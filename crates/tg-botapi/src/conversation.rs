//! Waiting, inside a handler, for what a user sends next: conversations
//! written as plain code, step by step.
//!
//! ```no_run
//! use std::time::Duration;
//! use tg_botapi::conversation::Conversations;
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::types::Message;
//!
//! let conversations = Conversations::new();
//! let talk = conversations.clone();
//! Dispatcher::new()
//!     .conversations(&conversations)
//!     .on_message(filters::command(&["order"]), move |ctx, message: Message| {
//!         let talk = talk.clone();
//!         async move {
//!             // Waiting starts here, before the question is asked, so that
//!             // no answer comes too soon to be seen.
//!             let answer = talk.next_message(message.chat.id).timeout(Duration::from_secs(60));
//!             ctx.bot.send_message(&message, "What would you like?").await?;
//!             let Ok(answer) = answer.await else {
//!                 ctx.bot.send_message(&message, "Never mind, then.").await?;
//!                 return Ok(());
//!             };
//!             let text = format!("One {}, coming up", answer.text.unwrap_or_default());
//!             ctx.bot.send_message(&message, text).await?;
//!             Ok(())
//!         }
//!     });
//! ```
//!
//! Updates are offered to the waits as they come in, oldest wait first,
//! before any handler sees them: an update that a wait takes goes to that
//! wait alone. While a handler waits, its worker handles other updates,
//! so it may wait even with [`sequential`](crate::dispatcher::Dispatcher::sequential);
//! once its update came, it waits for a worker again. With
//! [`in_order_by_chat`](crate::dispatcher::Dispatcher::in_order_by_chat),
//! the chat's other updates wait for it (the one waited for aside), and
//! count toward the workers meanwhile. When the dispatcher stops, waits
//! end with [`WaitError::Stopped`], and the handlers are waited for.

use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::time::Instant;

use crate::dispatcher::{Context, Filter, Worker};
use crate::types::{CallbackQuery, Message, Update};

/// Why a wait ended without an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitError {
    /// Nothing came in time.
    TimedOut,
    /// The dispatcher stopped.
    Stopped,
}

impl std::fmt::Display for WaitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TimedOut => "nothing came in time",
            Self::Stopped => "the dispatcher stopped",
        })
    }
}

impl std::error::Error for WaitError {}

struct Waiter {
    id: u64,
    filter: Filter<Update>,
    send: oneshot::Sender<Update>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    waiters: Vec<Waiter>,
    stopped: bool,
}

/// The waits of a dispatcher's handlers. Clones share them.
#[derive(Clone, Default)]
pub struct Conversations(Arc<Mutex<State>>);

impl Conversations {
    pub fn new() -> Self {
        Self::default()
    }

    /// Waits for the next update that `filter` takes. The kinds of update
    /// waited for must be asked for: [`Dispatcher::conversations`](crate::dispatcher::Dispatcher::conversations)
    /// asks for messages and button presses; others need a handler, or
    /// [`Dispatcher::allow`](crate::dispatcher::Dispatcher::allow).
    ///
    /// The wait starts now, not when it is awaited.
    pub fn wait_for(&self, filter: Filter<Update>) -> Waiting<Update> {
        self.wait(filter, Some)
    }

    /// Waits for the next message in a chat, from anyone.
    pub fn next_message(&self, chat: i64) -> Waiting<Message> {
        self.next_message_where(chat, Filter::new(|_, _| true))
    }

    /// Waits for the next message in a chat from one user: for groups,
    /// where others talk too.
    pub fn next_message_from(&self, chat: i64, user: i64) -> Waiting<Message> {
        let from = Filter::new(move |message: &Message, _| message.from.as_ref().is_some_and(|from| from.id == user));
        self.next_message_where(chat, from)
    }

    /// Waits for the next message in a chat that `filter` takes; others go
    /// to the handlers.
    pub fn next_message_where(&self, chat: i64, filter: Filter<Message>) -> Waiting<Message> {
        let filter = Filter::new(move |update: &Update, ctx| {
            update
                .message
                .as_ref()
                .is_some_and(|message| message.chat.id == chat && filter.check(message, ctx))
        });
        self.wait(filter, |update| update.message.map(|message| *message))
    }

    /// Waits for the next press of a button under `message`.
    pub fn next_callback_query(&self, message: &Message) -> Waiting<CallbackQuery> {
        let (chat, id) = (message.chat.id, message.message_id);
        let filter = Filter::new(move |update: &Update, _| {
            let pressed = update
                .callback_query
                .as_ref()
                .and_then(|query| query.message.as_deref());
            pressed.is_some_and(|pressed| pressed.chat().id == chat && pressed.message_id() == id)
        });
        self.wait(filter, |update| update.callback_query.map(|query| *query))
    }

