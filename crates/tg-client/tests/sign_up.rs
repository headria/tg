//! Signing up, codes sent again, a new phone number, the terms of service
//! and the app config, against a fake data centre.

mod common;

use common::*;
use tg_client::{Client, Json, SignInError};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const PHONE: &str = "+999661234567";
const NEW_PHONE: &str = "+999667654321";

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn sent(hash: &str, r#type: enums::auth::SentCodeType) -> Vec<Action> {
    result(enums::auth::SentCode::from(types::auth::SentCode {
        r#type,
        phone_code_hash: hash.into(),
        next_type: Some(enums::auth::CodeType::Sms),
        timeout: Some(30),
    }))
}

fn terms(id: &str) -> enums::help::TermsOfService {
    types::help::TermsOfService {
        popup: true,
        id: types::DataJSON { data: id.into() }.into(),
        text: "Be nice".into(),
        entities: vec![types::MessageEntityBold { offset: 3, length: 4 }.into()],
        min_age_confirm: Some(16),
    }
    .into()
}

fn authorization() -> Vec<Action> {
    let mut out = Vec::new();
    types::auth::Authorization::CONSTRUCTOR_ID.serialize(&mut out);
    0u32.serialize(&mut out);
    fake_user(1000, 1, "Ada", "").serialize(&mut out);
    vec![Action::Result(out)]
}

