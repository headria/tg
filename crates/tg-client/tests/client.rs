//! Runs the client against a data centre that the test plays, on loopback.
//!
//! The fake speaks real MTProto under a key that the session is given, so
//! everything after the key exchange is the code that runs against Telegram.
//! The key exchange itself needs one of Telegram's private keys to answer,
//! and is covered by `tg-mtproto`'s own tests and by the live example.

mod common;

use std::time::{Duration, Instant};

use tokio::net::TcpListener;

use common::*;
use tg_client::{Client, Config, Error, TransportKind};
use tg_mtproto::transport;
use tg_tl::{enums, functions, types, Serializable};

#[tokio::test]
async fn a_request_returns_its_typed_result() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(
        (nearest.country.as_str(), nearest.this_dc, nearest.nearest_dc),
        ("NL", 2, 4)
    );

    // The first request says which application this is. The client didn't
    // know the salt, so it took two tries, and the fake only counts the second.
    let calls = dc.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(dc.state.lock().unwrap().refused_salts, 1);
    assert!(calls[0].is::<functions::help::GetNearestDc>());
    assert_eq!(
        calls[0].init,
        Some(Init {
            layer: tg_tl::LAYER,
            api_id: API_ID,
            device_model: "test rig".into(),
            lang_code: "en".into(),
            proxy: None,
            params: None,
        })
    );

    // Once that worked, requests go as they are.
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    let calls = dc.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].init, None);
    assert_eq!(calls[1].query, functions::help::GetNearestDc {}.to_bytes());
    assert_eq!(dc.connections(), 1);
}

#[tokio::test]
async fn the_abridged_framing_works_too() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut config = config(&[(2, &dc)]);
    config.transport = TransportKind::Abridged;
    let client = Client::connect(config, session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(dc.calls().len(), 1);
}

#[tokio::test]
async fn an_error_from_the_server_is_typed() {
    let dc = FakeDc::start(2, |_| vec![Action::Error(400, "PHONE_NUMBER_INVALID")]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    let Error::Rpc(error) = error else {
        panic!("not an rpc error: {error:?}");
    };
    assert_eq!(error.code, 400);
    assert!(error.is("PHONE_NUMBER_INVALID"));
    assert_eq!(error.to_string(), "rpc error 400: PHONE_NUMBER_INVALID");
    // Nothing about that error is worth another try.
    assert_eq!(dc.calls().len(), 1);
}

#[tokio::test]
async fn a_short_flood_wait_is_waited_out() {
    let mut seen = 0;
    let dc = FakeDc::start(2, move |_| {
        seen += 1;
        match seen {
            1 => vec![Action::Error(420, "FLOOD_WAIT_1")],
            _ => vec![Action::Result(nearest_dc(2))],
        }
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let started = Instant::now();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "waited only {:?}",
        started.elapsed()
    );
    assert_eq!(dc.calls().len(), 2);
}

#[tokio::test]
async fn a_long_flood_wait_is_an_error() {
    let dc = FakeDc::start(2, |_| vec![Action::Error(420, "FLOOD_WAIT_3600")]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let started = Instant::now();
    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1));
    let Error::Rpc(error) = error else {
        panic!("not an rpc error: {error:?}");
    };
    assert_eq!(error.wait(), Some(Duration::from_secs(3600)));
    assert_eq!(dc.calls().len(), 1);
}

#[tokio::test]
async fn a_lost_connection_is_opened_again_and_the_request_sent_again() {
    let dc = FakeDc::start(2, |call| match call.connection {
        0 => vec![Action::Close],
        _ => vec![Action::Result(nearest_dc(2))],
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    let calls = dc.calls();
    assert_eq!(dc.connections(), 2);
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].connection, calls[1].connection), (0, 1));
    // The same message, so that a server that already ran it doesn't run it again.
    assert_eq!(calls[0].msg_id, calls[1].msg_id);
    assert_eq!(calls[0].query, calls[1].query);
    assert!(calls[1].init.is_some());
}

