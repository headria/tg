//! Ephemeral messages, widgets, guest chats, join requests and managed
//! bots, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    CachedPeer, Client, EphemeralMessage, EphemeralOptions, InlineArticle, InputMessage, JoinRequestAnswer, NewWidget,
    PeerId, PeerKind, ReportResult,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const BOT: i64 = 1000;
const ADA: i64 = 500;
const BEN: i64 = 501;
const GROUP: i64 = 300;
const MANAGED: i64 = 2000;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn group() -> enums::Peer {
    types::PeerChannel { channel_id: GROUP }.into()
}

/// The ephemeral message the fake answers with: its text and id come from
/// the request.
fn ephemeral(id: i32, text: &str, peer: Option<enums::Peer>, welcome_template: bool) -> enums::EphemeralMessage {
    types::EphemeralMessage {
        out: true,
        welcome_template,
        invert_media: true,
        noforwards: false,
        id,
        from_id: types::PeerUser { user_id: BOT }.into(),
        peer_id: peer,
        receiver_id: ADA,
        top_msg_id: Some(7),
        date: 1700,
        message: text.into(),
        entities: Some(vec![types::MessageEntityBold { offset: 0, length: 2 }.into()]),
        media: None,
        reply_markup: None,
        reply_to: None,
        rich_message: None,
        chat_instance: Some(42),
        anchor_msg_id: Some(9),
    }
    .into()
}

