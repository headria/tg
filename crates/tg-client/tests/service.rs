//! MTProto's own service requests, and requests that the caller gives up
//! on, against a fake data centre.

mod common;

use std::time::Duration;

use common::*;
use tg_client::{Client, ServerSalt};
use tg_tl::mtproto::{functions as mt_fn, types as mt};
use tg_tl::{functions, Deserializable, RawVec, Serializable};

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<mt_fn::Ping>() {
            let ping = mt_fn::Ping::from_bytes(&call.query).unwrap();
            vec![Action::Push(boxed(&mt::Pong {
                msg_id: call.msg_id,
                ping_id: ping.ping_id,
            }))]
        } else if call.is::<mt_fn::GetFutureSalts>() {
            let asked = mt_fn::GetFutureSalts::from_bytes(&call.query).unwrap();
            let salts = (0..asked.num)
                .map(|i| mt::FutureSalt {
                    valid_since: 100 + i,
                    valid_until: 200 + i,
                    salt: i64::from(i) * 11,
                })
                .collect();
            vec![Action::Push(boxed(&mt::FutureSalts {
                req_msg_id: call.msg_id,
                now: 150,
                salts: RawVec(salts),
            }))]
        } else if call.is::<mt_fn::DestroySession>() {
            let session_id = mt_fn::DestroySession::from_bytes(&call.query).unwrap().session_id;
            if session_id == 7 {
                vec![Action::Push(boxed(&mt::DestroySessionOk { session_id }))]
            } else {
                vec![Action::Push(boxed(&mt::DestroySessionNone { session_id }))]
            }
        } else if call.is::<mt_fn::RpcDropAnswer>() {
            vec![Action::Result(0xcd78e586u32.to_le_bytes().to_vec())]
        } else {
            // Anything else never gets an answer.
            Vec::new()
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    Client::connect(config(&[(2, dc)]), session(2, &[2])).await.unwrap()
}

#[tokio::test]
async fn service_requests_go_bare() {
    let dc = fake().await;
    let client = client(&dc).await;

    client.ping().await.unwrap();
    let (salts, now) = client.future_salts(2).await.unwrap();
    assert_eq!(now, 150);
    assert_eq!(
        salts,
        [
            ServerSalt {
                salt: 0,
                valid_since: 100,
                valid_until: 200
            },
            ServerSalt {
                salt: 11,
                valid_since: 101,
                valid_until: 201
            },
        ]
    );
    assert!(client.destroy_session(7).await.unwrap());
    assert!(!client.destroy_session(8).await.unwrap());

    // None of them carried `initConnection`, and each went as it is.
    let calls = dc.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls.iter().all(|call| call.init.is_none()));
    assert!(calls[0].is::<mt_fn::Ping>());
    assert_eq!(calls[1].query, mt_fn::GetFutureSalts { num: 2 }.to_bytes());
    assert_eq!(calls[3].query, mt_fn::DestroySession { session_id: 8 }.to_bytes());
}

#[tokio::test]
async fn a_request_that_nobody_waits_for_is_dropped() {
    let dc = fake().await;
    let client = client(&dc).await;

    let gave_up = tokio::time::timeout(
        Duration::from_millis(200),
        client.invoke(&functions::help::GetConfig {}),
    )
    .await;
    assert!(gave_up.is_err());
    let asked = dc
        .calls()
        .into_iter()
        .find(|call| call.is::<functions::help::GetConfig>())
        .unwrap();

    // The next request wakes the connection's task, which tells the server.
    client.ping().await.unwrap();
    eventually("the answer is dropped", || {
        dc.calls().iter().any(|call| {
            call.is::<mt_fn::RpcDropAnswer>()
                && mt_fn::RpcDropAnswer::from_bytes(&call.query).unwrap().req_msg_id == asked.msg_id
        })
    })
    .await;
    // The drop's own answer bothers nobody, and the connection still works.
    client.ping().await.unwrap();
    assert_eq!(
        dc.calls()
            .iter()
            .filter(|call| call.is::<mt_fn::RpcDropAnswer>())
            .count(),
        1
    );
}

#[tokio::test]
async fn a_pong_for_another_ping_is_refused() {
    let dc = FakeDc::start(2, |call| {
        let ping = mt_fn::Ping::from_bytes(&call.query).unwrap();
        vec![Action::Push(boxed(&mt::Pong {
            msg_id: call.msg_id,
            ping_id: ping.ping_id ^ 1,
        }))]
    })
    .await;
    assert!(client(&dc).await.ping().await.is_err());
}
