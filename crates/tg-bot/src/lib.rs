//! Telegram's Bot API over HTTPS.
//!
//! Every type and method of the Bot API is here, generated from its
//! documentation (see [`methods::VERSION`]). Each method has a function on
//! [`Bot`] that takes the required parameters; the optional ones are set on
//! the request before it is awaited:
//!
//! ```no_run
//! # async fn example() -> Result<(), tg_bot::Error> {
//! use tg_bot::types::{InlineKeyboardButton, InlineKeyboardMarkup};
//! use tg_bot::{Bot, InputFile, ParseMode};
//!
//! let bot = Bot::new(std::env::var("TG_BOT_TOKEN").unwrap());
//! let me = bot.get_me().await?;
//!
//! let button = InlineKeyboardButton::new("Press me").callback_data("pressed");
//! bot.send_message(-1001234567890, "<b>Hello</b>")
//!     .parse_mode(ParseMode::Html)
//!     .reply_markup(InlineKeyboardMarkup::new(vec![vec![button]]))
//!     .await?;
//!
//! bot.send_photo(-1001234567890, InputFile::path("cat.jpg")).caption("A cat").await?;
//!
//! let mut updates = bot.poller();
//! loop {
//!     let update = updates.next().await?;
//!     if let Some(message) = update.message {
//!         println!("{}: {:?}", message.chat.id, message.text);
//!     }
//! }
//! # }
//! ```
//!
//! Files are uploaded from memory or from disk, or sent again by `file_id`
//! or URL ([`InputFile`]). Flood waits up to a threshold are waited out.
//! Updates come by long polling ([`Poller`]) or by webhook ([`webhook`]).
//! Bot tokens never appear in errors or in debug output.

mod bot;
pub mod callback_data;
pub mod chat_action;
pub mod commands;
pub mod conversation;
mod defaults;
pub mod dispatcher;
mod error;
pub mod fmt;
pub mod format;
pub mod hydrate;
pub mod i18n;
mod input_file;
pub mod keyboard;
pub mod media_group;
pub mod members;
pub mod menu;
mod polling;
pub mod question;
pub mod ratelimit;
pub mod scenes;
pub mod session;
pub mod stream;
pub mod throttle;
pub mod types;
pub mod web_app;
pub mod webhook;

/// One function per Bot API method, as a request to fill in and send.
#[allow(clippy::all, rustdoc::all)]
pub mod methods {
    use crate::types::*;
    use crate::{Method, Request};
    use serde::Serialize;

    include!(concat!(env!("OUT_DIR"), "/methods.rs"));
}

pub use bot::{Bot, BotBuilder, Method, Request};
pub use error::{ApiError, Error};
pub use input_file::InputFile;
pub use polling::Poller;
/// The SQLite library that [`session::SqliteStorage`] keeps sessions with.
#[cfg(feature = "sqlite")]
pub use rusqlite;
pub use types::{ChatId, MessageOrTrue, ParseMode, ReplyMarkup};

/// The examples in the README, compiled as tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
