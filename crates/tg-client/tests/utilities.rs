//! Kurigram's utilities: reconnecting, running several clients, and idling.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use tg_client::dispatcher::{compose, Dispatcher};
use tg_client::{Client, Error};
use tg_tl::mtproto::{functions as mt_fn, types as mt};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, Serializable};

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

/// A data centre whose `help.getNearestDc` fails with `errors`, one per
/// call, then answers; `None` gives no answer at all.
async fn flaky(dc_id: i32, errors: Vec<Option<(i32, &'static str)>>) -> FakeDc {
    let mut errors = errors.into_iter();
    FakeDc::start(dc_id, move |call| {
        // The client lets go of a request that took too long.
        if call.is::<mt_fn::RpcDropAnswer>() {
            return vec![Action::Result(0xcd78e586u32.to_le_bytes().to_vec())];
        }
        assert!(call.is::<functions::help::GetNearestDc>());
        match errors.next() {
            Some(Some((code, message))) => vec![Action::Error(code, message)],
            Some(None) => Vec::new(),
            None => vec![Action::Result(nearest_dc(dc_id))],
        }
    })
    .await
}

fn asked(dc: &FakeDc) -> usize {
    dc.calls()
        .iter()
        .filter(|call| call.is::<functions::help::GetNearestDc>())
        .count()
}

async fn retrying(dc: &FakeDc, retries: u32, timeout: Option<Duration>) -> Client {
    let mut config = config(&[(2, dc)]);
    config.server_error_retries = retries;
    config.retry_delay = Duration::from_millis(60);
    config.request_timeout = timeout;
    Client::connect(config, session(2, &[2])).await.unwrap()
}

#[tokio::test]
async fn server_errors_are_tried_again_if_asked() {
    // Not by default.
    let dc = flaky(2, vec![Some((500, "INTERNAL"))]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    assert!(matches!(&error, Error::Rpc(rpc) if rpc.code == 500), "{error:?}");
    assert_eq!(asked(&dc), 1);

    // Twice, after a wait each time.
    let dc = flaky(2, vec![Some((500, "INTERNAL")), Some((-503, "Timeout"))]).await;
    let client = retrying(&dc, 2, None).await;
    let started = std::time::Instant::now();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_millis(120),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(asked(&dc), 3);

    // Out of retries, the last error.
    let dc = flaky(2, vec![Some((500, "INTERNAL")), Some((502, "BAD_GATEWAY"))]).await;
    let client = retrying(&dc, 1, None).await;
    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    assert!(matches!(&error, Error::Rpc(rpc) if rpc.code == 502), "{error:?}");
    assert_eq!(asked(&dc), 2);

    // Errors that won't pass go back at once.
    let dc = flaky(2, vec![Some((400, "BAD_REQUEST"))]).await;
    let client = retrying(&dc, 3, None).await;
    assert!(client.invoke(&functions::help::GetNearestDc {}).await.is_err());
    assert_eq!(asked(&dc), 1);
}

#[tokio::test]
async fn a_request_without_an_answer_in_time_fails_or_goes_again() {
    let dc = flaky(2, vec![None]).await;
    let client = retrying(&dc, 0, Some(Duration::from_millis(200))).await;
    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    assert!(matches!(error, Error::TimedOut), "{error:?}");
    assert_eq!(error.to_string(), "the request had no answer in time");

    let dc = flaky(2, vec![None]).await;
    let client = retrying(&dc, 1, Some(Duration::from_millis(200))).await;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(asked(&dc), 2);
}

#[tokio::test]
async fn requests_on_other_data_centres_are_tried_again_too() {
    let home = flaky(2, Vec::new()).await;
    let other = flaky(4, vec![Some((500, "INTERNAL")), None]).await;
    let mut config = config(&[(2, &home), (4, &other)]);
    config.server_error_retries = 2;
    config.retry_delay = Duration::from_millis(10);
    config.request_timeout = Some(Duration::from_millis(200));
    let client = Client::connect(config, session(2, &[2, 4])).await.unwrap();
    client.invoke_in_dc(4, &functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(asked(&other), 3);
    assert_eq!(asked(&home), 0);
}

#[tokio::test]
async fn connections_that_wont_open_are_tried_again_too() {
    // DC 2 listens, until it doesn't; DC 4 never does.
    // A port that refuses connections: bound but never listening, held so
    // that no other test's server takes it.
    let refusing = |address: std::net::SocketAddr| {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(address).unwrap();
        socket
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held = refusing("127.0.0.1:0".parse().unwrap());
    let closed = held.local_addr().unwrap();
    let mut config = tg_client::Config::new(API_ID, "hash");
    config.transport = tg_client::TransportKind::Intermediate;
    config.dc_addresses = [(2, listener.local_addr().unwrap()), (4, closed)].into();
    config.server_error_retries = 2;
    config.retry_delay = Duration::from_millis(100);
    let client = Client::connect(config, session(2, &[2, 4])).await.unwrap();
    client.disconnect().await;
    let address = listener.local_addr().unwrap();
    drop(listener);
    let _held_too = refusing(address);

    for dc_id in [2, 4] {
        let started = std::time::Instant::now();
        let error = client
            .invoke_in_dc(dc_id, &functions::help::GetNearestDc {})
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Io(_)), "{error:?}");
        assert!(
            started.elapsed() >= Duration::from_millis(200),
            "DC {dc_id}: {:?}",
            started.elapsed()
        );
    }
}

#[tokio::test]
async fn the_connection_can_carry_parameters_and_go_without_updates() {
    let without = functions::InvokeWithoutUpdates::<functions::help::GetConfig>::CONSTRUCTOR_ID.to_le_bytes();
    let dc = FakeDc::start(2, move |call| {
        // What is inside the wrapper.
        let inner = call.query.strip_prefix(&without[..]).unwrap_or(&call.query);
        if inner[..4] == functions::users::GetUsers::CONSTRUCTOR_ID.to_le_bytes() {
            vec![Action::Result(vec![user(1)].to_bytes())]
        } else {
            vec![Action::Result(state())]
        }
    })
    .await;
    let mut config = config(&[(2, &dc)]);
    let params: enums::JSONValue = types::JsonObject {
        value: vec![types::JsonObjectValue {
            key: "tz_offset".into(),
            value: types::JsonNumber { value: 3600.0 }.into(),
        }
        .into()],
    }
    .into();
    config.init_params = Some(params.clone());
    config.no_updates = true;
    let mut session = session(2, &[2]);
    session.user_id = Some(1);
    let client = Client::connect(config, session).await.unwrap();

    let me = client.get_me().await.unwrap();
    assert!(matches!(me, enums::User::User(user) if user.id == 1));
    let calls = dc.calls();
    let first = calls.iter().find(|call| call.init.is_some()).unwrap();
    assert_eq!(first.init.as_ref().unwrap().params, Some(params));
    // Every request asks for no updates.
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|call| call.query[..4] == without), "{calls:?}");

    // And updates aren't followed.
    let waiting = tokio::spawn({
        let client = client.clone();
        async move { client.next_update().await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    waiting.abort();
    assert_eq!(dc.calls().len(), calls.len());

    // By default, neither.
    let dc = account(1, false).await;
    let client = self::client(&dc, 1).await;
    client.get_me().await.unwrap();
    let calls = dc.calls();
    assert_eq!(calls[0].init.as_ref().unwrap().params, None);
    assert!(calls[0].is::<functions::users::GetUsers>());
}
