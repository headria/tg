//! Filters that choose which updates a handler gets. They combine with
//! `&`, `|` and `!`:
//!
//! ```
//! use tg_botapi::dispatcher::filters;
//!
//! let filter = filters::command(&["start", "help"]) & filters::private();
//! let photos_in_groups = filters::photo() & (filters::group() | filters::channel());
//! ```

use std::ops::{BitAnd, BitOr, Not};
use std::sync::{Arc, Mutex};

use super::Context;
use crate::members::MemberStatus;
use crate::session::Sent;
use crate::throttle::{Limit, Windows};
use crate::types::*;

#[cfg(feature = "regex")]
pub use regex::Regex;

type Test<T> = dyn Fn(&T, &Context) -> bool + Send + Sync;

/// A test on an update of type `T`.
pub struct Filter<T>(Arc<Test<T>>);

impl<T> Clone for Filter<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: 'static> Filter<T> {
    /// A filter of your own.
    pub fn new(test: impl Fn(&T, &Context) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(test))
    }

    pub fn check(&self, item: &T, ctx: &Context) -> bool {
        (self.0)(item, ctx)
    }
}

impl<T: 'static> BitAnd for Filter<T> {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self::new(move |item, ctx| self.check(item, ctx) && other.check(item, ctx))
    }
}

impl<T: 'static> BitOr for Filter<T> {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self::new(move |item, ctx| self.check(item, ctx) || other.check(item, ctx))
    }
}

impl<T: 'static> Not for Filter<T> {
    type Output = Self;

    fn not(self) -> Self {
        Self::new(move |item, ctx| !self.check(item, ctx))
    }
}

/// Everything.
pub fn all<T: 'static>() -> Filter<T> {
    Filter::new(|_, _| true)
}

fn message(test: impl Fn(&Message) -> bool + Send + Sync + 'static) -> Filter<Message> {
    Filter::new(move |message: &Message, _| test(message))
}

/// Has text, as a text message; captions don't count.
pub fn text() -> Filter<Message> {
    message(|m| m.text.is_some())
}

/// Has a caption.
pub fn caption() -> Filter<Message> {
    message(|m| m.caption.is_some())
}

pub fn photo() -> Filter<Message> {
    message(|m| !m.photo.is_empty())
}

pub fn video() -> Filter<Message> {
    message(|m| m.video.is_some())
}

pub fn animation() -> Filter<Message> {
    message(|m| m.animation.is_some())
}

pub fn audio() -> Filter<Message> {
    message(|m| m.audio.is_some())
}

/// A file sent as a file. Animations also come with this.
pub fn document() -> Filter<Message> {
    message(|m| m.document.is_some())
}

pub fn voice() -> Filter<Message> {
    message(|m| m.voice.is_some())
}

pub fn video_note() -> Filter<Message> {
    message(|m| m.video_note.is_some())
}

pub fn sticker() -> Filter<Message> {
    message(|m| m.sticker.is_some())
}

pub fn poll() -> Filter<Message> {
    message(|m| m.poll.is_some())
}

pub fn dice() -> Filter<Message> {
    message(|m| m.dice.is_some())
}

pub fn location() -> Filter<Message> {
    message(|m| m.location.is_some())
}

pub fn venue() -> Filter<Message> {
    message(|m| m.venue.is_some())
}

pub fn contact() -> Filter<Message> {
    message(|m| m.contact.is_some())
}

/// Carries a photo, file, sticker or other media.
pub fn has_media() -> Filter<Message> {
    message(|m| {
        !m.photo.is_empty()
            || m.video.is_some()
            || m.animation.is_some()
            || m.audio.is_some()
            || m.document.is_some()
            || m.voice.is_some()
            || m.video_note.is_some()
            || m.sticker.is_some()
            || m.paid_media.is_some()
    })
}

/// Part of an album.
pub fn media_group() -> Filter<Message> {
    message(|m| m.media_group_id.is_some())
}

/// A reply to another message.
pub fn reply() -> Filter<Message> {
    message(|m| m.reply_to_message.is_some())
}

pub fn forwarded() -> Filter<Message> {
    message(|m| m.forward_origin.is_some())
}

