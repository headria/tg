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

/// Each code request gets a hash of its own, as Telegram's do: if the
/// request went out twice, the hash kept would be the first and the
/// server's the second, and the code would be refused.
#[tokio::test]
async fn a_login_code_is_asked_for_once_over_http() {
    use std::sync::{Arc, Mutex};
    use tg_tl::{types, Cursor, Deserializable, Serializable};

    let issued = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = issued.clone();
    let dc = FakeDc::start(2, move |call| {
        if call.is::<functions::auth::SendCode>() {
            let mut issued = seen.lock().unwrap();
            let hash = format!("hash-{}", issued.len() + 1);
            issued.push(hash.clone());
            let sent = enums::auth::SentCode::from(types::auth::SentCode {
                r#type: types::auth::SentCodeTypeSms { length: 5 }.into(),
                phone_code_hash: hash,
                next_type: None,
                timeout: None,
            });
            vec![Action::Result(sent.to_bytes())]
        } else if call.is::<functions::auth::SignIn>() {
            let request = functions::auth::SignIn::deserialize(&mut Cursor::new(&call.query)).unwrap();
            let latest = seen.lock().unwrap().last().cloned();
            if Some(&request.phone_code_hash) == latest.as_ref() && request.phone_code.as_deref() == Some("22222") {
                vec![Action::Error(400, "PHONE_NUMBER_UNOCCUPIED")]
            } else {
                vec![Action::Error(400, "PHONE_CODE_INVALID")]
            }
        } else if call.is::<functions::help::GetNearestDc>() {
            vec![Action::Result(nearest_dc(2))]
        } else {
            vec![Action::Error(400, "UNEXPECTED")]
        }
    })
    .await;
    let front = HttpFront::start(dc.address).await;
    let client = Client::connect(http_config(&front, None), Default::default())
        .await
        .unwrap();
    let token = client.request_login_code("9996621234").await.unwrap();
    // Time for anything that would be sent again to be.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let signed = client.sign_in(&token, "22222").await;
    assert!(
        matches!(signed, Err(tg_client::SignInError::SignUpRequired(_))),
        "{signed:?}"
    );
    assert_eq!(*issued.lock().unwrap(), ["hash-1"]);
}
