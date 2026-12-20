//! Account settings and security, against a fake data centre.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::password::PasswordServer;
use common::*;
use tg_client::{
    AutoSaveScope, CachedPeer, Client, DownloadPreset, EmailProof, EmailPurpose, EmailVerified, EmojiListKind,
    PasswordReset, PeerId, PeerKind, ReportReason, SessionSettings,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const BOT: i64 = 600;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn theme(id: i64, slug: &str) -> enums::Theme {
    types::Theme {
        creator: true,
        r#default: false,
        for_chat: false,
        id,
        access_hash: id * 3,
        slug: slug.into(),
        title: format!("{slug} title"),
        document: None,
        settings: None,
        emoticon: None,
        installs_count: Some(2),
    }
    .into()
}

fn document(id: i64) -> types::Document {
    types::Document {
        id,
        access_hash: id * 5,
        file_reference: vec![id as u8],
        date: 1,
        mime_type: "audio/ogg".into(),
        size: 10,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes: Vec::new(),
    }
}

fn paper(id: i64) -> enums::WallPaper {
    types::WallPaper {
        id,
        creator: false,
        r#default: false,
        pattern: false,
        dark: false,
        access_hash: id * 11,
        slug: format!("bg{id}"),
        document: types::DocumentEmpty { id: 1 }.into(),
        settings: None,
    }
    .into()
}

fn no_file(id: i64) -> enums::WallPaper {
    types::WallPaperNoFile {
        id,
        r#default: true,
        dark: false,
        settings: None,
    }
    .into()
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

fn no_updates() -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }
    .into()
}

fn download_settings(photo_size_max: i32) -> enums::AutoDownloadSettings {
    types::AutoDownloadSettings {
        disabled: false,
        video_preload_large: false,
        audio_preload_next: false,
        phonecalls_less_data: false,
        stories_preload: false,
        photo_size_max,
        video_size_max: 0,
        file_size_max: 0,
        video_upload_maxbitrate: 0,
        small_queue_active_operations_max: 1,
        large_queue_active_operations_max: 1,
    }
    .into()
}

fn save_settings() -> types::AutoSaveSettings {
    types::AutoSaveSettings {
        photos: true,
        videos: false,
        video_max_size: None,
    }
}

fn browser(open_external: bool) -> enums::account::WebBrowserSettings {
    types::account::WebBrowserSettings {
        open_external_browser: open_external,
        display_close_button: true,
        external_exceptions: vec![types::WebDomainException {
            domain: "example.com".into(),
            url: "https://example.com".into(),
            title: "Example".into(),
            favicon: None,
        }
        .into()],
        inapp_exceptions: Vec::new(),
        hash: 1,
    }
    .into()
}

