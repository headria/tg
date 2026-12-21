//! Signing in by asking, as Kurigram's `start` does.

mod common;

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

use common::*;
use tg_client::{Client, LoginToken, SignInPrompt, TermsOfService};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, Serializable};

const PHONE: &str = "+999661234567";
const NO_ACCOUNT: &str = "+999660000000";
const CODE: &str = "12345";
const EXPIRED: &str = "00000";
const PASSWORD: &str = "hunter2";
const TOKEN: &str = "123456:right";

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn authorization(id: i64) -> Vec<Action> {
    let mut out = Vec::new();
    types::auth::Authorization::CONSTRUCTOR_ID.serialize(&mut out);
    0u32.serialize(&mut out);
    fake_user(id, 1, "Ada", "").serialize(&mut out);
    vec![Action::Result(out)]
}

/// A data centre where `PHONE` has an account (with a password if one is
/// given), `NO_ACCOUNT` has none, and `TOKEN` is a bot's.
async fn fake(password: Option<PasswordServer>) -> FakeDc {
    let password = password.map(|server| Arc::new(Mutex::new(server)));
    let mut signed_in = false;
    FakeDc::start(2, move |call| {
        let query = &call.query;
        if call.is::<functions::updates::GetState>() {
            if !signed_in {
                return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
            }
            result(enums::updates::State::from(types::updates::State {
                pts: 1,
                qts: 0,
                date: 1,
                seq: 1,
                unread_count: 0,
            }))
        } else if call.is::<functions::users::GetUsers>() {
            result(vec![fake_user(1000, 1, "Ada", "")])
        } else if call.is::<functions::auth::ImportBotAuthorization>() {
            let request = functions::auth::ImportBotAuthorization::from_bytes(query).unwrap();
            if request.bot_auth_token != TOKEN {
                return vec![Action::Error(401, "ACCESS_TOKEN_INVALID")];
            }
            signed_in = true;
            authorization(42)
        } else if call.is::<functions::auth::SendCode>() {
            let request = functions::auth::SendCode::from_bytes(query).unwrap();
            if request.phone_number != PHONE && request.phone_number != NO_ACCOUNT {
                return vec![Action::Error(400, "PHONE_NUMBER_INVALID")];
            }
            result(enums::auth::SentCode::from(types::auth::SentCode {
                r#type: types::auth::SentCodeTypeApp { length: 5 }.into(),
                phone_code_hash: request.phone_number,
                next_type: None,
                timeout: None,
            }))
        } else if call.is::<functions::auth::SignIn>() {
            let request = functions::auth::SignIn::from_bytes(query).unwrap();
            match request.phone_code.as_deref() {
                Some(EXPIRED) => vec![Action::Error(400, "PHONE_CODE_EXPIRED")],
                Some(CODE) if request.phone_number == NO_ACCOUNT => result(enums::auth::Authorization::from(
                    types::auth::AuthorizationSignUpRequired { terms_of_service: None },
                )),
                Some(CODE) if password.is_some() => vec![Action::Error(401, "SESSION_PASSWORD_NEEDED")],
                Some(CODE) => {
                    signed_in = true;
                    authorization(1000)
                }
                _ => vec![Action::Error(400, "PHONE_CODE_INVALID")],
            }
        } else if call.is::<functions::account::GetPassword>() {
            vec![Action::Result(
                password.as_ref().unwrap().lock().unwrap().password().to_bytes(),
            )]
        } else if call.is::<functions::auth::CheckPassword>() {
            let input = enums::InputCheckPasswordSRP::from_bytes(&query[4..]).unwrap();
            match password.as_ref().unwrap().lock().unwrap().verify(&input) {
                Ok(()) => {
                    signed_in = true;
                    authorization(1000)
                }
                Err(name) => vec![Action::Error(400, name)],
            }
        } else if call.is::<functions::auth::SignUp>() {
            let request = functions::auth::SignUp::from_bytes(query).unwrap();
            assert_eq!((request.first_name.as_str(), request.last_name.as_str()), ("Ada", "L"));
            signed_in = true;
            authorization(2000)
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

/// Answers in order, and keeps what it was asked and told.
#[derive(Default)]
struct Script {
    answers: VecDeque<&'static str>,
    asked: Vec<String>,
    told: Vec<String>,
    name: Option<(String, String)>,
}

impl Script {
    fn new(answers: &[&'static str]) -> Self {
        Self {
            answers: answers.iter().copied().collect(),
            ..Self::default()
        }
    }

    fn next(&mut self, what: String) -> io::Result<String> {
        self.asked.push(what);
        self.answers
            .pop_front()
            .map(str::to_owned)
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no more answers"))
    }
}

impl SignInPrompt for Script {
    async fn phone_or_token(&mut self) -> io::Result<String> {
        self.next("phone".into())
    }
    async fn code(&mut self, sent: &LoginToken) -> io::Result<String> {
        self.next(format!("code for {}", sent.phone()))
    }
    async fn password(&mut self, hint: Option<&str>) -> io::Result<String> {
        self.next(format!("password ({})", hint.unwrap_or("-")))
    }
    async fn sign_up(&mut self, terms: Option<&TermsOfService>) -> io::Result<Option<(String, String)>> {
        self.asked.push(format!("sign up ({})", terms.is_some()));
        Ok(self.name.clone())
    }
    async fn wrong(&mut self, why: &str) {
        self.told.push(why.to_owned());
    }
}

async fn client(dc: &FakeDc) -> Client {
    Client::connect(config(&[(2, dc)]), session(2, &[2])).await.unwrap()
}

fn id(user: &enums::User) -> i64 {
    match user {
        enums::User::User(user) => user.id,
        enums::User::Empty(user) => user.id,
    }
}

#[tokio::test]
async fn a_user_is_asked_for_the_code_and_password_until_they_are_right() {
    let dc = fake(Some(PasswordServer::new(PASSWORD))).await;
    let client = client(&dc).await;
    let mut script = Script::new(&["", "+1", PHONE, "54321", " 12345 ", "hunter3", PASSWORD]);
    let user = client.start(&mut script).await.unwrap();
    assert_eq!(id(&user), 1000);
    assert_eq!(
        script.asked,
        [
            "phone",
            "phone",
            "phone",
            "code for +999661234567",
            "code for +999661234567",
            "password (the usual)",
            "password (the usual)",
        ]
    );
    assert_eq!(script.told.len(), 3);
    assert!(script.told[0].contains("PHONE_NUMBER_INVALID"), "{:?}", script.told);
    assert_eq!(script.told[1..], ["The code is wrong.", "The password is wrong."]);
    assert_eq!(client.session().await.user_id, Some(1000));

    // Signed in, nothing is asked.
    let mut silent = Script::new(&[]);
    assert_eq!(id(&client.start(&mut silent).await.unwrap()), 1000);
    assert!(silent.asked.is_empty());
}

#[tokio::test]
async fn an_expired_code_starts_over() {
    let dc = fake(None).await;
    let client = client(&dc).await;
    let mut script = Script::new(&[PHONE, EXPIRED, PHONE, CODE]);
    client.start(&mut script).await.unwrap();
    assert_eq!(script.told, ["The code has expired."]);
    assert_eq!(script.asked.len(), 4);
}

#[tokio::test]
async fn a_bot_signs_in_with_its_token() {
    let dc = fake(None).await;
    let client = client(&dc).await;
    let mut script = Script::new(&["123456:wrong", TOKEN]);
    assert_eq!(id(&client.start(&mut script).await.unwrap()), 42);
    assert_eq!(script.told.len(), 1);
    assert!(script.told[0].contains("ACCESS_TOKEN_INVALID"));
    assert_eq!(client.session().await.user_id, Some(42));
}

#[tokio::test]
async fn a_number_without_an_account_gets_one_if_wanted() {
    let dc = fake(None).await;
    let client = client(&dc).await;
    let mut script = Script::new(&[NO_ACCOUNT, CODE]);
    script.name = Some(("Ada".into(), "L".into()));
    assert_eq!(id(&client.start(&mut script).await.unwrap()), 2000);
    assert_eq!(script.asked.last().unwrap(), "sign up (false)");

    let dc = fake(None).await;
    let client = self::client(&dc).await;
    let mut script = Script::new(&[NO_ACCOUNT, CODE]);
    let error = client.start(&mut script).await.unwrap_err();
    assert!(matches!(error, tg_client::Error::Unexpected(_)), "{error:?}");

    // Out of answers: the prompt's error.
    let mut script = Script::new(&[PHONE]);
    let error = client.start(&mut script).await.unwrap_err();
    assert!(
        matches!(&error, tg_client::Error::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof),
        "{error:?}"
    );
}
