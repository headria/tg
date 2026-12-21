//! The `invokeAfter…` wrappers and those that carry APNs secrets and Play
//! Integrity tokens, against a fake data centre.

mod common;

use common::*;
use tg_client::{Client, PeerId};
use tg_tl::{enums, functions, Serializable};

const ME: i64 = 1000;
/// Only the wrapped answers name this user.
const CY: i64 = 502;

fn is_wrapper(call: &Call) -> bool {
    call.is::<functions::InvokeAfterMsg<functions::users::GetUsers>>()
        || call.is::<functions::InvokeAfterMsgs<functions::users::GetUsers>>()
        || call.is::<functions::InvokeWithApnsSecret<functions::users::GetUsers>>()
        || call.is::<functions::InvokeWithGooglePlayIntegrity<functions::users::GetUsers>>()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        let inner = get_users().to_bytes();
        if is_wrapper(call) && call.query.ends_with(&inner) {
            vec![Action::Result(vec![fake_user(CY, CY * 7, "Cy", "cy")].to_bytes())]
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn wrapped(dc: &FakeDc) -> Vec<Vec<u8>> {
    dc.calls()
        .iter()
        .filter(|call| is_wrapper(call))
        .map(|call| call.query.clone())
        .collect()
}

fn get_users() -> functions::users::GetUsers {
    functions::users::GetUsers {
        id: vec![enums::InputUser::InputUserSelf],
    }
}

#[tokio::test]
async fn after_other_messages() {
    let dc = fake().await;
    let client = client(&dc).await;

    let users = client
        .invoke_after_msg(0x6000_0000_0000_0004, &get_users())
        .await
        .unwrap();
    assert_eq!(users.len(), 1);
    // The answer's users go into the cache.
    assert_eq!(client.cached_peer(PeerId::User(CY)).unwrap().access_hash, Some(CY * 7));
    client
        .invoke_after_msgs(&[0x6000_0000_0000_0008, 0x6000_0000_0000_000c], &get_users())
        .await
        .unwrap();
    client.invoke_after_msgs(&[], &get_users()).await.unwrap();
    assert_eq!(
        wrapped(&dc),
        [
            functions::InvokeAfterMsg {
                msg_id: 0x6000_0000_0000_0004,
                query: get_users(),
            }
            .to_bytes(),
            functions::InvokeAfterMsgs {
                msg_ids: vec![0x6000_0000_0000_0008, 0x6000_0000_0000_000c],
                query: get_users(),
            }
            .to_bytes(),
            functions::InvokeAfterMsgs {
                msg_ids: Vec::new(),
                query: get_users(),
            }
            .to_bytes(),
        ]
    );
}

#[tokio::test]
async fn with_apns_secrets_and_play_integrity_tokens() {
    let dc = fake().await;
    let client = client(&dc).await;

    client
        .invoke_with_apns_secret("nonce1", "secret1", &get_users())
        .await
        .unwrap();
    client
        .invoke_with_play_integrity("nonce2", "token2", &get_users())
        .await
        .unwrap();
    assert!(client.cached_peer(PeerId::User(CY)).is_some());
    assert_eq!(
        wrapped(&dc),
        [
            functions::InvokeWithApnsSecret {
                nonce: "nonce1".into(),
                secret: "secret1".into(),
                query: get_users(),
            }
            .to_bytes(),
            functions::InvokeWithGooglePlayIntegrity {
                nonce: "nonce2".into(),
                token: "token2".into(),
                query: get_users(),
            }
            .to_bytes(),
        ]
    );
}
