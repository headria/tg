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

/// Media with a caption.
pub fn caption() -> Filter<Message> {
    Filter::new(|message: &Message, _| message.media().is_some() && !message.text().is_empty())
}

/// A photo or video that destroys itself once seen, or after a time.
pub fn self_destruction() -> Filter<Message> {
    media(|media| match media {
        enums::MessageMedia::Photo(media) => media.ttl_seconds.is_some(),
        enums::MessageMedia::Document(media) => media.ttl_seconds.is_some(),
        _ => false,
    })
}

/// A photo or video under a spoiler.
pub fn media_spoiler() -> Filter<Message> {
    media(|media| match media {
        enums::MessageMedia::Photo(media) => media.spoiler,
        enums::MessageMedia::Document(media) => media.spoiler,
        _ => false,
    })
}

pub fn game() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Game(_)))
}

pub fn invoice() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Invoice(_)))
}

/// A giveaway that has started.
pub fn giveaway() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Giveaway(_)))
}

/// A giveaway's winners.
pub fn giveaway_winners() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::GiveawayResults(_)))
}

/// A location that is shared live, as it changes.
pub fn live_location() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::GeoLive(_)))
}

/// A story, shared or mentioning the user.
pub fn story() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::Story(_)))
}

/// Photos and videos that are seen once paid for in Stars.
pub fn paid_media() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::PaidMedia(_)))
}

pub fn checklist() -> Filter<Message> {
    media(|media| matches!(media, enums::MessageMedia::ToDo(_)))
}

/// A reply that quotes part of the message it replies to.
pub fn quote() -> Filter<Message> {
    raw(|m| matches!(&m.reply_to, Some(enums::MessageReplyHeader::MessageReplyHeader(header)) if header.quote))
}

/// Replaces the user's keyboard with buttons of the bot's.
pub fn reply_keyboard() -> Filter<Message> {
    raw(|m| matches!(m.reply_markup, Some(enums::ReplyMarkup::ReplyKeyboardMarkup(_))))
}

/// The sender paid Stars to send it.
pub fn paid_message() -> Filter<Message> {
    raw(|m| m.paid_message_stars.is_some())
}

/// Sent by a group or channel, not a user: a channel's posts, and messages
/// sent as a group or as a channel.
pub fn sender_chat() -> Filter<Message> {
    Filter::new(|message: &Message, _| matches!(message.sender(), Some(PeerId::Chat(_) | PeerId::Channel(_))))
}

/// A channel's post that it forwarded on its own into its discussion group.
pub fn linked_channel() -> Filter<Message> {
    raw(|m| match (&m.fwd_from, &m.from_id) {
        (Some(enums::MessageFwdHeader::MessageFwdHeader(header)), Some(from @ enums::Peer::Channel(_))) => {
            header.channel_post.is_some()
                && header.from_id.as_ref() == Some(from)
                && matches!(m.peer_id, enums::Peer::Channel(_))
        }
        _ => false,
    })
}

fn chat_flag(test: impl Fn(crate::ChatFlags) -> bool + Send + Sync + 'static) -> Filter<Message> {
    Filter::new(move |message: &Message, ctx| {
        message
            .chat()
            .and_then(|chat| ctx.client.chat_flags(chat))
            .is_some_and(&test)
    })
}

/// In a group or channel that this account made or is an admin of, as the
/// last copy of the chat that the client saw says. The updates that bring
/// a chat's messages bring a copy of it.
pub fn admin() -> Filter<Message> {
    chat_flag(|flags| flags.admin)
}

/// In a group or channel that this account made.
pub fn creator() -> Filter<Message> {
    chat_flag(|flags| flags.creator)
}

/// In a supergroup whose messages go in topics.
pub fn forum() -> Filter<Message> {
    chat_flag(|flags| flags.forum)
}

/// In a channel's direct messages.
pub fn direct() -> Filter<Message> {
    Filter::new(|message: &Message, _| {
        let saved_peer = match &message.raw {
            enums::Message::Message(m) => m.saved_peer_id.is_some(),
            enums::Message::Service(m) => m.saved_peer_id.is_some(),
            enums::Message::Empty(_) => false,
        };
        saved_peer && matches!(message.chat(), Some(PeerId::Channel(_)))
    })
}

fn action(test: impl Fn(&enums::MessageAction) -> bool + Send + Sync + 'static) -> Filter<Message> {
    Filter::new(move |message: &Message, _| message.action().is_some_and(&test))
}

/// The title changed.
pub fn new_chat_title() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::ChatEditTitle(_)))
}

/// The photo changed.
pub fn new_chat_photo() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::ChatEditPhoto(_)))
}

/// The photo was taken away.
pub fn delete_chat_photo() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::ChatDeletePhoto))
}

/// A basic group was made.
pub fn group_chat_created() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::ChatCreate(_)))
}

/// A supergroup was made.
pub fn supergroup_chat_created() -> Filter<Message> {
    channel_created(false)
}

/// A channel was made.
pub fn channel_chat_created() -> Filter<Message> {
    channel_created(true)
}

/// Both make `messageActionChannelCreate`; only the message's own flags
/// tell them apart: a channel's posts are posts.
fn channel_created(broadcast: bool) -> Filter<Message> {
    Filter::new(move |message: &Message, _| match &message.raw {
        enums::Message::Service(m) => matches!(m.action, enums::MessageAction::ChannelCreate(_)) && m.post == broadcast,
        _ => false,
    })
}

/// A basic group became a supergroup: the last message in the group.
pub fn migrate_to_chat_id() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::ChatMigrateTo(_)))
}

/// A basic group became a supergroup: the first message in the supergroup.
pub fn migrate_from_chat_id() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::ChannelMigrateFrom(_)))
}

