//! Buttons under a message, and keyboards in place of the user's own.
//!
//! ```
//! use tg_client::keyboard::{self, Button, InlineButton};
//!
//! // Buttons under the message, which bots read as callback queries.
//! let markup = keyboard::inline([
//!     vec![InlineButton::callback("Yes", b"yes"), InlineButton::callback("No", b"no")],
//!     vec![InlineButton::url("Docs", "https://core.telegram.org")],
//! ]);
//!
//! // A keyboard in place of the user's own, which sends the button's text.
//! let markup = keyboard::reply([vec![Button::text("Hello"), Button::request_phone("Share my number")]])
//!     .resize()
//!     .single_use()
//!     .build();
//! ```
//!
//! Either goes to [`InputMessage::reply_markup`](crate::InputMessage::reply_markup).

use tg_tl::{enums, types};

/// A button under a message.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineButton(types::KeyboardInlineButton);

impl InlineButton {
    fn new(text: impl Into<String>, kind: impl Into<enums::InlineButtonType>) -> Self {
        Self(types::KeyboardInlineButton {
            style: None,
            text: text.into(),
            r#type: kind.into(),
        })
    }

    /// Sends the bot a callback query with this data, at most 64 bytes.
    pub fn callback(text: impl Into<String>, data: impl AsRef<[u8]>) -> Self {
        Self::new(
            text,
            types::InlineButtonTypeCallback {
                requires_password: false,
                data: data.as_ref().to_vec(),
            },
        )
    }

    /// Opens a link.
    pub fn url(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(text, types::InlineButtonTypeUrl { url: url.into() })
    }

    /// Starts an inline query to the bot with this text: in the same chat,
    /// or in one that the user picks.
    pub fn switch_inline(text: impl Into<String>, query: impl Into<String>, same_chat: bool) -> Self {
        Self::new(
            text,
            types::InlineButtonTypeSwitchInline {
                same_peer: same_chat,
                query: query.into(),
                peer_types: None,
            },
        )
    }

    /// Opens a web app.
    pub fn web_app(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(text, types::InlineButtonTypeWebView { url: url.into() })
    }

    /// Copies a text to the user's clipboard.
    pub fn copy(text: impl Into<String>, copy_text: impl Into<String>) -> Self {
        Self::new(
            text,
            types::InlineButtonTypeCopy {
                copy_text: copy_text.into(),
            },
        )
    }

    /// Starts the bot's game. Only the first button of a game's message.
    pub fn game(text: impl Into<String>) -> Self {
        Self::new(text, enums::InlineButtonType::Game)
    }

    /// Pays an invoice. Only the first button of an invoice's message.
    pub fn buy(text: impl Into<String>) -> Self {
        Self::new(text, enums::InlineButtonType::Buy)
    }

    /// A button as the API has it, for kinds without a helper here.
    pub fn raw(button: types::KeyboardInlineButton) -> Self {
        Self(button)
    }
}

/// Buttons under a message, in rows.
pub fn inline(rows: impl IntoIterator<Item = Vec<InlineButton>>) -> enums::ReplyMarkup {
    types::ReplyInlineMarkup {
        force_reply: false,
        rows: rows
            .into_iter()
            .map(|row| {
                types::KeyboardInlineButtonRow {
                    buttons: row.into_iter().map(|button| button.0.into()).collect(),
                }
                .into()
            })
            .collect(),
    }
    .into()
}

/// A button of a keyboard that takes the place of the user's own.
#[derive(Debug, Clone, PartialEq)]
pub struct Button(types::KeyboardButton);

impl Button {
    fn new(text: impl Into<String>, kind: impl Into<enums::ButtonType>) -> Self {
        Self(types::KeyboardButton {
            style: None,
            text: text.into(),
            r#type: kind.into(),
        })
    }

    /// Sends its text as a message.
    pub fn text(text: impl Into<String>) -> Self {
        Self::new(text, enums::ButtonType::Default)
    }

    /// Sends the user's phone number, after they agree.
    pub fn request_phone(text: impl Into<String>) -> Self {
        Self::new(text, enums::ButtonType::RequestPhone)
    }

    /// Sends the user's location, after they agree.
    pub fn request_location(text: impl Into<String>) -> Self {
        Self::new(text, enums::ButtonType::RequestGeoLocation)
    }

    /// Lets the user make a poll and send it; with `Some(true)` only a quiz,
    /// with `Some(false)` never one.
    pub fn request_poll(text: impl Into<String>, quiz: Option<bool>) -> Self {
        Self::new(text, types::ButtonTypeRequestPoll { quiz })
    }

