//! Data kept between updates: per chat, per user, or by a key of your own.
//!
//! ```no_run
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//! use tg_botapi::session::{MemoryStorage, Sessions};
//! use tg_botapi::types::Message;
//!
//! #[derive(Clone, Default)]
//! struct Counter {
//!     messages: u32,
//! }
//!
//! let sessions = Sessions::new(MemoryStorage::new(), Counter::default);
//! Dispatcher::new().on_message(filters::text(), move |ctx, message: Message| {
//!     let sessions = sessions.clone();
//!     async move {
//!         // Other handlers wait for this chat's session until it is dropped.
//!         let mut session = sessions.get(&message).await?;
//!         session.messages += 1;
//!         let text = format!("{} messages so far", session.messages);
//!         session.save().await?;
//!         ctx.bot.send_message(&message, text).await?;
//!         Ok(())
//!     }
//! });
//! ```
//!
//! A session is read from its [`Storage`] when taken, starting from the
//! initial value when there is none, and written back by
//! [`save`](Session::save); dropped unsaved, its changes are forgotten.
//! While one handler holds a key's session, others asking for it wait, so
//! that updates handled at once don't undo each other's changes.

use std::collections::HashMap;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::sync::OwnedMutexGuard;

use crate::dispatcher::BoxError;
use crate::types::{CallbackQuery, ChatJoinRequest, ChatMemberUpdated, InlineQuery, Message, Update};

/// Where sessions are kept.
pub trait Storage<T>: Send + Sync + 'static {
    /// The value under `key`, if there is one.
    fn read(&self, key: &str) -> impl Future<Output = Result<Option<T>, BoxError>> + Send;
    fn write(&self, key: &str, value: &T) -> impl Future<Output = Result<(), BoxError>> + Send;
    fn delete(&self, key: &str) -> impl Future<Output = Result<(), BoxError>> + Send;
}

/// Sessions kept in memory, lost when the program ends.
pub struct MemoryStorage<T>(Mutex<HashMap<String, T>>);

impl<T> MemoryStorage<T> {
    pub fn new() -> Self {
        Self(Mutex::default())
    }

    /// How many sessions are kept.
    pub fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<T> Default for MemoryStorage<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Clone + Send + Sync + 'static> Storage<T> for MemoryStorage<T> {
    async fn read(&self, key: &str) -> Result<Option<T>, BoxError> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }

    async fn write(&self, key: &str, value: &T) -> Result<(), BoxError> {
        self.0.lock().unwrap().insert(key.to_owned(), value.clone());
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), BoxError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

/// Sessions kept as JSON files in a directory, one for each key.
pub struct FileStorage {
    directory: PathBuf,
}

