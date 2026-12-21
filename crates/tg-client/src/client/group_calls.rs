//! Group calls and live streams in groups and channels: what one is, who
//! is in it, and running it as an admin. Taking part, with sound and video,
//! needs WebRTC, which this library leaves to others.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::messages::updates_of;
use super::{Client, FullChat};
use crate::peers::PeerId;
use crate::Error;

/// Names a group call in requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroupCallRef {
    pub id: i64,
    pub access_hash: i64,
}

impl GroupCallRef {
    fn from_raw(call: &enums::InputGroupCall) -> Option<Self> {
        match call {
            enums::InputGroupCall::InputGroupCall(call) => Some(Self {
                id: call.id,
                access_hash: call.access_hash,
            }),
            _ => None,
        }
    }

    pub fn to_raw(self) -> enums::InputGroupCall {
        types::InputGroupCall {
            id: self.id,
            access_hash: self.access_hash,
        }
        .into()
    }
}

/// A group call or live stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupCall {
    pub id: i64,
    pub access_hash: i64,
    pub title: Option<String>,
    pub participants_count: i32,
    /// It has ended, after this many seconds.
    pub ended_after: Option<i32>,
    /// Starts at this time, in seconds since 1970, if it is scheduled.
    pub schedule_date: Option<i32>,
    /// This account asked to be told when it starts.
    pub schedule_start_subscribed: bool,
    /// New members join muted.
    pub join_muted: bool,
    pub can_change_join_muted: bool,
    /// Being recorded since then, in seconds since 1970.
    pub record_start_date: Option<i32>,
    pub record_video: bool,
    /// A stream from an outside app over RTMP.
    pub rtmp_stream: bool,
    /// Only the speakers are listed.
    pub listeners_hidden: bool,
    pub invite_link: Option<String>,
    pub version: i32,
    /// The data centre that serves its live stream, for
    /// [`Client::stream_chunk`].
    pub stream_dc_id: Option<i32>,
}

impl GroupCall {
    pub fn from_raw(call: &enums::GroupCall) -> Self {
        match call {
            enums::GroupCall::Discarded(call) => Self {
                id: call.id,
                access_hash: call.access_hash,
                ended_after: Some(call.duration),
                ..Self::default()
            },
            enums::GroupCall::GroupCall(call) => Self {
                id: call.id,
                access_hash: call.access_hash,
                title: call.title.clone(),
                participants_count: call.participants_count,
                ended_after: None,
                schedule_date: call.schedule_date,
                schedule_start_subscribed: call.schedule_start_subscribed,
                join_muted: call.join_muted,
                can_change_join_muted: call.can_change_join_muted,
                record_start_date: call.record_start_date,
                record_video: call.record_video_active,
                rtmp_stream: call.rtmp_stream,
                listeners_hidden: call.listeners_hidden,
                invite_link: call.invite_link.clone(),
                version: call.version,
                stream_dc_id: call.stream_dc_id,
            },
        }
    }

    pub fn reference(&self) -> GroupCallRef {
        GroupCallRef {
            id: self.id,
            access_hash: self.access_hash,
        }
    }
}

/// Someone in a group call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallMember {
    /// A user, or a chat they speak as.
    pub peer: PeerId,
    /// When they joined, and last spoke, in seconds since 1970.
    pub date: i32,
    pub active_date: Option<i32>,
    pub muted: bool,
    /// Muted, but may unmute themselves.
    pub can_self_unmute: bool,
    /// Muted for this account only.
    pub muted_by_you: bool,
    /// How loud, where 10000 is as sent.
    pub volume: Option<i32>,
    pub raised_hand: bool,
    pub video: bool,
    pub screen: bool,
    pub left: bool,
    pub just_joined: bool,
    /// This account.
    pub is_self: bool,
    pub about: Option<String>,
}

