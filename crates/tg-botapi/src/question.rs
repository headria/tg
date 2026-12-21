//! Questions whose answers are known without keeping anything, as
//! grammY's stateless-question plugin: the question is sent asking for a
//! reply, with an invisible link at its end that names it (and holds a
//! bit of state). The answer is a reply to it, and the link comes back
//! with the message replied to.
//!
//! ```no_run
//! # fn example() -> tg_botapi::dispatcher::Dispatcher {
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::question::Question;
//!
//! let city = Question::new("city");
//! let asking = city.clone();
//! Dispatcher::new()
//!     .on_message(city.filter(), move |ctx, answer| {
//!         let city = city.clone();
//!         async move {
//!             let trip = city.state_of(&answer).unwrap_or_default();
//!             let text = format!("{} it is, for trip {trip}", answer.text.clone().unwrap_or_default());
//!             ctx.bot.send_message(&answer, text).await?;
//!             Ok(())
//!         }
//!     })
//!     .on_message(filters::command(&["trip"]), move |ctx, message| {
//!         let city = asking.clone();
//!         async move {
//!             city.ask(&ctx.bot, &message, "Which city?", "7").await?;
//!             Ok(())
//!         }
//!     })
//! # }
//! ```
//!
//! In groups, the bot sees replies to its own messages even with privacy
//! mode on.

use crate::dispatcher::Filter;
use crate::fmt::{link, Text};
use crate::methods::SendMessage;
use crate::types::{ChatId, ForceReply, Message, MessageEntity};
use crate::{Bot, Request};

/// What the link says before the question's name.
const PREFIX: &str = "http://t.me/#";

/// What the link is on: nothing that shows.
const INVISIBLE: &str = "\u{2060}";

/// A question, by a name of its own among the bot's questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    id: String,
}

impl Question {
    /// The name must not have `#` in it.
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        assert!(!id.contains('#'), "a question's name has no #");
        Self { id }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The text of the question with its invisible link, holding `state`.
    pub fn text(&self, text: impl Into<Text>, state: &str) -> Text {
        let url = format!("{PREFIX}{}#{}", self.id, encode(state));
        text.into() + link(INVISIBLE, url)
    }

    /// Asks the question in a chat, asking for a reply, with `state` to
    /// come back with the answer. Set more on the request, such as
    /// `reply_parameters`, before awaiting it.
    pub fn ask(
        &self,
        bot: &Bot,
        chat_id: impl Into<ChatId>,
        text: impl Into<Text>,
        state: &str,
    ) -> Request<SendMessage> {
        bot.send_text(chat_id, self.text(text, state))
            .reply_markup(ForceReply::new())
    }

    /// The state given with the question, if the message answers it.
    pub fn state_of(&self, answer: &Message) -> Option<String> {
        let asked = answer.reply_to_message.as_deref()?;
        let entities = asked.entities.iter().chain(&asked.caption_entities);
        entities.filter_map(|entity| self.state_in(entity)).next()
    }

    /// Replies that answer the question.
    pub fn filter(&self) -> Filter<Message> {
        let this = self.clone();
        Filter::new(move |message: &Message, _| this.state_of(message).is_some())
    }

    fn state_in(&self, entity: &MessageEntity) -> Option<String> {
        if entity.kind != "text_link" {
            return None;
        }
        let rest = entity.url.as_deref()?.strip_prefix(PREFIX)?;
        let (id, state) = rest.split_once('#')?;
        (id == self.id).then(|| decode(state))
    }
}

/// Percent-encodes all but the characters that URLs keep as they are.
fn encode(state: &str) -> String {
    let mut encoded = String::with_capacity(state.len());
    for byte in state.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn decode(encoded: &str) -> String {
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|hex| std::str::from_utf8(hex).ok());
        match (bytes[i], hex.and_then(|hex| u8::from_str_radix(hex, 16).ok())) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                i += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_goes_through_the_url_as_it_was() {
        for state in ["", "7", "a b#c%d/é", "100%", "%zz"] {
            assert_eq!(decode(&encode(state)), state);
        }
        assert_eq!(encode("a b#"), "a%20b%23");
        // What wasn't encoded here is read as it is.
        assert_eq!(decode("50%"), "50%");
        assert_eq!(decode("%4"), "%4");
    }
}
