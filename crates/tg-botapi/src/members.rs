//! Chat members kept as they change, as grammY's chat-members plugin keeps
//! them: from the `chat_member` and `my_chat_member` updates, and from
//! `getChatMember` for those not seen yet.
//!
//! ```no_run
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::members::ChatMembers;
//! use tg_botapi::types::Message;
//! use tg_botapi::Bot;
//!
//! # async fn example() -> Result<(), tg_botapi::Error> {
//! let members = ChatMembers::new();
//! Dispatcher::new()
//!     .chat_members(&members)
//!     .on_message(filters::command(&["status"]), {
//!         let members = members.clone();
//!         move |ctx, message: Message| {
//!             let members = members.clone();
//!             async move {
//!                 let user = message.from.as_ref().ok_or("no sender")?;
//!                 let member = members.get(&ctx.bot, message.chat.id, user.id).await?;
//!                 let text = if member.is_present() { "You're in" } else { "You're not in" };
//!                 ctx.bot.send_message(&message, text).await?;
//!                 Ok(())
//!             }
//!         }
//!     })
//!     .run(Bot::new(std::env::var("TG_BOT_TOKEN").unwrap()))
//!     .await
//! # }
//! ```
//!
//! Telegram sends `chat_member` updates only to bots that are admins of the
//! chat, and only when asked for them, which
//! [`Dispatcher::chat_members`](crate::dispatcher::Dispatcher::chat_members)
//! does.

use std::sync::Arc;

use crate::dispatcher::{BoxError, BoxFuture, Context};
use crate::session::{MemoryStorage, Storage};
use crate::types::{ChatMember, ChatMemberUpdated, Update, User};
use crate::Bot;

/// Members kept in `S`, by chat and user. Clones share them.
pub struct ChatMembers<S = MemoryStorage<ChatMember>> {
    storage: Arc<S>,
    keep_left: bool,
    every_sender: bool,
}

impl<S> Clone for ChatMembers<S> {
    fn clone(&self) -> Self {
        Self {
            storage: self.storage.clone(),
            keep_left: self.keep_left,
            every_sender: self.every_sender,
        }
    }
}

impl ChatMembers {
    /// Members kept in memory.
    pub fn new() -> Self {
        Self::with_storage(MemoryStorage::new())
    }
}

impl Default for ChatMembers {
    fn default() -> Self {
        Self::new()
    }
}

/// The key a member is kept under: the chat's id and the user's.
pub fn key(chat_id: i64, user_id: i64) -> String {
    format!("{chat_id}_{user_id}")
}

impl<S: Storage<ChatMember>> ChatMembers<S> {
    /// Members kept in a storage of your own, such as a
    /// [`FileStorage`](crate::session::FileStorage).
    pub fn with_storage(storage: S) -> Self {
        Self {
            storage: Arc::new(storage),
            keep_left: false,
            every_sender: false,
        }
    }

    /// Keeps users who left or were banned, too. By default they are
    /// forgotten.
    pub fn keep_left(mut self, keep: bool) -> Self {
        self.keep_left = keep;
        self
    }

