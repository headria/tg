//! Keeping the messages a bot sends within Telegram's limits, by waiting
//! before sending rather than being told to wait after.
//!
//! ```no_run
//! use tg_botapi::throttle::Throttle;
//! use tg_botapi::Bot;
//!
//! let bot = Bot::builder("123:token").throttle(Throttle::new()).build();
//! ```
//!
//! Telegram asks bots to send at most about 30 messages a second in all,
//! 20 a minute to each group, and one a second to each private chat; past
//! that, it answers with flood waits. With a [`Throttle`], each request
//! that sends messages (the methods whose names start with `send`, `copy`
//! or `forward`, `sendChatAction` aside) waits until there is room in both
//! its windows: the bot's, and its chat's. Others aren't held up. Each
//! window counts the requests of the last span of time, so short bursts
//! up to the count go at once.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

/// At most `count` requests in any span of `per`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub count: usize,
    pub per: Duration,
}

impl Limit {
    pub fn new(count: usize, per: Duration) -> Self {
        Self {
            count: count.max(1),
            per,
        }
    }
}

/// What a request is counted against, besides the bot's window.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChatKey {
    /// A user's private chat.
    Private(i64),
    /// A group or channel, by id or `@username`.
    Group(String),
}

impl ChatKey {
    /// The key for a request's `chat_id`, as the Bot API takes it.
    pub fn of(chat_id: &Value) -> Option<Self> {
        match chat_id {
            Value::Number(id) => {
                let id = id.as_i64()?;
                Some(if id > 0 {
                    Self::Private(id)
                } else {
                    Self::Group(id.to_string())
                })
            }
            Value::String(name) => match name.parse::<i64>() {
                Ok(id) if id > 0 => Some(Self::Private(id)),
                _ => Some(Self::Group(name.to_lowercase())),
            },
            _ => None,
        }
    }
}

/// Whether requests to this method are counted.
pub fn counts(method: &str) -> bool {
    method != "sendChatAction"
        && ["send", "copy", "forward"]
            .iter()
            .any(|prefix| method.starts_with(prefix))
}

/// The requests sent in a window, oldest first.
#[derive(Default)]
pub(crate) struct Window(VecDeque<Instant>);

impl Window {
    /// Counts one at `now`.
    pub(crate) fn push(&mut self, now: Instant) {
        self.0.push_back(now);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How long until there is room, now that `now` has come.
    pub(crate) fn wait(&mut self, limit: Limit, now: Instant) -> Duration {
        while self
            .0
            .front()
            .is_some_and(|sent| now.duration_since(*sent) >= limit.per)
        {
            self.0.pop_front();
        }
        if self.0.len() < limit.count {
            return Duration::ZERO;
        }
        // Full: the window never holds more than its count. Room once the
        // oldest leaves it.
        let oldest = self.0[0];
        (oldest + limit.per).saturating_duration_since(now)
    }
}

/// Windows by key, those that emptied forgotten now and then.
pub(crate) struct Windows<K> {
    windows: HashMap<K, Window>,
    /// How many there were when last swept.
    swept_at: usize,
}

impl<K> Default for Windows<K> {
    fn default() -> Self {
        Self {
            windows: HashMap::new(),
            swept_at: 0,
        }
    }
}

impl<K: std::hash::Hash + Eq> Windows<K> {
    pub(crate) fn entry(&mut self, key: K) -> &mut Window {
        self.windows.entry(key).or_default()
    }

    pub(crate) fn len(&self) -> usize {
        self.windows.len()
    }

    /// Once there are twice as many as when last swept (and over 1024),
    /// forgets those with nothing left in their windows.
    pub(crate) fn sweep(&mut self, now: Instant, limit: impl Fn(&K) -> Limit) {
        if self.windows.len() > 2 * self.swept_at.max(512) {
            self.windows.retain(|key, window| {
                window.wait(limit(key), now);
                !window.is_empty()
            });
            self.swept_at = self.windows.len();
        }
    }
}

struct State {
    global: Window,
    chats: Windows<ChatKey>,
}

/// Limits on the messages a bot sends. See [the module](self).
pub struct Throttle {
    global: Limit,
    group: Limit,
    private: Limit,
    state: Mutex<State>,
}

impl Default for Throttle {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Throttle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Throttle")
            .field("global", &self.global)
            .field("group", &self.group)
            .field("private", &self.private)
            .finish_non_exhaustive()
    }
}

