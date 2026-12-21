//! Replies shown while they are written, as with grammY's stream plugin:
//! the text so far goes out as a draft (`sendMessageDraft`), no oftener
//! than a set pace, and is sent as messages once it is done. Made for
//! answers that come in pieces, such as a language model's.
//!
//! ```no_run
//! # async fn example(bot: tg_botapi::Bot, chat_id: i64) -> Result<(), tg_botapi::Error> {
//! use tg_botapi::stream::Reply;
//!
//! let mut reply = Reply::new(&bot, chat_id).can_stop(true);
//! reply.thinking().await?;
//! for piece in ["Once ", "upon ", "a time…"] {
//!     reply.push(piece).await?;
//! }
//! let messages = reply.finish().await?;
//! # Ok(()) }
//! ```
//!
//! A text longer than a message can hold is sent in parts as it grows:
//! each part, cut at a line break or a space where there is one, becomes
//! a message, and the draft goes on with the rest. Drafts are only
//! allowed in private chats.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::types::{Message, MessageGenerationStopped};
use crate::{Bot, Error};

/// The most a message, or a draft, may hold, in UTF-16 code units.
pub const MOST: usize = 4096;

/// How often a draft is shown again, unless [`Reply::every`] says otherwise.
pub const EVERY: Duration = Duration::from_millis(500);

/// A reply being written. See the [module](self).
#[derive(Debug)]
pub struct Reply {
    bot: Bot,
    chat_id: i64,
    thread: Option<i64>,
    draft_id: i64,
    every: Duration,
    can_stop: bool,
    /// What isn't in a sent message yet.
    text: String,
    /// The text that the shown draft has.
    shown: Option<String>,
    /// No draft before this.
    next: Option<Instant>,
    sent: Vec<Message>,
}

impl Reply {
    /// A reply to a private chat, with a draft id of its own.
    pub fn new(bot: &Bot, chat_id: i64) -> Self {
        Self {
            bot: bot.clone(),
            chat_id,
            thread: None,
            draft_id: new_draft_id(),
            every: EVERY,
            can_stop: false,
            text: String::new(),
            shown: None,
            next: None,
            sent: Vec::new(),
        }
    }

    /// The thread to reply in.
    pub fn thread(mut self, message_thread_id: i64) -> Self {
        self.thread = Some(message_thread_id);
        self
    }

    /// How often the draft may be shown again; pieces that come between
    /// wait for the next one.
    pub fn every(mut self, every: Duration) -> Self {
        self.every = every;
        self
    }

    /// Gives the user a button to stop the reply. Pressing it sends the
    /// bot a `stopped_message_generation` update; see [`stopped_by`](Self::stopped_by).
    pub fn can_stop(mut self, can_stop: bool) -> Self {
        self.can_stop = can_stop;
        self
    }

    /// The draft's id now. It changes when a part is sent as a message.
    pub fn draft_id(&self) -> i64 {
        self.draft_id
    }

    /// The text not yet sent as a message.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The messages sent so far, for a text too long for one.
    pub fn sent(&self) -> &[Message] {
        &self.sent
    }

    /// Whether the user stopped this reply, by the update the stop button sent.
    pub fn stopped_by(&self, stopped: &MessageGenerationStopped) -> bool {
        stopped.chat.id == self.chat_id && stopped.draft_id == self.draft_id
    }

    /// Shows the "Thinking…" placeholder, before any text has come.
    /// The first text shows as soon as it comes.
    pub async fn thinking(&mut self) -> Result<(), Error> {
        self.draft(String::new()).await?;
        self.next = None;
        Ok(())
    }

    /// Adds a piece of the text, and shows the draft if the pace allows.
    pub async fn push(&mut self, piece: &str) -> Result<(), Error> {
        self.text.push_str(piece);
        self.send_full_parts().await?;
        if self.next.is_none_or(|next| Instant::now() >= next) {
            self.show().await?;
        }
        Ok(())
    }

    /// Shows the draft now, whatever the pace.
    pub async fn flush(&mut self) -> Result<(), Error> {
        self.show().await
    }