/// Sent through a bot, inline.
pub fn via_bot() -> Filter<Message> {
    message(|m| m.via_bot.is_some())
}

/// Users joined, or were added.
pub fn new_chat_members() -> Filter<Message> {
    message(|m| !m.new_chat_members.is_empty())
}

pub fn left_chat_member() -> Filter<Message> {
    message(|m| m.left_chat_member.is_some())
}

/// In a forum topic.
pub fn topic() -> Filter<Message> {
    message(|m| m.is_topic_message)
}

/// In a private chat.
pub fn private() -> Filter<Message> {
    message(|m| m.chat.kind == "private")
}

/// In a group or supergroup.
pub fn group() -> Filter<Message> {
    message(|m| m.chat.kind == "group" || m.chat.kind == "supergroup")
}

pub fn channel() -> Filter<Message> {
    message(|m| m.chat.kind == "channel")
}

/// Sent by one of these users.
pub fn from(users: &[i64]) -> Filter<Message> {
    let users = users.to_vec();
    message(move |m| m.from.as_ref().is_some_and(|user| users.contains(&user.id)))
}

/// Sent by a bot.
pub fn from_bot() -> Filter<Message> {
    message(|m| m.from.as_ref().is_some_and(|user| user.is_bot))
}

/// In one of these chats.
pub fn chat(chats: &[i64]) -> Filter<Message> {
    let chats = chats.to_vec();
    message(move |m| chats.contains(&m.chat.id))
}

/// Text or a caption that has this in it, ignoring case.
pub fn contains(needle: &str) -> Filter<Message> {
    let needle = needle.to_lowercase();
    message(move |m| {
        m.text
            .as_deref()
            .or(m.caption.as_deref())
            .is_some_and(|text| text.to_lowercase().contains(&needle))
    })
}

/// A command, such as `/start` or `/start@this_bot with arguments`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Without its prefix, in lower case.
    pub name: String,
    /// The bot that it names after `@`, if any.
    pub mention: Option<String>,
    /// What follows, split at spaces, with quoted parts kept whole.
    pub args: Vec<String>,
    /// What follows, as it was written.
    pub rest: String,
}

/// Reads a command at the start of a text, after one of the prefixes.
pub fn parse_command(text: &str, prefixes: &[&str]) -> Option<Command> {
    let after = prefixes.iter().find_map(|prefix| text.strip_prefix(prefix))?;
    let (word, rest) = after.split_once(char::is_whitespace).unwrap_or((after, ""));
    if word.is_empty() {
        return None;
    }
    let (name, mention) = match word.split_once('@') {
        Some((name, mention)) => (name, Some(mention.to_owned())),
        None => (word, None),
    };
    Some(Command {
        name: name.to_lowercase(),
        mention,
        args: split_args(rest),
        rest: rest.trim().to_owned(),
    })
}