impl Throttle {
    /// Telegram's limits: 30 a second in all, 20 a minute to each group or
    /// channel, one a second to each private chat.
    pub fn new() -> Self {
        Self {
            global: Limit::new(30, Duration::from_secs(1)),
            group: Limit::new(20, Duration::from_secs(60)),
            private: Limit::new(1, Duration::from_secs(1)),
            state: Mutex::new(State {
                global: Window::default(),
                chats: Windows::default(),
            }),
        }
    }

    /// The bot's limit in all, such as more than 30 a second for bots
    /// with paid broadcasts.
    pub fn global(mut self, limit: Limit) -> Self {
        self.global = limit;
        self
    }

    /// The limit for each group and channel.
    pub fn group(mut self, limit: Limit) -> Self {
        self.group = limit;
        self
    }

    /// The limit for each private chat.
    pub fn private(mut self, limit: Limit) -> Self {
        self.private = limit;
        self
    }

    /// Waits until a request to `chat` (if it has one) may be sent, and
    /// counts it.
    pub async fn wait(&self, chat: Option<&ChatKey>) {
        loop {
            let wait = self.try_take(chat, Instant::now());
            if wait.is_zero() {
                return;
            }
            tokio::time::sleep(wait).await;
        }
    }

    /// Counts the request and gives zero when both its windows have room;
    /// otherwise how long to wait before asking again, counting nothing.
    fn try_take(&self, chat: Option<&ChatKey>, now: Instant) -> Duration {
        let mut state = self.state.lock().unwrap();
        let state = &mut *state;
        let mut wait = state.global.wait(self.global, now);
        if let Some(chat) = chat {
            let limit = self.limit(chat);
            let window = state.chats.entry(chat.clone());
            wait = wait.max(window.wait(limit, now));
            if wait.is_zero() {
                window.0.push_back(now);
            }
        }
        if wait.is_zero() {
            state.global.0.push_back(now);
        }
        state.chats.sweep(now, |chat| self.limit(chat));
        wait
    }

    fn limit(&self, chat: &ChatKey) -> Limit {
        match chat {
            ChatKey::Private(_) => self.private,
            ChatKey::Group(_) => self.group,
        }
    }