#[tokio::test]
async fn the_session_moves_when_the_server_says_where_the_account_is() {
    let dc2 = FakeDc::start(2, |_| vec![Action::Error(303, "PHONE_MIGRATE_4")]).await;
    let dc4 = FakeDc::start(4, |_| vec![Action::Result(nearest_dc(4))]).await;
    let client = Client::connect(config(&[(2, &dc2), (4, &dc4)]), session(2, &[2, 4]))
        .await
        .unwrap();
    assert_eq!(client.dc_id().await, 2);

    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(nearest.this_dc, 4);

    assert_eq!(client.dc_id().await, 4);
    assert_eq!(client.session().await.dc_id, Some(4));
    assert_eq!(dc2.calls().len(), 1);
    // The new connection has to say which application this is, again.
    let calls = dc4.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].init.as_ref().map(|init| init.api_id), Some(API_ID));

    // And that is where requests go from now on.
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!((dc2.calls().len(), dc4.calls().len()), (1, 2));
}

#[tokio::test]
async fn requests_from_many_tasks_share_one_connection() {
    let dc = FakeDc::start(2, |call| {
        // Answers with the version that was asked about, so that an answer
        // can be told from the others.
        let request_version = call.query[4..8].to_vec();
        let answer: enums::messages::DhConfig = types::messages::DhConfigNotModified {
            random: request_version,
        }
        .into();
        vec![Action::Result(answer.to_bytes())]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let tasks: Vec<_> = (0..50)
        .map(|version| {
            let client = client.clone();
            tokio::spawn(async move {
                let request = functions::messages::GetDhConfig {
                    version,
                    random_length: 0,
                };
                (version, client.invoke(&request).await.unwrap())
            })
        })
        .collect();
    for task in tasks {
        let (version, answer) = task.await.unwrap();
        let enums::messages::DhConfig::NotModified(answer) = answer else {
            panic!("not the answer that the fake gives");
        };
        assert_eq!(answer.random, version.to_le_bytes());
    }
    assert_eq!(dc.connections(), 1);
    assert_eq!(dc.calls().len(), 50);
}

#[tokio::test]
async fn updates_reach_whoever_asks_for_them() {
    let update: enums::Updates = types::UpdateShort {
        update: enums::Update::Config,
        date: 1_700_000_000,
    }
    .into();
    let pushed = update;
    let dc = FakeDc::start(2, move |_| {
        vec![Action::Push(pushed.to_bytes()), Action::Result(nearest_dc(2))]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    // Not signed in, so nothing is checked and it comes as it is.
    let received = tokio::time::timeout(Duration::from_secs(5), client.next_update())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(received.update, enums::Update::Config);
}

#[tokio::test]
async fn a_key_that_the_server_forgot_fails_requests_until_it_is_back() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    dc.state.lock().unwrap().forget_key = true;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    let Error::Disconnected { cause: Some(cause) } = &error else {
        panic!("not a lost connection: {error:?}");
    };
    assert!(
        matches!(**cause, Error::Transport(transport::Error::Status(-404))),
        "the cause is {cause:?}"
    );
    // A new connection would hear the same, so there was only one.
    assert_eq!(dc.connections(), 1);

    // The next request starts over.
    dc.state.lock().unwrap().forget_key = false;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(dc.connections(), 2);
}

#[tokio::test]
async fn pings_keep_the_connection_checked() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut config = config(&[(2, &dc)]);
    config.ping_interval = Duration::from_millis(100);
    let client = Client::connect(config, session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    eventually("three pings were sent", || dc.state.lock().unwrap().pings >= 3).await;
    // They were answered, so the connection stayed.
    assert_eq!(dc.connections(), 1);

    // A server that stops answering is taken for gone.
    dc.state.lock().unwrap().answer_pings = false;
    eventually("the client connected again", || dc.connections() >= 2).await;
    dc.state.lock().unwrap().answer_pings = true;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
}

#[tokio::test]
async fn a_closed_client_connects_again_for_the_next_request() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    client.disconnect().await;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(dc.connections(), 2);
}

#[tokio::test]
async fn keys_for_the_other_servers_are_refused() {
    let dc = FakeDc::start(2, |_| vec![]).await;
    let mut config = config(&[(2, &dc)]);
    config.test_mode = true;
    let error = Client::connect(config, session(2, &[2])).await.err().unwrap();
    assert!(matches!(error, Error::SessionModeMismatch), "{error:?}");
    assert_eq!(dc.connections(), 0);
}

#[tokio::test]
async fn a_server_that_is_not_there_is_an_error() {
    // Bind and drop, to get a port that nothing listens on.
    let address = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let mut config = Config::new(API_ID, "hash");
    config.dc_addresses.insert(2, address);
    let error = Client::connect(config, session(2, &[2])).await.err().unwrap();
    assert!(matches!(error, Error::Io(_)), "{error:?}");
}
