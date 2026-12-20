//! The two-step verification password, sessions and QR-code sign-in,
//! against fake data centres.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use tg_client::{Client, Error, PasswordSet, SignInError};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

/// The signed-in user, in an `auth.authorization`.
fn authorization() -> enums::auth::Authorization {
    let mut out = Vec::new();
    types::auth::Authorization::CONSTRUCTOR_ID.serialize(&mut out);
    0u32.serialize(&mut out);
    0xb1b8cc83u32.serialize(&mut out);
    // Itself, with a first name.
    ((1u32 << 10) | (1 << 1)).serialize(&mut out);
    0u32.serialize(&mut out);
    ME.serialize(&mut out);
    "Tester".serialize(&mut out);
    enums::auth::Authorization::from_bytes(&out).unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

/// What the account's server holds.
struct Account {
    password: PasswordServer,
    /// Settings that wait for the email to be confirmed.
    pending: Option<types::account::PasswordInputSettings>,
}

async fn password_dc(account: Arc<Mutex<Account>>) -> FakeDc {
    FakeDc::start(2, move |call| {
        let mut account = account.lock().unwrap();
        if call.is::<functions::account::GetPassword>() {
            result(account.password.password())
        } else if call.is::<functions::account::UpdatePasswordSettings>() {
            let request = functions::account::UpdatePasswordSettings::from_bytes(&call.query).unwrap();
            if let Err(name) = account.password.verify(&request.password) {
                return vec![Action::Error(400, name)];
            }
            let enums::account::PasswordInputSettings::PasswordInputSettings(settings) = request.new_settings;
            if settings.email.as_deref().is_some_and(|email| !email.is_empty()) {
                account.pending = Some(settings);
                return vec![Action::Error(400, "EMAIL_UNCONFIRMED_6")];
            }
            match account.password.update(&settings) {
                Ok(()) => vec![Action::Result(true.to_bytes())],
                Err(name) => vec![Action::Error(400, name)],
            }
        } else if call.is::<functions::account::ConfirmPasswordEmail>() {
            let request = functions::account::ConfirmPasswordEmail::from_bytes(&call.query).unwrap();
            if request.code != "123456" {
                return vec![Action::Error(400, "CODE_INVALID")];
            }
            let settings = account.pending.take().expect("an email to confirm");
            account.password.update(&settings).unwrap();
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::account::ResendPasswordEmail>()
            || call.is::<functions::account::CancelPasswordEmail>()
            || call.is::<functions::account::ResetAuthorization>()
            || call.is::<functions::auth::ResetAuthorizations>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::auth::RequestPasswordRecovery>() {
            result(enums::auth::PasswordRecovery::from(types::auth::PasswordRecovery {
                email_pattern: "a***@e*****.com".into(),
            }))
        } else if call.is::<functions::auth::RecoverPassword>() {
            account.password.has_password = false;
            result(authorization())
        } else if call.is::<functions::account::GetAuthorizations>() {
            let session = |hash: i64, current: bool, app: &str| -> enums::Authorization {
                types::Authorization {
                    current,
                    official_app: !current,
                    password_pending: false,
                    encrypted_requests_disabled: false,
                    call_requests_disabled: false,
                    unconfirmed: false,
                    sim_bind_primary: false,
                    hash,
                    device_model: "rig".into(),
                    platform: "linux".into(),
                    system_version: "6".into(),
                    api_id: 1,
                    app_name: app.into(),
                    app_version: "1.0".into(),
                    date_created: 1_600_000_000,
                    date_active: 1_700_000_000,
                    ip: "192.0.2.1".into(),
                    country: "Nowhere".into(),
                    region: "".into(),
                }
                .into()
            };
            result(enums::account::Authorizations::from(types::account::Authorizations {
                authorization_ttl_days: 180,
                authorizations: vec![session(0, true, "tg"), session(77, false, "Telegram Desktop")],
            }))
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

async fn client(dcs: &[(i32, &FakeDc)]) -> Client {
    let keys: Vec<i32> = dcs.iter().map(|(id, _)| *id).collect();
    let mut session = session(2, &keys);
    session.user_id = Some(ME);
    Client::connect(config(dcs), session).await.unwrap()
}

#[tokio::test]
async fn a_password_is_set_changed_and_removed() {
    let account = Arc::new(Mutex::new(Account {
        password: PasswordServer::none(),
        pending: None,
    }));
    let dc = password_dc(account.clone()).await;
    let client = client(&[(2, &dc)]).await;

    // Set with a recovery email, which has to be confirmed first.
    let set = client
        .enable_password("first secret", Some("the first"), Some("me@example.com"))
        .await
        .unwrap();
    assert_eq!(set, PasswordSet::EmailCodeSent { code_length: 6 });
    assert!(!account.lock().unwrap().password.has_password);
    client.resend_password_email().await.unwrap();
    assert!(client.confirm_password_email("000000").await.is_err());
    client.confirm_password_email("123456").await.unwrap();
    assert!(account.lock().unwrap().password.has_password);
    assert_eq!(account.lock().unwrap().password.hint.as_deref(), Some("the first"));
    // Turning it on again is refused before asking.
    assert!(client.enable_password("again", None, None).await.is_err());

    // Changing it takes a proof of the one set above: the verifier was right.
    let wrong = client
        .change_password("not it", "second secret", None)
        .await
        .unwrap_err();
    assert!(
        matches!(&wrong, Error::Rpc(error) if error.is("PASSWORD_HASH_INVALID")),
        "{wrong:?}"
    );
    let changed = client
        .change_password("first secret", "second secret", Some("the second"))
        .await
        .unwrap();
    assert_eq!(changed, PasswordSet::Done);
    assert_eq!(account.lock().unwrap().password.hint.as_deref(), Some("the second"));

    assert!(client.remove_password("first secret").await.is_err());
    client.remove_password("second secret").await.unwrap();
    assert!(!account.lock().unwrap().password.has_password);
    assert!(client.remove_password("second secret").await.is_err());

    // The wrong passwords were sent as proofs too; the last removal wasn't
    // sent, with no password left. The fake checked each new salt.
    let updates = requests::<functions::account::UpdatePasswordSettings>(&dc);
    assert_eq!(updates.len(), 5);
    // No password went out in plain text.
    for call in dc.calls() {
        for secret in ["first secret", "second secret"] {
            assert!(!call.query.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
}

#[tokio::test]
async fn a_forgotten_password_is_recovered_by_email() {
    let account = Arc::new(Mutex::new(Account {
        password: PasswordServer::new("lost"),
        pending: None,
    }));
    let dc = password_dc(account.clone()).await;
    let client = client(&[(2, &dc)]).await;
    assert_eq!(client.request_password_recovery().await.unwrap(), "a***@e*****.com");
    let user = client.recover_password("777").await.unwrap();
    assert!(matches!(user, enums::User::User(user) if user.id == ME));
    assert_eq!(requests::<functions::auth::RecoverPassword>(&dc)[0].code, "777");
    client.cancel_password_email().await.unwrap();
}

#[tokio::test]
async fn sessions_are_listed_and_ended() {
    let account = Arc::new(Mutex::new(Account {
        password: PasswordServer::none(),
        pending: None,
    }));
    let dc = password_dc(account).await;
    let client = client(&[(2, &dc)]).await;
    let sessions = client.sessions().await.unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].current);
    let other = &sessions[1];
    assert_eq!((other.hash, other.app_name.as_str()), (77, "Telegram Desktop"));
    assert_eq!(
        (other.created, other.active, other.ip.as_str()),
        (1_600_000_000, 1_700_000_000, "192.0.2.1")
    );
    assert!(other.official_app);
    client.end_session(other.hash).await.unwrap();
    client.end_other_sessions().await.unwrap();
    assert_eq!(requests::<functions::account::ResetAuthorization>(&dc)[0].hash, 77);
    assert_eq!(requests::<functions::auth::ResetAuthorizations>(&dc).len(), 1);
}

/// DC 2 hands out two codes, then says the account is on DC 4, which
/// takes the token in.
async fn qr_dcs(password_needed: bool) -> (FakeDc, FakeDc) {
    let mut exports = 0;
    let home = FakeDc::start(2, move |call| {
        assert!(
            call.is::<functions::auth::ExportLoginToken>(),
            "an unexpected request on DC 2"
        );
        let request = functions::auth::ExportLoginToken::from_bytes(&call.query).unwrap();
        assert_eq!((request.api_id, request.except_ids.as_slice()), (API_ID, &[55][..]));
        exports += 1;
        // The first code is given twice, then a new one.
        let code = |n: u8| -> enums::auth::LoginToken {
            types::auth::LoginToken {
                expires: 1_700_000_000 + i32::from(n) * 30,
                token: vec![0xfb, 0xff, n],
            }
            .into()
        };
        let answer: enums::auth::LoginToken = match exports {
            1 | 2 => code(1),
            3 => code(2),
            4 => types::auth::LoginTokenMigrateTo {
                dc_id: 4,
                token: b"moved".to_vec(),
            }
            .into(),
            _ => panic!("asked again after moving"),
        };
        result(answer)
    })
    .await;
    let other = FakeDc::start(4, move |call| {
        if password_needed && call.is::<functions::account::GetPassword>() {
            return result(PasswordServer::new("pw").password());
        }
        assert!(
            call.is::<functions::auth::ImportLoginToken>(),
            "an unexpected request on DC 4"
        );
        let request = functions::auth::ImportLoginToken::from_bytes(&call.query).unwrap();
        assert_eq!(request.token, b"moved");
        if password_needed {
            return vec![Action::Error(401, "SESSION_PASSWORD_NEEDED")];
        }
        result(enums::auth::LoginToken::from(types::auth::LoginTokenSuccess {
            authorization: authorization(),
        }))
    })
    .await;
    (home, other)
}

#[tokio::test]
async fn signing_in_by_qr_code_follows_the_account_to_its_data_centre() {
    let (home, other) = qr_dcs(false).await;
    let mut session = session(2, &[2, 4]);
    session.user_id = None;
    let client = Client::connect(config(&[(2, &home), (4, &other)]), session)
        .await
        .unwrap();

    let mut login = client.qr_login(&[55]).await.unwrap();
    assert_eq!(login.url(), "tg://login?token=-_8B");
    assert_eq!(login.expires(), 1_700_000_030);
    let mut shown = Vec::new();
    let user = login
        .wait(Duration::from_millis(10), |login| shown.push(login.url()))
        .await
        .unwrap();
    assert!(matches!(user, enums::User::User(user) if user.id == ME));
    assert_eq!(shown, ["tg://login?token=-_8C"]);
    assert_eq!(client.dc_id().await, 4);
    let session = client.session().await;
    assert_eq!((session.dc_id, session.user_id), (Some(4), Some(ME)));
}

#[tokio::test]
async fn a_qr_sign_in_can_need_the_password() {
    let (home, other) = qr_dcs(true).await;
    let client = Client::connect(config(&[(2, &home), (4, &other)]), session(2, &[2, 4]))
        .await
        .unwrap();
    let mut login = client.qr_login(&[55]).await.unwrap();
    assert!(login.check().await.unwrap().is_none());
    assert!(login.check().await.unwrap().is_none());
    let Err(SignInError::PasswordRequired(password)) = login.check().await else {
        panic!("no password asked for");
    };
    // Asked of the account's data centre, where the session now is.
    assert_eq!(password.hint(), Some("the usual"));
    assert_eq!(client.dc_id().await, 4);
}
