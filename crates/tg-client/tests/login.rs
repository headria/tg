//! Signing in and out, against the fake data centre.

mod common;

use std::sync::{Arc, Mutex};

use num_bigint::BigUint;

use common::*;
use tg_client::{Client, SignInError};
use tg_tl::{enums, functions, types, Cursor, Deserializable, Identifiable, Serializable};

const BOT_TOKEN: &str = "123456:test-token";
const PHONE: &str = "+999661234567";
const CODE_HASH: &str = "c0de-hash";
const CODE: &str = "12345";
const PASSWORD: &str = "hunter2";

/// A `user` with an id, a first name, and whether it is a bot and the session's own.
fn user(id: i64, bot: bool) -> Vec<u8> {
    const IS_SELF: u32 = 1 << 10;
    const BOT: u32 = 1 << 14;
    const FIRST_NAME: u32 = 1 << 1;
    let mut out = Vec::new();
    0xb1b8cc83u32.serialize(&mut out);
    (IS_SELF | FIRST_NAME | if bot { BOT } else { 0 }).serialize(&mut out);
    0u32.serialize(&mut out);
    id.serialize(&mut out);
    "Tester".serialize(&mut out);
    if bot {
        // `bot_info_version` comes with the bot flag.
        1i32.serialize(&mut out);
    }
    out
}

fn authorization(user: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    types::auth::Authorization::CONSTRUCTOR_ID.serialize(&mut out);
    0u32.serialize(&mut out);
    out.extend_from_slice(&user);
    out
}

/// Reads a request's fields, after its constructor id.
fn fields(call: &Call) -> Cursor<'_> {
    let mut cursor = Cursor::new(&call.query);
    u32::deserialize(&mut cursor).unwrap();
    cursor
}

fn updates_state() -> Vec<u8> {
    enums::updates::State::from(types::updates::State {
        pts: 1,
        qts: 0,
        date: 1_700_000_000,
        seq: 1,
        unread_count: 0,
    })
    .to_bytes()
}

/// Answers `updates.getState` once signed in, and with 401 before.
fn state_or_unregistered(signed_in: bool) -> Action {
    if signed_in {
        Action::Result(updates_state())
    } else {
        Action::Error(401, "AUTH_KEY_UNREGISTERED")
    }
}

/// Checks `auth.checkPassword`, as the server would.
fn check(server: &PasswordServer, call: &Call) -> Action {
    let input = enums::InputCheckPasswordSRP::deserialize(&mut fields(call)).unwrap();
    match server.verify(&input) {
        Ok(()) => Action::Result(authorization(user(1000, false))),
        Err(name) => Action::Error(400, name),
    }
}

