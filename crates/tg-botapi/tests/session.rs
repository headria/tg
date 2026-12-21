//! Sessions: kept, saved, shared safely between handlers, and keyed.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tg_botapi::dispatcher::BoxError;
use tg_botapi::session::{
    ByChatAndUser, ByUser, FileStorage, MemoryStorage, NoSessionKey, SessionKey, Sessions, Storage,
};
use tg_botapi::types::{CallbackQuery, Message, Update};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Counter {
    count: u32,
    name: String,
}

fn from_json<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
    serde_json::from_value(value).unwrap()
}

#[tokio::test]
async fn sessions_start_fresh_and_keep_what_is_saved() {
    let sessions = Sessions::new(MemoryStorage::new(), || Counter {
        count: 7,
        name: String::new(),
    });
    let message: Message = from_json(message(1, 5, "hi"));
    let mut session = sessions.get(&message).await.unwrap();
    assert_eq!(session.key(), "5");
    assert_eq!(session.count, 7, "starts as the initial value");
    session.count += 1;
    session.save().await.unwrap();
    assert_eq!(sessions.get(&message).await.unwrap().count, 8);
    assert_eq!(sessions.storage().len(), 1);

    // Unsaved changes are forgotten.
    let mut session = sessions.get(&message).await.unwrap();
    session.count = 100;
    drop(session);
    assert_eq!(sessions.get(&message).await.unwrap().count, 8);

    // Saved now, and kept on.
    let mut session = sessions.get_by("5").await.unwrap();
    session.count = 9;
    session.save_now().await.unwrap();
    session.count = 10;
    drop(session);
    assert_eq!(sessions.get(&message).await.unwrap().count, 9);

    let result = sessions.update(&message, |counter| {
        counter.count += 1;
        counter.count * 2
    });
    assert_eq!(result.await.unwrap(), 20);
    assert_eq!(sessions.get(&message).await.unwrap().count, 10);

    // Other chats have sessions of their own.
    assert_eq!(sessions.get(&6).await.unwrap().count, 7);

    sessions.get(&message).await.unwrap().delete().await.unwrap();
    assert!(sessions.storage().is_empty());
    assert_eq!(sessions.get(&message).await.unwrap().count, 7);
}

#[tokio::test]
async fn handlers_at_once_wait_for_each_other_on_one_key_only() {
    let sessions = Sessions::new(MemoryStorage::new(), Counter::default);
    let tasks: Vec<_> = (0..20)
        .map(|_| {
            let sessions = sessions.clone();
            tokio::spawn(async move {
                for _ in 0..5 {
                    let mut session = sessions.get_by("chat").await.unwrap();
                    let count = session.count;
                    tokio::task::yield_now().await;
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    session.count = count + 1;
                    session.save().await.unwrap();
                }
            })
        })
        .collect();
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(sessions.get_by("chat").await.unwrap().count, 100, "no change undone");

    // While one key's session is held, the next waits, and others don't.
    let held = sessions.get_by("chat").await.unwrap();
    assert!(tokio::time::timeout(Duration::from_millis(50), sessions.get_by("chat"))
        .await
        .is_err());
    tokio::time::timeout(Duration::from_millis(50), sessions.get_by("other"))
        .await
        .unwrap()
        .unwrap();
    let waiting = tokio::spawn({
        let sessions = sessions.clone();
        async move { sessions.get_by("chat").await.unwrap().count }
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!waiting.is_finished());
    drop(held);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .unwrap()
            .unwrap(),
        100
    );
}

/// Fails to read until told otherwise, and counts writes.
struct Flaky {
    fail: std::sync::atomic::AtomicBool,
    writes: AtomicUsize,
}

impl Storage<Counter> for Flaky {
    async fn read(&self, _: &str) -> Result<Option<Counter>, BoxError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err("storage down".into());
        }
        Ok(None)
    }

    async fn write(&self, _: &str, _: &Counter) -> Result<(), BoxError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn delete(&self, _: &str) -> Result<(), BoxError> {
        Ok(())
    }
}