    /// How many waits there are.
    pub fn waiting(&self) -> usize {
        self.0.lock().unwrap().waiters.len()
    }

    fn wait<T>(&self, filter: Filter<Update>, take: fn(Update) -> Option<T>) -> Waiting<T> {
        let (send, receive) = oneshot::channel();
        let mut state = self.0.lock().unwrap();
        let id = state.next_id;
        state.next_id += 1;
        // Once stopped, the sender is dropped at once.
        if !state.stopped {
            state.waiters.push(Waiter { id, filter, send });
        }
        Waiting {
            registration: Registration {
                conversations: self.clone(),
                id,
            },
            receive,
            take,
            deadline: None,
        }
    }

    /// Gives an update to the oldest wait that takes it. `None` when one
    /// did; otherwise the update, for the handlers.
    pub(crate) fn offer(&self, update: Update, ctx: &Context) -> Option<Update> {
        let mut update = update;
        let mut state = self.0.lock().unwrap();
        while let Some(index) = state
            .waiters
            .iter()
            .position(|waiter| waiter.filter.check(&update, ctx))
        {
            let waiter = state.waiters.remove(index);
            match waiter.send.send(update) {
                Ok(()) => return None,
                // Given up on just now: the next one may take it.
                Err(returned) => update = returned,
            }
        }
        Some(update)
    }

    /// Takes waits again, after a stop.
    pub(crate) fn start(&self) {
        self.0.lock().unwrap().stopped = false;
    }

    /// Ends every wait, and those started from now on, with
    /// [`WaitError::Stopped`].
    pub(crate) fn stop(&self) {
        let mut state = self.0.lock().unwrap();
        state.stopped = true;
        state.waiters.clear();
    }
}

/// Takes the wait away when it is given up on.
struct Registration {
    conversations: Conversations,
    id: u64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut state = self.conversations.0.lock().unwrap();
        state.waiters.retain(|waiter| waiter.id != self.id);
    }
}

/// A wait for an update: await it. Dropped, it ends.
#[must_use = "the wait ends when dropped"]
pub struct Waiting<T> {
    registration: Registration,
    receive: oneshot::Receiver<Update>,
    take: fn(Update) -> Option<T>,
    deadline: Option<Instant>,
}

impl<T> Waiting<T> {
    /// Gives up after `timeout`, counted from now, with [`WaitError::TimedOut`].
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.deadline = Some(Instant::now() + timeout);
        self
    }
}

impl<T: Send + 'static> IntoFuture for Waiting<T> {
    type Output = Result<T, WaitError>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        let Self {
            registration,
            receive,
            take,
            deadline,
        } = self;
        Box::pin(async move {
            let workers = Worker::release();
            let received = match deadline {
                Some(deadline) => tokio::time::timeout_at(deadline, receive)
                    .await
                    .map_err(|_| WaitError::TimedOut),
                None => Ok(receive.await),
            };
            drop(registration);
            Worker::rejoin(workers).await;
            let update = received?.map_err(|_| WaitError::Stopped)?;
            Ok(take(update).expect("the filter took only updates of this kind"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bot;

    fn ctx() -> Context {
        let me = serde_json::json!({"id": 1, "is_bot": true, "first_name": "Bot"});
        Context {
            bot: Bot::new("1:x"),
            me: Arc::new(serde_json::from_value(me).unwrap()),
        }
    }

    fn message(chat: i64) -> Update {
        serde_json::from_value(serde_json::json!({"update_id": 1, "message": {
            "message_id": 1, "date": 0, "chat": {"id": chat, "type": "private"}, "text": "hi",
        }}))
        .unwrap()
    }

    #[tokio::test]
    async fn waits_after_a_stop_end_at_once_until_the_next_start() {
        let conversations = Conversations::new();
        conversations.stop();
        let wait = conversations.next_message(1);
        assert_eq!(conversations.waiting(), 0);
        assert_eq!(wait.await.err(), Some(WaitError::Stopped));
        conversations.start();
        let wait = conversations.next_message(1);
        assert!(conversations.offer(message(1), &ctx()).is_none());
        assert_eq!(wait.await.unwrap().chat.id, 1);
    }

    #[tokio::test]
    async fn an_update_given_up_on_goes_to_the_next_wait() {
        let conversations = Conversations::new();
        // Given up on, but not yet taken away.
        let Waiting {
            registration, receive, ..
        } = conversations.next_message(1);
        drop(receive);
        let next = conversations.next_message(1);
        assert!(conversations.offer(message(1), &ctx()).is_none());
        assert_eq!(next.await.unwrap().chat.id, 1);
        drop(registration);
        // With no wait left, it goes to the handlers.
        assert!(conversations.offer(message(1), &ctx()).is_some());
    }
}
