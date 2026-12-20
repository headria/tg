//! A chat's settings beyond its title, photo and permissions: slow mode,
//! auto-delete timers, who may write, and how it shows its posts and
//! members. Most of them are for channels and supergroups.

use tg_tl::{enums, functions, RemoteCall};

use super::Client;
use crate::peers::{CachedPeer, PeerId};
use crate::Error;

/// A chat that this account can send messages as, in some chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendAs {
    pub chat: PeerId,
    /// Only Premium accounts can send as it.
    pub premium_required: bool,
}

impl Client {
    /// Runs a request that answers with updates: [`invoke`](Self::invoke)
    /// takes those in.
    async fn apply<R>(&self, request: &R) -> Result<(), Error>
    where
        R: RemoteCall<Return = enums::Updates>,
    {
        self.invoke(request).await.map(drop)
    }

    /// The chats of an answer that lists them, from the peer cache that it filled.
    pub(super) fn chats_of(&self, chats: enums::messages::Chats) -> Vec<CachedPeer> {
        let chats = match chats {
            enums::messages::Chats::Chats(chats) => chats.chats,
            enums::messages::Chats::Slice(chats) => chats.chats,
        };
        chats
            .iter()
            .filter_map(|chat| match chat {
                enums::Chat::Chat(chat) => Some(PeerId::Chat(chat.id)),
                enums::Chat::Channel(chat) => Some(PeerId::Channel(chat.id)),
                _ => None,
            })
            .filter_map(|id| self.cached_peer(id))
            .collect()
    }

    /// Lets members of a supergroup send a message only once in so many
    /// seconds: 0 (off), 10, 30, 60, 300, 900 or 3600.
    pub async fn set_slow_mode(&self, chat: PeerId, seconds: i32) -> Result<(), Error> {
        let request = functions::channels::ToggleSlowMode {
            channel: self.input_channel(chat)?,
            seconds,
        };
        self.apply(&request).await
    }

    /// Deletes new messages in a chat this many seconds after they are
    /// sent, or with 0, stops. Telegram allows a day, a week or a month.
    pub async fn set_chat_ttl(&self, chat: PeerId, seconds: i32) -> Result<(), Error> {
        let request = functions::messages::SetHistoryTTL {
            peer: self.input_peer(chat).await?,
            period: seconds,
        };
        self.apply(&request).await
    }

    /// Stops, or with `false`, lets, members forward and save what is in a chat.
    pub async fn set_protected_content(&self, chat: PeerId, protected: bool) -> Result<(), Error> {
        let request = functions::messages::ToggleNoForwards {
            peer: self.input_peer(chat).await?,
            enabled: protected,
            request_msg_id: None,
        };
        self.apply(&request).await
    }

    /// Signs a channel's posts with their authors' names, and with
    /// `profiles`, links their profiles.
    pub async fn set_signatures(&self, chat: PeerId, signatures: bool, profiles: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleSignatures {
            signatures_enabled: signatures,
            profiles_enabled: profiles,
            channel: self.input_channel(chat)?,
        };
        self.apply(&request).await
    }

    /// In a discussion group, lets only members write, rather than anyone
    /// who comments on the channel's posts.
    pub async fn set_join_to_send(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleJoinToSend {
            channel: self.input_channel(chat)?,
            enabled,
        };
        self.apply(&request).await
    }

    /// Makes those who join by a public link ask first, for an admin to approve.
    pub async fn set_join_requests(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleJoinRequest {
            apply_to_invites: false,
            channel: self.input_channel(chat)?,
            enabled,
            guard_bot: None,
        };
        self.apply(&request).await
    }

    /// Hides a supergroup's earlier messages from new members, or with
    /// `false`, shows them.
    pub async fn set_history_hidden(&self, chat: PeerId, hidden: bool) -> Result<(), Error> {
        let request = functions::channels::TogglePreHistoryHidden {
            channel: self.input_channel(chat)?,
            enabled: hidden,
        };
        self.apply(&request).await
    }

    /// Hides a supergroup's member list from its members, admins aside.
    pub async fn set_members_hidden(&self, chat: PeerId, hidden: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleParticipantsHidden {
            channel: self.input_channel(chat)?,
            enabled: hidden,
        };
        self.apply(&request).await
    }

