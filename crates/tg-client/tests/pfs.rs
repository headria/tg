//! Perfect forward secrecy against the fake data centre: temporary keys
//! made with the key exchange, bound to the permanent key, renewed before
//! they expire, and made again when the server forgets one.
//!
//! The fake runs the server's side of the key exchange with a test RSA
//! key, which the configuration trusts in place of Telegram's, and checks
//! each bind by opening its inner message with the permanent key.

mod common;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::*;
use tg_client::{Client, Config, SessionData};
use tg_crypto::AuthKey;
use tg_tl::{enums, functions, types, Serializable};

fn pfs_config(dc: &FakeDc, lifetime: Duration) -> Config {
    let mut config = config(&[(2, dc)]);
    config.pfs = Some(lifetime);
    config.server_keys = Some(vec![key_exchange::public_key()]);
    config
}

async fn nearest_dc_dc() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::help::GetNearestDc>() {
            vec![Action::Result(nearest_dc(2))]
        } else {
            vec![Action::Error(400, "UNEXPECTED")]
        }
    })
    .await
}

async fn nearest(client: &Client) {
    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(nearest.this_dc, 2);
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

async fn wait_until(what: &str, limit: Duration, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn perm_id() -> i64 {
    key_id_of(&AuthKey::from_bytes(key(2)))
}

#[tokio::test]
async fn traffic_goes_under_a_bound_temporary_key() {
    let dc = nearest_dc_dc().await;
    let client = Client::connect(pfs_config(&dc, Duration::from_secs(3600)), session(2, &[2]))
        .await
        .unwrap();
    nearest(&client).await;
    nearest(&client).await;

    let temp_id = {
        let state = dc.state.lock().unwrap();
        assert_eq!(state.bind_errors, Vec::<String>::new());
        assert_eq!(
            state.exchanges.len(),
            1,
            "one temporary key, and the saved permanent one"
        );
        let made = &state.exchanges[0];
        assert_eq!(made.expires_in, Some(3600));
        assert_eq!(made.dc, 2);
        let temp_id = key_id_of(&made.key);

        assert_eq!(state.binds.len(), 1);
        let bind = &state.binds[0];
        assert_eq!((bind.temp_key_id, bind.perm_key_id), (temp_id, perm_id()));
        assert!((bind.expires_at as i64 - (unix_now() + 3600)).abs() < 30);

        // The permanent key carries nothing but the bind, which goes under the
        // temporary key. The first request says which application this is.
        assert_eq!(state.calls.len(), 2);
        assert!(state.calls.iter().all(|call| call.key_id == temp_id));
        assert!(state.calls[0].init.is_some());
        assert!(state.calls[1].init.is_none());
        assert_eq!(state.unknown_keys, 0);
        assert_eq!(state.not_inited, 0);
        temp_id
    };
    assert!(dc.is_bound(temp_id));
    assert_eq!(client.temp_key_id().await.unwrap(), Some(temp_id));

    // What is saved is the permanent key alone.
    let saved = client.session().await;
    assert_eq!(saved.auth_keys.values().collect::<Vec<_>>(), [&key(2)]);
}

#[tokio::test]
async fn a_new_session_makes_both_keys() {
    let dc = nearest_dc_dc().await;
    let mut config = pfs_config(&dc, Duration::from_secs(600));
    config.dc_id = 2;
    let client = Client::connect(config, SessionData::default()).await.unwrap();
    nearest(&client).await;

    let perm = {
        let state = dc.state.lock().unwrap();
        assert_eq!(state.bind_errors, Vec::<String>::new());
        let kinds: Vec<Option<i32>> = state.exchanges.iter().map(|made| made.expires_in).collect();
        assert_eq!(kinds, [None, Some(600)], "the permanent key first");
        let perm = state.exchanges[0].key.clone();
        let temp_id = key_id_of(&state.exchanges[1].key);
        assert_eq!(state.binds.len(), 1);
        assert_eq!(
            (state.binds[0].temp_key_id, state.binds[0].perm_key_id),
            (temp_id, key_id_of(&perm))
        );
        assert!(state.calls.iter().all(|call| call.key_id == temp_id));
        perm
    };

    let saved = client.session().await;
    assert_eq!(saved.auth_keys.get(&2), Some(&perm.to_bytes()));
}

#[tokio::test]
async fn the_key_is_replaced_before_it_expires() {
    let dc = nearest_dc_dc().await;
    // A key of four seconds is replaced a second before it expires.
    let client = Client::connect(pfs_config(&dc, Duration::from_secs(4)), session(2, &[2]))
        .await
        .unwrap();
    nearest(&client).await;
    let first = client.temp_key_id().await.unwrap().unwrap();
    let started = Instant::now();

    wait_until("a second key is bound", Duration::from_secs(10), || {
        dc.binds().len() == 2
    })
    .await;
    wait_until("the client moved to it", Duration::from_secs(5), || {
        dc.state.lock().unwrap().calls.len() == 2
    })
    .await;
    assert!(started.elapsed() < Duration::from_secs(4), "before the first expired");

    let binds = dc.binds();
    assert_ne!(binds[1].temp_key_id, first);
    assert_eq!(binds[1].perm_key_id, perm_id());
    assert_ne!(
        binds[1].temp_session_id, binds[0].temp_session_id,
        "a session of its own"
    );
    assert_ne!(binds[1].connection, binds[0].connection, "on a connection of its own");

    // The new session says which application this is, on its own.
    let calls = dc.calls();
    assert_eq!(calls[1].key_id, binds[1].temp_key_id);
    assert!(calls[1].init.is_some());
    assert!(calls[1].is::<functions::help::GetNearestDc>());

    // Past the first key's expiry, requests go under the second, and need
    // not say again which application this is.
    tokio::time::sleep(Duration::from_secs(4).saturating_sub(started.elapsed())).await;
    nearest(&client).await;
    let calls = dc.calls();
    let last = calls.last().unwrap();
    assert_eq!(last.key_id, binds[1].temp_key_id);
    assert!(last.init.is_none());
    assert_eq!(client.temp_key_id().await.unwrap(), Some(binds[1].temp_key_id));

    let state = dc.state.lock().unwrap();
    assert_eq!(state.unknown_keys, 0, "no packet came under an expired key");
    assert_eq!(state.not_inited, 0);
    assert_eq!(state.bind_errors, Vec::<String>::new());
    assert!(state.exchanges.iter().all(|made| made.expires_in == Some(4)));
}

#[tokio::test]
async fn dropping_the_key_in_use_makes_another() {
    let dc = nearest_dc_dc().await;
    let client = Client::connect(pfs_config(&dc, Duration::from_secs(3600)), session(2, &[2]))
        .await
        .unwrap();
    nearest(&client).await;
    let first = client.temp_key_id().await.unwrap().unwrap();

    // Dropping all but the key in use changes nothing.
    client.drop_temp_keys(&[first]).await.unwrap();
    let drop_call = dc.calls().pop().unwrap();
    assert!(drop_call.is::<functions::auth::DropTempAuthKeys>());
    assert!(dc.is_bound(first));
    nearest(&client).await;
    assert_eq!(dc.binds().len(), 1);

    // Dropping it too: the server forgets it, and the next request finds
    // that out, makes a new key and goes again under it.
    client.drop_temp_keys(&[]).await.unwrap();
    assert!(!dc.is_bound(first));
    nearest(&client).await;

    let binds = dc.binds();
    assert_eq!(binds.len(), 2);
    let second = binds[1].temp_key_id;
    assert_ne!(second, first);
    assert_eq!(client.temp_key_id().await.unwrap(), Some(second));
    let state = dc.state.lock().unwrap();
    assert!(state.unknown_keys >= 1);
    assert_eq!(state.calls.last().unwrap().key_id, second);
    assert_eq!(state.bind_errors, Vec::<String>::new());
}

#[tokio::test]
async fn a_key_that_lost_its_binding_is_replaced() {
    let dc = nearest_dc_dc().await;
    let client = Client::connect(pfs_config(&dc, Duration::from_secs(3600)), session(2, &[2]))
        .await
        .unwrap();
    nearest(&client).await;
    let first = client.temp_key_id().await.unwrap().unwrap();

    // The server forgets the binding: it answers AUTH_KEY_PERM_EMPTY.
    if let Some(FakeKey {
        temp: Some((_, bound)), ..
    }) = dc.state.lock().unwrap().keys.get_mut(&first)
    {
        *bound = None;
    }
    nearest(&client).await;

    let binds = dc.binds();
    assert_eq!(binds.len(), 2);
    assert_ne!(binds[1].temp_key_id, first);
    let calls = dc.calls();
    assert_eq!(calls.last().unwrap().key_id, binds[1].temp_key_id);
    assert_eq!(dc.state.lock().unwrap().bind_errors, Vec::<String>::new());
}

#[tokio::test]
async fn updates_that_come_while_binding_are_kept() {
    let dc = nearest_dc_dc().await;
    let update: enums::Updates = types::UpdateShort {
        update: enums::Update::Config,
        date: 1_700_000_000,
    }
    .into();
    dc.state.lock().unwrap().push_on_bind = Some(update.to_bytes());
    let client = Client::connect(pfs_config(&dc, Duration::from_secs(3600)), session(2, &[2]))
        .await
        .unwrap();
    let received = tokio::time::timeout(Duration::from_secs(5), client.next_update())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(received.update, enums::Update::Config);
}

#[tokio::test]
async fn without_the_option_there_are_no_temporary_keys() {
    let dc = nearest_dc_dc().await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    nearest(&client).await;
    assert_eq!(client.temp_key_id().await.unwrap(), None);
    let state = dc.state.lock().unwrap();
    assert!(state.exchanges.is_empty());
    assert!(state.binds.is_empty());
    assert!(state.calls.iter().all(|call| call.key_id == perm_id()));
}

#[tokio::test]
async fn the_next_key_waits_for_answers_but_not_for_ever() {
    // getConfig is never answered.
    let dc = FakeDc::start(2, |call| {
        if call.is::<functions::help::GetNearestDc>() {
            vec![Action::Result(nearest_dc(2))]
        } else {
            Vec::new()
        }
    })
    .await;
    let mut config = pfs_config(&dc, Duration::from_secs(4));
    config.pfs_switch_wait = Duration::from_millis(600);
    let client = Client::connect(config, session(2, &[2])).await.unwrap();
    nearest(&client).await;
    let first = client.temp_key_id().await.unwrap().unwrap();
    let asking = client.clone();
    let _unanswered = tokio::spawn(async move { asking.invoke(&functions::help::GetConfig {}).await });
    wait_until("getConfig went", Duration::from_secs(2), || {
        dc.calls().iter().any(|call| call.is::<functions::help::GetConfig>())
    })
    .await;

    wait_until("a second key is bound", Duration::from_secs(10), || {
        dc.binds().len() == 2
    })
    .await;
    let ready = Instant::now();
    let second = dc.binds()[1].temp_key_id;
    // The new key's own connection says which application this is as it
    // binds; getConfig going again under it is what shows the move.
    let resent = |dc: &FakeDc| {
        dc.calls()
            .iter()
            .any(|call| call.key_id == second && call.is::<functions::help::GetConfig>())
    };
    // Traffic stays under the first key while the answer may still come.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!resent(&dc), "moved before the wait was over");
    assert_eq!(client.temp_key_id().await.unwrap(), Some(first));

    // Then it moves, and the request goes again under the new key.
    wait_until("getConfig went again", Duration::from_secs(2), || resent(&dc)).await;
    let waited = ready.elapsed();
    assert!(waited >= Duration::from_millis(500), "after {waited:?}");
    assert_eq!(client.temp_key_id().await.unwrap(), Some(second));
    let asked = dc
        .calls()
        .iter()
        .filter(|call| call.is::<functions::help::GetConfig>())
        .count();
    assert_eq!(asked, 2);
    assert_eq!(dc.state.lock().unwrap().unknown_keys, 0);
}
