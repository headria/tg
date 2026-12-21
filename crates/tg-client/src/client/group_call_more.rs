//! Taking part in group calls, up to the media: joining and leaving with
//! the VoIP library's parameters, sharing a screen, who to join as, the
//! streams of a live stream and its RTMP address, Stars sent to a call,
//! the call's chat, and conference calls with their blockchain of keys.

use tg_tl::{enums, functions, types};

use super::group_calls::{call_in, GroupCall, GroupCallRef};
use super::messages::updates_of;
use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// How to join a group call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JoinCall {
    /// As this channel or group, rather than as the account itself.
    pub join_as: Option<PeerId>,
    pub muted: bool,
    pub video_stopped: bool,
    /// A speaker's invite link's hash, to join able to speak.
    pub invite_hash: Option<String>,
    /// For a conference call: this side's public key and its block of the
    /// call's chain.
    pub conference: Option<([u8; 32], Vec<u8>)>,
}

/// One of a live stream's channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamChannel {
    pub channel: i32,
    pub scale: i32,
    pub last_timestamp_ms: i64,
}

/// What part of a live stream to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamPart {
    /// The sound of everyone, mixed.
    Audio,
    /// A video channel, from [`Client::stream_channels_in`], in a quality:
    /// 0 for a thumbnail, 1 for medium and 2 for full.
    Video { channel: i32, quality: i32 },
}

/// What a live stream's server gave for a chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamChunk {
    /// The chunk, as the stream's media library reads it.
    Ready(Vec<u8>),
    /// Not streamed yet: ask again a little later, nearer the live edge.
    NotYet,
    /// The call must be joined before its stream can be fetched.
    JoinFirst,
}

/// The most bytes that a chunk of sound, and of video, may have.
const AUDIO_CHUNK: i32 = 128 * 1024;
const VIDEO_CHUNK: i32 = 512 * 1024;

/// Who sent Stars to a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallDonor {
    /// `None` when anonymous.
    pub peer: Option<PeerId>,
    pub stars: i64,
    pub top: bool,
    /// This account.
    pub me: bool,
}

/// A conference call to make.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewConference {
    pub muted: bool,
    pub video_stopped: bool,
    /// To join at once: this side's public key, its block of the chain and
    /// the VoIP library's parameters.
    pub join: Option<([u8; 32], Vec<u8>, String)>,
}

fn json(data: &str) -> enums::DataJSON {
    types::DataJSON { data: data.to_owned() }.into()
}

/// The parameters that the server answers a join with.
fn connection_in(updates: &enums::Updates, presentation: bool) -> Option<String> {
    updates_of(updates).into_iter().find_map(|update| match update {
        enums::Update::GroupCallConnection(update) if update.presentation == presentation => {
            let enums::DataJSON::DataJSON(json) = update.params;
            Some(json.data)
        }
        _ => None,
    })
}

impl Client {
    async fn join_as_peer(&self, join_as: Option<PeerId>) -> Result<enums::InputPeer, Error> {
        match join_as {
            Some(peer) => self.input_peer(peer).await,
            None => Ok(enums::InputPeer::InputPeerSelf),
        }
    }

    /// Joins a group call with the VoIP library's parameters, as JSON.
    /// Gives the server's parameters for the library.
    pub async fn join_group_call(&self, call: GroupCallRef, params: &str, join: JoinCall) -> Result<String, Error> {
        let (public_key, block) = join.conference.unzip();
        let request = functions::phone::JoinGroupCall {
            muted: join.muted,
            video_stopped: join.video_stopped,
            call: call.to_raw(),
            join_as: self.join_as_peer(join.join_as).await?,
            invite_hash: join.invite_hash,
            public_key,
            block,
            params: json(params),
        };
        let updates = self.invoke(&request).await?;
        connection_in(&updates, false).ok_or(Error::Unexpected("no parameters in the answer"))
    }