#[tokio::test]
async fn a_bot_signs_in_with_its_token() {
    let signed_in = Arc::new(Mutex::new(false));
    let flag = signed_in.clone();
    let dc = FakeDc::start(2, move |call| {
        if call.is::<functions::updates::GetState>() {
            return vec![state_or_unregistered(*flag.lock().unwrap())];
        }
        assert!(call.is::<functions::auth::ImportBotAuthorization>());
        let mut fields = fields(call);
        assert_eq!(i32::deserialize(&mut fields).unwrap(), 0);
        assert_eq!(i32::deserialize(&mut fields).unwrap(), API_ID);
        assert_eq!(String::deserialize(&mut fields).unwrap(), "hash");
        if String::deserialize(&mut fields).unwrap() != BOT_TOKEN {
            return vec![Action::Error(401, "ACCESS_TOKEN_INVALID")];
        }
        *flag.lock().unwrap() = true;
        vec![Action::Result(authorization(user(42, true)))]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    assert!(!client.is_authorized().await.unwrap());

    let error = client.bot_sign_in("123456:wrong").await.unwrap_err();
    assert!(
        matches!(&error, tg_client::Error::Rpc(rpc) if rpc.is("ACCESS_TOKEN_INVALID")),
        "{error:?}"
    );

    let enums::User::User(bot) = client.bot_sign_in(BOT_TOKEN).await.unwrap() else {
        panic!("not a full user");
    };
    assert_eq!(
        (bot.id, bot.bot, bot.is_self, bot.first_name.as_deref()),
        (42, true, true, Some("Tester"))
    );
    assert!(client.is_authorized().await.unwrap());
    let session = client.session().await;
    assert_eq!((session.user_id, session.bot), (Some(42), true));
}

#[tokio::test]
async fn a_bot_on_another_data_centre_is_followed_there() {
    let dc2 = FakeDc::start(2, |_| vec![Action::Error(303, "USER_MIGRATE_4")]).await;
    let dc4 = FakeDc::start(4, |_| vec![Action::Result(authorization(user(42, true)))]).await;
    // A session that has no key for DC 4 yet would create one there; this
    // one has both, since the fake can't do the key exchange.
    let client = Client::connect(config(&[(2, &dc2), (4, &dc4)]), session(2, &[2, 4]))
        .await
        .unwrap();

    client.bot_sign_in(BOT_TOKEN).await.unwrap();
    let session = client.session().await;
    assert_eq!((session.dc_id, session.user_id), (Some(4), Some(42)));
    assert_eq!(dc4.calls().len(), 1);
}

/// A fake that sends a code for [`PHONE`] and signs in with [`CODE`], and
/// asks for a password if the account has one.
async fn user_dc(password: Option<Arc<Mutex<PasswordServer>>>) -> FakeDc {
    FakeDc::start(2, move |call| {
        if call.is::<functions::auth::SendCode>() {
            let mut fields = fields(call);
            assert_eq!(String::deserialize(&mut fields).unwrap(), PHONE);
            assert_eq!(i32::deserialize(&mut fields).unwrap(), API_ID);
            let sent: enums::auth::SentCode = types::auth::SentCode {
                r#type: types::auth::SentCodeTypeApp { length: 5 }.into(),
                phone_code_hash: CODE_HASH.into(),
                next_type: None,
                timeout: Some(60),
            }
            .into();
            vec![Action::Result(sent.to_bytes())]
        } else if call.is::<functions::auth::SignIn>() {
            let mut fields = fields(call);
            assert_eq!(u32::deserialize(&mut fields).unwrap(), 1, "only the code is set");
            assert_eq!(String::deserialize(&mut fields).unwrap(), PHONE);
            assert_eq!(String::deserialize(&mut fields).unwrap(), CODE_HASH);
            if String::deserialize(&mut fields).unwrap() != CODE {
                vec![Action::Error(400, "PHONE_CODE_INVALID")]
            } else if password.is_some() {
                vec![Action::Error(401, "SESSION_PASSWORD_NEEDED")]
            } else {
                vec![Action::Result(authorization(user(1000, false)))]
            }
        } else if call.is::<functions::account::GetPassword>() {
            vec![Action::Result(
                password.as_ref().unwrap().lock().unwrap().password().to_bytes(),
            )]
        } else if call.is::<functions::auth::CheckPassword>() {
            vec![check(&password.as_ref().unwrap().lock().unwrap(), call)]
        } else if call.is::<functions::auth::LogOut>() {
            let logged_out: enums::auth::LoggedOut = types::auth::LoggedOut {
                future_auth_token: None,
            }
            .into();
            vec![Action::Result(logged_out.to_bytes())]
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

#[tokio::test]
async fn a_user_signs_in_with_a_code() {
    let dc = user_dc(None).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let token = client.request_login_code(PHONE).await.unwrap();
    assert_eq!(token.phone(), PHONE);
    assert!(matches!(&token.sent_as, enums::auth::SentCodeType::App(app) if app.length == 5));
    assert_eq!(token.timeout, Some(60));

    let error = client.sign_in(&token, "54321").await.unwrap_err();
    assert!(matches!(error, SignInError::InvalidCode), "{error:?}");

    let enums::User::User(user) = client.sign_in(&token, CODE).await.unwrap() else {
        panic!("not a full user");
    };
    assert_eq!((user.id, user.bot), (1000, false));
    let session = client.session().await;
    assert_eq!((session.user_id, session.bot), (Some(1000), false));
}

#[tokio::test]
async fn a_user_with_a_password_proves_it_without_sending_it() {
    let server = Arc::new(Mutex::new(PasswordServer::new(PASSWORD)));
    let dc = user_dc(Some(server.clone())).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let token = client.request_login_code(PHONE).await.unwrap();
    let SignInError::PasswordRequired(password) = client.sign_in(&token, CODE).await.unwrap_err() else {
        panic!("no password asked for");
    };
    assert_eq!(password.hint(), Some("the usual"));

    let error = client.check_password(password.clone(), "hunter3").await.unwrap_err();
    assert!(matches!(error, SignInError::InvalidPassword), "{error:?}");
    let user = client.check_password(password, PASSWORD).await.unwrap();
    assert!(matches!(user, enums::User::User(user) if user.id == 1000));
    assert_eq!(client.session().await.user_id, Some(1000));

    // Nothing that the client sent holds the password.
    for call in dc.calls() {
        let found = call
            .query
            .windows(PASSWORD.len())
            .any(|window| window == PASSWORD.as_bytes());
        assert!(!found, "the password went out in plain text");
    }
}

#[tokio::test]
async fn stale_password_parameters_are_fetched_again() {
    let server = Arc::new(Mutex::new(PasswordServer::new(PASSWORD)));
    let dc = user_dc(Some(server.clone())).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let token = client.request_login_code(PHONE).await.unwrap();
    let SignInError::PasswordRequired(password) = client.sign_in(&token, CODE).await.unwrap_err() else {
        panic!("no password asked for");
    };
    // The server moves on before the user types the password.
    server.lock().unwrap().srp_id = 2;
    server.lock().unwrap().b = BigUint::from_bytes_be(&[0x6c; 256]);

    client.check_password(password, PASSWORD).await.unwrap();
    let calls = dc.calls();
    let fetched = calls
        .iter()
        .filter(|call| call.is::<functions::account::GetPassword>())
        .count();
    let checked = calls
        .iter()
        .filter(|call| call.is::<functions::auth::CheckPassword>())
        .count();
    assert_eq!((fetched, checked), (2, 2));
}

#[tokio::test]
async fn signing_out_forgets_the_keys() {
    let dc = user_dc(None).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    let token = client.request_login_code(PHONE).await.unwrap();
    client.sign_in(&token, CODE).await.unwrap();

    client.sign_out().await.unwrap();
    let session = client.session().await;
    assert!(session.auth_keys.is_empty());
    assert_eq!(session.user_id, None);
}

#[tokio::test]
async fn signing_in_wakes_a_wait_for_updates() {
    let signed_in = Arc::new(Mutex::new(false));
    let flag = signed_in.clone();
    let dc = FakeDc::start(2, move |call| {
        if call.is::<functions::updates::GetState>() {
            return vec![state_or_unregistered(*flag.lock().unwrap())];
        }
        assert!(call.is::<functions::auth::ImportBotAuthorization>());
        *flag.lock().unwrap() = true;
        vec![Action::Result(authorization(user(42, true)))]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    // Waiting before signing in: updates aren't followed yet.
    let waiting = tokio::spawn({
        let client = client.clone();
        async move { client.next_update().await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!dc.calls().iter().any(|call| call.is::<functions::updates::GetState>()));

    client.bot_sign_in(BOT_TOKEN).await.unwrap();
    // The wait starts following them at once, without an update to wake it.
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    waiting.abort();
}
