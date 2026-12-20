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
use std::sync::Arc;

use super::Context;
use crate::types::*;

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

/// Inline queries that start with this.
pub fn query_prefix(prefix: &str) -> Filter<InlineQuery> {
    let prefix = prefix.to_owned();
    Filter::new(move |query: &InlineQuery, _| query.query.starts_with(&prefix))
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