fn updates(update: enums::Update) -> enums::Updates {
    types::Updates {
        // An unrelated update comes first.
        updates: vec![
            types::UpdateDeleteMessages {
                messages: vec![1],
                pts: 0,
                pts_count: 0,
            }
            .into(),
            update,
        ],
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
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

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::ephemeral::SendMessage>() {
            let request = functions::ephemeral::SendMessage::from_bytes(&call.query).unwrap();
            if request.message == "lost" {
                return result(no_updates());
            }
            let peer = request.peer.map(|_| group());
            let message = ephemeral(11, &request.message, peer, request.welcome);
            result(updates(types::UpdateNewEphemeralMessage { message }.into()))
        } else if call.is::<functions::ephemeral::EditMessage>() {
            let request = functions::ephemeral::EditMessage::from_bytes(&call.query).unwrap();
            if request.message.as_deref() == Some("lost") {
                return result(no_updates());
            }
            let message = ephemeral(request.id, request.message.as_deref().unwrap(), None, false);
            result(updates(types::UpdateEditEphemeralMessage { message }.into()))
        } else if call.is::<functions::ephemeral::GetCallbackAnswer>() {
            result(enums::messages::BotCallbackAnswer::from(
                types::messages::BotCallbackAnswer {
                    alert: true,
                    has_url: true,
                    native_ui: false,
                    message: Some("Done".into()),
                    url: Some("https://t.me/x".into()),
                    cache_time: 30,
                },
            ))
        } else if call.is::<functions::ephemeral::ReportMessage>() {
            let request = functions::ephemeral::ReportMessage::from_bytes(&call.query).unwrap();
            match request.option.as_slice() {
                b"" => result(enums::ReportResult::from(types::ReportResultChooseOption {
                    title: "Why?".into(),
                    options: vec![types::MessageReportOption {
                        text: "Spam".into(),
                        option: b"1".to_vec(),
                    }
                    .into()],
                })),
                _ => result(enums::ReportResult::Reported),
            }
        } else if call.is::<functions::ephemeral::GetWelcomeMessages>() {
            result(enums::ephemeral::WelcomeMessages::from(
                types::ephemeral::WelcomeMessages {
                    hash: 5,
                    messages: vec![
                        ephemeral(1, "hi", Some(group()), true),
                        ephemeral(2, "rules", Some(group()), true),
                    ],
                },
            ))
        } else if call.is::<functions::bots::GetProfileWidgetPublicData>() {
            let request = functions::bots::GetProfileWidgetPublicData::from_bytes(&call.query).unwrap();
            match request.bot {
                enums::InputUser::InputUser(user) if user.user_id == MANAGED => {
                    result(enums::messages::WidgetPublicData::from(
                        types::messages::WidgetPublicDataNotModified { period: 60 },
                    ))
                }
                _ => result(enums::messages::WidgetPublicData::from(
                    types::messages::WidgetPublicData {
                        hash: 1,
                        data: "{\"score\":3}".into(),
                        period: 120,
                    },
                )),
            }
        } else if call.is::<functions::bots::GetProfileWidgetQueryAnswer>() {
            let request = functions::bots::GetProfileWidgetQueryAnswer::from_bytes(&call.query).unwrap();
            let result_text = (!request.data.is_empty()).then(|| format!("echo {}", request.data.len()));
            result(enums::messages::BotWidgetQueryAnswer::from(
                types::messages::BotWidgetQueryAnswer { result: result_text },
            ))
        } else if call.is::<functions::messages::SetBotGuestChatResult>() {
            result(enums::InputBotInlineMessageID::from(types::InputBotInlineMessageID64 {
                dc_id: 2,
                owner_id: ADA,
                id: 77,
                access_hash: 88,
            }))
        } else if call.is::<functions::bots::CheckUsername>() {
            let request = functions::bots::CheckUsername::from_bytes(&call.query).unwrap();
            result(request.username == "free_bot")
        } else if call.is::<functions::bots::CreateBot>() {
            let request = functions::bots::CreateBot::from_bytes(&call.query).unwrap();
            result(fake_user(MANAGED, MANAGED * 7, &request.name, &request.username))
        } else if call.is::<functions::bots::ExportBotToken>() {
            let request = functions::bots::ExportBotToken::from_bytes(&call.query).unwrap();
            let token = if request.revoke { "2000:new" } else { "2000:old" };
            result(enums::bots::ExportedBotToken::from(types::bots::ExportedBotToken {
                token: token.into(),
            }))
        } else if call.is::<functions::bots::GetAccessSettings>() {
            result(enums::bots::AccessSettings::from(types::bots::AccessSettings {
                restricted: true,
                add_users: Some(vec![
                    fake_user(ADA, ADA * 7, "Ada", "ada"),
                    types::UserEmpty { id: 3 }.into(),
                    fake_user(BEN, BEN * 7, "Ben", "ben"),
                ]),
            }))
        } else if call.is::<functions::messages::EditMessageWidgetData>() {
            result(no_updates())
        } else if call.is::<functions::ephemeral::DeleteMessage>()
            || call.is::<functions::ephemeral::DeleteWelcomeMessage>()
            || call.is::<functions::ephemeral::DeleteAllWelcomeMessages>()
            || call.is::<functions::messages::SetBotWidgetQueryAnswer>()
            || call.is::<functions::messages::EditInlineBotMessageWidgetData>()
            || call.is::<functions::messages::EditWidgetData>()
            || call.is::<functions::bots::EditProfileWidgetData>()
            || call.is::<functions::bots::EditProfileWidgetChatData>()
            || call.is::<functions::bots::SetJoinChatResults>()
            || call.is::<functions::bots::EditAccessSettings>()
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

fn cached(id: PeerId, kind: PeerKind, hash: i64) -> CachedPeer {
    CachedPeer {
        id,
        kind,
        access_hash: Some(hash),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(BOT);
    session.peers = vec![
        cached(PeerId::User(ADA), PeerKind::User, ADA * 7),
        cached(PeerId::User(BEN), PeerKind::User, BEN * 7),
        cached(PeerId::User(MANAGED), PeerKind::Bot, MANAGED * 7),
        cached(PeerId::Channel(GROUP), PeerKind::Megagroup, GROUP * 7),
    ];
    // Plain strings are read as Markdown, as Kurigram's `parse_mode` has them.
    let mut config = config(&[(2, dc)]);
    config.parse_mode = Some(tg_client::text::ParseMode::Markdown);
    Client::connect(config, session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn input_user(id: i64) -> enums::InputUser {
    types::InputUser {
        user_id: id,
        access_hash: id * 7,
    }
    .into()
}

fn input_group() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: GROUP,
        access_hash: GROUP * 7,
    }
    .into()
}

#[tokio::test]
async fn ephemeral_messages_are_sent_edited_and_deleted() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);
    let chat = PeerId::Channel(GROUP);

    let options = EphemeralOptions {
        welcome: true,
        anchor: true,
        query_id: Some(5),
    };
    let message = InputMessage::html("<b>hi</b> there").reply_to(9).noforwards();
    let sent = client
        .send_ephemeral_message(Some(chat), ada, message, options)
        .await
        .unwrap();
    assert_eq!(
        sent,
        EphemeralMessage {
            id: 11,
            from: PeerId::User(BOT),
            chat: Some(chat),
            receiver: ada,
            date: 1700,
            text: "hi there".into(),
            entities: vec![types::MessageEntityBold { offset: 0, length: 2 }.into()],
            media: None,
            reply_markup: None,
            topic: Some(7),
            anchor_message_id: Some(9),
            chat_instance: Some(42),
            outgoing: true,
            welcome_template: true,
            noforwards: false,
            invert_media: true,
        }
    );
    assert_eq!(sent.html(), "<b>hi</b> there");
    let asked = &requests::<functions::ephemeral::SendMessage>(&dc)[0];
    assert!(asked.welcome && asked.anchor && asked.noforwards && !asked.invert_media);
    assert_eq!(asked.peer, Some(input_group()));
    assert_eq!(asked.receiver_id, input_user(ADA));
    assert_eq!(asked.query_id, Some(5));
    assert_eq!(asked.message, "hi there");
    assert_eq!(
        asked.entities,
        Some(vec![types::MessageEntityBold { offset: 0, length: 2 }.into()])
    );
    assert!(asked.reply_to.is_some());

    // In the bot's own chat with the user.
    let private = client
        .send_ephemeral_message(None, ada, "__just__ you", EphemeralOptions::default())
        .await
        .unwrap();
    assert_eq!((private.chat, private.text.as_str()), (None, "just you"));
    let asked = &requests::<functions::ephemeral::SendMessage>(&dc)[1];
    assert!(!asked.welcome && !asked.anchor && asked.query_id.is_none() && asked.peer.is_none());
    assert_ne!(
        asked.random_id,
        requests::<functions::ephemeral::SendMessage>(&dc)[0].random_id
    );
    assert!(client
        .send_ephemeral_message(None, ada, "lost", EphemeralOptions::default())
        .await
        .is_err());

    let edited = client
        .edit_ephemeral_message(Some(chat), ada, 11, "**new** text", true)
        .await
        .unwrap();
    assert_eq!(
        (edited.id, edited.text.as_str(), edited.welcome_template),
        (11, "new text", false)
    );
    let asked = &requests::<functions::ephemeral::EditMessage>(&dc)[0];
    assert!(asked.welcome);
    assert_eq!(
        (asked.peer.clone(), asked.receiver_id.clone(), asked.id),
        (Some(input_group()), input_user(ADA), 11)
    );
    assert_eq!(
        asked.entities,
        Some(vec![types::MessageEntityBold { offset: 0, length: 3 }.into()])
    );
    assert!(client
        .edit_ephemeral_message(None, ada, 11, "lost", false)
        .await
        .is_err());
    assert!(!requests::<functions::ephemeral::EditMessage>(&dc)[1].welcome);

    client.delete_ephemeral_message(Some(chat), ada, 11).await.unwrap();
    client.delete_ephemeral_message(None, ada, 12).await.unwrap();
    let deleted = requests::<functions::ephemeral::DeleteMessage>(&dc);
    assert_eq!(
        deleted
            .iter()
            .map(|d| (d.peer.clone(), d.receiver_id.clone(), d.id))
            .collect::<Vec<_>>(),
        [(Some(input_group()), input_user(ADA), 11), (None, input_user(ADA), 12)]
    );
}

#[tokio::test]
async fn ephemeral_buttons_reports_and_welcome_messages() {
    let dc = fake().await;
    let client = client(&dc).await;
    let chat = PeerId::Channel(GROUP);

    let answer = client.press_ephemeral_button(chat, 11, b"go").await.unwrap();
    assert_eq!(
        (
            answer.message.as_deref(),
            answer.alert,
            answer.url.as_deref(),
            answer.cache_time
        ),
        (Some("Done"), true, Some("https://t.me/x"), 30)
    );
    let asked = &requests::<functions::ephemeral::GetCallbackAnswer>(&dc)[0];
    assert_eq!(
        (asked.peer.clone(), asked.id, asked.data.clone()),
        (input_group(), 11, Some(b"go".to_vec()))
    );

    let first = client.report_ephemeral_message(chat, 11, b"", "").await.unwrap();
    assert_eq!(
        first,
        ReportResult::ChooseOption {
            title: "Why?".into(),
            options: vec![("Spam".into(), b"1".to_vec())],
        }
    );
    let done = client.report_ephemeral_message(chat, 11, b"1", "ads").await.unwrap();
    assert_eq!(done, ReportResult::Reported);
    let asked = &requests::<functions::ephemeral::ReportMessage>(&dc)[1];
    assert_eq!(
        (asked.id, asked.option.as_slice(), asked.message.as_str()),
        (11, &b"1"[..], "ads")
    );

    let welcome = client.welcome_messages(chat).await.unwrap();
    assert_eq!(
        welcome
            .iter()
            .map(|m| (m.id, m.text.as_str(), m.welcome_template))
            .collect::<Vec<_>>(),
        [(1, "hi", true), (2, "rules", true)]
    );
    assert_eq!(
        requests::<functions::ephemeral::GetWelcomeMessages>(&dc)[0].peer,
        input_group()
    );

    client.delete_welcome_messages(chat, Some(2)).await.unwrap();
    let one = &requests::<functions::ephemeral::DeleteWelcomeMessage>(&dc)[0];
    assert_eq!((one.peer.clone(), one.id), (input_group(), 2));
    assert!(requests::<functions::ephemeral::DeleteAllWelcomeMessages>(&dc).is_empty());
    client.delete_welcome_messages(chat, None).await.unwrap();
    assert_eq!(
        requests::<functions::ephemeral::DeleteAllWelcomeMessages>(&dc)[0].peer,
        input_group()
    );
    assert_eq!(requests::<functions::ephemeral::DeleteWelcomeMessage>(&dc).len(), 1);
}

#[test]
fn widgets_go_in_messages() {
    let mut widget = NewWidget::new("<p>3</p>", 300, 200);
    widget.allow_queries = true;
    widget.public_data = Some("p".into());
    let message = InputMessage::text("").widget(widget.clone());
    assert_eq!(
        message,
        InputMessage::text("").media(types::InputMediaWidget {
            allow_queries: true,
            shared_widget: false,
            width: 300,
            height: 200,
            html: "<p>3</p>".into(),
            public_data: Some("p".into()),
            chat_data: None,
        })
    );
    widget.shared = true;
    widget.chat_data = Some("c".into());
    assert_eq!(
        InputMessage::text("").widget(widget),
        InputMessage::text("").media(types::InputMediaWidget {
            allow_queries: true,
            shared_widget: true,
            width: 300,
            height: 200,
            html: "<p>3</p>".into(),
            public_data: Some("p".into()),
            chat_data: Some("c".into()),
        })
    );
    assert_eq!(
        InputMessage::text("").widget_id(9, Some("c".into())),
        InputMessage::text("").media(types::InputMediaWidgetId {
            widget_id: 9,
            chat_data: Some("c".into()),
        })
    );
}

#[tokio::test]
async fn widget_data_and_queries() {
    let dc = fake().await;
    let client = client(&dc).await;
    let chat = PeerId::Channel(GROUP);

    client.answer_widget_query(4, Some("ok")).await.unwrap();
    client.answer_widget_query(5, None).await.unwrap();
    let answers = requests::<functions::messages::SetBotWidgetQueryAnswer>(&dc);
    assert_eq!(
        answers
            .iter()
            .map(|a| (a.query_id, a.result.clone()))
            .collect::<Vec<_>>(),
        [(4, Some("ok".into())), (5, None)]
    );

    client.edit_widget_data(chat, 11, Some("p"), None).await.unwrap();
    let edit = &requests::<functions::messages::EditMessageWidgetData>(&dc)[0];
    assert_eq!(
        (
            edit.peer.clone(),
            edit.id,
            edit.public_data.clone(),
            edit.chat_data.clone()
        ),
        (input_group(), 11, Some("p".into()), None)
    );

    let inline: enums::InputBotInlineMessageID = types::InputBotInlineMessageID64 {
        dc_id: 2,
        owner_id: ADA,
        id: 77,
        access_hash: 88,
    }
    .into();
    client.edit_inline_widget_data(&inline, None, Some("c")).await.unwrap();
    let edit = &requests::<functions::messages::EditInlineBotMessageWidgetData>(&dc)[0];
    assert_eq!(
        (edit.id.clone(), edit.public_data.clone(), edit.chat_data.clone()),
        (inline, None, Some("c".into()))
    );

    client.edit_shared_widget_data(9, "all", Some(30)).await.unwrap();
    let edit = &requests::<functions::messages::EditWidgetData>(&dc)[0];
    assert_eq!(
        (edit.widget_id, edit.public_data.as_str(), edit.cache_time),
        (9, "all", Some(30))
    );

    client.set_profile_widget_data("pub", None).await.unwrap();
    let edit = &requests::<functions::bots::EditProfileWidgetData>(&dc)[0];
    assert_eq!((edit.public_data.as_str(), edit.cache_time), ("pub", None));
    client
        .set_profile_widget_chat_data(PeerId::User(ADA), "yours")
        .await
        .unwrap();
    let edit = &requests::<functions::bots::EditProfileWidgetChatData>(&dc)[0];
    assert_eq!(
        (edit.user_id.clone(), edit.chat_data.as_str()),
        (input_user(ADA), "yours")
    );

    let data = client.profile_widget_data(PeerId::User(BEN)).await.unwrap();
    assert_eq!(data, Some(("{\"score\":3}".into(), 120)));
    let asked = &requests::<functions::bots::GetProfileWidgetPublicData>(&dc)[0];
    assert_eq!((asked.bot.clone(), asked.hash), (input_user(BEN), 0));
    assert_eq!(client.profile_widget_data(PeerId::User(MANAGED)).await.unwrap(), None);

    let query: enums::WidgetQueryType = types::WidgetQueryTypeData { with_wallet: true }.into();
    let answer = client
        .query_profile_widget(PeerId::User(BEN), query.clone(), b"abc")
        .await
        .unwrap();
    assert_eq!(answer.as_deref(), Some("echo 3"));
    let asked = &requests::<functions::bots::GetProfileWidgetQueryAnswer>(&dc)[0];
    assert_eq!(
        (asked.bot.clone(), asked.query_type.clone()),
        (input_user(BEN), query.clone())
    );
    assert_eq!(
        client
            .query_profile_widget(PeerId::User(BEN), query, b"")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn guest_chats_and_join_requests_are_answered() {
    let dc = fake().await;
    let client = client(&dc).await;

    let article = InlineArticle::article("a1", "Answer", InputMessage::html("<b>yes</b>"));
    let id = client.answer_guest_chat_query(3, article).await.unwrap();
    assert_eq!(
        id,
        types::InputBotInlineMessageID64 {
            dc_id: 2,
            owner_id: ADA,
            id: 77,
            access_hash: 88,
        }
        .into()
    );
    let asked = &requests::<functions::messages::SetBotGuestChatResult>(&dc)[0];
    assert_eq!(asked.query_id, 3);
    let enums::InputBotInlineResult::InputBotInlineResult(result) = &asked.result else {
        panic!("not an article: {:?}", asked.result);
    };
    assert_eq!((result.id.as_str(), result.title.as_deref()), ("a1", Some("Answer")));
    let enums::InputBotInlineMessage::Text(text) = &result.send_message else {
        panic!("not a text message");
    };
    assert_eq!(text.message, "yes");
    assert_eq!(
        text.entities,
        Some(vec![types::MessageEntityBold { offset: 0, length: 3 }.into()])
    );

    for (query_id, answer) in [
        (1, JoinRequestAnswer::Approve),
        (2, JoinRequestAnswer::Decline),
        (3, JoinRequestAnswer::Queue),
        (4, JoinRequestAnswer::WebView("https://example.com/check".into())),
    ] {
        client.answer_join_request_query(query_id, answer).await.unwrap();
    }
    let answers = requests::<functions::bots::SetJoinChatResults>(&dc);
    assert_eq!(
        answers
            .iter()
            .map(|a| (a.query_id, a.result.clone()))
            .collect::<Vec<_>>(),
        [
            (1, enums::JoinChatBotResult::Approved),
            (2, enums::JoinChatBotResult::Declined),
            (3, enums::JoinChatBotResult::Queued),
            (
                4,
                types::JoinChatBotResultWebView {
                    url: "https://example.com/check".into()
                }
                .into()
            ),
        ]
    );
}

#[tokio::test]
async fn managed_bots() {
    let dc = fake().await;
    let client = client(&dc).await;
    let managed = PeerId::User(MANAGED);

    assert!(client.check_bot_username("free_bot", false).await.unwrap());
    assert!(!client.check_bot_username("taken_bot", true).await.unwrap());
    let checks = requests::<functions::bots::CheckUsername>(&dc);
    assert_eq!(
        checks
            .iter()
            .map(|c| (c.username.as_str(), c.additional))
            .collect::<Vec<_>>(),
        [("free_bot", false), ("taken_bot", true)]
    );

    let created = client
        .create_bot("Helper", "helper_bot", PeerId::User(BEN), true)
        .await
        .unwrap();
    let enums::User::User(created) = created else {
        panic!("an empty user");
    };
    assert_eq!((created.id, created.username.as_deref()), (MANAGED, Some("helper_bot")));
    let asked = &requests::<functions::bots::CreateBot>(&dc)[0];
    assert!(asked.via_deeplink);
    assert_eq!(
        (asked.name.as_str(), asked.username.as_str(), asked.manager_id.clone()),
        ("Helper", "helper_bot", input_user(BEN))
    );

    assert_eq!(client.bot_token(managed, false).await.unwrap(), "2000:old");
    assert_eq!(client.bot_token(managed, true).await.unwrap(), "2000:new");
    let exports = requests::<functions::bots::ExportBotToken>(&dc);
    assert_eq!(exports[0].bot, input_user(MANAGED));

    let (restricted, users) = client.bot_access_settings(managed).await.unwrap();
    assert!(restricted);
    assert_eq!(users, [PeerId::User(ADA), PeerId::User(BEN)]);
    assert_eq!(
        requests::<functions::bots::GetAccessSettings>(&dc)[0].bot,
        input_user(MANAGED)
    );

    client
        .set_bot_access_settings(managed, true, &[PeerId::User(ADA)])
        .await
        .unwrap();
    client.set_bot_access_settings(managed, false, &[]).await.unwrap();
    let edits = requests::<functions::bots::EditAccessSettings>(&dc);
    assert_eq!(
        edits
            .iter()
            .map(|e| (e.restricted, e.bot.clone(), e.add_users.clone()))
            .collect::<Vec<_>>(),
        [
            (true, input_user(MANAGED), Some(vec![input_user(ADA)])),
            (false, input_user(MANAGED), None),
        ]
    );
}