impl FileStorage {
    /// Keeps sessions in `directory`, which is made if it doesn't exist.
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    /// A key's file: its name is the key, in hex, so that any key will do.
    fn path(&self, key: &str) -> PathBuf {
        let name: String = key.bytes().map(|byte| format!("{byte:02x}")).collect();
        self.directory.join(format!("{name}.json"))
    }
}

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> Storage<T> for FileStorage {
    async fn read(&self, key: &str) -> Result<Option<T>, BoxError> {
        match tokio::fs::read(self.path(key)).await {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn write(&self, key: &str, value: &T) -> Result<(), BoxError> {
        let bytes = serde_json::to_vec(value)?;
        tokio::fs::create_dir_all(&self.directory).await?;
        // Written whole, then put in place: never half a file.
        let path = self.path(key);
        let partial = path.with_extension("json.partial");
        tokio::fs::write(&partial, bytes).await?;
        tokio::fs::rename(&partial, &path).await?;
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), BoxError> {
        match tokio::fs::remove_file(self.path(key)).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// A session as [`Enhanced`] keeps it: the value, as JSON, with the
/// version of its shape and when it expires.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct Stamped {
    /// How many migrations the value has been through.
    #[serde(rename = "v")]
    pub version: u32,
    /// When it expires, in milliseconds since the Unix epoch.
    #[serde(rename = "e", default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(rename = "d")]
    pub value: serde_json::Value,
}

type Migration = Box<dyn Fn(serde_json::Value) -> serde_json::Value + Send + Sync>;

/// A storage that forgets sessions some time after they were last saved,
/// and brings old ones up to date as they are read, as grammY's
/// `enhanceStorage`. It keeps [`Stamped`] values in the storage it wraps.
///
/// ```
/// use std::time::Duration;
/// use tg_botapi::session::{Enhanced, MemoryStorage};
///
/// let storage = Enhanced::new(MemoryStorage::new())
///     .time_to_live(Duration::from_secs(24 * 60 * 60))
///     // Sessions were a bare count; now they are an object.
///     .migration(|count| serde_json::json!({ "count": count }));
/// # let _ = storage;
/// ```
pub struct Enhanced<S> {
    inner: S,
    time_to_live: Option<std::time::Duration>,
    migrations: Vec<Migration>,
}

impl<S: Storage<Stamped>> Enhanced<S> {
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            time_to_live: None,
            migrations: Vec::new(),
        }
    }

    /// Forgets a session this long after it was last saved.
    pub fn time_to_live(mut self, time_to_live: std::time::Duration) -> Self {
        self.time_to_live = Some(time_to_live);
        self
    }

    /// The next change of the sessions' shape: a value saved before it was
    /// added is changed by it, and by the ones after, when it is read.
    pub fn migration(
        mut self,
        migrate: impl Fn(serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
    ) -> Self {
        self.migrations.push(Box::new(migrate));
        self
    }

    pub fn inner(&self) -> &S {
        &self.inner
    }

    fn now() -> u64 {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.map_or(0, |since| since.as_millis() as u64)
    }
}

impl<T, S> Storage<T> for Enhanced<S>
where
    T: Serialize + DeserializeOwned + Send + Sync + 'static,
    S: Storage<Stamped>,
{
    async fn read(&self, key: &str) -> Result<Option<T>, BoxError> {
        let Some(stamped) = self.inner.read(key).await? else {
            return Ok(None);
        };
        if stamped.expires_at.is_some_and(|expires_at| expires_at <= Self::now()) {
            self.inner.delete(key).await?;
            return Ok(None);
        }
        let from = (stamped.version as usize).min(self.migrations.len());
        let value = self.migrations[from..]
            .iter()
            .fold(stamped.value, |value, migrate| migrate(value));
        Ok(Some(serde_json::from_value(value)?))
    }

    async fn write(&self, key: &str, value: &T) -> Result<(), BoxError> {
        let stamped = Stamped {
            version: self.migrations.len() as u32,
            expires_at: self
                .time_to_live
                .map(|time_to_live| Self::now().saturating_add(time_to_live.as_millis() as u64)),
            value: serde_json::to_value(value)?,
        };
        self.inner.write(key, &stamped).await
    }

    async fn delete(&self, key: &str) -> Result<(), BoxError> {
        self.inner.delete(key).await
    }
}

/// Sessions kept as JSON in an SQLite database, in a table of their own.
#[cfg(feature = "sqlite")]
pub struct SqliteStorage {
    connection: Arc<Mutex<rusqlite::Connection>>,
    table: String,
}

#[cfg(feature = "sqlite")]
impl SqliteStorage {
    /// Keeps sessions in the database at `path`, made if it doesn't exist,
    /// in the table `sessions`.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, BoxError> {
        Self::with_connection(rusqlite::Connection::open(path)?, "sessions")
    }

    /// Keeps sessions in memory, for tests.
    pub fn in_memory() -> Result<Self, BoxError> {
        Self::with_connection(rusqlite::Connection::open_in_memory()?, "sessions")
    }

    /// Keeps sessions in a table of this name, of letters, digits and
    /// underscores, made if it doesn't exist, in an open database.
    pub fn with_connection(connection: rusqlite::Connection, table: &str) -> Result<Self, BoxError> {
        let named = !table.is_empty()
            && !table.starts_with(|ch: char| ch.is_ascii_digit())
            && table.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
        if !named {
            return Err(format!("not a table name: {table:?}").into());
        }
        connection.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS {table} (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)"
        ))?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            table: table.to_owned(),
        })
    }

    /// Runs `work` on the connection away from the async workers.
    async fn run<R: Send + 'static>(
        &self,
        work: impl FnOnce(&rusqlite::Connection, &str) -> rusqlite::Result<R> + Send + 'static,
    ) -> Result<R, BoxError> {
        let (connection, table) = (self.connection.clone(), self.table.clone());
        let result = tokio::task::spawn_blocking(move || work(&connection.lock().unwrap(), &table)).await?;
        Ok(result?)
    }
}

