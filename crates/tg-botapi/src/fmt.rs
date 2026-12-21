//! Formatted text built as it is written, as grammY's `fmt`: the text and
//! its entities together, with no parse mode to escape for.
//!
//! ```
//! use tg_botapi::fmt::{bold, italic, link, Text};
//!
//! let text = Text::from("Hello, ") + bold(italic("world")) + "! " + link("Docs", "https://core.telegram.org");
//! assert_eq!(text.text(), "Hello, world! Docs");
//! let entities: Vec<_> = text.entities().iter().map(|e| (e.kind.as_str(), e.offset, e.length)).collect();
//! assert_eq!(entities, [("bold", 7, 5), ("italic", 7, 5), ("text_link", 14, 4)]);
//! assert_eq!(text.html(), r#"Hello, <b><i>world</i></b>! <a href="https://core.telegram.org">Docs</a>"#);
//! ```
//!
//! Offsets are counted in UTF-16 code units, as the Bot API counts them.

use std::fmt;
use std::ops::{Add, AddAssign};

use crate::methods::SendMessage;
use crate::types::{ChatId, Message, MessageEntity, User};
use crate::{Bot, Request};

/// A text and its entities, sorted by where they start, outer ones first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Text {
    text: String,
    entities: Vec<MessageEntity>,
    /// The text's length in UTF-16 code units.
    units: i64,
}

impl Text {
    pub fn new() -> Self {
        Self::default()
    }

    /// A text that already has its entities, as a received message's.
    pub fn with_entities(text: impl Into<String>, entities: Vec<MessageEntity>) -> Self {
        let text = text.into();
        let units = utf16_len(&text);
        Self { text, entities, units }
    }

    /// The message's text, or else its caption, with its formatting.
    pub fn of_message(message: &Message) -> Option<Self> {
        match (&message.text, &message.caption) {
            (Some(text), _) => Some(Self::with_entities(text.clone(), message.entities.clone())),
            (None, Some(caption)) => Some(Self::with_entities(caption.clone(), message.caption_entities.clone())),
            (None, None) => None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn entities(&self) -> &[MessageEntity] {
        &self.entities
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Its length in UTF-16 code units, as the Bot API's limits count it.
    pub fn len_utf16(&self) -> i64 {
        self.units
    }

    pub fn into_parts(self) -> (String, Vec<MessageEntity>) {
        (self.text, self.entities)
    }

    /// Adds text, plain or formatted, at the end.
    pub fn push(&mut self, more: impl Into<Text>) {
        let more = more.into();
        let shift = self.units;
        self.text.push_str(&more.text);
        self.entities.extend(more.entities.into_iter().map(|mut entity| {
            entity.offset += shift;
            entity
        }));
        self.units += more.units;
    }

    /// Texts with a separator between each two.
    pub fn join<T: Into<Text>>(parts: impl IntoIterator<Item = T>, separator: impl Into<Text>) -> Self {
        let separator = separator.into();
        let mut joined = Self::new();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                joined.push(separator.clone());
            }
            joined.push(part);
        }
        joined
    }

    /// The whole text in one more entity, outside the ones it has. An empty
    /// text stays as it is: Telegram takes no empty entities.
    pub fn wrap(mut self, entity: MessageEntity) -> Self {
        if self.units > 0 {
            let mut entity = entity;
            entity.offset = 0;
            entity.length = self.units;
            self.entities.insert(0, entity);
        }
        self
    }

    /// The text as HTML, for [`ParseMode::Html`](crate::ParseMode::Html).
    pub fn html(&self) -> String {
        crate::format::html(&self.text, &self.entities)
    }

    /// The text as MarkdownV2.
    pub fn markdown_v2(&self) -> String {
        crate::format::markdown_v2(&self.text, &self.entities)
    }
}

fn utf16_len(text: &str) -> i64 {
    text.encode_utf16().count() as i64
}

impl fmt::Display for Text {
    /// The text without its formatting.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        Self::with_entities(text, Vec::new())
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        Self::with_entities(text, Vec::new())
    }
}

impl From<&String> for Text {
    fn from(text: &String) -> Self {
        Self::from(text.as_str())
    }
}

impl From<&Text> for Text {
    fn from(text: &Text) -> Self {
        text.clone()
    }
}

impl<T: Into<Text>> Add<T> for Text {
    type Output = Text;

    fn add(mut self, more: T) -> Text {
        self.push(more);
        self
    }
}

impl<T: Into<Text>> AddAssign<T> for Text {
    fn add_assign(&mut self, more: T) {
        self.push(more);
    }
}

impl<T: Into<Text>> FromIterator<T> for Text {
    fn from_iter<I: IntoIterator<Item = T>>(parts: I) -> Self {
        let mut text = Text::new();
        for part in parts {
            text.push(part);
        }
        text
    }
}

fn styled(text: impl Into<Text>, kind: &str) -> Text {
    text.into().wrap(MessageEntity::new(kind, 0, 0))
}

pub fn bold(text: impl Into<Text>) -> Text {
    styled(text, "bold")
}

pub fn italic(text: impl Into<Text>) -> Text {
    styled(text, "italic")
}

pub fn underline(text: impl Into<Text>) -> Text {
    styled(text, "underline")
}

pub fn strikethrough(text: impl Into<Text>) -> Text {
    styled(text, "strikethrough")
}

pub fn spoiler(text: impl Into<Text>) -> Text {
    styled(text, "spoiler")
}

/// Monowidth text, in a line.
pub fn code(text: impl Into<Text>) -> Text {
    styled(text, "code")
}

