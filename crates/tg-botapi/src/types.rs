//! The Bot API's types.
//!
//! Types with subtypes, such as [`ChatMember`] or [`InputMedia`], are
//! enums; each has an `Unknown` variant for kinds that a newer Bot API
//! sends, as they came. Optional flags and lists of responses are plain
//! `bool`s and `Vec`s, false and empty when the field is missing.

use serde::{Deserialize, Serialize};

pub use crate::input_file::InputFile;

#[allow(clippy::all, rustdoc::all)]
mod generated {
    use super::*;

    include!(concat!(env!("OUT_DIR"), "/types.rs"));
}

pub use generated::*;

/// A chat by its id, or a public chat by its `@username`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChatId {
    Id(i64),
    Username(String),
}

impl From<i64> for ChatId {
    fn from(id: i64) -> Self {
        Self::Id(id)
    }
}

impl From<&str> for ChatId {
    fn from(username: &str) -> Self {
        Self::from(username.to_owned())
    }
}

impl From<String> for ChatId {
    /// `@username`, with the `@` added when it is missing.
    fn from(username: String) -> Self {
        if username.starts_with('@') {
            Self::Username(username)
        } else {
            Self::Username(format!("@{username}"))
        }
    }
}

impl From<&Chat> for ChatId {
    fn from(chat: &Chat) -> Self {
        Self::Id(chat.id)
    }
}

impl From<&User> for ChatId {
    fn from(user: &User) -> Self {
        Self::Id(user.id)
    }
}

impl From<&Message> for ChatId {
    /// The chat that the message is in.
    fn from(message: &Message) -> Self {
        Self::Id(message.chat.id)
    }
}

/// Buttons under a message, or a keyboard in place of the user's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ReplyMarkup {
    Inline(InlineKeyboardMarkup),
    Keyboard(ReplyKeyboardMarkup),
    Remove(ReplyKeyboardRemove),
    ForceReply(ForceReply),
}

impl From<InlineKeyboardMarkup> for ReplyMarkup {
    fn from(markup: InlineKeyboardMarkup) -> Self {
        Self::Inline(markup)
    }
}

impl From<ReplyKeyboardMarkup> for ReplyMarkup {
    fn from(markup: ReplyKeyboardMarkup) -> Self {
        Self::Keyboard(markup)
    }
}

impl From<ReplyKeyboardRemove> for ReplyMarkup {
    fn from(markup: ReplyKeyboardRemove) -> Self {
        Self::Remove(markup)
    }
}

impl From<ForceReply> for ReplyMarkup {
    fn from(markup: ForceReply) -> Self {
        Self::ForceReply(markup)
    }
}

/// What an edit returns: the edited message, or just `true` for a message
/// that was sent inline.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageOrTrue {
    Message(Box<Message>),
    True,
}

impl MessageOrTrue {
    pub fn message(self) -> Option<Message> {
        match self {
            Self::Message(message) => Some(*message),
            Self::True => None,
        }
    }
}

impl Serialize for MessageOrTrue {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Message(message) => message.serialize(serializer),
            Self::True => serializer.serialize_bool(true),
        }
    }
}

impl<'de> Deserialize<'de> for MessageOrTrue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(match value {
            serde_json::Value::Bool(_) => Self::True,
            value => Self::Message(Box::new(from_value(value)?)),
        })
    }
}

/// How a text's formatting is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseMode {
    Html,
    MarkdownV2,
    /// The older Markdown, kept for old bots.
    Markdown,
}

impl From<ParseMode> for String {
    fn from(mode: ParseMode) -> Self {
        match mode {
            ParseMode::Html => "HTML",
            ParseMode::MarkdownV2 => "MarkdownV2",
            ParseMode::Markdown => "Markdown",
        }
        .into()
    }
}

/// A new message, as the update it would come in (with id 0): for what
/// takes an update, such as [`Scenes`](crate::scenes::Scenes).
impl From<Message> for Update {
    fn from(message: Message) -> Self {
        let mut update = Update::new(0);
        update.message = Some(Box::new(message));
        update
    }
}

impl From<&Message> for Update {
    fn from(message: &Message) -> Self {
        message.clone().into()
    }
}

/// A button press, as the update it would come in (with id 0).
impl From<CallbackQuery> for Update {
    fn from(query: CallbackQuery) -> Self {
        let mut update = Update::new(0);
        update.callback_query = Some(Box::new(query));
        update
    }
}

impl From<&CallbackQuery> for Update {
    fn from(query: &CallbackQuery) -> Self {
        query.clone().into()
    }
}

impl From<&Update> for Update {
    fn from(update: &Update) -> Self {
        update.clone()
    }
}

impl Update {
    /// The message, edited message, channel post, business message or
    /// guest message that the update carries, if any.
    pub fn any_message(&self) -> Option<&Message> {
        self.message
            .as_deref()
            .or(self.edited_message.as_deref())
            .or(self.channel_post.as_deref())
            .or(self.edited_channel_post.as_deref())
            .or(self.business_message.as_deref())
            .or(self.edited_business_message.as_deref())
            .or(self.guest_message.as_deref())
    }