    /// Leaves a group call; `source` is the library's audio source id.
    pub async fn leave_group_call(&self, call: GroupCallRef, source: i32) -> Result<(), Error> {
        let request = functions::phone::LeaveGroupCall {
            call: call.to_raw(),
            source,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Starts sharing the screen in a group call. Gives the server's
    /// parameters for the library.
    pub async fn start_screen_share(&self, call: GroupCallRef, params: &str) -> Result<String, Error> {
        let request = functions::phone::JoinGroupCallPresentation {
            call: call.to_raw(),
            params: json(params),
        };
        let updates = self.invoke(&request).await?;
        connection_in(&updates, true).ok_or(Error::Unexpected("no parameters in the answer"))
    }

    pub async fn stop_screen_share(&self, call: GroupCallRef) -> Result<(), Error> {
        let request = functions::phone::LeaveGroupCallPresentation { call: call.to_raw() };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Of these audio sources, the ones that the server still has in the
    /// call: to check that this side is still connected.
    pub async fn check_group_call(&self, call: GroupCallRef, sources: &[i32]) -> Result<Vec<i32>, Error> {
        let request = functions::phone::CheckGroupCall {
            call: call.to_raw(),
            sources: sources.to_vec(),
        };
        self.invoke(&request).await
    }

    /// Whom this account can join a chat's group calls as.
    pub async fn group_call_join_as(&self, chat: PeerId) -> Result<Vec<PeerId>, Error> {
        let request = functions::phone::GetGroupCallJoinAs {
            peer: self.input_peer(chat).await?,
        };
        let enums::phone::JoinAsPeers::JoinAsPeers(answer) = self.invoke(&request).await?;
        Ok(answer.peers.iter().map(PeerId::from_peer).collect())
    }

    /// Whom to join a chat's group calls as, from now on.
    pub async fn set_default_join_as(&self, chat: PeerId, join_as: PeerId) -> Result<(), Error> {
        let request = functions::phone::SaveDefaultGroupCallJoinAs {
            peer: self.input_peer(chat).await?,
            join_as: self.input_peer(join_as).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Whom to send messages in a call's chat as, from now on.
    pub async fn set_default_call_send_as(&self, call: GroupCallRef, send_as: PeerId) -> Result<(), Error> {
        let request = functions::phone::SaveDefaultSendAs {
            call: call.to_raw(),
            send_as: self.input_peer(send_as).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// A live stream's channels, asked of this account's own data centre;
    /// [`stream_channels_in`](Self::stream_channels_in) asks the one that
    /// serves the stream, as the apps do.
    pub async fn stream_channels(&self, call: GroupCallRef) -> Result<Vec<StreamChannel>, Error> {
        let request = functions::phone::GetGroupCallStreamChannels { call: call.to_raw() };
        let enums::phone::GroupCallStreamChannels::GroupCallStreamChannels(answer) = self.invoke(&request).await?;
        Ok(answer.channels.into_iter().map(stream_channel).collect())
    }

    /// A live stream's channels, from the data centre that serves it
    /// ([`GroupCall::stream_dc_id`]).
    pub async fn stream_channels_in(&self, call: GroupCallRef, stream_dc: i32) -> Result<Vec<StreamChannel>, Error> {
        let request = functions::phone::GetGroupCallStreamChannels { call: call.to_raw() };
        let enums::phone::GroupCallStreamChannels::GroupCallStreamChannels(answer) =
            self.invoke_in_dc(stream_dc, &request).await?;
        Ok(answer.channels.into_iter().map(stream_channel).collect())
    }

    /// Where a live stream is now, in milliseconds: the last chunk's time
    /// on its main channel (1, at scale 0), or on its first; `None` before
    /// anything was streamed.
    pub async fn stream_live_edge(&self, call: GroupCallRef, stream_dc: i32) -> Result<Option<i64>, Error> {
        let channels = self.stream_channels_in(call, stream_dc).await?;
        let main = channels
            .iter()
            .find(|channel| channel.channel == 1 && channel.scale == 0)
            .or(channels.first());
        Ok(main.map(|channel| channel.last_timestamp_ms).filter(|time| *time >= 0))
    }

    /// A chunk of a live stream, from the data centre that serves it: the
    /// one that starts at `time_ms` and lasts `1000 >> scale`
    /// milliseconds. A chunk not streamed yet is [`StreamChunk::NotYet`]
    /// (short flood waits are slept through first, as for any request).
    pub async fn stream_chunk(
        &self,
        call: GroupCallRef,
        stream_dc: i32,
        time_ms: i64,
        scale: i32,
        part: StreamPart,
    ) -> Result<StreamChunk, Error> {
        let (video_channel, video_quality, limit) = match part {
            StreamPart::Audio => (None, None, AUDIO_CHUNK),
            StreamPart::Video { channel, quality } => (Some(channel), Some(quality), VIDEO_CHUNK),
        };
        let request = functions::upload::GetFile {
            precise: false,
            cdn_supported: false,
            location: types::InputGroupCallStream {
                call: call.to_raw(),
                time_ms,
                scale,
                video_channel,
                video_quality,
            }
            .into(),
            offset: 0,
            limit,
        };
        match self.invoke_in_dc(stream_dc, &request).await {
            Ok(enums::upload::File::File(file)) => Ok(StreamChunk::Ready(file.bytes)),
            Ok(enums::upload::File::CdnRedirect(_)) => Err(Error::Unexpected("a stream chunk on a CDN")),
            Err(Error::Rpc(error)) if error.is("TIME_TOO_BIG") || error.is("FLOOD_WAIT") => Ok(StreamChunk::NotYet),
            Err(Error::Rpc(error)) if error.is("GROUPCALL_JOIN_MISSING") => Ok(StreamChunk::JoinFirst),
            Err(error) => Err(error),
        }
    }

    /// The address and key to stream to a chat from an outside app over
    /// RTMP; `revoke` makes a new key. `live_story` for a live story.
    pub async fn stream_rtmp_url(
        &self,
        chat: PeerId,
        revoke: bool,
        live_story: bool,
    ) -> Result<(String, String), Error> {
        let request = functions::phone::GetGroupCallStreamRtmpUrl {
            live_story,
            peer: self.input_peer(chat).await?,
            revoke,
        };
        let enums::phone::GroupCallStreamRtmpUrl::GroupCallStreamRtmpUrl(answer) = self.invoke(&request).await?;
        Ok((answer.url, answer.key))
    }

    /// How many Stars a call got, and from whom.
    pub async fn group_call_stars(&self, call: GroupCallRef) -> Result<(i64, Vec<CallDonor>), Error> {
        let request = functions::phone::GetGroupCallStars { call: call.to_raw() };
        let enums::phone::GroupCallStars::GroupCallStars(answer) = self.invoke(&request).await?;
        let donors = answer
            .top_donors
            .into_iter()
            .map(|enums::GroupCallDonor::GroupCallDonor(donor)| CallDonor {
                peer: donor.peer_id.as_ref().map(PeerId::from_peer),
                stars: donor.stars,
                top: donor.top,
                me: donor.my,
            })
            .collect();
        Ok((answer.total_stars, donors))
    }

    /// Sends a message to a call's chat, paying up to `paid_stars` where
    /// it charges.
    pub async fn send_group_call_message(
        &self,
        call: GroupCallRef,
        text: &str,
        entities: Vec<enums::MessageEntity>,
        paid_stars: Option<i64>,
        send_as: Option<PeerId>,
    ) -> Result<(), Error> {
        let send_as = match send_as {
            Some(peer) => Some(self.input_peer(peer).await?),
            None => None,
        };
        let request = functions::phone::SendGroupCallMessage {
            call: call.to_raw(),
            random_id: super::messages::random_id(),
            message: types::TextWithEntities {
                text: text.to_owned(),
                entities,
            }
            .into(),
            allow_paid_stars: paid_stars,
            send_as,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes messages from a call's chat, reporting them as spam too.
    pub async fn delete_group_call_messages(
        &self,
        call: GroupCallRef,
        ids: &[i32],
        report_spam: bool,
    ) -> Result<(), Error> {
        let request = functions::phone::DeleteGroupCallMessages {
            report_spam,
            call: call.to_raw(),
            messages: ids.to_vec(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes everything that one member wrote in a call's chat.
    pub async fn delete_group_call_member_messages(
        &self,
        call: GroupCallRef,
        member: PeerId,
        report_spam: bool,
    ) -> Result<(), Error> {
        let request = functions::phone::DeleteGroupCallParticipantMessages {
            report_spam,
            call: call.to_raw(),
            participant: self.input_peer(member).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Sends a message that the call's members encrypted among themselves.
    pub async fn send_group_call_encrypted(&self, call: GroupCallRef, data: Vec<u8>) -> Result<(), Error> {
        let request = functions::phone::SendGroupCallEncryptedMessage {
            call: call.to_raw(),
            encrypted_message: data,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Makes a conference call. Gives the call, and when joining at once,
    /// the server's parameters for the library.
    pub async fn create_conference_call(
        &self,
        conference: NewConference,
    ) -> Result<(GroupCall, Option<String>), Error> {
        let join = conference.join.is_some();
        let (public_key, block, params) = match conference.join {
            Some((key, block, params)) => (Some(key), Some(block), Some(json(&params))),
            None => (None, None, None),
        };
        let request = functions::phone::CreateConferenceCall {
            muted: conference.muted,
            video_stopped: conference.video_stopped,
            join,
            random_id: i32::from_le_bytes(tg_crypto::random_array()),
            public_key,
            block,
            params,
        };
        let updates = self.invoke(&request).await?;
        let call = call_in(&updates).ok_or(Error::Unexpected("the new call is not in the answer"))?;
        Ok((call, connection_in(&updates, false)))
    }

    /// Invites a user to a conference call.
    pub async fn invite_to_conference(&self, call: GroupCallRef, user: PeerId, video: bool) -> Result<(), Error> {
        let request = functions::phone::InviteConferenceCallParticipant {
            video,
            call: call.to_raw(),
            user_id: self.input_user(user).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Declines an invite to a conference call, by the message that it came in.
    pub async fn decline_conference_invite(&self, message_id: i32) -> Result<(), Error> {
        self.invoke(&functions::phone::DeclineConferenceCallInvite { msg_id: message_id })
            .await?;
        Ok(())
    }

    /// Removes members from a conference call, by user id, with the block
    /// that takes them off the chain; `only_left` for those who left
    /// already, `kick` to keep them out.
    pub async fn remove_conference_members(
        &self,
        call: GroupCallRef,
        user_ids: &[i64],
        block: Vec<u8>,
        only_left: bool,
        kick: bool,
    ) -> Result<(), Error> {
        let request = functions::phone::DeleteConferenceCallParticipants {
            only_left,
            kick,
            call: call.to_raw(),
            ids: user_ids.to_vec(),
            block,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Adds a block to a conference call's chain.
    pub async fn send_conference_block(&self, call: GroupCallRef, block: Vec<u8>) -> Result<(), Error> {
        let request = functions::phone::SendConferenceCallBroadcast {
            call: call.to_raw(),
            block,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Blocks of a conference call's chain, from `offset`. Gives them and
    /// the offset to go on from.
    pub async fn conference_blocks(
        &self,
        call: GroupCallRef,
        sub_chain_id: i32,
        offset: i32,
        limit: i32,
    ) -> Result<(Vec<Vec<u8>>, i32), Error> {
        let request = functions::phone::GetGroupCallChainBlocks {
            call: call.to_raw(),
            sub_chain_id,
            offset,
            limit,
        };
        let updates = self.invoke(&request).await?;
        updates_of(&updates)
            .into_iter()
            .find_map(|update| match update {
                enums::Update::GroupCallChainBlocks(update) if update.sub_chain_id == sub_chain_id => {
                    Some((update.blocks, update.next_offset))
                }
                _ => None,
            })
            .ok_or(Error::Unexpected("no blocks in the answer"))
    }
}

fn stream_channel(channel: enums::GroupCallStreamChannel) -> StreamChannel {
    let enums::GroupCallStreamChannel::GroupCallStreamChannel(channel) = channel;
    StreamChannel {
        channel: channel.channel,
        scale: channel.scale,
        last_timestamp_ms: channel.last_timestamp_ms,
    }
}
