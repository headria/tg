//! Filters that choose which updates a handler gets. They combine with
//! `&`, `|` and `!`:
//!
//! ```
//! use tg_client::filters;
//!
//! let filter = filters::command(&["start", "help"]) & filters::private() & !filters::outgoing();
//! let photos_in_groups = filters::photo() & (filters::group() | filters::channel());
//! ```
//!
//! See [`dispatcher`](crate::dispatcher).

use std::ops::{BitAnd, BitOr, Not};
use std::sync::Arc;

use tg_tl::enums;

use crate::dispatcher::{CallbackQuery, Context, InlineQuery};
use crate::peers::{PeerId, PeerKind};
use crate::Message;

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

/// A filter on a message's raw form, for fields without accessors.
fn raw(test: impl Fn(&tg_tl::types::Message) -> bool + Send + Sync + 'static) -> Filter<Message> {
    Filter::new(move |message: &Message, _| match &message.raw {
        enums::Message::Message(m) => test(m),
        _ => false,
    })
}

fn media(test: impl Fn(&enums::MessageMedia) -> bool + Send + Sync + 'static) -> Filter<Message> {
    Filter::new(move |message: &Message, _| message.media().is_some_and(&test))
}

/// Documents of a kind, by their attributes.
fn document(kind: crate::file_id::FileType) -> Filter<Message> {
    media(move |media| match media {
        enums::MessageMedia::Document(media) => match &media.document {
            Some(enums::Document::Document(document)) => crate::file_id::document_type(document) == kind,
            _ => false,
        },
        _ => false,
    })
}

/// Sent by this account.
pub fn outgoing() -> Filter<Message> {
    Filter::new(|message: &Message, _| message.outgoing())
}

pub fn incoming() -> Filter<Message> {
    !outgoing()
}

/// Sent by this account, as [`outgoing`] is, or in "Saved Messages".
pub fn me() -> Filter<Message> {
    Filter::new(|message: &Message, ctx| message.outgoing() || message.sender() == Some(PeerId::User(ctx.me.id)))
}

/// Has text: a text message, or media with a caption.
pub fn text() -> Filter<Message> {
    Filter::new(|message: &Message, _| !message.text().is_empty())
}

/// Carries a photo, file, poll or anything else besides text.
pub fn has_media() -> Filter<Message> {
    media(|media| !matches!(media, enums::MessageMedia::Empty | enums::MessageMedia::Unsupported))
}

pub fn photo() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Photo(_)))
}

pub fn video() -> Filter<Message> {
    document(crate::file_id::FileType::Video)
}

pub fn animation() -> Filter<Message> {
    document(crate::file_id::FileType::Animation)
}

pub fn audio() -> Filter<Message> {
    document(crate::file_id::FileType::Audio)
}

pub fn voice() -> Filter<Message> {
    document(crate::file_id::FileType::Voice)
}

pub fn video_note() -> Filter<Message> {
    document(crate::file_id::FileType::VideoNote)
}

pub fn sticker() -> Filter<Message> {
    document(crate::file_id::FileType::Sticker)
}

/// A file sent as a file, not as a photo, video, song or the like.
pub fn document_file() -> Filter<Message> {
    document(crate::file_id::FileType::Document)
}

pub fn poll() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Poll(_)))
}

pub fn dice() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Dice(_)))
}

pub fn location() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Geo(_) | enums::MessageMedia::GeoLive(_)))
}

pub fn venue() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Venue(_)))
}

pub fn contact() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Contact(_)))
}

/// Has a link preview.
pub fn web_page() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::WebPage(_)))
}

/// Part of an album.
pub fn media_group() -> Filter<Message> {
    Filter::new(|message: &Message, _| message.grouped_id().is_some())
}

/// A reply to another message.
pub fn reply() -> Filter<Message> {
    raw(|m| m.reply_to.is_some())
}

pub fn forwarded() -> Filter<Message> {
    raw(|m| m.fwd_from.is_some())
}

/// Sent through a bot, inline.
pub fn via_bot() -> Filter<Message> {
    raw(|m| m.via_bot_id.is_some())
}

/// Mentions this account, or replies to its message.
pub fn mentioned() -> Filter<Message> {
    raw(|m| m.mentioned)
}

/// Has buttons under it.
pub fn inline_keyboard() -> Filter<Message> {
    raw(|m| matches!(m.reply_markup, Some(enums::ReplyMarkup::ReplyInlineMarkup(_))))
}

