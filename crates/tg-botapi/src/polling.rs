use std::collections::VecDeque;

use crate::types::Update;
use crate::{Bot, Error};

/// Fetches updates by long polling, one at a time. An update counts as
/// handled, and isn't fetched again, once the next one is asked for.
///
/// Long polling doesn't work while the bot has a webhook: the Bot API
/// answers 409 until [`delete_webhook`](Bot::delete_webhook) is called.
#[derive(Debug)]
pub struct Poller {
    bot: Bot,
    offset: Option<i64>,
    timeout: i64,
    limit: Option<i64>,
    allowed_updates: Option<Vec<String>>,
    buffer: VecDeque<Update>,
}

impl Bot {
    /// Long polling for updates, waiting up to 30 seconds a request.
    pub fn poller(&self) -> Poller {
        Poller {
            bot: self.clone(),
            offset: None,
            timeout: 30,
            limit: None,
            allowed_updates: None,
            buffer: VecDeque::new(),
        }
    }
}

impl Poller {
    /// How long each request waits for updates, in seconds.
    pub fn timeout(mut self, seconds: i64) -> Self {
        self.timeout = seconds;
        self
    }

    /// At most this many updates a request, from 1 to 100.
    pub fn limit(mut self, limit: i64) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Only these kinds of update, such as `["message", "callback_query"]`.
    /// Empty asks for every kind but `chat_member`, `message_reaction` and
    /// `message_reaction_count`, which bots get only when they ask.
    pub fn allowed_updates<S: Into<String>>(mut self, kinds: impl IntoIterator<Item = S>) -> Self {
        self.allowed_updates = Some(kinds.into_iter().map(Into::into).collect());
        self
    }

    /// Starts from this update id; earlier ones are dropped.
    pub fn offset(mut self, offset: i64) -> Self {
        self.offset = Some(offset);
        self
    }

    /// The id that the next request starts from.
    pub fn next_offset(&self) -> Option<i64> {
        self.offset
    }

    /// Drops the updates that are waiting, and those fetched and not yet
    /// handed out, so that polling starts with the next one to come. It
    /// leaves a webhook alone, unlike `deleteWebhook`'s
    /// `drop_pending_updates`.
    pub async fn drop_pending(&mut self) -> Result<(), Error> {
        self.buffer.clear();
        // The last update, which forgets all before it.
        let mut request = self.bot.get_updates().offset(-1).limit(1).timeout(0);
        if let Some(kinds) = &self.allowed_updates {
            request = request.allowed_updates(kinds.clone());
        }
        if let Some(last) = request.await?.last() {
            self.offset = Some(last.update_id + 1);
        }
        Ok(())
    }

    /// Takes the updates that were fetched but not yet handed out. They
    /// count as handled once the next request is made, by
    /// [`next`](Self::next) or [`confirm`](Self::confirm).
    pub fn take_fetched(&mut self) -> Vec<Update> {
        self.buffer.drain(..).collect()
    }

    /// Tells the Bot API that every update handed out so far was handled,
    /// so that it doesn't send them again, for example to the next poller
    /// after this one stops. It asks for one update without waiting, and
    /// keeps it, unconfirmed, for [`next`](Self::next): a poller dropped
    /// now leaves it to be fetched again.
    pub async fn confirm(&mut self) -> Result<(), Error> {
        let Some(offset) = self.offset else {
            return Ok(());
        };
        let mut request = self.bot.get_updates().offset(offset).limit(1).timeout(0);
        if let Some(kinds) = &self.allowed_updates {
            request = request.allowed_updates(kinds.clone());
        }
        self.keep(request.await?);
        Ok(())
    }

    /// The next update, waiting for one. An error is from fetching; the
    /// next call tries again.
    pub async fn next(&mut self) -> Result<Update, Error> {
        loop {
            if let Some(update) = self.buffer.pop_front() {
                return Ok(update);
            }
            let mut request = self.bot.get_updates().timeout(self.timeout);
            if let Some(offset) = self.offset {
                request = request.offset(offset);
            }
            if let Some(limit) = self.limit {
                request = request.limit(limit);
            }
            if let Some(kinds) = &self.allowed_updates {
                request = request.allowed_updates(kinds.clone());
            }
            self.keep(request.await?);
        }
    }

    /// Updates fetched, to hand out; the next request confirms them.
    fn keep(&mut self, updates: Vec<Update>) {
        for update in updates {
            self.offset = Some(update.update_id + 1);
            self.buffer.push_back(update);
        }
    }
}
