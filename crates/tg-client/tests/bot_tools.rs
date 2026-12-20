//! More for and about bots, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    BotSettings, CachedPeer, Client, EmojiStatus, InlineArticle, PeerId, PeerKind, UrlAuth, UrlAuthAnswer,
    UrlAuthTarget,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const BOT: i64 = 600;
const ADA: i64 = 500;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn photo_media(id: i64) -> enums::MessageMedia {
    types::MessageMediaPhoto {
        spoiler: false,
        live_photo: false,
        photo: Some(
            types::Photo {
                has_stickers: false,
                id,
                access_hash: id * 3,
                file_reference: vec![1],
                date: 1,
                sizes: Vec::new(),
                video_sizes: None,
                dc_id: 2,
            }
            .into(),
        ),
        ttl_seconds: None,
        video: None,
    }
    .into()
}

fn preview(id: i64) -> enums::BotPreviewMedia {
    types::BotPreviewMedia {
        date: id as i32,
        media: photo_media(id),
    }
    .into()
}

fn input_photo(id: i64) -> enums::InputMedia {
    types::InputMediaPhoto {
        spoiler: false,
        live_photo: false,
        id: types::InputPhoto {
            id,
            access_hash: id * 3,
            file_reference: vec![1],
        }
        .into(),
        ttl_seconds: None,
        video: None,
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

fn attach_bot(id: i64) -> enums::AttachMenuBot {
    types::AttachMenuBot {
        inactive: false,
        has_settings: true,
        request_write_access: true,
        show_in_attach_menu: true,
        show_in_side_menu: false,
        side_menu_disclaimer_needed: false,
        bot_id: id,
        short_name: "shop".into(),
        // Shares its flag with show_in_attach_menu.
        peer_types: Some(Vec::new()),
        icons: Vec::new(),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::bots::GetPreviewMedias>() {
            result(vec![
                preview(10),
                types::BotPreviewMedia {
                    date: 11,
                    media: enums::MessageMedia::Empty,
                }
                .into(),
            ])
        } else if call.is::<functions::bots::GetPreviewInfo>() {
            result(enums::bots::PreviewInfo::from(types::bots::PreviewInfo {
                media: vec![preview(12)],
                lang_codes: vec!["en".into(), "de".into()],
            }))
        } else if call.is::<functions::bots::AddPreviewMedia>() || call.is::<functions::bots::EditPreviewMedia>() {
            result(preview(13))
        } else if call.is::<functions::bots::GetPopularAppBots>() {
            let request = functions::bots::GetPopularAppBots::from_bytes(&call.query).unwrap();
            result(enums::bots::PopularAppBots::from(types::bots::PopularAppBots {
                next_offset: Some(if request.offset.is_empty() { "n" } else { "" }.into()),
                users: vec![fake_user(BOT, BOT * 7, "Shop", "shopbot")],
            }))
        } else if call.is::<functions::bots::GetBotRecommendations>() {
            result(enums::users::Users::from(types::users::UsersSlice {
                count: 9,
                users: vec![fake_user(601, 1, "Other", "otherbot")],
            }))
        } else if call.is::<functions::bots::SendCustomRequest>()
            || call.is::<functions::bots::InvokeWebViewCustomMethod>()
        {
            result(enums::DataJSON::from(types::DataJSON {
                data: "{\"ok\":true}".into(),
            }))
        } else if call.is::<functions::bots::SetBotSettings>() {
            result(fake_user(BOT, BOT * 7, "Shop", "shopbot"))
        } else if call.is::<functions::bots::UpdateStarRefProgram>() {
            let request = functions::bots::UpdateStarRefProgram::from_bytes(&call.query).unwrap();
            result(enums::StarRefProgram::from(types::StarRefProgram {
                bot_id: BOT,
                commission_permille: request.commission_permille,
                duration_months: request.duration_months,
                end_date: None,
                daily_revenue_per_user: Some(types::StarsAmount { amount: 3, nanos: 0 }.into()),
            }))
        } else if call.is::<functions::messages::GetAttachMenuBots>() {
            result(enums::AttachMenuBots::from(types::AttachMenuBots {
                hash: 1,
                bots: vec![attach_bot(BOT)],
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetBotApp>() {
            result(enums::messages::BotApp::from(types::messages::BotApp {
                inactive: true,
                request_write_access: false,
                has_settings: false,
                app: types::BotApp {
                    id: 1,
                    access_hash: 2,
                    short_name: "game".into(),
                    title: "Game".into(),
                    description: String::new(),
                    photo: types::PhotoEmpty { id: 0 }.into(),
                    document: None,
                    hash: 0,
                }
                .into(),
            }))
        } else if call.is::<functions::messages::RequestUrlAuth>() {
            let request = functions::messages::RequestUrlAuth::from_bytes(&call.query).unwrap();
            if request.url.is_some() {
                result(enums::UrlAuthResult::Default)
            } else {
                result(enums::UrlAuthResult::from(types::UrlAuthResultRequest {
                    request_write_access: true,
                    request_phone_number: false,
                    match_codes_first: false,
                    is_app: false,
                    request_wallet: false,
                    bot: fake_user(BOT, BOT * 7, "Shop", "shopbot"),
                    domain: "shop.example".into(),
                    browser: None,
                    platform: None,
                    ip: None,
                    region: None,
                    match_codes: Some(vec!["12".into(), "34".into()]),
                    user_id_hint: None,
                    verified_app_name: None,
                    tc_session_id: None,
                    tc_client_id: None,
                }))
            }
        } else if call.is::<functions::messages::AcceptUrlAuth>() {
            result(enums::UrlAuthResult::from(types::UrlAuthResultAccepted {
                url: Some("https://shop.example/?auth".into()),
            }))
        } else if call.is::<functions::messages::SavePreparedInlineMessage>() {
            result(enums::messages::BotPreparedInlineMessage::from(
                types::messages::BotPreparedInlineMessage {
                    id: "prep".into(),
                    expire_date: 99,
                },
            ))
        } else if call.is::<functions::messages::SendBotRequestedPeer>()
            || call.is::<functions::bots::AllowSendMessage>()
        {
            result(no_updates())
        } else if call.is::<functions::messages::GetWidgetPublicData>() {
            result(enums::messages::WidgetPublicData::from(
                types::messages::WidgetPublicData {
                    hash: 1,
                    data: "{}".into(),
                    period: 30,
                },
            ))
        } else if call.is::<functions::bots::DeletePreviewMedia>()
            || call.is::<functions::bots::ReorderPreviewMedias>()
            || call.is::<functions::bots::CanSendMessage>()
            || call.is::<functions::bots::SetCustomVerification>()
            || call.is::<functions::bots::UpdateUserEmojiStatus>()
            || call.is::<functions::messages::ToggleBotInAttachMenu>()
            || call.is::<functions::messages::InviteUsersToBot>()
        {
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
    session.peers = [
        (PeerId::User(BOT), PeerKind::Bot, BOT),
        (PeerId::User(ADA), PeerKind::User, ADA),
        (PeerId::Channel(NEWS), PeerKind::Broadcast, NEWS),
    ]
    .into_iter()
    .map(|(id, kind, n)| CachedPeer {
        id,
        kind,
        access_hash: Some(n * 7),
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

fn input_bot() -> enums::InputUser {
    types::InputUser {
        user_id: BOT,
        access_hash: BOT * 7,
    }
    .into()
}

fn input_news() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: NEWS,
        access_hash: NEWS * 7,
    }
    .into()
}

#[tokio::test]
async fn preview_media() {
    let dc = fake().await;
    let client = client(&dc).await;
    let bot = PeerId::User(BOT);

    let media = client.bot_preview_media(bot).await.unwrap();
    assert_eq!(media.iter().map(|m| m.date).collect::<Vec<_>>(), [10, 11]);

    let info = client.bot_preview_info(bot, "en").await.unwrap();
    assert_eq!(info.languages, ["en", "de"]);
    assert_eq!(info.media[0].date, 12);

    let edited = client
        .edit_bot_preview_media(bot, "en", &media[0], input_photo(20))
        .await
        .unwrap();
    assert_eq!(edited.date, 13);
    let edit = &requests::<functions::bots::EditPreviewMedia>(&dc)[0];
    assert_eq!(
        (edit.media.clone(), edit.new_media.clone()),
        (input_photo(10), input_photo(20))
    );
    assert_eq!(edit.lang_code, "en");

    // Media that can't be sent again is refused before anything is sent.
    assert!(client.delete_bot_preview_media(bot, "", &media).await.is_err());
    assert!(requests::<functions::bots::DeletePreviewMedia>(&dc).is_empty());
    client.reorder_bot_preview_media(bot, "", &media[..1]).await.unwrap();
    assert_eq!(
        requests::<functions::bots::ReorderPreviewMedias>(&dc)[0].order,
        [input_photo(10)]
    );
}

#[tokio::test]
async fn bot_lists_and_settings() {
    let dc = fake().await;
    let client = client(&dc).await;
    let bot = PeerId::User(BOT);

    let first = client.popular_app_bots("", 10).await.unwrap();
    assert_eq!(first.next_offset.as_deref(), Some("n"));
    assert_eq!(first.bots.len(), 1);
    assert_eq!(client.popular_app_bots("n", 10).await.unwrap().next_offset, None);
    assert_eq!(client.similar_bots(bot).await.unwrap().len(), 1);

    assert_eq!(
        client.send_custom_request("getMe", "{}").await.unwrap(),
        "{\"ok\":true}"
    );
    client.invoke_web_app_method(bot, "ping", "{\"a\":1}").await.unwrap();
    let custom = &requests::<functions::bots::InvokeWebViewCustomMethod>(&dc)[0];
    assert_eq!(custom.custom_method, "ping");
    assert_eq!(
        custom.params,
        types::DataJSON {
            data: "{\"a\":1}".into()
        }
        .into()
    );

    let settings = BotSettings {
        inline_mode: Some(true),
        no_chats: Some(false),
        guest_chat: Some(true),
        bot_to_bot: Some(true),
        callback_mode: Some("fast".into()),
        ..BotSettings::default()
    };
    client.set_bot_settings(None, settings.clone()).await.unwrap();
    client.set_bot_settings(Some(bot), settings).await.unwrap();
    let sent = requests::<functions::bots::SetBotSettings>(&dc);
    assert_eq!(sent[0].bot, None);
    assert_eq!(sent[1].bot, Some(input_bot()));
    assert_eq!(
        (
            sent[0].inline_mode,
            sent[0].nochats,
            sent[0].guestchat,
            sent[0].bot_to_bot_communication_mode
        ),
        (Some(true), Some(false), Some(true), Some(true))
    );
    assert_eq!(sent[0].inline_geo, None);
    assert_eq!(sent[0].callback_mode.as_deref(), Some("fast"));

    client
        .set_custom_verification(None, PeerId::Channel(NEWS), true, Some("Official"))
        .await
        .unwrap();
    let verification = &requests::<functions::bots::SetCustomVerification>(&dc)[0];
    assert!(verification.enabled);
    assert_eq!(verification.peer, input_news());
    assert_eq!(
        verification.custom_description,
        Some(
            types::TextWithEntities {
                text: "Official".into(),
                entities: Vec::new()
            }
            .into()
        )
    );

    client.set_user_emoji_status(PeerId::User(ADA), None).await.unwrap();
    let status = EmojiStatus::Emoji {
        document_id: 5,
        until: None,
    };
    client
        .set_user_emoji_status(PeerId::User(ADA), Some(&status))
        .await
        .unwrap();
    let statuses = requests::<functions::bots::UpdateUserEmojiStatus>(&dc);
    assert_eq!(statuses[0].emoji_status, enums::EmojiStatus::Empty);
    assert_eq!(statuses[1].emoji_status, status.to_raw());

    let program = client.set_affiliate_program(bot, 150, Some(6)).await.unwrap();
    assert_eq!((program.commission_permille, program.duration_months), (150, Some(6)));
    assert_eq!(program.daily_revenue_per_user.map(|a| a.amount), Some(3));
}

#[tokio::test]
async fn menus_and_sign_ins() {
    let dc = fake().await;
    let client = client(&dc).await;
    let bot = PeerId::User(BOT);

    let bots = client.attach_menu_bots().await.unwrap();
    assert_eq!(
        (
            bots[0].bot_id,
            bots[0].in_attach_menu,
            bots[0].in_side_menu,
            bots[0].has_settings
        ),
        (BOT, true, false, true)
    );
    client.set_attach_menu_bot(bot, true, true).await.unwrap();
    let toggled = &requests::<functions::messages::ToggleBotInAttachMenu>(&dc)[0];
    assert!(toggled.enabled && toggled.write_allowed);

    let app = client.bot_app(bot, "game").await.unwrap();
    assert!(app.inactive && !app.request_write_access);
    assert_eq!(
        requests::<functions::messages::GetBotApp>(&dc)[0].app,
        types::InputBotAppShortName {
            bot_id: input_bot(),
            short_name: "game".into()
        }
        .into()
    );

    let button = UrlAuthTarget::Button {
        chat: PeerId::Channel(NEWS),
        message_id: 5,
        button_id: 2,
    };
    let UrlAuth::Request(asked) = client.request_url_auth(&button).await.unwrap() else {
        panic!("not a request");
    };
    assert_eq!(asked.domain, "shop.example");
    let link = UrlAuthTarget::Url {
        url: "https://shop.example".into(),
        in_app_origin: Some("app".into()),
    };
    assert_eq!(client.request_url_auth(&link).await.unwrap(), UrlAuth::Default);
    let sent = requests::<functions::messages::RequestUrlAuth>(&dc);
    assert_eq!(
        (
            sent[0].peer.clone(),
            sent[0].msg_id,
            sent[0].button_id,
            sent[0].url.clone()
        ),
        (Some(input_news()), Some(5), Some(2), None)
    );
    assert_eq!(
        (
            sent[1].peer.clone(),
            sent[1].url.as_deref(),
            sent[1].in_app_origin.as_deref()
        ),
        (None, Some("https://shop.example"), Some("app"))
    );
    assert_eq!(sent[0].in_app_origin, None);

    let answer = UrlAuthAnswer {
        write_allowed: true,
        share_phone_number: false,
        match_code: Some("34".into()),
        ton_connect: None,
    };
    assert_eq!(
        client.accept_url_auth(&button, answer).await.unwrap(),
        UrlAuth::Accepted {
            url: Some("https://shop.example/?auth".into())
        }
    );
    let accepted = &requests::<functions::messages::AcceptUrlAuth>(&dc)[0];
    assert!(accepted.write_allowed && !accepted.share_phone_number);
    assert_eq!(
        (accepted.msg_id, accepted.button_id, accepted.match_code.as_deref()),
        (Some(5), Some(2), Some("34"))
    );
}

#[tokio::test]
async fn prepared_messages_and_shared_peers() {
    let dc = fake().await;
    let client = client(&dc).await;

    let prepared = client
        .save_prepared_inline_message(PeerId::User(ADA), InlineArticle::article("1", "Hi", "hello"), &[])
        .await
        .unwrap();
    assert_eq!((prepared.id.as_str(), prepared.expires), ("prep", 99));
    client
        .save_prepared_inline_message(
            PeerId::User(ADA),
            InlineArticle::article("2", "Hi", "hello"),
            &[enums::InlineQueryPeerType::PM],
        )
        .await
        .unwrap();
    let saved = requests::<functions::messages::SavePreparedInlineMessage>(&dc);
    assert_eq!(saved[0].peer_types, None);
    assert_eq!(saved[1].peer_types, Some(vec![enums::InlineQueryPeerType::PM]));

    client
        .send_requested_peers(
            PeerId::User(BOT),
            Some(8),
            None,
            3,
            &[PeerId::Channel(NEWS), PeerId::User(ADA)],
        )
        .await
        .unwrap();
    let shared = &requests::<functions::messages::SendBotRequestedPeer>(&dc)[0];
    assert_eq!(
        (shared.msg_id, shared.button_id, shared.webapp_req_id.clone()),
        (Some(8), 3, None)
    );
    assert_eq!(
        shared.requested_peers,
        [
            input_news(),
            types::InputPeerUser {
                user_id: ADA,
                access_hash: ADA * 7
            }
            .into()
        ]
    );

    client
        .invite_users_to_bot(PeerId::User(BOT), &[PeerId::User(ADA)])
        .await
        .unwrap();
    assert_eq!(requests::<functions::messages::InviteUsersToBot>(&dc)[0].users.len(), 1);

    assert_eq!(
        client.message_widget_data(PeerId::Channel(NEWS), 4).await.unwrap(),
        Some(("{}".into(), 30))
    );
}