    /// How many chats have windows kept.
    pub fn chats(&self) -> usize {
        self.state.lock().unwrap().chats.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_limit_lets_one_through_at_least() {
        assert_eq!(Limit::new(0, MS).count, 1);
        let throttle = Throttle::new().global(Limit::new(0, 10 * MS));
        let start = Instant::now();
        assert_eq!(throttle.try_take(None, start), Duration::ZERO);
        assert_eq!(throttle.try_take(None, start), 10 * MS);
    }

    #[test]
    fn chats_are_told_apart() {
        assert_eq!(ChatKey::of(&json!(5)), Some(ChatKey::Private(5)));
        assert_eq!(ChatKey::of(&json!("5")), Some(ChatKey::Private(5)));
        assert_eq!(ChatKey::of(&json!(-100)), Some(ChatKey::Group("-100".into())));
        assert_eq!(ChatKey::of(&json!("-100")), Some(ChatKey::Group("-100".into())));
        assert_eq!(ChatKey::of(&json!("@News")), Some(ChatKey::Group("@news".into())));
        assert_eq!(ChatKey::of(&json!(null)), None);
        for method in [
            "sendMessage",
            "sendPhoto",
            "copyMessage",
            "forwardMessages",
            "sendMediaGroup",
        ] {
            assert!(counts(method), "{method}");
        }
        for method in ["sendChatAction", "editMessageText", "getUpdates", "answerCallbackQuery"] {
            assert!(!counts(method), "{method}");
        }
    }

    #[test]
    fn windows_let_bursts_through_and_then_wait() {
        let throttle = Throttle::new()
            .global(Limit::new(3, 100 * MS))
            .private(Limit::new(2, 1000 * MS))
            .group(Limit::new(5, 1000 * MS));
        let start = Instant::now();
        let (a, b, g) = (ChatKey::Private(1), ChatKey::Private(2), ChatKey::Group("-1".into()));
        assert_eq!(throttle.try_take(Some(&a), start), Duration::ZERO);
        assert_eq!(throttle.try_take(Some(&a), start + 10 * MS), Duration::ZERO);
        // The chat is full until its first leaves its window.
        assert_eq!(throttle.try_take(Some(&a), start + 20 * MS), 980 * MS);
        // The bot's window is shared: one more fits, then 100 ms after the first.
        assert_eq!(throttle.try_take(Some(&b), start + 20 * MS), Duration::ZERO);
        assert_eq!(throttle.try_take(Some(&g), start + 30 * MS), 70 * MS);
        assert_eq!(throttle.try_take(None, start + 30 * MS), 70 * MS);
        // A wait counts nothing: room comes as the first leaves.
        assert_eq!(throttle.try_take(Some(&g), start + 100 * MS), Duration::ZERO);
        assert_eq!(throttle.try_take(None, start + 105 * MS), 5 * MS);
        assert_eq!(throttle.try_take(None, start + 110 * MS), Duration::ZERO);
        // The chat's own window, after a second.
        assert_eq!(throttle.try_take(Some(&a), start + 999 * MS), MS);
        assert_eq!(throttle.try_take(Some(&a), start + 1000 * MS), Duration::ZERO);
        assert_eq!(throttle.try_take(Some(&a), start + 1001 * MS), 9 * MS);
    }

    #[test]
    fn groups_and_private_chats_have_their_own_limits() {
        let throttle = Throttle::new().global(Limit::new(100, 1000 * MS));
        let start = Instant::now();
        let group = ChatKey::Group("@g".into());
        for i in 0..20 {
            assert_eq!(throttle.try_take(Some(&group), start + i * MS), Duration::ZERO, "{i}");
        }
        assert_eq!(
            throttle.try_take(Some(&group), start + 20 * MS),
            Duration::from_secs(60) - 20 * MS
        );
        let user = ChatKey::Private(7);
        assert_eq!(throttle.try_take(Some(&user), start), Duration::ZERO);
        assert_eq!(throttle.try_take(Some(&user), start + 500 * MS), 500 * MS);
    }

    #[test]
    fn chats_with_empty_windows_are_forgotten() {
        let throttle = Throttle::new().global(Limit::new(10_000, 1000 * MS));
        let start = Instant::now();
        for user in 1..=1025 {
            throttle.try_take(Some(&ChatKey::Private(user)), start);
        }
        // Swept once past 1024, but each still has its request; the next
        // sweep waits until the chats double.
        assert_eq!(throttle.chats(), 1025);
        assert_eq!(throttle.state.lock().unwrap().chats.swept_at, 1025);
        // A second later their windows are empty, and once the chats have
        // doubled again, they are forgotten.
        for user in 10_001..=11_026 {
            throttle.try_take(Some(&ChatKey::Private(user)), start + 1000 * MS);
        }
        assert_eq!(throttle.chats(), 1026);
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_waits_for_room() {
        let throttle = Throttle::new().private(Limit::new(1, 1000 * MS));
        let start = Instant::now();
        let chat = ChatKey::Private(1);
        throttle.wait(Some(&chat)).await;
        throttle.wait(Some(&chat)).await;
        throttle.wait(Some(&chat)).await;
        assert_eq!(start.elapsed(), 2000 * MS);
        // Others aren't held up.
        throttle.wait(Some(&ChatKey::Private(2))).await;
        assert_eq!(start.elapsed(), 2000 * MS);
    }
}