async fn fake() -> FakeDc {
    let mut terms_asked = 0;
    FakeDc::start(2, move |call| {
        if call.is::<functions::updates::GetState>() {
            result(enums::updates::State::from(types::updates::State {
                pts: 1,
                qts: 0,
                date: 1,
                seq: 1,
                unread_count: 0,
            }))
        } else if call.is::<functions::auth::SendCode>() {
            sent("first", types::auth::SentCodeTypeApp { length: 5 }.into())
        } else if call.is::<functions::auth::ResendCode>() {
            sent("second", types::auth::SentCodeTypeSms { length: 6 }.into())
        } else if call.is::<functions::account::SendChangePhoneCode>() {
            sent("change", types::auth::SentCodeTypeSms { length: 5 }.into())
        } else if call.is::<functions::auth::CancelCode>() || call.is::<functions::help::AcceptTermsOfService>() {
            result(true)
        } else if call.is::<functions::auth::SignIn>() {
            let request = functions::auth::SignIn::from_bytes(&call.query).unwrap();
            match request.phone_code.as_deref() {
                Some("11111") => result(enums::auth::Authorization::from(
                    types::auth::AuthorizationSignUpRequired {
                        terms_of_service: Some(terms("v1")),
                    },
                )),
                _ => vec![Action::Error(400, "PHONE_NUMBER_UNOCCUPIED")],
            }
        } else if call.is::<functions::auth::SignUp>() {
            authorization()
        } else if call.is::<functions::help::GetTermsOfServiceUpdate>() {
            terms_asked += 1;
            if terms_asked > 1 {
                return result(enums::help::TermsOfServiceUpdate::from(
                    types::help::TermsOfServiceUpdateEmpty { expires: 9 },
                ));
            }
            result(enums::help::TermsOfServiceUpdate::from(
                types::help::TermsOfServiceUpdate {
                    expires: 9,
                    terms_of_service: terms("v2"),
                },
            ))
        } else if call.is::<functions::account::ChangePhone>() {
            result(fake_user(1000, 1, "Ada", "ada"))
        } else if call.is::<functions::help::GetAppConfig>() {
            let entry = |key: &str, value: enums::JSONValue| -> enums::JSONObjectValue {
                types::JsonObjectValue { key: key.into(), value }.into()
            };
            result(enums::help::AppConfig::from(types::help::AppConfig {
                hash: 7,
                config: types::JsonObject {
                    value: vec![
                        entry(
                            "caption_length_limit_default",
                            types::JsonNumber { value: 1024.0 }.into(),
                        ),
                        entry("premium_purchase_blocked", types::JsonBool { value: false }.into()),
                        entry(
                            "emojies_send_dice",
                            types::JsonArray {
                                value: vec![types::JsonString { value: "🎲".into() }.into()],
                            }
                            .into(),
                        ),
                        entry("nothing", enums::JSONValue::JsonNull),
                        entry(
                            "nested",
                            types::JsonObject {
                                value: vec![entry("x", types::JsonNumber { value: 0.25 }.into())],
                            }
                            .into(),
                        ),
                    ],
                }
                .into(),
            }))
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn a_new_number_signs_up_and_agrees_to_the_terms() {
    let dc = fake().await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let first = client.request_login_code(PHONE).await.unwrap();
    let token = client.resend_login_code(&first).await.unwrap();
    assert!(matches!(&token.sent_as, enums::auth::SentCodeType::Sms(sms) if sms.length == 6));
    assert_eq!((token.phone(), token.timeout), (PHONE, Some(30)));
    assert_eq!(token.next_type, Some(enums::auth::CodeType::Sms));
    let resent = &requests::<functions::auth::ResendCode>(&dc)[0];
    assert_eq!(
        (
            resent.phone_number.as_str(),
            resent.phone_code_hash.as_str(),
            &resent.reason
        ),
        (PHONE, "first", &None)
    );

    // Without terms, as when the server only says so in an error.
    let Err(SignInError::SignUpRequired(bare)) = client.sign_in(&token, "22222").await else {
        panic!("no sign-up asked for")
    };
    assert_eq!((bare.phone(), &bare.terms), (PHONE, &None));

    let Err(SignInError::SignUpRequired(sign_up)) = client.sign_in(&token, "11111").await else {
        panic!("no sign-up asked for")
    };
    let terms = sign_up.terms.clone().unwrap();
    assert_eq!(
        (terms.id.as_str(), terms.text.as_str(), terms.popup, terms.min_age),
        ("v1", "Be nice", true, Some(16))
    );
    assert_eq!(
        terms.entities,
        [types::MessageEntityBold { offset: 3, length: 4 }.into()]
    );
    assert_eq!(requests::<functions::auth::SignIn>(&dc)[1].phone_code_hash, "second");

    client.sign_up(&bare, "Ada", "").await.unwrap();
    assert!(
        requests::<functions::help::AcceptTermsOfService>(&dc).is_empty(),
        "no terms to agree to"
    );
    let enums::User::User(user) = client.sign_up(&sign_up, "Ada", "Lovelace").await.unwrap() else {
        panic!("not a full user")
    };
    assert_eq!(user.id, 1000);
    assert_eq!(client.session().await.user_id, Some(1000));
    let signed_up = &requests::<functions::auth::SignUp>(&dc)[1];
    assert_eq!(
        (
            signed_up.phone_number.as_str(),
            signed_up.phone_code_hash.as_str(),
            signed_up.first_name.as_str(),
            signed_up.last_name.as_str(),
            signed_up.no_joined_notifications
        ),
        (PHONE, "second", "Ada", "Lovelace", false)
    );
    let accepted = requests::<functions::help::AcceptTermsOfService>(&dc);
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].id, types::DataJSON { data: "v1".into() }.into());

    client.cancel_login_code(&first).await.unwrap();
    let cancelled = &requests::<functions::auth::CancelCode>(&dc)[0];
    assert_eq!(
        (cancelled.phone_number.as_str(), cancelled.phone_code_hash.as_str()),
        (PHONE, "first")
    );

    let update = client.terms_of_service_update().await.unwrap().unwrap();
    assert_eq!(update.id, "v2");
    client.accept_terms_of_service(&update.id).await.unwrap();
    assert_eq!(client.terms_of_service_update().await.unwrap(), None, "agreed to");
    assert_eq!(
        requests::<functions::help::AcceptTermsOfService>(&dc)[1].id,
        types::DataJSON { data: "v2".into() }.into()
    );
}

#[tokio::test]
async fn the_phone_number_changes_and_the_config_is_read() {
    let dc = fake().await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let token = client.request_phone_change_code(NEW_PHONE).await.unwrap();
    assert_eq!(token.phone(), NEW_PHONE);
    assert!(matches!(&token.sent_as, enums::auth::SentCodeType::Sms(sms) if sms.length == 5));
    assert_eq!(
        requests::<functions::account::SendChangePhoneCode>(&dc)[0].phone_number,
        NEW_PHONE
    );
    let enums::User::User(user) = client.change_phone(&token, "33333").await.unwrap() else {
        panic!("not a full user")
    };
    assert_eq!(user.id, 1000);
    let changed = &requests::<functions::account::ChangePhone>(&dc)[0];
    assert_eq!(
        (
            changed.phone_number.as_str(),
            changed.phone_code_hash.as_str(),
            changed.phone_code.as_str()
        ),
        (NEW_PHONE, "change", "33333")
    );

    let config = client.app_config().await.unwrap();
    assert_eq!(
        config.get("caption_length_limit_default").and_then(Json::as_i64),
        Some(1024)
    );
    assert_eq!(
        config.get("premium_purchase_blocked").and_then(Json::as_bool),
        Some(false)
    );
    assert_eq!(
        config
            .get("nested")
            .and_then(|nested| nested.get("x"))
            .and_then(Json::as_f64),
        Some(0.25)
    );
    assert_eq!(
        config.to_string(),
        r#"{"caption_length_limit_default":1024,"premium_purchase_blocked":false,"emojies_send_dice":["🎲"],"nothing":null,"nested":{"x":0.25}}"#
    );
    assert_eq!(requests::<functions::help::GetAppConfig>(&dc)[0].hash, 0);
}
