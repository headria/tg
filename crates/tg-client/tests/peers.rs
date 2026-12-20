//! The peer cache, against the fake data centre.

mod common;

use std::time::Duration;

use common::*;
use tg_client::{Client, Error, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Cursor, Deserializable, Serializable};

const ME: i64 = 1000;

/// A user with an access hash and a username.
fn user(id: i64, hash: i64, username: &str) -> enums::User {
    const ACCESS_HASH: u32 = 1 << 0;
    const FIRST_NAME: u32 = 1 << 1;
    const USERNAME: u32 = 1 << 3;
    let mut bytes = Vec::new();
    0xb1b8cc83u32.serialize(&mut bytes);
    (ACCESS_HASH | FIRST_NAME | USERNAME).serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    hash.serialize(&mut bytes);
    "Ada".serialize(&mut bytes);
    username.serialize(&mut bytes);
    enums::User::from_bytes(&bytes).unwrap()
}

fn resolved(user: enums::User, id: i64) -> Vec<u8> {
    let resolved: enums::contacts::ResolvedPeer = types::contacts::ResolvedPeer {
        peer: types::PeerUser { user_id: id }.into(),
        chats: Vec::new(),
        users: vec![user],
    }
    .into();
    resolved.to_bytes()
}

/// A fake that knows `@ada`, id 5, hash 55.
async fn dc() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::contacts::ResolveUsername>() {
            let mut fields = Cursor::new(&call.query[4..]);
            let _flags = u32::deserialize(&mut fields).unwrap();
            match String::deserialize(&mut fields).unwrap().as_str() {
                "ada" => vec![Action::Result(resolved(user(5, 55, "ada"), 5))],
                _ => vec![Action::Error(400, "USERNAME_NOT_OCCUPIED")],
            }
        } else if call.is::<functions::users::GetUsers>() {
            let users = vec![user(ME, 1, "me")];
            vec![Action::Result(users.to_bytes())]
        } else {
            vec![Action::Result(nearest_dc(2))]
        }
    })
    .await
}

fn resolves(dc: &FakeDc) -> usize {
    dc.calls()
        .iter()
        .filter(|call| call.is::<functions::contacts::ResolveUsername>())
        .count()
}

#[tokio::test]
async fn a_username_is_asked_for_once() {
    let dc = dc().await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let error = client.input_peer(PeerId::User(5)).await.unwrap_err();
    assert!(matches!(error, Error::PeerNotCached(PeerId::User(5))), "{error:?}");

    let ada = client.resolve_username("@ada").await.unwrap().unwrap();
    assert_eq!(
        (ada.id, ada.kind, ada.access_hash),
        (PeerId::User(5), PeerKind::User, Some(55))
    );
    assert_eq!(
        client.resolve_username("ADA").await.unwrap().unwrap().id,
        PeerId::User(5)
    );
    assert_eq!(resolves(&dc), 1);

    assert_eq!(
        client.input_peer(PeerId::User(5)).await.unwrap(),
        types::InputPeerUser {
            user_id: 5,
            access_hash: 55
        }
        .into()
    );
    assert_eq!(client.resolve_username("nobody").await.unwrap(), None);
}

#[tokio::test]
async fn the_cache_is_saved_with_the_session() {
    let dc = dc().await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    client.resolve_username("ada").await.unwrap();
    let saved = client.session().await;
    assert_eq!(saved.peers.len(), 1);
    drop(client);

    // Through the file's text form, as a program that restarts would.
    let saved = tg_client::SessionData::parse(&saved.serialize()).unwrap();
    let client = Client::connect(config(&[(2, &dc)]), saved).await.unwrap();
    assert_eq!(
        client.resolve_username("ada").await.unwrap().unwrap().access_hash,
        Some(55)
    );
    assert_eq!(resolves(&dc), 1);
}

#[tokio::test]
async fn the_account_itself_is_input_peer_self() {
    let dc = dc().await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();
    assert_eq!(
        client.input_peer(PeerId::User(ME)).await.unwrap(),
        enums::InputPeer::InputPeerSelf
    );
    let enums::User::User(me) = client.get_me().await.unwrap() else {
        panic!("not a whole user");
    };
    assert_eq!(me.id, ME);
    assert!(client.cached_peer(PeerId::User(ME)).is_some());
}

#[tokio::test]
async fn updates_fill_the_cache() {
    let batch: enums::Updates = types::Updates {
        updates: vec![enums::Update::Config],
        users: vec![user(7, 77, "grace")],
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }
    .into();
    let pushed = batch.to_bytes();
    let dc = FakeDc::start(2, move |_| {
        vec![Action::Push(pushed.clone()), Action::Result(nearest_dc(2))]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    let update = tokio::time::timeout(Duration::from_secs(5), client.next_update())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(update.users.len(), 1);
    let grace = client.cached_peer(PeerId::User(7)).unwrap();
    assert_eq!(
        (grace.access_hash, grace.username.as_deref()),
        (Some(77), Some("grace"))
    );
}
