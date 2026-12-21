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