/// A message was pinned.
pub fn pinned_message() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::PinMessage))
}

/// A new high score in a game.
pub fn game_high_score() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::GameScore(_)))
}

/// A video chat or live stream started.
pub fn video_chat_started() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::GroupCall(call) if call.duration.is_none()))
}

/// A video chat or live stream ended.
pub fn video_chat_ended() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::GroupCall(call) if call.duration.is_some()))
}

/// A video chat or live stream was scheduled.
pub fn video_chat_scheduled() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::GroupCallScheduled(_)))
}

/// Users were invited to a video chat.
pub fn video_chat_members_invited() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::InviteToGroupCall(_)))
}

/// An invoice was paid.
pub fn successful_payment() -> Filter<Message> {
    action(|action| {
        matches!(
            action,
            enums::MessageAction::PaymentSent(_) | enums::MessageAction::PaymentSentMe(_)
        )
    })
}

/// A Premium gift code.
pub fn gift_code() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::GiftCode(_)))
}

/// A gift, or a unique gift.
pub fn gift() -> Filter<Message> {
    action(|action| {
        matches!(
            action,
            enums::MessageAction::StarGift(_) | enums::MessageAction::StarGiftUnique(_)
        )
    })
}

/// An offer to buy a unique gift, still open.
pub fn gift_offer() -> Filter<Message> {
    action(
        |action| matches!(action, enums::MessageAction::StarGiftPurchaseOffer(offer) if !offer.accepted && !offer.declined),
    )
}

/// An offer to buy a unique gift, accepted.
pub fn gift_offer_accepted() -> Filter<Message> {
    action(|action| matches!(action, enums::MessageAction::StarGiftPurchaseOffer(offer) if offer.accepted))
}

/// An offer to buy a unique gift, declined or expired.
pub fn gift_offer_rejected() -> Filter<Message> {
    action(|action| match action {
        enums::MessageAction::StarGiftPurchaseOffer(offer) => offer.declined,
        enums::MessageAction::StarGiftPurchaseOfferDeclined(_) => true,
        _ => false,
    })
}

/// Users that a user chose with a button that asks for them.
pub fn users_shared() -> Filter<Message> {
    shared(true)
}

/// Groups or channels that a user chose with a button that asks for them.
pub fn chat_shared() -> Filter<Message> {
    shared(false)
}

fn shared(users: bool) -> Filter<Message> {
    action(move |action| match action {
        enums::MessageAction::RequestedPeer(shared) => shared
            .peers
            .first()
            .is_some_and(|peer| matches!(peer, enums::Peer::User(_)) == users),
        enums::MessageAction::RequestedPeerSentMe(shared) => shared
            .peers
            .first()
            .is_some_and(|peer| matches!(peer, enums::RequestedPeer::User(_)) == users),
        _ => false,
    })
}

/// Sent by a user or chat that has one of these usernames, ignoring case
/// and `@`, as the peer cache knows them.
pub fn from_usernames(usernames: &[&str]) -> Filter<Message> {
    let usernames = lowered(usernames);
    Filter::new(move |message: &Message, ctx| {
        message
            .sender()
            .is_some_and(|sender| has_username(ctx, sender, &usernames))
    })
}

/// In a chat that has one of these usernames, ignoring case and `@`, as
/// the peer cache knows them.
pub fn chat_usernames(usernames: &[&str]) -> Filter<Message> {
    let usernames = lowered(usernames);
    Filter::new(move |message: &Message, ctx| message.chat().is_some_and(|chat| has_username(ctx, chat, &usernames)))
}

fn lowered(usernames: &[&str]) -> Vec<String> {
    usernames
        .iter()
        .map(|name| name.trim_start_matches('@').to_lowercase())
        .collect()
}

fn has_username(ctx: &Context, peer: PeerId, usernames: &[String]) -> bool {
    ctx.client.cached_peer(peer).is_some_and(|peer| {
        peer.username
            .iter()
            .chain(&peer.other_usernames)
            .any(|name| usernames.contains(&name.to_lowercase()))
    })
}

/// What [`regex()`] searches in an update. With the `regex` feature.
#[cfg(feature = "regex")]
pub trait Searchable {
    fn searched(&self) -> Option<std::borrow::Cow<'_, str>>;
}

/// A message's text or caption.
#[cfg(feature = "regex")]
impl Searchable for Message {
    fn searched(&self) -> Option<std::borrow::Cow<'_, str>> {
        Some(self.text().into())
    }
}

/// A button's data, if it is text.
#[cfg(feature = "regex")]
impl Searchable for CallbackQuery {
    fn searched(&self) -> Option<std::borrow::Cow<'_, str>> {
        std::str::from_utf8(self.data.as_deref()?).ok().map(Into::into)
    }
}

/// The query's text.
#[cfg(feature = "regex")]
impl Searchable for InlineQuery {
    fn searched(&self) -> Option<std::borrow::Cow<'_, str>> {
        Some(self.query.as_str().into())
    }
}

/// Text that the pattern matches somewhere in. With the `regex` feature. Read what it caught with
/// `pattern.captures` in the handler.
///
/// ```
/// use tg_client::filters::{self, Regex};
///
/// let greeting = filters::regex::<tg_client::Message>(Regex::new(r"(?i)^(hi|hello)\b").unwrap());
/// let votes = filters::regex::<tg_client::dispatcher::CallbackQuery>(Regex::new(r"^vote:\d+$").unwrap());
/// ```
#[cfg(feature = "regex")]
pub fn regex<T: Searchable + 'static>(pattern: Regex) -> Filter<T> {
    Filter::new(move |item: &T, _| item.searched().is_some_and(|text| pattern.is_match(&text)))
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