    /// Opens a web app.
    pub fn web_app(text: impl Into<String>, url: impl Into<String>) -> Self {
        Self::new(text, types::ButtonTypeSimpleWebView { url: url.into() })
    }

    pub fn raw(button: types::KeyboardButton) -> Self {
        Self(button)
    }
}

/// A keyboard that takes the place of the user's own. See [`reply`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReplyKeyboard(types::ReplyKeyboardMarkup);

/// A keyboard of these rows of buttons.
pub fn reply(rows: impl IntoIterator<Item = Vec<Button>>) -> ReplyKeyboard {
    ReplyKeyboard(types::ReplyKeyboardMarkup {
        resize: false,
        single_use: false,
        selective: false,
        persistent: false,
        force_reply: false,
        rows: rows
            .into_iter()
            .map(|row| {
                types::KeyboardButtonRow {
                    buttons: row.into_iter().map(|button| button.0.into()).collect(),
                }
                .into()
            })
            .collect(),
        placeholder: None,
    })
}

impl ReplyKeyboard {
    /// As tall as its buttons need, rather than as the user's keyboard.
    pub fn resize(mut self) -> Self {
        self.0.resize = true;
        self
    }

    /// Hidden once a button is pressed.
    pub fn single_use(mut self) -> Self {
        self.0.single_use = true;
        self
    }

    /// Shown even when the user hides it.
    pub fn persistent(mut self) -> Self {
        self.0.persistent = true;
        self
    }

    /// Only for the users mentioned in the message, or the sender of the
    /// message it replies to.
    pub fn selective(mut self) -> Self {
        self.0.selective = true;
        self
    }

    /// Shown in the text field while it is empty.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.0.placeholder = Some(text.into());
        self
    }

    pub fn build(self) -> enums::ReplyMarkup {
        self.0.into()
    }
}

impl From<ReplyKeyboard> for enums::ReplyMarkup {
    fn from(keyboard: ReplyKeyboard) -> Self {
        keyboard.build()
    }
}

/// Takes a bot's keyboard away, for the users mentioned with `selective`.
pub fn hide(selective: bool) -> enums::ReplyMarkup {
    types::ReplyKeyboardHide { selective }.into()
}

/// Opens a reply to the message, as if the user had chosen to answer it.
pub fn force_reply(placeholder: Option<&str>, selective: bool) -> enums::ReplyMarkup {
    types::ReplyKeyboardForceReply {
        single_use: false,
        selective,
        placeholder: placeholder.map(str::to_owned),
    }
    .into()
}

/// The callback data of each button under a message, by row and column,
/// for [`Client::press_button`](crate::Client::press_button).
pub fn callback_data(markup: &enums::ReplyMarkup) -> Vec<Vec<(String, Option<Vec<u8>>)>> {
    let enums::ReplyMarkup::ReplyInlineMarkup(markup) = markup else {
        return Vec::new();
    };
    markup
        .rows
        .iter()
        .map(|row| {
            let enums::KeyboardInlineButtonRow::KeyboardInlineButtonRow(row) = row;
            row.buttons
                .iter()
                .map(|button| {
                    let enums::KeyboardInlineButton::KeyboardInlineButton(button) = button;
                    let data = match &button.r#type {
                        enums::InlineButtonType::Callback(callback) => Some(callback.data.clone()),
                        _ => None,
                    };
                    (button.text.clone(), data)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_buttons_keep_their_rows_and_data() {
        let markup = inline([
            vec![
                InlineButton::callback("Yes", b"y"),
                InlineButton::url("Docs", "https://x.org"),
            ],
            vec![InlineButton::callback("No", "n")],
        ]);
        assert_eq!(
            callback_data(&markup),
            vec![
                vec![("Yes".to_owned(), Some(b"y".to_vec())), ("Docs".to_owned(), None)],
                vec![("No".to_owned(), Some(b"n".to_vec()))],
            ]
        );
    }

    #[test]
    fn reply_keyboards_take_their_options() {
        let enums::ReplyMarkup::ReplyKeyboardMarkup(markup) = reply([vec![Button::text("a")]])
            .resize()
            .single_use()
            .placeholder("pick")
            .build()
        else {
            panic!("not a reply keyboard")
        };
        assert!(markup.resize && markup.single_use && !markup.persistent);
        assert_eq!(markup.placeholder.as_deref(), Some("pick"));
        assert_eq!(markup.rows.len(), 1);
    }
}
