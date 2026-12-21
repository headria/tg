//! Keeps users who send too much from the handlers, as grammY's
//! ratelimiter plugin: each user (or whatever [`key`](RateLimiter::key)
//! says) may send so many updates in each window of time, and the rest
//! in that window are dropped before any handler sees them. Watchers, as
//! [chat members](crate::members) are recorded, still see every update.
//!
//! ```no_run
//! # fn example(dispatcher: tg_botapi::dispatcher::Dispatcher) -> tg_botapi::dispatcher::Dispatcher {
//! use std::time::Duration;
//! use tg_botapi::ratelimit::RateLimiter;
//!
//! let limiter = RateLimiter::new(3, Duration::from_secs(2)).on_exceeded(|ctx, update| async move {
//!     if let Some(chat) = update.chat() {
//!         ctx.bot.send_message(chat.id, "Slow down, please.").await?;
//!     }
//!     Ok(())
//! });
//! dispatcher.rate_limit(limiter)
//! # }
//! ```

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::dispatcher::{BoxFuture, Context, HandlerResult};
use crate::types::Update;

type Key = Arc<dyn Fn(&Update) -> Option<i64> + Send + Sync>;
type Exceeded = Arc<dyn Fn(Context, Update) -> BoxFuture + Send + Sync>;

/// How many updates each key may send in a window. Cloning shares the
/// counts.
#[derive(Clone)]
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    key: Key,
    on_exceeded: Option<Exceeded>,
    windows: Arc<Mutex<HashMap<i64, Window>>>,
}

#[derive(Clone, Copy)]
struct Window {
    started: Instant,
    count: u32,
}

/// What [`RateLimiter::check`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Within the limit, or an update with no key.
    Allowed,
    /// Over it: the first update over it in its window, which
    /// [`on_exceeded`](RateLimiter::on_exceeded) is run for.
    FirstOver,
    /// Over it again in the same window.
    Over,
}

/// Windows that ended are forgotten once there are more than this many.
const KEEP: usize = 1024;

impl RateLimiter {
    /// `limit` updates in each `window`, by sender: the user who sent
    /// the update, pressed the button or asked inline. Updates with no
    /// sender, as channel posts, are never limited.
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            key: Arc::new(|update: &Update| update.from().map(|user| user.id)),
            on_exceeded: None,
            windows: Arc::default(),
        }
    }

    /// Counts by something else than the sender, such as the chat;
    /// `None` leaves an update unlimited.
    pub fn key(mut self, key: impl Fn(&Update) -> Option<i64> + Send + Sync + 'static) -> Self {
        self.key = Arc::new(key);
        self
    }

    /// Runs when a key first goes over its limit in a window, with the
    /// update that went over (once a window, so that a flood of updates
    /// isn't answered by a flood of messages).
    pub fn on_exceeded<H, F>(mut self, handler: H) -> Self
    where
        H: Fn(Context, Update) -> F + Send + Sync + 'static,
        F: Future<Output = HandlerResult> + Send + 'static,
    {
        self.on_exceeded = Some(Arc::new(move |ctx, update| Box::pin(handler(ctx, update))));
        self
    }

    /// Counts an update, now.
    pub fn check(&self, update: &Update) -> Verdict {
        match (self.key)(update) {
            Some(key) => self.check_key(key, Instant::now()),
            None => Verdict::Allowed,
        }
    }

    /// Counts an update from `key` at `now`.
    pub fn check_key(&self, key: i64, now: Instant) -> Verdict {
        let mut windows = self.windows.lock().expect("never poisoned");
        if windows.len() > KEEP {
            windows.retain(|_, window| now.duration_since(window.started) < self.window);
        }
        let window = windows.entry(key).or_insert(Window { started: now, count: 0 });
        if now.duration_since(window.started) >= self.window {
            *window = Window { started: now, count: 0 };
        }
        window.count = window.count.saturating_add(1);
        match window.count.checked_sub(self.limit) {
            None | Some(0) => Verdict::Allowed,
            Some(1) => Verdict::FirstOver,
            Some(_) => Verdict::Over,
        }
    }

    /// Whether an update may go on to the handlers, running
    /// [`on_exceeded`](Self::on_exceeded) if it is the first one over.
    pub(crate) fn admit(&self, ctx: &Context, update: &Update) -> Result<(), Option<BoxFuture>> {
        match self.check(update) {
            Verdict::Allowed => Ok(()),
            Verdict::FirstOver => Err(self
                .on_exceeded
                .as_ref()
                .map(|handler| handler(ctx.clone(), update.clone()))),
            Verdict::Over => Err(None),
        }
    }

    #[cfg(test)]
    fn tracked(&self) -> usize {
        self.windows.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_in_windows() {
        let limiter = RateLimiter::new(2, Duration::from_secs(10));
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        assert_eq!(limiter.check_key(1, at(0)), Verdict::Allowed);
        assert_eq!(limiter.check_key(1, at(1)), Verdict::Allowed);
        assert_eq!(limiter.check_key(1, at(2)), Verdict::FirstOver);
        assert_eq!(limiter.check_key(1, at(3)), Verdict::Over);
        // Another key counts on its own.
        assert_eq!(limiter.check_key(2, at(3)), Verdict::Allowed);
        // The window started at 0: at 10 a new one starts.
        assert_eq!(limiter.check_key(1, at(9)), Verdict::Over);
        assert_eq!(limiter.check_key(1, at(10)), Verdict::Allowed);
        assert_eq!(limiter.check_key(1, at(11)), Verdict::Allowed);
        assert_eq!(limiter.check_key(1, at(12)), Verdict::FirstOver);

        let none = RateLimiter::new(0, Duration::from_secs(1));
        assert_eq!(none.check_key(1, start), Verdict::FirstOver);
    }

    #[test]
    fn ended_windows_are_forgotten() {
        let limiter = RateLimiter::new(1, Duration::from_secs(10));
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        for key in 0..KEEP as i64 - 1 {
            limiter.check_key(key, at(0));
        }
        limiter.check_key(-1, at(9));
        assert_eq!(limiter.tracked(), KEEP);
        // No more than KEEP: nothing is forgotten, ended or not.
        limiter.check_key(-2, at(10));
        assert_eq!(limiter.tracked(), KEEP + 1);
        // More: those whose windows ended go, those still open stay.
        limiter.check_key(-3, at(10));
        assert_eq!(limiter.tracked(), 3);
        assert_eq!(limiter.check_key(-1, at(10)), Verdict::FirstOver);
        assert_eq!(limiter.tracked(), 3);
    }
}