    /// Sends what is left as a message, and gives every message sent.
    pub async fn finish(mut self) -> Result<Vec<Message>, Error> {
        self.send_full_parts().await?;
        if !self.text.trim().is_empty() {
            let text = std::mem::take(&mut self.text);
            self.send_part(text).await?;
        }
        Ok(self.sent)
    }

    async fn show(&mut self) -> Result<(), Error> {
        if self.text.trim().is_empty() || self.shown.as_ref() == Some(&self.text) {
            return Ok(());
        }
        self.draft(self.text.clone()).await
    }

    async fn draft(&mut self, text: String) -> Result<(), Error> {
        let mut request = self
            .bot
            .send_message_draft(self.chat_id, self.draft_id)
            .text(text.clone());
        if let Some(thread) = self.thread {
            request = request.message_thread_id(thread);
        }
        if self.can_stop {
            request = request.can_stop(true);
        }
        let now = Instant::now();
        match request.send().await {
            Ok(_) => {
                self.shown = Some(text);
                self.next = Some(now + self.every);
                Ok(())
            }
            // A draft is a preview: when told to slow down, skip it.
            Err(Error::Api(error)) if error.retry_after.is_some() => {
                let wait = Duration::from_secs(error.retry_after.unwrap_or(1).max(1) as u64);
                self.next = Some(now + wait.max(self.every));
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    async fn send_full_parts(&mut self) -> Result<(), Error> {
        while utf16_len(&self.text) > MOST {
            let (part, rest) = split(&self.text);
            let (part, rest) = (part.to_owned(), rest.to_owned());
            self.text = rest;
            self.send_part(part).await?;
        }
        Ok(())
    }

    async fn send_part(&mut self, text: String) -> Result<(), Error> {
        let mut request = self.bot.send_message(self.chat_id, text);
        if let Some(thread) = self.thread {
            request = request.message_thread_id(thread);
        }
        self.sent.push(request.send().await?);
        // The next part's draft starts afresh, not animated from this one.
        self.draft_id = new_draft_id();
        self.shown = None;
        self.next = None;
        Ok(())
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The first part that fits in a message, cut at a line break or a space
/// in its second half if it has one; and the rest, without that break.
fn split(text: &str) -> (&str, &str) {
    let mut units = 0;
    let mut fits = text.len();
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > MOST {
            fits = at;
            break;
        }
    }
    let head = &text[..fits];
    let half = head.len() / 2;
    for separator in ['\n', ' '] {
        if let Some(at) = head.rfind(separator).filter(|at| *at >= half) {
            return (&text[..at], &text[at + 1..]);
        }
    }
    (head, &text[fits..])
}

/// Non-zero, and different for each draft of this process.
fn new_draft_id() -> i64 {
    static NEXT: AtomicI64 = AtomicI64::new(0);
    let start = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |since| since.as_millis() as i64);
    let _ = NEXT.compare_exchange(0, start, Ordering::Relaxed, Ordering::Relaxed);
    NEXT.fetch_add(1, Ordering::Relaxed).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_cut_at_a_break_in_their_second_half() {
        let text = format!("{}\n{}", "a".repeat(3000), "b".repeat(2000));
        let (part, rest) = split(&text);
        assert_eq!(part, "a".repeat(3000));
        assert_eq!(rest, "b".repeat(2000));

        // A break too early is passed over for a word's end.
        let text = format!("a\n{} {}", "b".repeat(3000), "c".repeat(2000));
        let (part, rest) = split(&text);
        assert_eq!(utf16_len(part), 3002);
        assert_eq!(rest, "c".repeat(2000));

        // No break at all: cut where it is full, counting UTF-16.
        let text = "😀".repeat(3000);
        let (part, rest) = split(&text);
        assert_eq!(utf16_len(part), MOST);
        assert_eq!(part.chars().count() + rest.chars().count(), 3000);
    }

    #[test]
    fn draft_ids_are_never_zero_or_the_same() {
        let (a, b) = (new_draft_id(), new_draft_id());
        assert!(a > 0 && b > a);
    }
}