/// A monowidth block, of code in a language if it is given.
pub fn pre(text: impl Into<Text>, language: Option<&str>) -> Text {
    let mut entity = MessageEntity::new("pre", 0, 0);
    entity.language = language.map(str::to_owned);
    text.into().wrap(entity)
}

pub fn blockquote(text: impl Into<Text>) -> Text {
    styled(text, "blockquote")
}

/// A quotation shown folded until it is tapped.
pub fn expandable_blockquote(text: impl Into<Text>) -> Text {
    styled(text, "expandable_blockquote")
}

/// Text that opens a link.
pub fn link(text: impl Into<Text>, url: impl Into<String>) -> Text {
    let mut entity = MessageEntity::new("text_link", 0, 0);
    entity.url = Some(url.into());
    text.into().wrap(entity)
}

/// Text that mentions a user by their id, as for users without a username.
pub fn mention(text: impl Into<Text>, user_id: i64) -> Text {
    link(text, format!("tg://user?id={user_id}"))
}

/// Text that mentions this user.
pub fn text_mention(text: impl Into<Text>, user: User) -> Text {
    let mut entity = MessageEntity::new("text_mention", 0, 0);
    entity.user = Some(user);
    text.into().wrap(entity)
}

/// A custom emoji, shown as `alt` (an emoji) where it can't be.
pub fn custom_emoji(alt: impl Into<Text>, custom_emoji_id: impl Into<String>) -> Text {
    let mut entity = MessageEntity::new("custom_emoji", 0, 0);
    entity.custom_emoji_id = Some(custom_emoji_id.into());
    alt.into().wrap(entity)
}

/// A time that each reader's app shows in their own time zone, `text`
/// being what older apps show, in a format of the Bot API's date-time
/// entity formatting, or the app's own if none.
pub fn date_time(text: impl Into<Text>, unix_time: i64, format: Option<&str>) -> Text {
    let mut entity = MessageEntity::new("date_time", 0, 0);
    entity.unix_time = Some(unix_time);
    entity.date_time_format = format.map(str::to_owned);
    text.into().wrap(entity)
}

impl Bot {
    /// Sends a formatted text with its entities, even none, so that no
    /// parse mode, not even the bot's default one, reads it.
    pub fn send_text(&self, chat_id: impl Into<ChatId>, text: impl Into<Text>) -> Request<SendMessage> {
        let (text, entities) = text.into().into_parts();
        self.send_message(chat_id, text).entities(entities)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(text: &Text) -> Vec<(&str, i64, i64)> {
        text.entities()
            .iter()
            .map(|entity| (entity.kind.as_str(), entity.offset, entity.length))
            .collect()
    }

    #[test]
    fn offsets_count_utf16_units() {
        let text = Text::from("😀 é ") + bold("𝔘") + " " + code("x");
        assert_eq!(text.len_utf16(), 9);
        assert_eq!(shape(&text), [("bold", 5, 2), ("code", 8, 1)]);
    }

    #[test]
    fn nesting_puts_outer_entities_first() {
        let text = bold(Text::from("a ") + italic("b") + underline("c"));
        assert_eq!(shape(&text), [("bold", 0, 4), ("italic", 2, 1), ("underline", 3, 1)]);
        assert_eq!(text.html(), "<b>a <i>b</i><u>c</u></b>");
    }

    #[test]
    fn empty_parts_have_no_entities() {
        let text = bold("") + italic(Text::new()) + "x";
        assert!(text.entities().is_empty());
        assert_eq!(text.text(), "x");
        assert!(Text::new().is_empty() && !text.is_empty());
    }

    #[test]
    fn every_kind_carries_its_details() {
        let user = User::new(7, false, "Ada");
        let text: Text = [
            pre("fn main() {}", Some("rust")),
            pre("plain", None),
            link("site", "https://example.com"),
            mention("Ada", 7),
            text_mention("Ada", user.clone()),
            custom_emoji("👍", "5368324170671202286"),
            date_time("noon", 1_700_000_000, Some("t")),
            spoiler("s") + strikethrough("t") + blockquote("q") + expandable_blockquote("e"),
        ]
        .into_iter()
        .collect();
        let entities = text.entities();
        assert_eq!(entities[0].language.as_deref(), Some("rust"));
        assert_eq!(entities[1].language, None);
        assert_eq!(entities[2].url.as_deref(), Some("https://example.com"));
        assert_eq!(entities[3].url.as_deref(), Some("tg://user?id=7"));
        assert_eq!(entities[4].user, Some(user));
        assert_eq!(entities[5].custom_emoji_id.as_deref(), Some("5368324170671202286"));
        assert_eq!(
            (entities[6].unix_time, entities[6].date_time_format.as_deref()),
            (Some(1_700_000_000), Some("t"))
        );
        let kinds: Vec<&str> = entities[7..].iter().map(|entity| entity.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["spoiler", "strikethrough", "blockquote", "expandable_blockquote"]
        );
    }

    #[test]
    fn texts_join_and_keep_received_formatting() {
        let joined = Text::join([bold("a"), "b".into(), italic("c")], ", ");
        assert_eq!(joined.text(), "a, b, c");
        assert_eq!(shape(&joined), [("bold", 0, 1), ("italic", 6, 1)]);
        let mut grown = Text::with_entities("hi", vec![MessageEntity::new("bold", 0, 2)]);
        grown += " there";
        assert_eq!(grown.to_string(), "hi there");
        assert_eq!(grown.markdown_v2(), "*hi* there");
        let (text, entities) = grown.into_parts();
        assert_eq!((text.as_str(), entities.len()), ("hi there", 1));
    }
}
