//! Keyboards built button by button and row by row.
//!
//! ```
//! use tg_botapi::keyboard::{InlineKeyboard, Keyboard};
//!
//! let votes = InlineKeyboard::new()
//!     .text("Yes", "vote:yes")
//!     .text("No", "vote:no")
//!     .row()
//!     .url("Rules", "https://example.com/rules")
//!     .build();
//! assert_eq!(votes.inline_keyboard.len(), 2);
//!
//! let menu = Keyboard::new().text("Help").text("Settings").row().request_contact("Share my number").resized().one_time();
//! assert_eq!(menu.build().keyboard[1][0].text, "Share my number");
//! ```

use crate::types::{
    CallbackGame, CopyTextButton, ForceReply, InlineKeyboardButton, InlineKeyboardMarkup, KeyboardButton,
    KeyboardButtonPollType, LoginUrl, ReplyKeyboardMarkup, ReplyKeyboardRemove, WebAppInfo,
};
use crate::ReplyMarkup;

/// Buttons under a message. Buttons go in the last row until
/// [`row`](Self::row) starts another.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InlineKeyboard {
    rows: Vec<Vec<InlineKeyboardButton>>,
}

impl InlineKeyboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a button to the last row.
    pub fn button(mut self, button: InlineKeyboardButton) -> Self {
        match self.rows.last_mut() {
            Some(row) => row.push(button),
            None => self.rows.push(vec![button]),
        }
        self
    }

    /// Starts a new row, unless the last one is still empty.
    pub fn row(mut self) -> Self {
        if self.rows.last().is_some_and(|row| !row.is_empty()) {
            self.rows.push(Vec::new());
        }
        self
    }

    /// A button that sends `data` back to the bot as a callback query.
    pub fn text(self, label: impl Into<String>, data: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).callback_data(data))
    }

    pub fn url(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).url(url))
    }

    /// A button that opens a Web App.
    pub fn web_app(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).web_app(WebAppInfo::new(url)))
    }

    /// A button that signs the user in to a website.
    pub fn login(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).login_url(LoginUrl::new(url)))
    }

    /// A button that has the user pick a chat and starts an inline query
    /// to the bot there.
    pub fn switch_inline(self, label: impl Into<String>, query: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).switch_inline_query(query))
    }

    /// A button that starts an inline query to the bot in the same chat.
    pub fn switch_inline_current(self, label: impl Into<String>, query: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).switch_inline_query_current_chat(query))
    }

    /// A button that copies `text` to the clipboard.
    pub fn copy_text(self, label: impl Into<String>, text: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).copy_text(CopyTextButton::new(text)))
    }

    /// The button that starts the bot's game: first in the first row.
    pub fn game(self, label: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).callback_game(CallbackGame::new()))
    }

    /// The pay button of an invoice: first in the first row.
    pub fn pay(self, label: impl Into<String>) -> Self {
        self.button(InlineKeyboardButton::new(label).pay(true))
    }

    /// The rows so far, with an empty last one left out.
    pub fn build(mut self) -> InlineKeyboardMarkup {
        if self.rows.last().is_some_and(Vec::is_empty) {
            self.rows.pop();
        }
        InlineKeyboardMarkup::new(self.rows)
    }
}

impl From<InlineKeyboard> for InlineKeyboardMarkup {
    fn from(keyboard: InlineKeyboard) -> Self {
        keyboard.build()
    }
}

impl From<InlineKeyboard> for ReplyMarkup {
    fn from(keyboard: InlineKeyboard) -> Self {
        ReplyMarkup::Inline(keyboard.build())
    }
}

/// A keyboard in place of the user's. Buttons go in the last row until
/// [`row`](Self::row) starts another.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Keyboard {
    rows: Vec<Vec<KeyboardButton>>,
    persistent: bool,
    resized: bool,
    one_time: bool,
    placeholder: Option<String>,
    selective: bool,
}

impl Keyboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a button to the last row.
    pub fn button(mut self, button: KeyboardButton) -> Self {
        match self.rows.last_mut() {
            Some(row) => row.push(button),
            None => self.rows.push(vec![button]),
        }
        self
    }

    /// Starts a new row, unless the last one is still empty.
    pub fn row(mut self) -> Self {
        if self.rows.last().is_some_and(|row| !row.is_empty()) {
            self.rows.push(Vec::new());
        }
        self
    }

    /// A button that sends its label as a message.
    pub fn text(self, label: impl Into<String>) -> Self {
        self.button(KeyboardButton::new(label))
    }

    /// A button that sends the user's phone number, in private chats.
    pub fn request_contact(self, label: impl Into<String>) -> Self {
        self.button(KeyboardButton::new(label).request_contact(true))
    }

    /// A button that sends the user's location, in private chats.
    pub fn request_location(self, label: impl Into<String>) -> Self {
        self.button(KeyboardButton::new(label).request_location(true))
    }

    /// A button that has the user make a poll and send it, in private chats.
    pub fn request_poll(self, label: impl Into<String>) -> Self {
        self.button(KeyboardButton::new(label).request_poll(KeyboardButtonPollType::new()))
    }

    /// A button that opens a Web App, in private chats.
    pub fn web_app(self, label: impl Into<String>, url: impl Into<String>) -> Self {
        self.button(KeyboardButton::new(label).web_app(WebAppInfo::new(url)))
    }

    /// Shown even once the user hides it.
    pub fn persistent(mut self) -> Self {
        self.persistent = true;
        self
    }

    /// Only as tall as its buttons need.
    pub fn resized(mut self) -> Self {
        self.resized = true;
        self
    }

    /// Hidden once a button is pressed.
    pub fn one_time(mut self) -> Self {
        self.one_time = true;
        self
    }

    /// Shown in the empty message field.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// Only for the users that the message mentions, or replies to.
    pub fn selective(mut self) -> Self {
        self.selective = true;
        self
    }

    /// The rows so far, with an empty last one left out.
    pub fn build(mut self) -> ReplyKeyboardMarkup {
        if self.rows.last().is_some_and(Vec::is_empty) {
            self.rows.pop();
        }
        let mut markup = ReplyKeyboardMarkup::new(self.rows)
            .is_persistent(self.persistent)
            .resize_keyboard(self.resized)
            .one_time_keyboard(self.one_time)
            .selective(self.selective);
        if let Some(placeholder) = self.placeholder {
            markup = markup.input_field_placeholder(placeholder);
        }
        markup
    }

    /// Takes the bot's keyboard away, and shows the user's own again.
    pub fn remove() -> ReplyKeyboardRemove {
        ReplyKeyboardRemove::new()
    }

    /// Has the user's app open a reply to the bot's message.
    pub fn force_reply() -> ForceReply {
        ForceReply::new()
    }
}

impl From<Keyboard> for ReplyKeyboardMarkup {
    fn from(keyboard: Keyboard) -> Self {
        keyboard.build()
    }
}

impl From<Keyboard> for ReplyMarkup {
    fn from(keyboard: Keyboard) -> Self {
        ReplyMarkup::Keyboard(keyboard.build())
    }
}