#[tokio::test]
async fn a_storage_error_is_returned_and_lets_the_key_go() {
    let sessions = Sessions::new(
        Flaky {
            fail: true.into(),
            writes: AtomicUsize::new(0),
        },
        Counter::default,
    );
    let error = sessions.get_by("k").await.err().unwrap();
    assert_eq!(error.to_string(), "storage down");
    sessions.storage().fail.store(false, Ordering::SeqCst);
    let session = tokio::time::timeout(Duration::from_millis(100), sessions.get_by("k"))
        .await
        .unwrap()
        .unwrap();
    session.save().await.unwrap();
    assert_eq!(sessions.storage().writes.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn files_keep_sessions_across_storages() {
    let directory = std::env::temp_dir().join(format!("tg-botapi-sessions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let sessions = Sessions::new(FileStorage::new(&directory), Counter::default);
    let mut session = sessions.get_by("-100/../5").await.unwrap();
    session.count = 3;
    session.name = "Ada".into();
    session.save().await.unwrap();
    sessions.get_by("other").await.unwrap().save().await.unwrap();

    // Another storage over the same directory reads them back.
    let again = Sessions::new(FileStorage::new(&directory), Counter::default);
    let read = again.get_by("-100/../5").await.unwrap();
    assert_eq!(
        *read,
        Counter {
            count: 3,
            name: "Ada".into()
        }
    );
    drop(read);
    let mut names: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    // Keys are written in hex: none escapes the directory or leaves a
    // partial file behind.
    assert_eq!(names, ["2d3130302f2e2e2f35.json", "6f74686572.json"]);

    again.get_by("-100/../5").await.unwrap().delete().await.unwrap();
    assert_eq!(again.get_by("-100/../5").await.unwrap().count, 0);
    // Deleting what isn't there is fine.
    again.get_by("-100/../5").await.unwrap().delete().await.unwrap();

    std::fs::write(directory.join("6f74686572.json"), b"not json").unwrap();
    assert!(again.get_by("other").await.is_err());
    // A file that can't be read is an error, not a new session.
    std::fs::create_dir(directory.join("646972.json")).unwrap();
    assert!(again.get_by("dir").await.is_err());
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn updates_are_keyed_by_chat_or_sender() {
    let mut in_group = message(1, -9, "hi");
    in_group["from"] = user(5, "Ada");
    let message: Message = from_json(in_group.clone());
    assert_eq!(message.session_key().as_deref(), Some("-9"));
    assert_eq!(ByUser(&message).session_key().as_deref(), Some("5"));
    assert_eq!(ByChatAndUser(&message).session_key().as_deref(), Some("-9/5"));

    // Posted as a channel: keyed by the channel.
    let mut as_channel = in_group.clone();
    as_channel.as_object_mut().unwrap().remove("from");
    as_channel["sender_chat"] = json!({"id": -100, "type": "channel", "title": "News"});
    let as_channel: Message = from_json(as_channel);
    assert_eq!(ByUser(&as_channel).session_key().as_deref(), Some("-100"));

    let pressed: CallbackQuery =
        from_json(json!({"id": "q", "from": user(5, "Ada"), "chat_instance": "c", "message": in_group, "data": "x"}));
    assert_eq!(pressed.session_key().as_deref(), Some("-9"));
    assert_eq!(ByUser(&pressed).session_key().as_deref(), Some("5"));
    assert_eq!(ByChatAndUser(&pressed).session_key().as_deref(), Some("-9/5"));
    let inline: CallbackQuery =
        from_json(json!({"id": "q", "from": user(5, "Ada"), "chat_instance": "c", "inline_message_id": "m"}));
    assert_eq!(inline.session_key().as_deref(), Some("5"));
    assert_eq!(ByChatAndUser(&inline).session_key(), None);

    let update: Update = from_json(json!({"update_id": 1, "message": in_group}));
    assert_eq!(update.session_key().as_deref(), Some("-9"));
    assert_eq!(ByUser(&update).session_key().as_deref(), Some("5"));
    let update: Update = from_json(
        json!({"update_id": 2, "inline_query": {"id": "i", "from": user(6, "Bo"), "query": "", "offset": ""}}),
    );
    assert_eq!(update.session_key().as_deref(), Some("6"));
    assert_eq!(update.inline_query.unwrap().session_key().as_deref(), Some("6"));
    let update: Update = from_json(json!({"update_id": 3}));
    assert_eq!(update.session_key(), None);
}

#[tokio::test]
async fn updates_without_a_key_have_no_session() {
    let sessions = Sessions::new(MemoryStorage::new(), Counter::default);
    let update: Update = from_json(json!({"update_id": 3}));
    let error = sessions.get(&update).await.err().unwrap();
    assert!(error.downcast_ref::<NoSessionKey>().is_some());
}

mod enhanced {
    use std::time::Duration;

    use serde_json::json;
    use tg_botapi::session::{Enhanced, MemoryStorage, Sessions, Stamped, Storage};

    #[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Profile {
        name: String,
        count: u32,
    }

    #[tokio::test]
    async fn sessions_expire_after_their_time_to_live() {
        let storage = Enhanced::new(MemoryStorage::new()).time_to_live(Duration::from_millis(60));
        let sessions = Sessions::new(storage, Profile::default);
        sessions.update(&7i64, |profile| profile.count = 3).await.unwrap();
        assert_eq!(sessions.get(&7i64).await.unwrap().count, 3);
        let stamped = sessions.storage().inner().read("7").await.unwrap().unwrap();
        assert!(stamped.expires_at.is_some() && stamped.version == 0);

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sessions.get(&7i64).await.unwrap().count, 0);
        // The expired one is gone from the storage it was in.
        assert!(sessions.storage().inner().is_empty());
    }

    #[tokio::test]
    async fn old_sessions_are_migrated_as_they_are_read() {
        let inner = MemoryStorage::new();
        inner
            .write(
                "a",
                &Stamped {
                    version: 0,
                    expires_at: None,
                    value: json!(5),
                },
            )
            .await
            .unwrap();
        inner
            .write(
                "b",
                &Stamped {
                    version: 1,
                    expires_at: None,
                    value: json!({"count": 6}),
                },
            )
            .await
            .unwrap();
        let storage = Enhanced::new(inner)
            .migration(|count| json!({ "count": count }))
            .migration(|mut value| {
                value["name"] = json!("anon");
                value
            });
        let a: Profile = storage.read("a").await.unwrap().unwrap();
        assert_eq!(
            a,
            Profile {
                name: "anon".into(),
                count: 5
            }
        );
        let b: Profile = storage.read("b").await.unwrap().unwrap();
        assert_eq!(
            b,
            Profile {
                name: "anon".into(),
                count: 6
            }
        );
        assert_eq!(Storage::<Profile>::read(&storage, "c").await.unwrap(), None);

        // Written back at the newest version, with no expiry.
        storage.write("a", &a).await.unwrap();
        let stamped = storage.inner().read("a").await.unwrap().unwrap();
        assert_eq!(
            stamped,
            Stamped {
                version: 2,
                expires_at: None,
                value: json!({"name": "anon", "count": 5})
            }
        );
        Storage::<Profile>::delete(&storage, "a").await.unwrap();
        assert_eq!(storage.inner().len(), 1);
    }
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use tg_botapi::session::{Sessions, SqliteStorage, Storage};

    #[tokio::test]
    async fn sessions_are_kept_in_sqlite() {
        let directory = std::env::temp_dir().join(format!("tg-botapi-sqlite-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("sessions.db");
        {
            let sessions = Sessions::new(SqliteStorage::open(&path).unwrap(), || 0u32);
            sessions.update(&1i64, |count| *count += 2).await.unwrap();
            sessions.update(&1i64, |count| *count += 3).await.unwrap();
            sessions.update(&2i64, |count| *count += 1).await.unwrap();
        }
        let storage = SqliteStorage::open(&path).unwrap();
        assert_eq!(Storage::<u32>::read(&storage, "1").await.unwrap(), Some(5));
        Storage::<u32>::delete(&storage, "1").await.unwrap();
        assert_eq!(Storage::<u32>::read(&storage, "1").await.unwrap(), None);
        assert_eq!(Storage::<u32>::read(&storage, "2").await.unwrap(), Some(1));
        std::fs::remove_dir_all(&directory).unwrap();

        assert!(SqliteStorage::in_memory().is_ok());
        assert!(SqliteStorage::with_connection(open(), "bad name").is_err());
        assert!(SqliteStorage::with_connection(open(), "1st").is_err());
        assert!(SqliteStorage::with_connection(open(), "").is_err());
        let custom = SqliteStorage::with_connection(open(), "bot_sessions").unwrap();
        custom.write("k", &"v".to_owned()).await.unwrap();
        assert_eq!(
            Storage::<String>::read(&custom, "k").await.unwrap().as_deref(),
            Some("v")
        );
    }

    fn open() -> tg_botapi::rusqlite::Connection {
        tg_botapi::rusqlite::Connection::open_in_memory().unwrap()
    }
}
