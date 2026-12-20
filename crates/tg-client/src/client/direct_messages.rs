//! A channel's direct messages: the chats users start with a channel, which
//! may charge Stars for each message, and the posts they suggest in them.

use tg_tl::{enums, functions, types};

use super::chat_tools::SavedDialogIter;
use super::{Client, StarsAmount};
use crate::peers::PeerId;
use crate::Error;

/// A post suggested to a channel: what it pays and when it should go out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SuggestedPost {
    /// Paid to the channel once the post is published.
    pub price: Option<StarsAmount>,
    /// When it should be published, in seconds since 1970.
    pub schedule_date: Option<i32>,
    /// Set by Telegram once the channel took or turned it down.
    pub accepted: bool,
    pub rejected: bool,
}

impl SuggestedPost {
    /// A post suggested for nothing, to go out when the channel says.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn price(mut self, price: StarsAmount) -> Self {
        self.price = Some(price);
        self
    }

    pub fn schedule(mut self, date: i32) -> Self {
        self.schedule_date = Some(date);
        self
    }

    pub fn from_raw(post: &enums::SuggestedPost) -> Self {
        let enums::SuggestedPost::SuggestedPost(post) = post;
        Self {
            price: post.price.as_ref().map(StarsAmount::from_raw),
            schedule_date: post.schedule_date,
            accepted: post.accepted,
            rejected: post.rejected,
        }
    }

    pub fn to_raw(self) -> enums::SuggestedPost {
        types::SuggestedPost {
            accepted: self.accepted,
            rejected: self.rejected,
            price: self.price.map(StarsAmount::to_raw),
            schedule_date: self.schedule_date,
        }
        .into()
    }
}

impl Client {
    /// Opens or closes a channel's direct messages, with the Stars each
    /// message costs (0 for free).
    pub async fn set_direct_messages(&self, channel: PeerId, enabled: bool, stars: i64) -> Result<(), Error> {
        self.update_message_price(channel, enabled, stars).await
    }

    /// Makes members pay this many Stars for each message in a supergroup;
    /// 0 for free. For a channel's direct messages, see
    /// [`set_direct_messages`](Self::set_direct_messages).
    pub async fn set_message_price(&self, chat: PeerId, stars: i64) -> Result<(), Error> {
        self.update_message_price(chat, false, stars).await
    }

    async fn update_message_price(&self, chat: PeerId, direct: bool, stars: i64) -> Result<(), Error> {
        let request = functions::channels::UpdatePaidMessagesPrice {
            broadcast_messages_allowed: direct,
            channel: self.input_channel(chat)?,
            send_paid_messages_stars: stars,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The chats with users in a channel's direct messages, as one of its
    /// admins, newest first.
    pub fn direct_chats(&self, channel: PeerId) -> SavedDialogIter {
        let mut chats = self.saved_dialogs();
        chats.parent = Some(channel);
        chats
    }

    /// Marks a chat in a channel's direct messages read, up to a message.
    pub async fn read_direct_chat(&self, channel: PeerId, user: PeerId, max_id: i32) -> Result<(), Error> {
        let request = functions::messages::ReadSavedHistory {
            parent_peer: self.input_peer(channel).await?,
            peer: self.input_peer(user).await?,
            max_id,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Deletes the messages of a chat in a channel's direct messages.
    pub async fn delete_direct_chat(&self, channel: PeerId, user: PeerId) -> Result<(), Error> {
        self.delete_saved(Some(channel), user).await
    }

    /// Deletes the messages saved from a chat in Saved Messages.
    pub async fn delete_saved_history(&self, chat: PeerId) -> Result<(), Error> {
        self.delete_saved(None, chat).await
    }

    async fn delete_saved(&self, parent: Option<PeerId>, chat: PeerId) -> Result<(), Error> {
        let parent_peer = match parent {
            Some(parent) => Some(self.input_peer(parent).await?),
            None => None,
        };
        let peer = self.input_peer(chat).await?;
        // A channel's messages keep its own sequence; Saved Messages, the account's.
        let sequence = parent.unwrap_or(chat);
        self.until_done(sequence, || functions::messages::DeleteSavedHistory {
            parent_peer: parent_peer.clone(),
            peer: peer.clone(),
            max_id: 0,
            min_date: None,
            max_date: None,
        })
        .await
    }

    /// Lets a user write without paying, or with `false`, makes them pay
    /// again; `refund` gives back what they paid. Without `channel` it is
    /// for this account's own chats, else for a channel's direct messages.
    pub async fn allow_free_messages(
        &self,
        user: PeerId,
        channel: Option<PeerId>,
        allowed: bool,
        refund: bool,
    ) -> Result<(), Error> {
        let parent_peer = match channel {
            Some(channel) => Some(self.input_peer(channel).await?),
            None => None,
        };
        let request = functions::account::ToggleNoPaidMessagesException {
            refund_charged: refund,
            require_payment: !allowed,
            parent_peer,
            user_id: self.input_user(user).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The Stars a user paid to write to this account, or to a channel's
    /// direct messages.
    pub async fn paid_messages_revenue(&self, user: PeerId, channel: Option<PeerId>) -> Result<i64, Error> {
        let parent_peer = match channel {
            Some(channel) => Some(self.input_peer(channel).await?),
            None => None,
        };
        let request = functions::account::GetPaidMessagesRevenue {
            parent_peer,
            user_id: self.input_user(user).await?,
        };
        let enums::account::PaidMessagesRevenue::PaidMessagesRevenue(revenue) = self.invoke(&request).await?;
        Ok(revenue.stars_amount)
    }

    /// Accepts a post suggested in a channel's direct messages, to go out
    /// at a time or, with none, now.
    pub async fn approve_suggested_post(
        &self,
        channel: PeerId,
        message_id: i32,
        schedule_date: Option<i32>,
    ) -> Result<(), Error> {
        let request = functions::messages::ToggleSuggestedPostApproval {
            reject: false,
            peer: self.input_peer(channel).await?,
            msg_id: message_id,
            schedule_date,
            reject_comment: None,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Turns down a post suggested in a channel's direct messages, saying why.
    pub async fn decline_suggested_post(
        &self,
        channel: PeerId,
        message_id: i32,
        comment: Option<&str>,
    ) -> Result<(), Error> {
        let request = functions::messages::ToggleSuggestedPostApproval {
            reject: true,
            peer: self.input_peer(channel).await?,
            msg_id: message_id,
            schedule_date: None,
            reject_comment: comment.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }
}