impl CallMember {
    fn from_raw(member: &enums::GroupCallParticipant) -> Self {
        let enums::GroupCallParticipant::GroupCallParticipant(member) = member;
        Self {
            peer: PeerId::from_peer(&member.peer),
            date: member.date,
            active_date: member.active_date,
            muted: member.muted,
            can_self_unmute: member.can_self_unmute,
            muted_by_you: member.muted_by_you,
            volume: member.volume,
            raised_hand: member.raise_hand_rating.is_some(),
            video: member.video.is_some(),
            screen: member.presentation.is_some(),
            left: member.left,
            just_joined: member.just_joined,
            is_self: member.is_self,
            about: member.about.clone(),
        }
    }
}

/// The members of a group call, page by page. See [`Client::group_call_members`].
pub struct CallMemberIter {
    client: Client,
    call: GroupCallRef,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<CallMember>,
    done: bool,
}

const BATCH: usize = 100;

impl CallMemberIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<CallMember>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let member = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&member, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(member)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let request = functions::phone::GetGroupParticipants {
            call: self.call.to_raw(),
            ids: Vec::new(),
            sources: Vec::new(),
            offset: self.offset.clone(),
            limit: self.remaining.unwrap_or(BATCH).min(BATCH) as i32,
        };
        let enums::phone::GroupParticipants::GroupParticipants(page) = self.client.invoke(&request).await?;
        if page.next_offset.is_empty() || page.participants.is_empty() {
            self.done = true;
        } else {
            self.offset = page.next_offset;
        }
        self.buffer.extend(page.participants.iter().map(CallMember::from_raw));
        Ok(())
    }
}

/// The call that an answer's updates are about.
pub(super) fn call_in(updates: &enums::Updates) -> Option<GroupCall> {
    updates_of(updates).iter().find_map(|update| match update {
        enums::Update::GroupCall(update) => Some(GroupCall::from_raw(&update.call)),
        _ => None,
    })
}

impl Client {
    /// The group call that a group or channel has going, or scheduled.
    pub async fn chat_group_call(&self, chat: PeerId) -> Result<Option<GroupCallRef>, Error> {
        let call = match self.get_chat(chat).await?.full {
            FullChat::Group(full) => full.call,
            FullChat::Channel(full) => full.call,
            FullChat::User(_) => None,
        };
        Ok(call.as_ref().and_then(GroupCallRef::from_raw))
    }

    /// A group call, as it is now.
    pub async fn group_call(&self, call: GroupCallRef) -> Result<GroupCall, Error> {
        let request = functions::phone::GetGroupCall {
            call: call.to_raw(),
            limit: 0,
        };
        let enums::phone::GroupCall::GroupCall(answer) = self.invoke(&request).await?;
        Ok(GroupCall::from_raw(&answer.call))
    }