fn split_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let (mut quoted, mut started) = (false, false);
    for ch in text.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ch if ch.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            ch => {
                current.push(ch);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

impl Message {
    /// The command that the message's text starts with, after `/`.
    pub fn command(&self) -> Option<Command> {
        parse_command(self.text.as_deref()?, &["/"])
    }
}

/// Commands by name, after `/`. One that names a bot after `@` must name
/// this one.
pub fn command(names: &[&str]) -> Filter<Message> {
    command_with_prefixes(names, &["/"])
}

/// Commands by name, after any of these prefixes, such as `!` or `.`.
pub fn command_with_prefixes(names: &[&str], prefixes: &[&str]) -> Filter<Message> {
    let names: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let prefixes: Vec<String> = prefixes.iter().map(|prefix| (*prefix).to_owned()).collect();
    Filter::new(move |message: &Message, ctx| {
        let prefixes: Vec<&str> = prefixes.iter().map(String::as_str).collect();
        let Some(command) = message.text.as_deref().and_then(|text| parse_command(text, &prefixes)) else {
            return false;
        };
        let for_us = match (&command.mention, &ctx.me.username) {
            (None, _) => true,
            (Some(mention), Some(username)) => mention.eq_ignore_ascii_case(username),
            (Some(_), None) => false,
        };
        for_us && names.contains(&command.name)
    })
}

/// Callback data that is exactly this.
pub fn data(data: &str) -> Filter<CallbackQuery> {
    let data = data.to_owned();
    Filter::new(move |query: &CallbackQuery, _| query.data.as_deref() == Some(&data))
}

/// Callback data that starts with this, as `vote:` does `vote:3`.
pub fn data_prefix(prefix: &str) -> Filter<CallbackQuery> {
    let prefix = prefix.to_owned();
    Filter::new(move |query: &CallbackQuery, _| query.data.as_deref().is_some_and(|data| data.starts_with(&prefix)))
}

/// Reactions that added any of these emoji, as grammY's
/// `bot.reaction`. An empty list takes any emoji added.
pub fn reaction(emoji: &[&str]) -> Filter<MessageReactionUpdated> {
    let emoji: Vec<String> = emoji.iter().map(|emoji| (*emoji).to_owned()).collect();
    Filter::new(move |update: &MessageReactionUpdated, _| {
        let added = update.reactions();
        let added = added.emoji_added();
        added
            .iter()
            .any(|added| emoji.is_empty() || emoji.iter().any(|emoji| emoji == added))
    })
}

/// Reactions that took away any of these emoji. An empty list takes any
/// emoji taken away.
pub fn reaction_removed(emoji: &[&str]) -> Filter<MessageReactionUpdated> {
    let emoji: Vec<String> = emoji.iter().map(|emoji| (*emoji).to_owned()).collect();
    Filter::new(move |update: &MessageReactionUpdated, _| {
        let change = update.reactions();
        let removed = change.emoji_removed();
        removed
            .iter()
            .any(|removed| emoji.is_empty() || emoji.iter().any(|emoji| emoji == removed))
    })
}

/// Membership changes from one status to another, as grammY's
/// `chatMemberFilter`: for `on_chat_member` and `on_my_chat_member`.
pub fn member_change(from: MemberStatus, to: MemberStatus) -> Filter<ChatMemberUpdated> {
    Filter::new(move |update: &ChatMemberUpdated, _| {
        from.matches(&update.old_chat_member) && to.matches(&update.new_chat_member)
    })
}

/// Users coming into the chat, however they came.
pub fn joined() -> Filter<ChatMemberUpdated> {
    member_change(MemberStatus::Out, MemberStatus::In)
}

/// Users leaving the chat, or put out of it.
pub fn left() -> Filter<ChatMemberUpdated> {
    member_change(MemberStatus::In, MemberStatus::Out)
}

/// Members made admins.
pub fn promoted() -> Filter<ChatMemberUpdated> {
    member_change(MemberStatus::Regular, MemberStatus::Admin)
}

/// Admins made members again.
pub fn demoted() -> Filter<ChatMemberUpdated> {
    member_change(MemberStatus::Admin, MemberStatus::Regular)
}

/// Presses of a game's button, for any of these games by short name,
/// as Telegraf's `gameQuery`. An empty list takes every game.
pub fn game_query(games: &[&str]) -> Filter<CallbackQuery> {
    let games: Vec<String> = games.iter().map(|game| (*game).to_owned()).collect();
    Filter::new(move |query: &CallbackQuery, _| {
        query
            .game_short_name
            .as_ref()
            .is_some_and(|name| games.is_empty() || games.contains(name))
    })
}

/// Presses of buttons under messages sent inline through the bot, which
/// name the message by `inline_message_id` rather than by chat.
pub fn inline_message() -> Filter<CallbackQuery> {
    Filter::new(|query: &CallbackQuery, _| query.inline_message_id.is_some())
}

/// Inline queries that start with this.
pub fn query_prefix(prefix: &str) -> Filter<InlineQuery> {
    let prefix = prefix.to_owned();
    Filter::new(move |query: &InlineQuery, _| query.query.starts_with(&prefix))
}

macro_rules! fields {
    ($($(#[$doc:meta])* $name:ident: $test:ident $field:ident;)*) => {
        $(
            $(#[$doc])*
            pub fn $name() -> Filter<Message> {
                message(|m| fields!(@$test m.$field))
            }
        )*
    };
    (@some $value:expr) => { $value.is_some() };
    (@filled $value:expr) => { !$value.is_empty() };
    (@set $value:expr) => { $value };
}

fields! {
    /// Sent on behalf of a channel or a group, not a user.
    sender_chat: some sender_chat;
    /// Quotes part of the message that it replies to.
    quote: some quote;
    /// Has buttons under it.
    inline_keyboard: some reply_markup;
    /// The sender paid Stars to send it.
    paid_message: some paid_star_count;
    /// Sent to a business account that the bot is connected to.
    business: some business_connection_id;
    /// In a channel's direct messages.
    direct: some direct_messages_topic;
    edited: some edit_date;
    /// A channel's post that it forwarded on its own into its discussion
    /// group.
    automatic_forward: set is_automatic_forward;
    /// A photo or video under a spoiler.
    media_spoiler: set has_media_spoiler;
    /// Can't be forwarded or saved.
    protected_content: set has_protected_content;
    /// Sent by an away or greeting message of a business account, or
    /// scheduled: sent while the user wasn't online.
    from_offline: set is_from_offline;
    /// A paid post in a channel.
    paid_post: set is_paid_post;
    game: some game;
    invoice: some invoice;
    story: some story;
    paid_media: some paid_media;
    checklist: some checklist;
    live_photo: some live_photo;
    widget: some widget;
    giveaway: some giveaway;
    giveaway_created: some giveaway_created;
    giveaway_winners: some giveaway_winners;
    giveaway_completed: some giveaway_completed;
    new_chat_title: some new_chat_title;
    new_chat_photo: filled new_chat_photo;
    delete_chat_photo: set delete_chat_photo;
    group_chat_created: set group_chat_created;
    supergroup_chat_created: set supergroup_chat_created;
    channel_chat_created: set channel_chat_created;
    message_auto_delete_timer_changed: some message_auto_delete_timer_changed;
    migrate_to_chat_id: some migrate_to_chat_id;
    migrate_from_chat_id: some migrate_from_chat_id;
    pinned_message: some pinned_message;
    successful_payment: some successful_payment;
    refunded_payment: some refunded_payment;
    users_shared: some users_shared;
    chat_shared: some chat_shared;
    gift: some gift;
    unique_gift: some unique_gift;
    connected_website: some connected_website;
    write_access_allowed: some write_access_allowed;
    passport_data: some passport_data;
    proximity_alert_triggered: some proximity_alert_triggered;
    boost_added: some boost_added;
    chat_background_set: some chat_background_set;
    forum_topic_created: some forum_topic_created;
    forum_topic_edited: some forum_topic_edited;
    forum_topic_closed: some forum_topic_closed;
    forum_topic_reopened: some forum_topic_reopened;
    video_chat_scheduled: some video_chat_scheduled;
    video_chat_started: some video_chat_started;
    video_chat_ended: some video_chat_ended;
    video_chat_participants_invited: some video_chat_participants_invited;
    web_app_data: some web_app_data;
}

/// Text or a caption with an entity of this kind, such as `"url"`,
/// `"mention"`, `"hashtag"` or `"bold"`: the `type` of the Bot API's
/// `MessageEntity`.
pub fn entity(kind: &str) -> Filter<Message> {
    let kind = kind.to_owned();
    message(move |m| {
        m.entities
            .iter()
            .chain(&m.caption_entities)
            .any(|entity| entity.kind == kind)
    })
}

/// Messages with any of these hashtags, without the `#` and in any case,
/// as Telegraf's `hashtag`.
pub fn hashtag(tags: &[&str]) -> Filter<Message> {
    tagged("hashtag", '#', tags)
}

/// Messages with any of these cashtags, such as `USD`, without the `$`
/// and in any case.
pub fn cashtag(tags: &[&str]) -> Filter<Message> {
    tagged("cashtag", '$', tags)
}

/// Messages that mention any of these usernames, without the `@` and in
/// any case, as Telegraf's `mention`.
pub fn mention(usernames: &[&str]) -> Filter<Message> {
    tagged("mention", '@', usernames)
}

fn tagged(kind: &'static str, sign: char, tags: &[&str]) -> Filter<Message> {
    let tags: Vec<String> = tags
        .iter()
        .map(|tag| tag.trim_start_matches(sign).to_lowercase())
        .collect();
    message(move |m| {
        m.entity_texts(kind).iter().any(|found| {
            let found = found.trim_start_matches(sign).to_lowercase();
            // A hashtag may name a chat too: #tag@chat.
            let found = found.split('@').next().unwrap_or_default();
            tags.iter().any(|tag| tag == found)
        })
    })
}

/// What [`regex()`] searches in an update. With the `regex` feature.
#[cfg(feature = "regex")]
pub trait Searchable {
    fn searched(&self) -> Option<&str>;
}

/// A message's text, or its caption.
#[cfg(feature = "regex")]
impl Searchable for Message {
    fn searched(&self) -> Option<&str> {
        self.text.as_deref().or(self.caption.as_deref())
    }
}

/// A button's data.
#[cfg(feature = "regex")]
impl Searchable for CallbackQuery {
    fn searched(&self) -> Option<&str> {
        self.data.as_deref()
    }
}

/// The query's text.
#[cfg(feature = "regex")]
impl Searchable for InlineQuery {
    fn searched(&self) -> Option<&str> {
        Some(&self.query)
    }
}

/// The invoice payload that a payment is about to be made for.
#[cfg(feature = "regex")]
impl Searchable for PreCheckoutQuery {
    fn searched(&self) -> Option<&str> {
        Some(&self.invoice_payload)
    }
}

/// Text that the pattern matches somewhere in, as grammY's `hears` does.
/// Read what it caught with `pattern.captures` in the handler. With the
/// `regex` feature.
///
/// ```
/// use tg_botapi::dispatcher::filters::{self, Regex};
/// use tg_botapi::types::{CallbackQuery, Message};
///
/// let greeting = filters::regex::<Message>(Regex::new(r"(?i)^(hi|hello)\b").unwrap());
/// let votes = filters::regex::<CallbackQuery>(Regex::new(r"^vote:\d+$").unwrap());
/// ```
#[cfg(feature = "regex")]
pub fn regex<T: Searchable + 'static>(pattern: Regex) -> Filter<T> {
    Filter::new(move |item: &T, _| item.searched().is_some_and(|text| pattern.is_match(text)))
}

/// Lets each sender through at most `limit.count` times in any span of
/// `limit.per`, counting each time it lets one through; updates without a
/// sender always pass. To drop what users send past the limit, as grammY's
/// rate limiter does, stop the updates that it doesn't let through in an
/// early group:
///
/// ```
/// use std::time::Duration;
/// use tg_botapi::dispatcher::{filters, Dispatcher, StopPropagation};
/// use tg_botapi::throttle::Limit;
///
/// let flooding = !filters::rate_limit(Limit::new(3, Duration::from_secs(2)));
/// Dispatcher::new()
///     .group(-1)
///     .on_update(flooding, |_, _| async { Err(StopPropagation.into()) })
///     .group(0);
///     // The handlers.
/// ```
///
/// Combined with `&`, it counts only the updates that the filters before
/// it let through.
pub fn rate_limit<T: Sent + 'static>(limit: Limit) -> Filter<T> {
    let senders: Mutex<Windows<i64>> = Mutex::default();
    Filter::new(move |item: &T, _| {
        let Some(sender) = item.sender() else { return true };
        let now = tokio::time::Instant::now();
        let mut senders = senders.lock().unwrap();
        let window = senders.entry(sender);
        let room = window.wait(limit, now).is_zero();
        if room {
            window.push(now);
        }
        senders.sweep(now, |_| limit);
        room
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read() {
        let command = parse_command("/Start@my_bot  one \"two three\"", &["/"]).unwrap();
        assert_eq!(command.name, "start");
        assert_eq!(command.mention.as_deref(), Some("my_bot"));
        assert_eq!(command.args, ["one", "two three"]);
        assert_eq!(parse_command("/", &["/"]), None);
        assert_eq!(parse_command("hi /start", &["/"]), None);
    }
}
