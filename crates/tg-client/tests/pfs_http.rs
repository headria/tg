//! MTProto over HTTP against the fake data centre, perfect forward
//! secrecy included: the key exchange, the bind and the next key, each
//! request a POST and each answer a POST's response.
#![cfg(feature = "http")]

mod common;

use std::time::{Duration, Instant};

use common::http_front::HttpFront;
use common::*;
use tg_client::{Client, Config, TransportKind};
use tg_tl::{enums, functions};

async fn fake() -> (FakeDc, HttpFront) {
    let dc = FakeDc::start(2, |call| {
        if call.is::<functions::help::GetNearestDc>() {
            vec![Action::Result(nearest_dc(2))]
        } else {
            vec![Action::Error(400, "UNEXPECTED")]
        }
    })
    .await;
    let front = HttpFront::start(dc.address).await;
    (dc, front)
}

fn http_config(front: &HttpFront, pfs: Option<Duration>) -> Config {
    let mut config = Config::new(API_ID, "hash");
    config.transport = TransportKind::Http;
    config.device_model = "test rig".into();
    config.dc_addresses = [(2, front.address)].into_iter().collect();
    config.pfs = pfs;
    config.server_keys = Some(vec![key_exchange::public_key()]);
    config
}

async fn nearest(client: &Client) {
    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(nearest.this_dc, 2);
}

async fn wait_until(what: &str, limit: Duration, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn requests_go_as_posts() {
    let (dc, front) = fake().await;
    let client = Client::connect(http_config(&front, None), session(2, &[2]))
        .await
        .unwrap();
    nearest(&client).await;
    nearest(&client).await;
    assert_eq!(dc.calls().len(), 2);
    assert!(*front.posts.lock().unwrap() >= 2);
    // With nothing in flight, it polls.
    wait_until("it polls", Duration::from_secs(2), || {
        dc.state.lock().unwrap().http_waits > 0
    })
    .await;
    assert_eq!(client.temp_key_id().await.unwrap(), None);
}

#[tokio::test]
async fn a_temporary_key_is_made_bound_and_replaced() {
    let (dc, front) = fake().await;
    let client = Client::connect(http_config(&front, Some(Duration::from_secs(4))), session(2, &[2]))
        .await
        .unwrap();
    nearest(&client).await;
    let started = Instant::now();
    let binds = dc.binds();
    assert_eq!(binds.len(), 1);
    let first = binds[0].temp_key_id;
    assert_eq!(client.temp_key_id().await.unwrap(), Some(first));
    assert!(dc.calls().iter().all(|call| call.key_id == first));

    wait_until("a second key is bound", Duration::from_secs(10), || {
        dc.binds().len() == 2
    })
    .await;
    let second = dc.binds()[1].temp_key_id;
    assert_ne!(second, first);
    // Past the first key's expiry, requests go under the second.
    tokio::time::sleep(Duration::from_secs(4).saturating_sub(started.elapsed())).await;
    nearest(&client).await;
    assert_eq!(dc.calls().last().unwrap().key_id, second);
    assert_eq!(client.temp_key_id().await.unwrap(), Some(second));
    assert!(*front.posts.lock().unwrap() > 0);
    let state = dc.state.lock().unwrap();
    assert_eq!(state.unknown_keys, 0);
    assert_eq!(state.bind_errors, Vec::<String>::new());
}
