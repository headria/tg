//! Kurigram's utilities: reconnecting, running several clients, and idling.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use tg_client::dispatcher::{compose, Dispatcher};
use tg_client::Client;
use tg_tl::mtproto::{functions as mt_fn, types as mt};
use tg_tl::{enums, functions, types, Deserializable, Serializable};

type Log = Arc<Mutex<Vec<String>>>;

fn user(id: i64) -> enums::User {
    let mut user = fake_user(id, 77, "Bot", "some_bot");
    if let enums::User::User(user) = &mut user {
        user.bot = true;
        user.bot_info_version = Some(1);
    }
    user
}

fn state() -> Vec<u8> {
    enums::updates::State::from(types::updates::State {
        pts: 1,
        qts: 0,
        date: 1_700_000_000,
        seq: 0,
        unread_count: 0,
    })
    .to_bytes()
}

/// A data centre for an account with this id; with `fail`, it can't say
/// who the account is.
async fn account(id: i64, fail: bool) -> FakeDc {
    FakeDc::start(2, move |call| {
        if call.is::<functions::users::GetUsers>() && fail {
            vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")]
        } else if call.is::<functions::users::GetUsers>() {
            vec![Action::Result(vec![user(id)].to_bytes())]
        } else if call.is::<functions::updates::GetState>() {
            vec![Action::Result(state())]
        } else if call.is::<mt_fn::Ping>() {
            let ping = mt_fn::Ping::from_bytes(&call.query).unwrap();
            vec![Action::Push(boxed(&mt::Pong {
                msg_id: call.msg_id,
                ping_id: ping.ping_id,
            }))]
        } else {
            vec![Action::Result(nearest_dc(2))]
        }
    })
    .await
}

async fn client(dc: &FakeDc, id: i64) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(id);
    session.bot = true;
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn hooked(log: &Log) -> Dispatcher {
    let (started, stopped) = (log.clone(), log.clone());
    Dispatcher::new()
        .on_start(move |ctx| {
            let log = started.clone();
            async move {
                log.lock().unwrap().push(format!("start {}", ctx.me.id));
                Ok(())
            }
        })
        .on_stop(move |ctx| {
            let log = stopped.clone();
            async move {
                log.lock().unwrap().push(format!("stop {}", ctx.me.id));
                Ok(())
            }
        })
}

#[tokio::test]
async fn reconnecting_opens_a_new_connection_at_once() {
    let dc = account(1, false).await;
    let client = client(&dc, 1).await;
    client.ping().await.unwrap();
    assert_eq!(dc.connections(), 1);
    client.reconnect().await.unwrap();
    assert_eq!(dc.connections(), 2);
}

#[tokio::test]
async fn composed_dispatchers_run_and_stop_together() {
    let (first, second) = (account(1, false).await, account(2, false).await);
    let log: Log = Arc::default();
    let runs = vec![
        (hooked(&log), client(&first, 1).await),
        (hooked(&log), client(&second, 2).await),
    ];
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let running = tokio::spawn(compose(runs, async {
        let _ = stopped.await;
    }));
    eventually("both started", || log.lock().unwrap().len() == 2).await;
    assert!(!running.is_finished());
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let mut log = log.lock().unwrap().clone();
    log.sort();
    assert_eq!(log, ["start 1", "start 2", "stop 1", "stop 2"]);
}

#[tokio::test]
async fn one_failing_stops_the_rest() {
    let (good, bad) = (account(1, false).await, account(2, true).await);
    let log: Log = Arc::default();
    let runs = vec![
        (hooked(&log), client(&good, 1).await),
        (hooked(&log), client(&bad, 2).await),
    ];
    let result = tokio::time::timeout(Duration::from_secs(5), compose(runs, std::future::pending())).await;
    let error = result.expect("stopped").unwrap_err();
    assert!(error.to_string().contains("AUTH_KEY_UNREGISTERED"), "{error}");
    // The one that started was stopped cleanly.
    eventually("the good one stopped", || {
        log.lock().unwrap().iter().any(|entry| entry == "stop 1")
    })
    .await;
    assert!(!log.lock().unwrap().iter().any(|entry| entry.ends_with(" 2")));
}

#[cfg(unix)]
#[tokio::test]
async fn idling_ends_when_the_program_is_asked_to_stop() {
    for signal in ["-TERM", "-INT"] {
        let idle = tokio::spawn(tg_client::idle());
        // Let its handlers be set up first.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!idle.is_finished());
        let status = std::process::Command::new("kill")
            .arg(signal)
            .arg(std::process::id().to_string())
            .status()
            .unwrap();
        assert!(status.success());
        tokio::time::timeout(Duration::from_secs(5), idle)
            .await
            .unwrap()
            .unwrap();
    }
}
