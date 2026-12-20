//! Sessions kept in a storage and saved as they change, against the fake
//! data centre.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use tg_client::storage::{MemoryStorage, Storage};
use tg_client::{Client, PeerId};
use tg_tl::{enums, functions, types, Serializable};

fn input_user(user_id: i64) -> enums::InputUser {
    types::InputUser {
        user_id,
        access_hash: 0,
    }
    .into()
}

async fn fake_dc() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::users::GetUsers>() {
            vec![Action::Result(vec![fake_user(5, 55, "Ada", "ada")].to_bytes())]
        } else {
            vec![Action::Result(nearest_dc(2))]
        }
    })
    .await
}

#[tokio::test]
async fn changes_are_saved_as_they_come() {
    let dc = fake_dc().await;
    let storage = Arc::new(MemoryStorage::new(session(2, &[2])));
    let mut config = common::config(&[(2, &dc)]);
    config.save_interval = Duration::from_millis(30);
    let client = Client::connect_with(config, storage.clone()).await.unwrap();
    // Nothing changed yet: the dc was already known.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(storage.saves(), 0);

    client
        .invoke(&functions::users::GetUsers {
            id: vec![input_user(5)],
        })
        .await
        .unwrap();
    eventually("the peer was saved", || {
        storage.get().peers.iter().any(|peer| peer.id == PeerId::User(5))
    })
    .await;
    let saved = storage.get();
    let ada = saved.peers.iter().find(|peer| peer.id == PeerId::User(5)).unwrap();
    assert_eq!((ada.access_hash, ada.username.as_deref()), (Some(55), Some("ada")));
    assert_eq!(saved.auth_keys.keys().collect::<Vec<_>>(), [&2]);

    // Saved once, and not again while nothing changes.
    let saves = storage.saves();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(storage.saves(), saves);
    client.save().await.unwrap();
    assert_eq!(storage.saves(), saves + 1);

    // Gone with the client.
    drop(client);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(storage.saves(), saves + 1);
}

#[tokio::test]
async fn a_storage_that_fails_says_so() {
    struct Broken;
    impl Storage for Broken {
        fn load(&self) -> std::io::Result<tg_client::SessionData> {
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "no"))
        }
        fn save(&self, _: &tg_client::SessionData) -> std::io::Result<()> {
            unreachable!()
        }
    }
    let dc = fake_dc().await;
    let Err(error) = Client::connect_with(common::config(&[(2, &dc)]), Arc::new(Broken)).await else {
        panic!("connected without a session");
    };
    assert!(matches!(error, tg_client::Error::Storage(_)), "{error:?}");
    assert_eq!(error.to_string(), "session storage: no");
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn sqlite_storage_keeps_the_session_across_runs() {
    use tg_client::storage::SqliteStorage;

    let dc = fake_dc().await;
    let dir = std::env::temp_dir().join(format!("tg-client-sqlite-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.db");
    SqliteStorage::open(&path).unwrap().save(&session(2, &[2])).unwrap();

    let storage = Arc::new(SqliteStorage::open(&path).unwrap());
    let client = Client::connect_with(common::config(&[(2, &dc)]), storage)
        .await
        .unwrap();
    client
        .invoke(&functions::users::GetUsers {
            id: vec![input_user(5)],
        })
        .await
        .unwrap();
    client.save().await.unwrap();
    drop(client);

    // The next run knows the peer straight away.
    let storage = Arc::new(SqliteStorage::open(&path).unwrap());
    let client = Client::connect_with(common::config(&[(2, &dc)]), storage)
        .await
        .unwrap();
    let ada = client.cached_peer(PeerId::User(5)).expect("cached");
    assert_eq!(ada.access_hash, Some(55));
    std::fs::remove_dir_all(&dir).unwrap();
}