    /// Lets Telegram remove spam in a big supergroup by itself.
    pub async fn set_anti_spam(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleAntiSpam {
            channel: self.input_channel(chat)?,
            enabled,
        };
        self.apply(&request).await
    }

    /// The chats that this account can send messages as in a chat: itself,
    /// and the channels it owns.
    pub async fn send_as_chats(&self, chat: PeerId) -> Result<Vec<SendAs>, Error> {
        let request = functions::channels::GetSendAs {
            for_paid_reactions: false,
            for_live_stories: false,
            peer: self.input_peer(chat).await?,
        };
        let enums::channels::SendAsPeers::SendAsPeers(answer) = self.invoke(&request).await?;
        Ok(answer
            .peers
            .iter()
            .map(|enums::SendAsPeer::SendAsPeer(peer)| SendAs {
                chat: PeerId::from_peer(&peer.peer),
                premium_required: peer.premium_required,
            })
            .collect())
    }

    /// Sends this account's messages in a chat as another chat, from
    /// [`send_as_chats`](Self::send_as_chats), until changed.
    pub async fn set_send_as(&self, chat: PeerId, send_as: PeerId) -> Result<(), Error> {
        let request = functions::messages::SaveDefaultSendAs {
            peer: self.input_peer(chat).await?,
            send_as: self.input_peer(send_as).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Channels like a channel, or with `None`, like the ones this account
    /// joined.
    pub async fn similar_channels(&self, chat: Option<PeerId>) -> Result<Vec<CachedPeer>, Error> {
        let channel = match chat {
            Some(chat) => Some(self.input_channel(chat)?),
            None => None,
        };
        let request = functions::channels::GetChannelRecommendations { channel };
        Ok(self.chats_of(self.invoke(&request).await?))
    }

    /// How many of a chat's members are online now.
    pub async fn online_count(&self, chat: PeerId) -> Result<i32, Error> {
        let request = functions::messages::GetOnlines {
            peer: self.input_peer(chat).await?,
        };
        let enums::ChatOnlines::ChatOnlines(online) = self.invoke(&request).await?;
        Ok(online.onlines)
    }

    /// Links a supergroup to a channel for comments on its posts, or with
    /// `None`, unlinks the one it has.
    pub async fn set_discussion_group(&self, channel: PeerId, group: Option<PeerId>) -> Result<(), Error> {
        let group = match group {
            Some(group) => self.input_channel(group)?,
            None => enums::InputChannel::Empty,
        };
        let request = functions::channels::SetDiscussionGroup {
            broadcast: self.input_channel(channel)?,
            group,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The supergroups that this account could link to a channel for comments.
    pub async fn discussion_group_candidates(&self) -> Result<Vec<CachedPeer>, Error> {
        Ok(self.chats_of(self.invoke(&functions::channels::GetGroupsForDiscussion {}).await?))
    }

    /// The public channels and supergroups that this account owns.
    pub async fn owned_public_chats(&self) -> Result<Vec<CachedPeer>, Error> {
        let request = functions::channels::GetAdminedPublicChannels {
            by_location: false,
            check_limit: false,
            for_personal: false,
            for_community_peer: false,
        };
        Ok(self.chats_of(self.invoke(&request).await?))
    }

    /// Unpins every message in a chat, or in one of its forum topics.
    pub async fn unpin_all_messages(&self, chat: PeerId, topic: Option<i32>) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        self.until_done(chat, || functions::messages::UnpinAllMessages {
            peer: peer.clone(),
            top_msg_id: topic,
            saved_peer_id: None,
        })
        .await
    }

    /// Deletes everything that a member sent in a supergroup.
    pub async fn delete_member_history(&self, chat: PeerId, member: PeerId) -> Result<(), Error> {
        let channel = self.input_channel(chat)?;
        let participant = self.input_peer(member).await?;
        self.until_done(chat, || functions::channels::DeleteParticipantHistory {
            channel: channel.clone(),
            participant: participant.clone(),
        })
        .await
    }

    /// Makes another member a chat's owner. Needs this account's two-step
    /// verification password.
    pub async fn transfer_chat_ownership(&self, chat: PeerId, to: PeerId, password: &str) -> Result<(), Error> {
        let settings = self.password_settings().await?;
        let request = functions::messages::EditChatCreator {
            peer: self.input_peer(chat).await?,
            user_id: self.input_user(to).await?,
            password: self.proof_of(&settings, password).await?,
        };
        self.apply(&request).await
    }
}