#[cfg(feature = "sqlite")]
impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> Storage<T> for SqliteStorage {
    async fn read(&self, key: &str) -> Result<Option<T>, BoxError> {
        use rusqlite::OptionalExtension;
        let key = key.to_owned();
        let text: Option<String> = self
            .run(move |connection, table| {
                connection
                    .query_row(&format!("SELECT value FROM {table} WHERE key = ?1"), [key], |row| {
                        row.get(0)
                    })
                    .optional()
            })
            .await?;
        Ok(match text {
            Some(text) => Some(serde_json::from_str(&text)?),
            None => None,
        })
    }

    async fn write(&self, key: &str, value: &T) -> Result<(), BoxError> {
        let (key, text) = (key.to_owned(), serde_json::to_string(value)?);
        self.run(move |connection, table| {
            connection.execute(
                &format!("INSERT INTO {table} (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value"),
                [key, text],
            )
        })
        .await?;
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), BoxError> {
        let key = key.to_owned();
        self.run(move |connection, table| connection.execute(&format!("DELETE FROM {table} WHERE key = ?1"), [key]))
            .await?;
        Ok(())
    }
}

/// What a session is kept for. Messages and the like are keyed by their
/// chat, and updates without one by their sender; wrap them in [`ByUser`]
/// or [`ByChatAndUser`] to key them otherwise, or give a key of your own
/// to [`Sessions::get_by`].
pub trait SessionKey {
    /// `None` for updates that have neither a chat nor a sender.
    fn session_key(&self) -> Option<String>;
}

impl SessionKey for Message {
    fn session_key(&self) -> Option<String> {
        Some(self.chat.id.to_string())
    }
}

impl SessionKey for CallbackQuery {
    fn session_key(&self) -> Option<String> {
        let chat = self.message.as_deref().map(|message| message.chat().id);
        Some(chat.unwrap_or(self.from.id).to_string())
    }
}

impl SessionKey for InlineQuery {
    fn session_key(&self) -> Option<String> {
        Some(self.from.id.to_string())
    }
}

impl SessionKey for ChatMemberUpdated {
    fn session_key(&self) -> Option<String> {
        Some(self.chat.id.to_string())
    }
}

impl SessionKey for ChatJoinRequest {
    fn session_key(&self) -> Option<String> {
        Some(self.chat.id.to_string())
    }
}

impl SessionKey for Update {
    fn session_key(&self) -> Option<String> {
        let chat = self.chat().map(|chat| chat.id);
        chat.or_else(|| self.from().map(|user| user.id))
            .map(|id| id.to_string())
    }
}

impl SessionKey for i64 {
    fn session_key(&self) -> Option<String> {
        Some(self.to_string())
    }
}

/// Keys a session by who sent the update, wherever it was sent: one
/// session for each user.
pub struct ByUser<'a, T>(pub &'a T);

/// Keys a session by chat and sender together: one for each user in each
/// group.
pub struct ByChatAndUser<'a, T>(pub &'a T);

/// The sender, and the chat, of updates of each kind.
pub trait Sent {
    fn sender(&self) -> Option<i64>;
    fn chat_id(&self) -> Option<i64>;
}

impl Sent for Message {
    fn sender(&self) -> Option<i64> {
        self.from
            .as_ref()
            .map(|user| user.id)
            .or(self.sender_chat.as_ref().map(|chat| chat.id))
    }

    fn chat_id(&self) -> Option<i64> {
        Some(self.chat.id)
    }
}

impl Sent for CallbackQuery {
    fn sender(&self) -> Option<i64> {
        Some(self.from.id)
    }

    fn chat_id(&self) -> Option<i64> {
        self.message.as_deref().map(|message| message.chat().id)
    }
}

impl Sent for InlineQuery {
    fn sender(&self) -> Option<i64> {
        Some(self.from.id)
    }

    fn chat_id(&self) -> Option<i64> {
        None
    }
}

impl Sent for Update {
    fn sender(&self) -> Option<i64> {
        self.from().map(|user| user.id)
    }

    fn chat_id(&self) -> Option<i64> {
        self.chat().map(|chat| chat.id)
    }
}

impl<T: Sent> SessionKey for ByUser<'_, T> {
    fn session_key(&self) -> Option<String> {
        self.0.sender().map(|id| id.to_string())
    }
}

impl<T: Sent> SessionKey for ByChatAndUser<'_, T> {
    fn session_key(&self) -> Option<String> {
        Some(format!("{}/{}", self.0.chat_id()?, self.0.sender()?))
    }
}

/// The update had nothing to key a session by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoSessionKey;

impl std::fmt::Display for NoSessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the update has no chat or sender to key a session by")
    }
}

impl std::error::Error for NoSessionKey {}

type Lock = Arc<tokio::sync::Mutex<()>>;

struct Inner<T, S> {
    storage: S,
    initial: Box<dyn Fn() -> T + Send + Sync>,
    /// A lock for each key whose session is taken or waited for.
    locks: Mutex<HashMap<String, Lock>>,
}

