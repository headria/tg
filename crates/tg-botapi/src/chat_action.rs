//! Chat actions kept up while work goes on, as grammY's auto-chat-action:
//! "typing…" or "sending a photo…" shows for five seconds after each
//! `sendChatAction`, so a long upload or answer sends it again until done.
//!
//! ```no_run
//! # async fn run(bot: tg_botapi::Bot) -> Result<(), tg_botapi::Error> {
//! use tg_botapi::InputFile;
//!
//! // "Sending a file…" while the upload runs.
//! bot.send_document(7, InputFile::path("report.pdf")).send_with_action().await?;
//!
//! // "Typing…" while the answer is worked out.
//! let typing = bot.keep_chat_action(7, "typing");
//! let answer = String::from("42"); // the slow part
//! drop(typing);
//! bot.send_message(7, answer).await?;
//! # Ok(())
//! # }
//! ```

use std::time::Duration;

use serde_json::Value;

use crate::methods::SendChatAction;
use crate::types::ChatId;
use crate::{Bot, Error, Method, Request};

/// How often an action is sent again: a little under the five seconds
/// that Telegram shows it for.
pub const REPEAT: Duration = Duration::from_secs(4);

/// Keeps a chat action up until it is dropped or [stopped](Self::stop).
#[must_use = "the action stops when this is dropped"]
#[derive(Debug)]
pub struct ChatActionGuard {
    task: tokio::task::JoinHandle<()>,
}

impl ChatActionGuard {
    pub fn stop(self) {}
}

impl Drop for ChatActionGuard {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The action that shows while a method sends what it sends, as
/// `upload_photo` for `sendPhoto`; none for methods that send nothing
/// slow to make.
pub fn action_for(method: &str) -> Option<&'static str> {
    Some(match method {
        "sendMessage" | "sendMessageDraft" => "typing",
        "sendPhoto" | "sendPaidMedia" | "sendMediaGroup" => "upload_photo",
        "sendVideo" | "sendAnimation" => "upload_video",
        "sendVoice" | "sendAudio" => "upload_voice",
        "sendDocument" => "upload_document",
        "sendVideoNote" => "upload_video_note",
        "sendSticker" => "choose_sticker",
        "sendLocation" | "sendVenue" => "find_location",
        _ => return None,
    })
}

impl Bot {
    /// Sends a chat action now and every [`REPEAT`] until the guard is
    /// dropped. The action's errors are let go: it is only a sign.
    pub fn keep_chat_action(&self, chat_id: impl Into<ChatId>, action: impl Into<String>) -> ChatActionGuard {
        self.keep_action(SendChatAction::new(chat_id, action), Duration::ZERO, REPEAT)
    }

    /// As [`keep_chat_action`](Self::keep_chat_action), for an action set up
    /// in full, as in a topic or through a business connection, sent every
    /// `period`.
    pub fn keep_chat_action_every(&self, action: SendChatAction, period: Duration) -> ChatActionGuard {
        self.keep_action(action, Duration::ZERO, period)
    }

    fn keep_action(&self, action: SendChatAction, first: Duration, period: Duration) -> ChatActionGuard {
        let bot = self.clone();
        let task = tokio::spawn(async move {
            let start = tokio::time::Instant::now() + first;
            let mut ticks = tokio::time::interval_at(start, period.max(Duration::from_millis(1)));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticks.tick().await;
                let _ = bot.call(&action).await;
            }
        });
        ChatActionGuard { task }
    }
}

/// The chat action that a request's method calls for, in its chat, topic
/// and business connection, if it has one and names its chat.
fn action_of<M: Method>(method: &M) -> Option<SendChatAction> {
    let action = action_for(M::NAME)?;
    let value = serde_json::to_value(method).ok()?;
    let chat_id = match value.get("chat_id")? {
        Value::Number(id) => ChatId::Id(id.as_i64()?),
        Value::String(name) => ChatId::Username(name.clone()),
        _ => return None,
    };
    let mut request = SendChatAction::new(chat_id, action);
    request.message_thread_id = value.get("message_thread_id").and_then(Value::as_i64);
    request.business_connection_id = value
        .get("business_connection_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some(request)
}

impl<M: Method> Request<M> {
    /// Sends the request, showing the [chat action](action_for) that its
    /// method calls for in its chat while it is sent, as "sending a
    /// photo…" while a photo uploads. A method with none is just sent.
    pub async fn send_with_action(self) -> Result<M::Output, Error> {
        self.send_with_action_every(REPEAT).await
    }

    /// As [`send_with_action`](Self::send_with_action), the action sent
    /// again every `period`.
    pub async fn send_with_action_every(self, period: Duration) -> Result<M::Output, Error> {
        let Some(action) = action_of(&self.method) else {
            return self.send().await;
        };
        let bot = self.bot.clone();
        // The first action goes out alongside the request; it repeats only
        // if the request takes long.
        let first = async {
            let _ = bot.call(&action).await;
        };
        let sent = async {
            let _repeating = bot.keep_action(action.clone(), period, period);
            self.send().await
        };
        let ((), result) = tokio::join!(first, sent);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::methods::{GetMe, SendDocument, SendMessage};
    use crate::InputFile;

    #[test]
    fn methods_have_their_actions() {
        assert_eq!(action_for("sendPhoto"), Some("upload_photo"));
        assert_eq!(action_for("sendVideoNote"), Some("upload_video_note"));
        assert_eq!(action_for("sendSticker"), Some("choose_sticker"));
        assert_eq!(action_for("getMe"), None);
    }

    #[test]
    fn an_action_is_made_for_the_requests_chat() {
        let mut document = SendDocument::new("@channel", InputFile::url("https://x.y/f.pdf"));
        document.message_thread_id = Some(3);
        document.business_connection_id = Some("biz".into());
        let action = action_of(&document).unwrap();
        assert_eq!(action.chat_id, ChatId::Username("@channel".into()));
        assert_eq!(action.action, "upload_document");
        assert_eq!(
            (action.message_thread_id, action.business_connection_id.as_deref()),
            (Some(3), Some("biz"))
        );
        let action = action_of(&SendMessage::new(-100, "hi")).unwrap();
        assert_eq!((action.chat_id, action.action.as_str()), (ChatId::Id(-100), "typing"));
        assert_eq!((action.message_thread_id, action.business_connection_id), (None, None));
        assert!(action_of(&GetMe::new()).is_none());
    }
}