    /// Also looks up, and so keeps, the sender of every update in a group
    /// or channel, as grammY's aggressive storage does. Each sender not
    /// kept yet costs a `getChatMember` before the handlers run.
    pub fn every_sender(mut self, every: bool) -> Self {
        self.every_sender = every;
        self
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    /// Keeps the new state of a member.
    pub async fn record(&self, changed: &ChatMemberUpdated) -> Result<(), BoxError> {
        match changed.new_chat_member.user() {
            Some(user) => self.put(changed.chat.id, user.id, &changed.new_chat_member).await,
            None => Ok(()),
        }
    }

    /// A member: as kept, or else as `getChatMember` says, which is then
    /// kept.
    pub async fn get(&self, bot: &Bot, chat_id: i64, user_id: i64) -> Result<ChatMember, BoxError> {
        if let Some(member) = self.cached(chat_id, user_id).await? {
            return Ok(member);
        }
        let member = bot.get_chat_member(chat_id, user_id).await?;
        self.put(chat_id, user_id, &member).await?;
        Ok(member)
    }

    /// A member as kept, without asking Telegram.
    pub async fn cached(&self, chat_id: i64, user_id: i64) -> Result<Option<ChatMember>, BoxError> {
        self.storage.read(&key(chat_id, user_id)).await
    }

    /// Forgets a member, so that the next [`get`](Self::get) asks again.
    pub async fn forget(&self, chat_id: i64, user_id: i64) -> Result<(), BoxError> {
        self.storage.delete(&key(chat_id, user_id)).await
    }

    async fn put(&self, chat_id: i64, user_id: i64, member: &ChatMember) -> Result<(), BoxError> {
        let key = key(chat_id, user_id);
        if self.keep_left || member.is_present() {
            self.storage.write(&key, member).await
        } else {
            self.storage.delete(&key).await
        }
    }

    /// What the dispatcher runs for an update, before its handlers.
    pub(crate) fn watch(&self, ctx: &Context, update: &Update) -> Option<BoxFuture> {
        let changed = update.chat_member.as_deref().or(update.my_chat_member.as_deref());
        if let Some(changed) = changed {
            let (members, changed) = (self.clone(), changed.clone());
            return Some(Box::pin(async move { members.record(&changed).await }));
        }
        if !self.every_sender {
            return None;
        }
        let chat = update.chat().filter(|chat| chat.kind != "private")?;
        let (members, bot, chat_id, user_id) = (self.clone(), ctx.bot.clone(), chat.id, update.from()?.id);
        Some(Box::pin(
            async move { members.get(&bot, chat_id, user_id).await.map(drop) },
        ))
    }
}

impl ChatMember {
    /// The user, unless the kind of member is one this version doesn't know.
    pub fn user(&self) -> Option<&User> {
        match self {
            ChatMember::Owner(member) => Some(&member.user),
            ChatMember::Administrator(member) => Some(&member.user),
            ChatMember::Member(member) => Some(&member.user),
            ChatMember::Restricted(member) => Some(&member.user),
            ChatMember::Left(member) => Some(&member.user),
            ChatMember::Banned(member) => Some(&member.user),
            ChatMember::Unknown(_) => None,
        }
    }

    /// Whether the user is in the chat: its owner, an admin, a member, or
    /// restricted but still a member.
    pub fn is_present(&self) -> bool {
        match self {
            ChatMember::Owner(_) | ChatMember::Administrator(_) | ChatMember::Member(_) => true,
            ChatMember::Restricted(member) => member.is_member,
            ChatMember::Left(_) | ChatMember::Banned(_) | ChatMember::Unknown(_) => false,
        }
    }
}

/// What a member is, or a group of what members can be, for
/// [`filters::member_change`](crate::dispatcher::filters::member_change),
/// as grammY's `chatMemberFilter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberStatus {
    /// In the chat: the owner, an admin, a member, or restricted but
    /// still a member.
    In,
    /// Not in it: left, banned, or restricted and not a member.
    Out,
    /// In it and not restricted: the owner, an admin or a member.
    Free,
    /// The owner or an admin.
    Admin,
    /// A member, restricted or not, who is no admin.
    Regular,
    Owner,
    Administrator,
    Member,
    Restricted,
    Left,
    Banned,
}

impl MemberStatus {
    pub fn matches(self, member: &ChatMember) -> bool {
        use ChatMember as M;
        match self {
            Self::In => member.is_present(),
            Self::Out => !member.is_present() && !matches!(member, M::Unknown(_)),
            Self::Free => matches!(member, M::Owner(_) | M::Administrator(_) | M::Member(_)),
            Self::Admin => matches!(member, M::Owner(_) | M::Administrator(_)),
            Self::Regular => matches!(member, M::Member(_) | M::Restricted(_)),
            Self::Owner => matches!(member, M::Owner(_)),
            Self::Administrator => matches!(member, M::Administrator(_)),
            Self::Member => matches!(member, M::Member(_)),
            Self::Restricted => matches!(member, M::Restricted(_)),
            Self::Left => matches!(member, M::Left(_)),
            Self::Banned => matches!(member, M::Banned(_)),
        }
    }
}