/// Sessions of type `T`, kept in `S`. Clones share them.
pub struct Sessions<T, S = MemoryStorage<T>>(Arc<Inner<T, S>>);

impl<T, S> Clone for Sessions<T, S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Send + Sync + 'static, S: Storage<T>> Sessions<T, S> {
    /// Sessions in `storage`, each new one starting as `initial` makes it.
    pub fn new(storage: S, initial: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self(Arc::new(Inner {
            storage,
            initial: Box::new(initial),
            locks: Mutex::default(),
        }))
    }

    /// The storage that the sessions are kept in.
    pub fn storage(&self) -> &S {
        &self.0.storage
    }

    /// The session of an update's chat (see [`SessionKey`]), waiting while
    /// another handler holds it.
    pub async fn get(&self, of: &impl SessionKey) -> Result<Session<T, S>, BoxError> {
        let key = of.session_key().ok_or(NoSessionKey)?;
        self.get_by(key).await
    }

    /// The session under a key of your own.
    pub async fn get_by(&self, key: impl Into<String>) -> Result<Session<T, S>, BoxError> {
        let key = key.into();
        let lock = self.0.locks.lock().unwrap().entry(key.clone()).or_default().clone();
        let guard = lock.clone().lock_owned().await;
        let mut session = Session {
            sessions: self.clone(),
            key,
            lock,
            guard: Some(guard),
            value: None,
        };
        // On an error, the session is dropped and its lock let go.
        let value = self.0.storage.read(&session.key).await?;
        session.value = Some(value.unwrap_or_else(|| (self.0.initial)()));
        Ok(session)
    }

    /// Changes an update's session and saves it.
    pub async fn update<R>(&self, of: &impl SessionKey, change: impl FnOnce(&mut T) -> R) -> Result<R, BoxError> {
        let mut session = self.get(of).await?;
        let result = change(&mut session);
        session.save().await?;
        Ok(result)
    }
}

/// A session taken from [`Sessions`]: the value, held until it is
/// dropped. [`save`](Self::save) it to keep its changes.
pub struct Session<T: Send + Sync + 'static, S: Storage<T>> {
    sessions: Sessions<T, S>,
    key: String,
    lock: Lock,
    guard: Option<OwnedMutexGuard<()>>,
    value: Option<T>,
}

impl<T: Send + Sync + 'static, S: Storage<T>> Session<T, S> {
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Writes the session to its storage, and lets it go.
    pub async fn save(self) -> Result<(), BoxError> {
        let value = self.value.as_ref().expect("read");
        self.sessions.0.storage.write(&self.key, value).await
    }

    /// Writes the session to its storage, keeping it.
    pub async fn save_now(&mut self) -> Result<(), BoxError> {
        let value = self.value.as_ref().expect("read");
        self.sessions.0.storage.write(&self.key, value).await
    }

    /// Deletes the session from its storage: the next one starts anew.
    pub async fn delete(self) -> Result<(), BoxError> {
        self.sessions.0.storage.delete(&self.key).await
    }
}

impl<T: Send + Sync + 'static, S: Storage<T>> Deref for Session<T, S> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value.as_ref().expect("read")
    }
}

impl<T: Send + Sync + 'static, S: Storage<T>> DerefMut for Session<T, S> {
    fn deref_mut(&mut self) -> &mut T {
        self.value.as_mut().expect("read")
    }
}

impl<T: Send + Sync + 'static, S: Storage<T>> Drop for Session<T, S> {
    fn drop(&mut self) {
        let mut locks = self.sessions.0.locks.lock().unwrap();
        self.guard.take();
        // No one else holds or waits for the key: forget its lock.
        if Arc::strong_count(&self.lock) == 2 {
            locks.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn locks_are_forgotten_when_no_one_holds_them() {
        let sessions = Sessions::new(MemoryStorage::<u32>::new(), || 0);
        let first = sessions.get_by("a").await.unwrap();
        let waiting = tokio::spawn({
            let sessions = sessions.clone();
            async move { drop(sessions.get_by("a").await.unwrap()) }
        });
        tokio::task::yield_now().await;
        let other = sessions.get_by("b").await.unwrap();
        assert_eq!(sessions.0.locks.lock().unwrap().len(), 2);
        drop(other);
        assert_eq!(sessions.0.locks.lock().unwrap().len(), 1);
        // Still waited for: kept.
        drop(first);
        assert_eq!(sessions.0.locks.lock().unwrap().len(), 1);
        waiting.await.unwrap();
        assert!(sessions.0.locks.lock().unwrap().is_empty());
    }
}