/// Sent at a time that was set for it.
pub fn from_scheduled() -> Filter<Message> {
    raw(|m| m.from_scheduled)
}

/// A service message: someone joined, the title changed, and so on.
pub fn service() -> Filter<Message> {
    Filter::new(|message: &Message, _| message.action().is_some())
}

/// Users joined, or were added.
pub fn new_chat_members() -> Filter<Message> {
    Filter::new(|message: &Message, _| {
        matches!(
            message.action(),
            Some(
                enums::MessageAction::ChatAddUser(_)
                    | enums::MessageAction::ChatJoinedByLink(_)
                    | enums::MessageAction::ChatJoinedByRequest
            )
        )
    })
}

/// A user left, or was removed.
pub fn left_chat_member() -> Filter<Message> {
    Filter::new(|message: &Message, _| matches!(message.action(), Some(enums::MessageAction::ChatDeleteUser(_))))
}

/// In a forum topic.
pub fn topic() -> Filter<Message> {
    raw(|m| matches!(&m.reply_to, Some(enums::MessageReplyHeader::MessageReplyHeader(header)) if header.forum_topic))
}

fn chat_kind(test: impl Fn(PeerId, Option<PeerKind>) -> bool + Send + Sync + 'static) -> Filter<Message> {
    Filter::new(move |message: &Message, ctx| match message.chat() {
        Some(chat) => test(chat, ctx.client.cached_peer(chat).map(|peer| peer.kind)),
        None => false,
    })
}

/// In a private chat, with a user or bot.
pub fn private() -> Filter<Message> {
    chat_kind(|chat, _| matches!(chat, PeerId::User(_)))
}

/// In a basic group or a supergroup.
pub fn group() -> Filter<Message> {
    chat_kind(|chat, kind| match chat {
        PeerId::Chat(_) => true,
        PeerId::Channel(_) => kind == Some(PeerKind::Megagroup),
        PeerId::User(_) => false,
    })
}

/// In a channel that only its admins post in.
pub fn channel() -> Filter<Message> {
    chat_kind(|chat, kind| matches!(chat, PeerId::Channel(_)) && kind == Some(PeerKind::Broadcast))
}

/// Sent by a bot.
pub fn bot() -> Filter<Message> {
    Filter::new(|message: &Message, ctx| {
        message
            .sender()
            .and_then(|sender| ctx.client.cached_peer(sender))
            .is_some_and(|peer| peer.kind == PeerKind::Bot)
    })
}

/// Sent by one of these users or chats.
pub fn from(senders: &[PeerId]) -> Filter<Message> {
    let senders = senders.to_vec();
    Filter::new(move |message: &Message, _| message.sender().is_some_and(|sender| senders.contains(&sender)))
}

/// In one of these chats.
pub fn chat(chats: &[PeerId]) -> Filter<Message> {
    let chats = chats.to_vec();
    Filter::new(move |message: &Message, _| message.chat().is_some_and(|chat| chats.contains(&chat)))
}

/// Text that has this in it, ignoring case.
pub fn contains(needle: &str) -> Filter<Message> {
    let needle = needle.to_lowercase();
    Filter::new(move |message: &Message, _| message.text().to_lowercase().contains(&needle))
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

/// Splits at spaces, keeping what is in double quotes together.
fn split_args(text: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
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
        parse_command(self.text(), &["/"])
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
        let Some(command) = parse_command(message.text(), &prefixes) else {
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
pub fn data(data: impl AsRef<[u8]>) -> Filter<CallbackQuery> {
    let data = data.as_ref().to_vec();
    Filter::new(move |query: &CallbackQuery, _| query.data.as_deref() == Some(&data[..]))
}

/// Callback data that starts with this, as `vote:` does `vote:3`.
pub fn data_prefix(prefix: impl AsRef<[u8]>) -> Filter<CallbackQuery> {
    let prefix = prefix.as_ref().to_vec();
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
        let command = parse_command("/Start@my_bot  one \"two three\" four", &["/"]).unwrap();
        assert_eq!(command.name, "start");
        assert_eq!(command.mention.as_deref(), Some("my_bot"));
        assert_eq!(command.args, ["one", "two three", "four"]);
        assert_eq!(command.rest, "one \"two three\" four");
        assert_eq!(parse_command("!ban", &["/", "!"]).unwrap().name, "ban");
        assert_eq!(parse_command("/", &["/"]), None);
        assert_eq!(parse_command("hello /start", &["/"]), None);
        assert_eq!(split_args("\"\" a"), ["", "a"]);
    }
}
