//! Signing in and out, against the fake data centre.

mod common;

use std::sync::{Arc, Mutex};

use num_bigint::BigUint;

use common::*;
use tg_client::{Client, SignInError};
use tg_crypto::{sha256, srp};
use tg_tl::{enums, functions, types, Cursor, Deserializable, Identifiable, Serializable};

const BOT_TOKEN: &str = "123456:test-token";
const PHONE: &str = "+999661234567";
const CODE_HASH: &str = "c0de-hash";
const CODE: &str = "12345";
const PASSWORD: &str = "hunter2";
const G: i32 = 3;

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

fn prime() -> Vec<u8> {
    let text = include_str!("../../tg-crypto/testdata/dh_test_prime.hex").trim();
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
        .collect()
}

fn pad(number: &BigUint) -> Vec<u8> {
    let bytes = number.to_bytes_be();
    let mut out = vec![0u8; 256 - bytes.len()];
    out.extend_from_slice(&bytes);
    out
}

/// The server's side of the password check. It knows only the verifier,
/// never the password.
struct PasswordServer {
    salt1: Vec<u8>,
    salt2: Vec<u8>,
    p: BigUint,
    verifier: BigUint,
    b: BigUint,
    srp_id: i64,
}

impl PasswordServer {
    fn new(password: &str) -> Self {
        let (salt1, salt2): (Vec<u8>, Vec<u8>) = ((1..=40).collect(), (50..82).collect());
        let hash = srp::password_hash(password.as_bytes(), &salt1, &salt2);
        let prime = prime();
        Self {
            verifier: BigUint::from_bytes_be(&srp::verifier(G, &prime, &hash)),
            p: BigUint::from_bytes_be(&prime),
            salt1,
            salt2,
            b: BigUint::from_bytes_be(&[0x5b; 256]),
            srp_id: 1,
        }
    }

    fn k(&self) -> BigUint {
        BigUint::from_bytes_be(&sha256(&[&pad(&self.p), &pad(&BigUint::from(G as u32))]))
    }

    fn g_b(&self) -> Vec<u8> {
        let g = BigUint::from(G as u32);
        pad(&((self.k() * &self.verifier + g.modpow(&self.b, &self.p)) % &self.p))
    }

    fn algo(&self) -> enums::PasswordKdfAlgo {
        types::PasswordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow {
            salt1: self.salt1.clone(),
            salt2: self.salt2.clone(),
            g: G,
            p: pad(&self.p),
        }
        .into()
    }

    /// The answer to `account.getPassword`.
    fn password(&self) -> Vec<u8> {
        enums::account::Password::from(types::account::Password {
            has_recovery: false,
            has_secure_values: false,
            has_password: true,
            current_algo: Some(self.algo()),
            srp_b: Some(self.g_b()),
            srp_id: Some(self.srp_id),
            hint: Some("the usual".into()),
            email_unconfirmed_pattern: None,
            new_algo: self.algo(),
            new_secure_algo: enums::SecurePasswordKdfAlgo::Unknown,
            secure_random: vec![1; 32],
            pending_reset_date: None,
            login_email_pattern: None,
        })
        .to_bytes()
    }

    /// Checks `auth.checkPassword`, as the server would.
    fn check(&self, call: &Call) -> Action {
        let enums::InputCheckPasswordSRP::InputCheckPasswordSRP(input) =
            enums::InputCheckPasswordSRP::deserialize(&mut fields(call)).unwrap()
        else {
            return Action::Error(400, "PASSWORD_HASH_INVALID");
        };
        if input.srp_id != self.srp_id {
            return Action::Error(400, "SRP_ID_INVALID");
        }
        let g_a = BigUint::from_bytes_be(&input.a);
        let g_b = self.g_b();
        let u = BigUint::from_bytes_be(&sha256(&[&pad(&g_a), &g_b]));
        let s_b = (&g_a * self.verifier.modpow(&u, &self.p)).modpow(&self.b, &self.p);
        let mut mixed = sha256(&[&pad(&self.p)]);
        for (mixed, byte) in mixed.iter_mut().zip(sha256(&[&pad(&BigUint::from(G as u32))])) {
            *mixed ^= byte;
        }
        let expected = sha256(&[
            &mixed,
            &sha256(&[&self.salt1]),
            &sha256(&[&self.salt2]),
            &pad(&g_a),
            &g_b,
            &sha256(&[&pad(&s_b)]),
        ]);
        if input.m1 == expected {
            Action::Result(authorization(user(1000, false)))
        } else {
            Action::Error(400, "PASSWORD_HASH_INVALID")
        }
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
            vec![Action::Result(password.as_ref().unwrap().lock().unwrap().password())]
        } else if call.is::<functions::auth::CheckPassword>() {
            vec![password.as_ref().unwrap().lock().unwrap().check(call)]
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