    /// The user that the update came from, when there is one.
    pub fn from(&self) -> Option<&User> {
        if let Some(message) = self.any_message() {
            return message.from.as_ref();
        }
        let user = None
            .or(self.callback_query.as_ref().map(|query| &query.from))
            .or(self.inline_query.as_ref().map(|query| &query.from))
            .or(self.chosen_inline_result.as_ref().map(|chosen| &chosen.from))
            .or(self.shipping_query.as_ref().map(|query| &query.from))
            .or(self.pre_checkout_query.as_ref().map(|query| &query.from))
            .or(self.my_chat_member.as_ref().map(|update| &update.from))
            .or(self.chat_member.as_ref().map(|update| &update.from))
            .or(self.chat_join_request.as_ref().map(|request| &request.from))
            .or(self.business_connection.as_ref().map(|connection| &connection.user))
            .or(self.purchased_paid_media.as_ref().map(|purchase| &purchase.from))
            .or(self.widget_query.as_ref().map(|query| &query.from))
            .or(self.shared_widget_query.as_ref().map(|query| &query.from))
            .or(self.managed_bot.as_ref().map(|update| &update.user))
            .or(self.subscription.as_ref().map(|update| &update.user));
        user.or_else(|| self.poll_answer.as_ref()?.user.as_ref())
            .or_else(|| self.message_reaction.as_ref()?.user.as_ref())
    }

    /// The chat that the update is about, when there is one.
    pub fn chat(&self) -> Option<&Chat> {
        if let Some(message) = self.any_message() {
            return Some(&message.chat);
        }
        if let Some(query) = &self.callback_query {
            return query.message.as_deref().map(MaybeInaccessibleMessage::chat);
        }
        if let Some(query) = &self.widget_query {
            return query.chat.as_ref();
        }
        None.or(self.my_chat_member.as_ref().map(|update| &update.chat))
            .or(self.chat_member.as_ref().map(|update| &update.chat))
            .or(self.chat_join_request.as_ref().map(|request| &request.chat))
            .or(self.message_reaction.as_ref().map(|update| &update.chat))
            .or(self.message_reaction_count.as_ref().map(|update| &update.chat))
            .or(self.chat_boost.as_ref().map(|update| &update.chat))
            .or(self.removed_chat_boost.as_ref().map(|update| &update.chat))
            .or(self.deleted_business_messages.as_ref().map(|update| &update.chat))
            .or(self.stopped_message_generation.as_ref().map(|update| &update.chat))
            .or_else(|| self.poll_answer.as_ref()?.voter_chat.as_ref())
    }
}

impl MaybeInaccessibleMessage {
    pub fn chat(&self) -> &Chat {
        match self {
            Self::Message(message) => &message.chat,
            Self::InaccessibleMessage(message) => &message.chat,
        }
    }

    pub fn message_id(&self) -> i64 {
        match self {
            Self::Message(message) => message.message_id,
            Self::InaccessibleMessage(message) => message.message_id,
        }
    }
}

pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

pub(crate) fn from_value<T: serde::de::DeserializeOwned, E: serde::de::Error>(
    value: serde_json::Value,
) -> Result<T, E> {
    serde_json::from_value(value).map_err(E::custom)
}

/// How a user's reactions to a message changed, as grammY's
/// `ctx.reactions()` tells: what they added, took away and kept.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReactionChange {
    pub added: Vec<ReactionType>,
    pub removed: Vec<ReactionType>,
    pub kept: Vec<ReactionType>,
}

impl ReactionChange {
    /// The emoji added, without custom emoji and paid reactions.
    pub fn emoji_added(&self) -> Vec<&str> {
        emoji_of(&self.added)
    }

    pub fn emoji_removed(&self) -> Vec<&str> {
        emoji_of(&self.removed)
    }

    pub fn emoji_kept(&self) -> Vec<&str> {
        emoji_of(&self.kept)
    }
}

fn emoji_of(reactions: &[ReactionType]) -> Vec<&str> {
    reactions
        .iter()
        .filter_map(|reaction| match reaction {
            ReactionType::Emoji(reaction) => Some(reaction.emoji.as_str()),
            _ => None,
        })
        .collect()
}

impl MessageReactionUpdated {
    /// How the reactions changed, from the old ones to the new.
    pub fn reactions(&self) -> ReactionChange {
        let mut change = ReactionChange::default();
        for reaction in &self.new_reaction {
            if self.old_reaction.contains(reaction) {
                change.kept.push(reaction.clone());
            } else {
                change.added.push(reaction.clone());
            }
        }
        change.removed = self
            .old_reaction
            .iter()
            .filter(|reaction| !self.new_reaction.contains(reaction))
            .cloned()
            .collect();
        change
    }
}

impl Message {
    /// The text that the message's entities of a kind, such as
    /// `"hashtag"` or `"url"`, cover, in its text or caption, as grammY's
    /// `ctx.entities`.
    pub fn entity_texts(&self, kind: &str) -> Vec<String> {
        let mut found = Vec::new();
        for (text, entities) in [(&self.text, &self.entities), (&self.caption, &self.caption_entities)] {
            let Some(text) = text else { continue };
            let units: Vec<u16> = text.encode_utf16().collect();
            for entity in entities.iter().filter(|entity| entity.kind == kind) {
                let start = usize::try_from(entity.offset).unwrap_or(usize::MAX).min(units.len());
                let length = usize::try_from(entity.length).unwrap_or(0);
                let end = start.saturating_add(length).min(units.len());
                found.push(String::from_utf16_lossy(&units[start..end]));
            }
        }
        found
    }
}
