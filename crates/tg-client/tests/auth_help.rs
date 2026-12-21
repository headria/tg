//! The rest of signing in, help and language packs, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, LangString, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn sent_code(hash: &str) -> enums::auth::SentCode {
    types::auth::SentCode {
        r#type: types::auth::SentCodeTypeSms { length: 5 }.into(),
        phone_code_hash: hash.into(),
        next_type: None,
        timeout: None,
    }
    .into()
}

fn authorization(user: i64) -> Vec<Action> {
    // auth.authorization with no flags, then the user.
    let mut bytes = Vec::new();
    0x2ea2c0d4u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    fake_user(user, user * 7, "Me", "me").serialize(&mut bytes);
    vec![Action::Result(bytes)]
}

fn colors(id: i32) -> enums::help::PeerColors {
    types::help::PeerColors {
        hash: 1,
        colors: vec![types::help::PeerColorOption {
            hidden: false,
            color_id: id,
            colors: None,
            dark_colors: None,
            channel_min_level: None,
            group_min_level: None,
        }
        .into()],
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::auth::AcceptLoginToken>() {
            result(enums::Authorization::from(types::Authorization {
                current: false,
                official_app: true,
                password_pending: false,
                encrypted_requests_disabled: false,
                call_requests_disabled: false,
                unconfirmed: false,
                sim_bind_primary: false,
                hash: 99,
                device_model: "Desktop".into(),
                platform: "linux".into(),
                system_version: "6".into(),
                api_id: 2040,
                app_name: "Telegram Desktop".into(),
                app_version: "5".into(),
                date_created: 1,
                date_active: 2,
                ip: "192.0.2.1".into(),
                country: "Nowhere".into(),
                region: String::new(),
            }))
        } else if call.is::<functions::auth::ImportWebTokenAuthorization>() {
            authorization(ME)
        } else if call.is::<functions::auth::CheckRecoveryPassword>() {
            let request = functions::auth::CheckRecoveryPassword::from_bytes(&call.query).unwrap();
            if request.code == "1111" {
                result(true)
            } else {
                vec![Action::Error(400, "PASSWORD_RECOVERY_CODE_INVALID")]
            }
        } else if call.is::<functions::auth::SendCode>() {
            result(sent_code("first"))
        } else if call.is::<functions::auth::ResetLoginEmail>() {
            result(sent_code("second"))
        } else if call.is::<functions::help::GetNearestDc>() {
            result(enums::NearestDc::from(types::NearestDc {
                country: "AE".into(),
                this_dc: 2,
                nearest_dc: 4,
            }))
        } else if call.is::<functions::help::GetAppUpdate>() {
            result(enums::help::AppUpdate::NoAppUpdate)
        } else if call.is::<functions::help::GetDeepLinkInfo>() {
            result(enums::help::DeepLinkInfo::from(types::help::DeepLinkInfo {
                update_app: true,
                message: "Update to open this".into(),
                entities: None,
            }))
        } else if call.is::<functions::help::GetCountriesList>() {
            result(enums::help::CountriesList::from(types::help::CountriesList {
                countries: vec![
                    types::help::Country {
                        hidden: false,
                        iso2: "AE".into(),
                        default_name: "United Arab Emirates".into(),
                        name: Some("Emirates".into()),
                        country_codes: vec![types::help::CountryCode {
                            country_code: "971".into(),
                            prefixes: None,
                            patterns: Some(vec!["XX XXX XXXX".into()]),
                        }
                        .into()],
                    }
                    .into(),
                    types::help::Country {
                        hidden: true,
                        iso2: "AQ".into(),
                        default_name: "Antarctica".into(),
                        name: None,
                        country_codes: Vec::new(),
                    }
                    .into(),
                ],
                hash: 1,
            }))
        } else if call.is::<functions::help::GetUserInfo>() {
            result(enums::help::UserInfo::Empty)
        } else if call.is::<functions::help::EditUserInfo>() {
            let request = functions::help::EditUserInfo::from_bytes(&call.query).unwrap();
            result(enums::help::UserInfo::from(types::help::UserInfo {
                message: request.message,
                entities: Vec::new(),
                author: "support".into(),
                date: 3,
            }))
        } else if call.is::<functions::help::GetPeerColors>() {
            result(colors(1))
        } else if call.is::<functions::help::GetPeerProfileColors>() {
            result(colors(2))
        } else if call.is::<functions::langpack::GetStrings>() || call.is::<functions::langpack::GetLangPack>() {
            let strings: Vec<enums::LangPackString> = vec![
                types::LangPackString {
                    key: "hi".into(),
                    value: "Hello".into(),
                }
                .into(),
                types::LangPackStringPluralized {
                    key: "n".into(),
                    zero_value: None,
                    one_value: Some("one".into()),
                    two_value: None,
                    few_value: None,
                    many_value: None,
                    other_value: "many".into(),
                }
                .into(),
                types::LangPackStringDeleted { key: "old".into() }.into(),
            ];
            if call.is::<functions::langpack::GetStrings>() {
                result(strings)
            } else {
                result(enums::LangPackDifference::from(types::LangPackDifference {
                    lang_code: "en".into(),
                    from_version: 0,
                    version: 3,
                    strings,
                }))
            }
        } else if call.is::<functions::help::DismissSuggestion>() || call.is::<functions::help::HidePromoData>() {
            result(true)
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
    session.peers = vec![CachedPeer {
        id: PeerId::User(ADA),
        kind: PeerKind::User,
        access_hash: Some(ADA * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn sign_in_extras() {
    let dc = fake().await;
    let client = client(&dc).await;

    let token = tg_client::login_token_of("tg://login?token=Zm9v").unwrap();
    let session = client.accept_login_token(&token).await.unwrap();
    assert_eq!((session.hash, session.app_name.as_str()), (99, "Telegram Desktop"));
    assert_eq!(requests::<functions::auth::AcceptLoginToken>(&dc)[0].token, b"foo");

    let user = client.import_web_token("web").await.unwrap();
    assert!(matches!(user, enums::User::User(ref user) if user.id == ME));
    let imported = &requests::<functions::auth::ImportWebTokenAuthorization>(&dc)[0];
    assert_eq!(
        (imported.api_hash.as_str(), imported.web_auth_token.as_str()),
        ("hash", "web")
    );

    assert!(client.check_recovery_code("1111").await.unwrap());
    assert!(!client.check_recovery_code("2222").await.unwrap());

    let login = client.request_login_code("+15550001").await.unwrap();
    let again = client.reset_login_email(&login).await.unwrap();
    assert_eq!(again.phone(), "+15550001");
    let reset = &requests::<functions::auth::ResetLoginEmail>(&dc)[0];
    assert_eq!(
        (reset.phone_number.as_str(), reset.phone_code_hash.as_str()),
        ("+15550001", "first")
    );
}

#[tokio::test]
async fn help_and_languages() {
    let dc = fake().await;
    let client = client(&dc).await;

    let nearest = client.nearest_dc().await.unwrap();
    assert_eq!(
        (nearest.country.as_str(), nearest.this_dc, nearest.nearest_dc),
        ("AE", 2, 4)
    );
    assert_eq!(client.app_update("store").await.unwrap(), None);

    let info = client.deep_link_info("tg://weird?x=1").await.unwrap().unwrap();
    assert!(info.update_app);
    assert_eq!(requests::<functions::help::GetDeepLinkInfo>(&dc)[0].path, "weird?x=1");

    let countries = client.countries("en").await.unwrap();
    assert_eq!(
        countries
            .iter()
            .map(|c| (c.iso2.as_str(), c.name.as_str(), c.hidden))
            .collect::<Vec<_>>(),
        [("AE", "Emirates", false), ("AQ", "Antarctica", true)]
    );
    assert_eq!(
        countries[0].codes,
        [("971".to_owned(), Vec::new(), vec!["XX XXX XXXX".to_owned()])]
    );

    assert_eq!(client.user_note(PeerId::User(ADA)).await.unwrap(), None);
    let note = client
        .set_user_note(PeerId::User(ADA), "VIP", Vec::new())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((note.message.as_str(), note.author.as_str()), ("VIP", "support"));

    client.dismiss_suggestion(None, "VALIDATE_PHONE_NUMBER").await.unwrap();
    client.dismiss_suggestion(Some(PeerId::User(ADA)), "X").await.unwrap();
    let dismissed = requests::<functions::help::DismissSuggestion>(&dc);
    assert_eq!(dismissed[0].peer, enums::InputPeer::Empty);
    assert_eq!(
        dismissed[1].peer,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );

    let names = client.peer_colors(false).await.unwrap();
    let profiles = client.peer_colors(true).await.unwrap();
    let id = |colors: &[enums::help::PeerColorOption]| match &colors[0] {
        enums::help::PeerColorOption::PeerColorOption(option) => option.color_id,
    };
    assert_eq!((id(&names), id(&profiles)), (1, 2));

    let strings = client.lang_strings("android", "en", &["hi", "n", "old"]).await.unwrap();
    assert_eq!(
        strings[0],
        LangString::Plain {
            key: "hi".into(),
            value: "Hello".into()
        }
    );
    assert!(matches!(&strings[1], LangString::Plural { one: Some(one), other, .. } if one == "one" && other == "many"));
    assert_eq!(strings[2], LangString::Deleted { key: "old".into() });
    let pack = client.lang_pack("android", "en").await.unwrap();
    assert_eq!((pack.language.as_str(), pack.version, pack.strings.len()), ("en", 3, 3));
}