    /// Who is in a group call, a hundred at a time.
    pub fn group_call_members(&self, call: GroupCallRef) -> CallMemberIter {
        CallMemberIter {
            client: self.clone(),
            call,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Starts a group call in a group or channel, or schedules one for a
    /// time in seconds since 1970. `rtmp` makes it a stream from an
    /// outside app.
    pub async fn create_group_call(
        &self,
        chat: PeerId,
        title: Option<&str>,
        schedule_date: Option<i32>,
        rtmp: bool,
    ) -> Result<GroupCall, Error> {
        let request = functions::phone::CreateGroupCall {
            rtmp_stream: rtmp,
            peer: self.input_peer(chat).await?,
            random_id: i32::from_le_bytes(tg_crypto::random_array()),
            title: title.map(str::to_owned),
            schedule_date,
        };
        let updates = self.invoke(&request).await?;
        call_in(&updates).ok_or(Error::Unexpected("the new call is not in the answer"))
    }

    async fn call_action<R>(&self, request: &R) -> Result<(), Error>
    where
        R: tg_tl::RemoteCall<Return = enums::Updates>,
    {
        self.invoke(request).await.map(drop)
    }

    /// Starts a scheduled group call now.
    pub async fn start_scheduled_group_call(&self, call: GroupCallRef) -> Result<(), Error> {
        self.call_action(&functions::phone::StartScheduledGroupCall { call: call.to_raw() })
            .await
    }

    /// Ends a group call for everyone.
    pub async fn end_group_call(&self, call: GroupCallRef) -> Result<(), Error> {
        self.call_action(&functions::phone::DiscardGroupCall { call: call.to_raw() })
            .await
    }

    pub async fn set_group_call_title(&self, call: GroupCallRef, title: &str) -> Result<(), Error> {
        let request = functions::phone::EditGroupCallTitle {
            call: call.to_raw(),
            title: title.to_owned(),
        };
        self.call_action(&request).await
    }

    /// Whether new members join muted.
    pub async fn set_group_call_join_muted(&self, call: GroupCallRef, muted: bool) -> Result<(), Error> {
        let request = functions::phone::ToggleGroupCallSettings {
            reset_invite_hash: false,
            call: call.to_raw(),
            join_muted: Some(muted),
            messages_enabled: None,
            send_paid_messages_stars: None,
        };
        self.call_action(&request).await
    }

    /// Makes the call's invite links stop working, for new ones.
    pub async fn reset_group_call_invite(&self, call: GroupCallRef) -> Result<(), Error> {
        let request = functions::phone::ToggleGroupCallSettings {
            reset_invite_hash: true,
            call: call.to_raw(),
            join_muted: None,
            messages_enabled: None,
            send_paid_messages_stars: None,
        };
        self.call_action(&request).await
    }

    /// Invites users to a group call.
    pub async fn invite_to_group_call(&self, call: GroupCallRef, users: &[PeerId]) -> Result<(), Error> {
        let request = functions::phone::InviteToGroupCall {
            call: call.to_raw(),
            users: self.input_users(users).await?,
        };
        self.call_action(&request).await
    }

    /// A link to a group call. With `speaker`, those who join by it may
    /// unmute themselves.
    pub async fn group_call_invite_link(&self, call: GroupCallRef, speaker: bool) -> Result<String, Error> {
        let request = functions::phone::ExportGroupCallInvite {
            can_self_unmute: speaker,
            call: call.to_raw(),
        };
        let enums::phone::ExportedGroupCallInvite::ExportedGroupCallInvite(invite) = self.invoke(&request).await?;
        Ok(invite.link)
    }

    /// Starts recording a group call, under a title, or with `None` stops.
    pub async fn record_group_call(&self, call: GroupCallRef, title: Option<&str>) -> Result<(), Error> {
        let request = functions::phone::ToggleGroupCallRecord {
            start: title.is_some(),
            video: false,
            call: call.to_raw(),
            title: title.map(str::to_owned),
            video_portrait: None,
        };
        self.call_action(&request).await
    }

    /// Asks to be told when a scheduled group call starts, or stops asking.
    pub async fn subscribe_to_group_call(&self, call: GroupCallRef, subscribed: bool) -> Result<(), Error> {
        let request = functions::phone::ToggleGroupCallStartSubscription {
            call: call.to_raw(),
            subscribed,
        };
        self.call_action(&request).await
    }

    async fn edit_call_member(
        &self,
        call: GroupCallRef,
        member: PeerId,
        muted: Option<bool>,
        volume: Option<i32>,
        raise_hand: Option<bool>,
    ) -> Result<(), Error> {
        let request = functions::phone::EditGroupCallParticipant {
            call: call.to_raw(),
            participant: self.input_peer(member).await?,
            muted,
            volume,
            raise_hand,
            video_stopped: None,
            video_paused: None,
            presentation_paused: None,
        };
        self.call_action(&request).await
    }

    /// Mutes or unmutes a member: for everyone, as an admin, or else for
    /// this account only.
    pub async fn mute_call_member(&self, call: GroupCallRef, member: PeerId, muted: bool) -> Result<(), Error> {
        self.edit_call_member(call, member, Some(muted), None, None).await
    }

    /// How loud a member is, from 1 to 20000, where 10000 is as sent.
    pub async fn set_call_member_volume(&self, call: GroupCallRef, member: PeerId, volume: i32) -> Result<(), Error> {
        self.edit_call_member(call, member, None, Some(volume.clamp(1, 20_000)), None)
            .await
    }

    /// Lowers a member's raised hand.
    pub async fn lower_call_member_hand(&self, call: GroupCallRef, member: PeerId) -> Result<(), Error> {
        self.edit_call_member(call, member, None, None, Some(false)).await
    }
}