async fn fake(password: Arc<PasswordServer>, resets: Arc<AtomicUsize>) -> FakeDc {
    FakeDc::start(2, move |call| {
        if call.is::<functions::account::GetThemes>() {
            result(enums::account::Themes::from(types::account::Themes {
                hash: 1,
                themes: vec![theme(7, "night"), theme(8, "day")],
            }))
        } else if call.is::<functions::account::GetChatThemes>() {
            result(enums::account::Themes::NotModified)
        } else if call.is::<functions::account::GetUniqueGiftChatThemes>() {
            let request = functions::account::GetUniqueGiftChatThemes::from_bytes(&call.query).unwrap();
            result(enums::account::ChatThemes::from(types::account::ChatThemes {
                hash: 1,
                themes: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
                next_offset: Some(if request.offset.is_empty() { "2" } else { "" }.into()),
            }))
        } else if call.is::<functions::account::GetTheme>() {
            let request = functions::account::GetTheme::from_bytes(&call.query).unwrap();
            let enums::InputTheme::Slug(slug) = request.theme else {
                panic!("a theme by id");
            };
            result(theme(9, &slug.slug))
        } else if call.is::<functions::account::CreateTheme>() {
            let request = functions::account::CreateTheme::from_bytes(&call.query).unwrap();
            result(theme(10, &request.slug))
        } else if call.is::<functions::account::GetWallPapers>() {
            result(enums::account::WallPapers::from(types::account::WallPapers {
                hash: 1,
                wallpapers: vec![paper(20), no_file(21)],
            }))
        } else if call.is::<functions::account::GetMultiWallPapers>() {
            result(vec![paper(20)])
        } else if call.is::<functions::account::GetAutoDownloadSettings>() {
            result(enums::account::AutoDownloadSettings::from(
                types::account::AutoDownloadSettings {
                    low: download_settings(1),
                    medium: download_settings(2),
                    high: download_settings(3),
                },
            ))
        } else if call.is::<functions::account::GetContentSettings>() {
            result(enums::account::ContentSettings::from(types::account::ContentSettings {
                sensitive_enabled: true,
                sensitive_can_change: false,
            }))
        } else if call.is::<functions::account::GetContactSignUpNotification>() {
            result(true)
        } else if call.is::<functions::account::GetSavedRingtones>() {
            result(enums::account::SavedRingtones::from(types::account::SavedRingtones {
                hash: 1,
                ringtones: vec![document(30).into(), types::DocumentEmpty { id: 31 }.into()],
            }))
        } else if call.is::<functions::account::SaveRingtone>() {
            let request = functions::account::SaveRingtone::from_bytes(&call.query).unwrap();
            if request.unsave {
                result(enums::account::SavedRingtone::SavedRingtone)
            } else {
                result(enums::account::SavedRingtone::from(
                    types::account::SavedRingtoneConverted {
                        document: document(32).into(),
                    },
                ))
            }
        } else if call.is::<functions::account::GetWebAuthorizations>() {
            result(enums::account::WebAuthorizations::from(
                types::account::WebAuthorizations {
                    authorizations: vec![types::WebAuthorization {
                        hash: 40,
                        bot_id: BOT,
                        domain: "example.com".into(),
                        browser: "Firefox".into(),
                        platform: "Linux".into(),
                        date_created: 1,
                        date_active: 2,
                        ip: "192.0.2.1".into(),
                        region: "Nowhere".into(),
                    }
                    .into()],
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::account::GetWebBrowserSettings>()
            || call.is::<functions::account::DeleteWebBrowserSettingsExceptions>()
        {
            result(browser(false))
        } else if call.is::<functions::account::UpdateWebBrowserSettings>() {
            let request = functions::account::UpdateWebBrowserSettings::from_bytes(&call.query).unwrap();
            result(browser(request.open_external_browser))
        } else if call.is::<functions::account::GetDefaultBackgroundEmojis>() {
            result(enums::EmojiList::from(types::EmojiList {
                hash: 1,
                document_id: vec![1],
            }))
        } else if call.is::<functions::account::GetDefaultGroupPhotoEmojis>() {
            result(enums::EmojiList::from(types::EmojiList {
                hash: 1,
                document_id: vec![2],
            }))
        } else if call.is::<functions::account::GetDefaultProfilePhotoEmojis>() {
            result(enums::EmojiList::from(types::EmojiList {
                hash: 1,
                document_id: vec![3],
            }))
        } else if call.is::<functions::account::GetChannelRestrictedStatusEmojis>() {
            result(enums::EmojiList::NotModified)
        } else if call.is::<functions::account::ResetPassword>() {
            match resets.fetch_add(1, Ordering::SeqCst) {
                0 => result(enums::account::ResetPasswordResult::from(
                    types::account::ResetPasswordRequestedWait { until_date: 50 },
                )),
                1 => result(enums::account::ResetPasswordResult::from(
                    types::account::ResetPasswordFailedWait { retry_date: 60 },
                )),
                _ => result(enums::account::ResetPasswordResult::ResetPasswordOk),
            }
        } else if call.is::<functions::account::GetPassword>() {
            result(password.password())
        } else if call.is::<functions::account::GetPasswordSettings>() {
            let request = functions::account::GetPasswordSettings::from_bytes(&call.query).unwrap();
            if let Err(name) = password.verify(&request.password) {
                return vec![Action::Error(400, name)];
            }
            result(enums::account::PasswordSettings::from(
                types::account::PasswordSettings {
                    email: Some("ada@example.com".into()),
                    secure_settings: None,
                },
            ))
        } else if call.is::<functions::account::DeleteAccount>() {
            let request = functions::account::DeleteAccount::from_bytes(&call.query).unwrap();
            match &request.password {
                Some(proof) => match password.verify(proof) {
                    Ok(()) => result(true),
                    Err(name) => vec![Action::Error(400, name)],
                },
                None => result(true),
            }
        } else if call.is::<functions::account::SendVerifyPhoneCode>() {
            result(sent_code("phone-hash"))
        } else if call.is::<functions::account::SendConfirmPhoneCode>() {
            result(sent_code("confirm-hash"))
        } else if call.is::<functions::account::SendVerifyEmailCode>() {
            result(enums::account::SentEmailCode::from(types::account::SentEmailCode {
                email_pattern: "a**@e******.com".into(),
                length: 6,
            }))
        } else if call.is::<functions::account::VerifyEmail>() {
            let request = functions::account::VerifyEmail::from_bytes(&call.query).unwrap();
            match request.purpose {
                enums::EmailVerifyPurpose::LoginSetup(_) => result(enums::account::EmailVerified::from(
                    types::account::EmailVerifiedLogin {
                        email: "ada@example.com".into(),
                        sent_code: sent_code("login-hash"),
                    },
                )),
                _ => result(enums::account::EmailVerified::from(types::account::EmailVerified {
                    email: "ada@example.com".into(),
                })),
            }
        } else if call.is::<functions::account::GetPasskeys>() {
            result(enums::account::Passkeys::from(types::account::Passkeys {
                passkeys: vec![types::Passkey {
                    id: "pk1".into(),
                    name: "Phone".into(),
                    date: 5,
                    software_emoji_id: None,
                    last_usage_date: Some(6),
                }
                .into()],
            }))
        } else if call.is::<functions::account::InitPasskeyRegistration>() {
            result(enums::account::PasskeyRegistrationOptions::from(
                types::account::PasskeyRegistrationOptions {
                    options: types::DataJSON {
                        data: "{\"rp\":{}}".into(),
                    }
                    .into(),
                },
            ))
        } else if call.is::<functions::account::GetAuthorizationForm>() {
            result(enums::account::AuthorizationForm::from(
                types::account::AuthorizationForm {
                    required_types: vec![types::SecureRequiredType {
                        native_names: false,
                        selfie_required: true,
                        translation_required: false,
                        r#type: enums::SecureValueType::Passport,
                    }
                    .into()],
                    values: Vec::new(),
                    errors: Vec::new(),
                    users: Vec::new(),
                    privacy_policy_url: Some("https://example.com/privacy".into()),
                },
            ))
        } else if call.is::<functions::account::GetAllSecureValues>() {
            result(Vec::<enums::SecureValue>::new())
        } else if call.is::<functions::account::GetSimBindState>()
            || call.is::<functions::account::ConfirmSimBindOutbound>()
        {
            result(no_updates())
        } else if call.is::<functions::account::SaveTheme>()
            || call.is::<functions::account::InstallTheme>()
            || call.is::<functions::account::SaveWallPaper>()
            || call.is::<functions::account::SaveAutoDownloadSettings>()
            || call.is::<functions::account::SaveAutoSaveSettings>()
            || call.is::<functions::account::SetContentSettings>()
            || call.is::<functions::account::ResetWebAuthorization>()
            || call.is::<functions::account::RegisterDevice>()
            || call.is::<functions::account::ConfirmPhone>()
            || call.is::<functions::account::InvalidateSignInCodes>()
            || call.is::<functions::account::ReportPeer>()
            || call.is::<functions::account::ChangeAuthorizationSettings>()
            || call.is::<functions::account::ConfirmBotConnection>()
            || call.is::<functions::account::DeclinePasswordReset>()
            || call.is::<functions::account::DeletePasskey>()
        {
            result(true)
        } else if call.is::<functions::account::ToggleWebBrowserSettingsException>() {
            result(no_updates())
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
    session.peers = [(ADA, PeerKind::User), (BOT, PeerKind::Bot)]
        .into_iter()
        .map(|(id, kind)| CachedPeer {
            id: PeerId::User(id),
            kind,
            access_hash: Some(id * 7),
            min: false,
            username: None,
            other_usernames: Vec::new(),
            phone: None,
            name: String::new(),
        })
        .collect();
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

async fn start() -> (FakeDc, Client) {
    let dc = fake(Arc::new(PasswordServer::new("pw")), Arc::new(AtomicUsize::new(0))).await;
    let client = client(&dc).await;
    (dc, client)
}

#[tokio::test]
async fn themes_and_wallpapers() {
    let (dc, client) = start().await;

    let themes = client.themes("tdesktop").await.unwrap();
    assert_eq!(
        themes.iter().map(|t| t.slug.as_str()).collect::<Vec<_>>(),
        ["night", "day"]
    );
    assert_eq!(requests::<functions::account::GetThemes>(&dc)[0].format, "tdesktop");
    assert!(client.chat_themes().await.unwrap().is_empty());

    let first = client.gift_chat_themes("", 10).await.unwrap();
    assert_eq!(first.next_offset.as_deref(), Some("2"));
    let last = client.gift_chat_themes("2", 10).await.unwrap();
    assert_eq!(last.next_offset, None);

    assert_eq!(client.theme_by_slug("android", "sea").await.unwrap().slug, "sea");
    let made = client.create_theme("new", "New", None, Vec::new()).await.unwrap();
    assert_eq!(made.id, 10);
    assert_eq!(requests::<functions::account::CreateTheme>(&dc)[0].settings, None);

    client.save_theme(&themes[0], true).await.unwrap();
    let saved = &requests::<functions::account::SaveTheme>(&dc)[0];
    assert!(saved.unsave);
    assert_eq!(saved.theme, types::InputTheme { id: 7, access_hash: 21 }.into());

    client
        .install_theme(Some(&themes[1]), Some("tdesktop"), None, true)
        .await
        .unwrap();
    let installed = &requests::<functions::account::InstallTheme>(&dc)[0];
    assert!(installed.dark);
    assert_eq!(
        installed.theme,
        Some(types::InputTheme { id: 8, access_hash: 24 }.into())
    );
    assert_eq!(installed.format.as_deref(), Some("tdesktop"));

    let papers = client.wallpapers().await.unwrap();
    assert_eq!(papers.len(), 2);
    client.refresh_wallpapers(&papers).await.unwrap();
    assert_eq!(
        requests::<functions::account::GetMultiWallPapers>(&dc)[0].wallpapers,
        vec![
            types::InputWallPaper {
                id: 20,
                access_hash: 220
            }
            .into(),
            types::InputWallPaperNoFile { id: 21 }.into(),
        ]
    );
    let settings = types::WallPaperSettings {
        blur: true,
        motion: false,
        background_color: None,
        second_background_color: None,
        third_background_color: None,
        fourth_background_color: None,
        intensity: None,
        rotation: None,
        emoticon: None,
    };
    client.save_wallpaper(&papers[0], settings, false).await.unwrap();
    assert!(!requests::<functions::account::SaveWallPaper>(&dc)[0].unsave);
}

#[tokio::test]
async fn settings() {
    let (dc, client) = start().await;

    let downloads = client.auto_download_settings().await.unwrap();
    assert_eq!(downloads.high, download_settings(3));
    let enums::AutoDownloadSettings::AutoDownloadSettings(medium) = downloads.medium;
    for preset in [DownloadPreset::Low, DownloadPreset::Medium, DownloadPreset::High] {
        client
            .save_auto_download_settings(preset, medium.clone())
            .await
            .unwrap();
    }
    let saved = requests::<functions::account::SaveAutoDownloadSettings>(&dc);
    assert_eq!(
        saved.iter().map(|s| (s.low, s.high)).collect::<Vec<_>>(),
        [(true, false), (false, false), (false, true)]
    );

    for scope in [
        AutoSaveScope::Users,
        AutoSaveScope::Chats,
        AutoSaveScope::Broadcasts,
        AutoSaveScope::Chat(PeerId::User(ADA)),
    ] {
        client.save_auto_save_settings(scope, save_settings()).await.unwrap();
    }
    let saved = requests::<functions::account::SaveAutoSaveSettings>(&dc);
    assert_eq!(
        saved
            .iter()
            .map(|s| (s.users, s.chats, s.broadcasts, s.peer.is_some()))
            .collect::<Vec<_>>(),
        [
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, false, false, true),
        ]
    );
    assert_eq!(
        saved[3].peer,
        Some(
            types::InputPeerUser {
                user_id: ADA,
                access_hash: ADA * 7
            }
            .into()
        )
    );

    let sensitive = client.sensitive_content().await.unwrap();
    assert!(sensitive.enabled && !sensitive.can_change);
    client.set_sensitive_content(false).await.unwrap();
    assert!(!requests::<functions::account::SetContentSettings>(&dc)[0].sensitive_enabled);
    assert!(client.contact_sign_ups_muted().await.unwrap());

    let ringtones = client.saved_ringtones().await.unwrap();
    assert_eq!(ringtones.iter().map(|d| d.id).collect::<Vec<_>>(), [30]);
    let converted = client.save_ringtone(&ringtones[0], false).await.unwrap();
    assert_eq!(converted.map(|d| d.id), Some(32));
    assert_eq!(client.save_ringtone(&ringtones[0], true).await.unwrap(), None);
    assert_eq!(
        requests::<functions::account::SaveRingtone>(&dc)[0].id,
        types::InputDocument {
            id: 30,
            access_hash: 150,
            file_reference: vec![30],
        }
        .into()
    );

    let sites = client.web_sign_ins().await.unwrap();
    assert_eq!((sites[0].hash, sites[0].bot_id, sites[0].active), (40, BOT, 2));
    client.sign_out_of_site(40).await.unwrap();
    assert_eq!(requests::<functions::account::ResetWebAuthorization>(&dc)[0].hash, 40);

    let browser = client.browser_settings().await.unwrap();
    assert!(!browser.open_external && browser.display_close_button);
    assert_eq!(browser.external_exceptions[0].domain, "example.com");
    assert!(client.set_browser_settings(true, true).await.unwrap().open_external);
    client
        .set_browser_exception("https://a.example", Some(true))
        .await
        .unwrap();
    client.set_browser_exception("https://b.example", None).await.unwrap();
    let exceptions = requests::<functions::account::ToggleWebBrowserSettingsException>(&dc);
    assert_eq!(
        exceptions
            .iter()
            .map(|e| (e.delete, e.open_external_browser))
            .collect::<Vec<_>>(),
        [(false, Some(true)), (true, None)]
    );

    let mut lists = Vec::new();
    for kind in [
        EmojiListKind::Backgrounds,
        EmojiListKind::GroupPhotos,
        EmojiListKind::ProfilePhotos,
        EmojiListKind::ChannelRestrictedStatuses,
    ] {
        lists.push(client.emoji_list(kind).await.unwrap());
    }
    assert_eq!(lists, [vec![1], vec![2], vec![3], vec![]]);
}

#[tokio::test]
async fn password_reset_and_deletion() {
    let (dc, client) = start().await;

    assert_eq!(
        client.reset_password().await.unwrap(),
        PasswordReset::Pending { until: 50 }
    );
    assert_eq!(
        client.reset_password().await.unwrap(),
        PasswordReset::TooSoon { retry_at: 60 }
    );
    assert_eq!(client.reset_password().await.unwrap(), PasswordReset::Done);

    let secrets = client.password_secrets("pw").await.unwrap();
    assert_eq!(secrets.email.as_deref(), Some("ada@example.com"));
    assert!(client.password_secrets("wrong").await.is_err());

    client.delete_account("leaving", None).await.unwrap();
    client.delete_account("leaving", Some("pw")).await.unwrap();
    assert!(client.delete_account("leaving", Some("wrong")).await.is_err());
    let deletions = requests::<functions::account::DeleteAccount>(&dc);
    assert_eq!(deletions[0].reason, "leaving");
    assert!(deletions[0].password.is_none());
    assert!(deletions[1].password.is_some());
}

#[tokio::test]
async fn email_phone_and_reports() {
    let (dc, client) = start().await;

    let sent = client
        .send_email_code(&EmailPurpose::LoginChange, "ada@example.com")
        .await
        .unwrap();
    assert_eq!((sent.pattern.as_str(), sent.code_length), ("a**@e******.com", 6));
    let verified = client
        .verify_email(&EmailPurpose::Passport, EmailProof::Code("123".into()))
        .await
        .unwrap();
    assert!(matches!(verified, EmailVerified::Done { email } if email == "ada@example.com"));

    let login = client.request_phone_verification_code("+15550001").await.unwrap();
    let purpose = EmailPurpose::LoginSetup(login);
    let EmailVerified::Login { email, token } = client
        .verify_email(&purpose, EmailProof::Google("tok".into()))
        .await
        .unwrap()
    else {
        panic!("not a login");
    };
    assert_eq!((email.as_str(), token.phone()), ("ada@example.com", "+15550001"));
    let verifications = requests::<functions::account::VerifyEmail>(&dc);
    assert_eq!(
        verifications[1].purpose,
        types::EmailVerifyPurposeLoginSetup {
            phone_number: "+15550001".into(),
            phone_code_hash: "phone-hash".into(),
        }
        .into()
    );
    assert_eq!(
        verifications[1].verification,
        types::EmailVerificationGoogle { token: "tok".into() }.into()
    );
    assert_eq!(
        verifications[0].verification,
        types::EmailVerificationCode { code: "123".into() }.into()
    );

    let confirm = client.send_confirm_phone_code("link-hash").await.unwrap();
    client.confirm_phone(&confirm, "11111").await.unwrap();
    assert_eq!(
        requests::<functions::account::SendConfirmPhoneCode>(&dc)[0].hash,
        "link-hash"
    );
    let confirmed = &requests::<functions::account::ConfirmPhone>(&dc)[0];
    assert_eq!(
        (confirmed.phone_code_hash.as_str(), confirmed.phone_code.as_str()),
        ("confirm-hash", "11111")
    );

    client.invalidate_sign_in_codes(&["12345"]).await.unwrap();
    assert_eq!(
        requests::<functions::account::InvalidateSignInCodes>(&dc)[0].codes,
        ["12345"]
    );

    client
        .report_chat(PeerId::User(ADA), ReportReason::Fake, "not them")
        .await
        .unwrap();
    client
        .report_chat(PeerId::User(ADA), ReportReason::Other, "")
        .await
        .unwrap();
    let reports = requests::<functions::account::ReportPeer>(&dc);
    assert_eq!(reports[0].reason, enums::ReportReason::InputReportReasonFake);
    assert_eq!(reports[1].reason, enums::ReportReason::InputReportReasonOther);
    assert_eq!(reports[0].message, "not them");

    client
        .set_session_settings(
            77,
            SessionSettings {
                confirmed: true,
                secret_chats_disabled: Some(true),
                calls_disabled: None,
            },
        )
        .await
        .unwrap();
    let changed = &requests::<functions::account::ChangeAuthorizationSettings>(&dc)[0];
    assert!(changed.confirmed);
    assert_eq!(
        (
            changed.hash,
            changed.encrypted_requests_disabled,
            changed.call_requests_disabled
        ),
        (77, Some(true), None)
    );

    client.confirm_bot_connection(PeerId::User(BOT)).await.unwrap();
    assert_eq!(
        requests::<functions::account::ConfirmBotConnection>(&dc)[0].bot_id,
        types::InputUser {
            user_id: BOT,
            access_hash: BOT * 7
        }
        .into()
    );
}

#[tokio::test]
async fn passkeys_sim_and_passport() {
    let (dc, client) = start().await;

    let passkeys = client.passkeys().await.unwrap();
    assert_eq!((passkeys[0].id.as_str(), passkeys[0].last_used), ("pk1", Some(6)));
    client.delete_passkey("pk1").await.unwrap();
    assert_eq!(requests::<functions::account::DeletePasskey>(&dc)[0].id, "pk1");
    assert_eq!(client.passkey_registration_options().await.unwrap(), "{\"rp\":{}}");

    assert!(client.sim_bind_state().await.unwrap().is_empty());
    client.confirm_sim_bind_outbound("t").await.unwrap();

    let form = client.passport_form(BOT, "{}", "KEY").await.unwrap();
    assert_eq!(form.required.len(), 1);
    assert_eq!(form.privacy_policy_url.as_deref(), Some("https://example.com/privacy"));
    let asked = &requests::<functions::account::GetAuthorizationForm>(&dc)[0];
    assert_eq!((asked.bot_id, asked.public_key.as_str()), (BOT, "KEY"));
    assert!(client.passport_values().await.unwrap().is_empty());
}
