//! Bot games, the menu button, default admin rights and web app answers,
//! against fake data centres.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::{AdminRights, CachedPeer, Client, HighScore, InlineArticle, MenuButton, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const BOT: i64 = 900;
const ADA: i64 = 5;
const TICKET: &[u8] = b"games ticket";

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn scores() -> Vec<Action> {
    result(enums::messages::HighScores::from(types::messages::HighScores {
        scores: vec![
            types::HighScore {
                pos: 1,
                user_id: 7,
                score: 900,
            }
            .into(),
            types::HighScore {
                pos: 2,
                user_id: ADA,
                score: 450,
            }
            .into(),
        ],
        users: Vec::new(),
    }))
}

fn no_updates() -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

fn authorization() -> Vec<u8> {
    let mut out = Vec::new();
    0x2ea2c0d4u32.serialize(&mut out);
    0u32.serialize(&mut out);
    0xd3bc4b7au32.serialize(&mut out);
    BOT.serialize(&mut out);
    out
}

fn inline_id() -> enums::InputBotInlineMessageID {
    types::InputBotInlineMessageID64 {
        dc_id: 4,
        owner_id: ADA,
        id: 12,
        access_hash: 34,
    }
    .into()
}

async fn fakes(log: Arc<Mutex<Vec<&'static str>>>) -> (FakeDc, FakeDc) {
    let seen = log.clone();
    let home = FakeDc::start(2, move |call| {
        if call.is::<functions::messages::SendMedia>() {
            let request = functions::messages::SendMedia::from_bytes(&call.query).unwrap();
            let mut message = fake_message(30, types::PeerUser { user_id: ADA }.into(), 1, "");
            if let (enums::Message::Message(message), enums::InputMedia::Game(_)) = (&mut message, &request.media) {
                message.out = true;
            }
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    types::UpdateMessageID {
                        id: 30,
                        random_id: request.random_id,
                    }
                    .into(),
                    types::UpdateNewMessage {
                        message,
                        pts: 0,
                        pts_count: 0,
                    }
                    .into(),
                ],
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else if call.is::<functions::messages::SetGameScore>() {
            no_updates()
        } else if call.is::<functions::messages::GetGameHighScores>() {
            scores()
        } else if call.is::<functions::bots::GetBotMenuButton>() {
            let request = functions::bots::GetBotMenuButton::from_bytes(&call.query).unwrap();
            match request.user_id {
                enums::InputUser::Empty => result(enums::BotMenuButton::Commands),
                _ => result(enums::BotMenuButton::from(types::BotMenuButton {
                    text: "Open".into(),
                    url: "https://example.com/app".into(),
                })),
            }
        } else if call.is::<functions::bots::SetBotMenuButton>()
            || call.is::<functions::bots::SetBotGroupDefaultAdminRights>()
            || call.is::<functions::bots::SetBotBroadcastDefaultAdminRights>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::SendWebViewResultMessage>() {
            result(enums::WebViewMessageSent::from(types::WebViewMessageSent {
                msg_id: Some(inline_id()),
            }))
        } else if call.is::<functions::auth::ExportAuthorization>() {
            result(enums::auth::ExportedAuthorization::from(
                types::auth::ExportedAuthorization {
                    id: 9,
                    bytes: TICKET.to_vec(),
                },
            ))
        } else {
            panic!("an unexpected request on DC 2");
        }
    })
    .await;
    let mut authorized = false;
    let far = FakeDc::start(4, move |call| {
        if call.is::<functions::auth::ImportAuthorization>() {
            authorized = true;
            return vec![Action::Result(authorization())];
        }
        if !authorized {
            return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
        }
        if call.is::<functions::messages::SetInlineGameScore>() {
            seen.lock().unwrap().push("dc4 score");
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::GetInlineGameHighScores>() {
            seen.lock().unwrap().push("dc4 scores");
            scores()
        } else {
            panic!("an unexpected request on DC 4");
        }
    })
    .await;
    (home, far)
}

async fn client(home: &FakeDc, far: &FakeDc) -> Client {
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(BOT);
    session.bot = true;
    session.peers = vec![CachedPeer {
        id: PeerId::User(ADA),
        kind: PeerKind::User,
        access_hash: Some(55),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }];
    Client::connect(config(&[(2, home), (4, far)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn ada_user() -> enums::InputUser {
    types::InputUser {
        user_id: ADA,
        access_hash: 55,
    }
    .into()
}

#[tokio::test]
async fn games_are_sent_and_scored() {
    let log = Arc::default();
    let (home, far) = fakes(Arc::clone(&log)).await;
    let client = client(&home, &far).await;
    let ada = PeerId::User(ADA);

    let sent = client.send_game(ada, "racer").await.unwrap();
    assert_eq!(sent.id(), 30);
    assert_eq!(
        requests::<functions::messages::SendMedia>(&home)[0].media,
        types::InputMediaGame {
            id: types::InputGameShortName {
                bot_id: enums::InputUser::InputUserSelf,
                short_name: "racer".into(),
            }
            .into(),
        }
        .into()
    );

    client.set_game_score(ada, 30, ada, 450, true, false).await.unwrap();
    client.set_game_score(ada, 30, ada, 500, false, true).await.unwrap();
    let set = requests::<functions::messages::SetGameScore>(&home);
    assert_eq!(
        set.iter()
            .map(|set| (set.id, set.score, set.force, set.edit_message))
            .collect::<Vec<_>>(),
        [(30, 450, true, false), (30, 500, false, true)]
    );
    assert_eq!(set[0].user_id, ada_user());

    let expected = [
        HighScore {
            position: 1,
            user: PeerId::User(7),
            score: 900,
        },
        HighScore {
            position: 2,
            user: ada,
            score: 450,
        },
    ];
    assert_eq!(client.game_high_scores(ada, 30, ada).await.unwrap(), expected);
    let asked = &requests::<functions::messages::GetGameHighScores>(&home)[0];
    assert_eq!((asked.id, &asked.user_id), (30, &ada_user()));

    // Inline games live on the data centre that their id names.
    client
        .set_inline_game_score(&inline_id(), ada, 70, true, true)
        .await
        .unwrap();
    assert_eq!(
        client.inline_game_high_scores(&inline_id(), ada).await.unwrap(),
        expected
    );
    assert_eq!(*log.lock().unwrap(), ["dc4 score", "dc4 scores"]);
    let inline = &requests::<functions::messages::SetInlineGameScore>(&far)[0];
    assert_eq!(
        (
            &inline.id,
            &inline.user_id,
            inline.score,
            inline.force,
            inline.edit_message
        ),
        (&inline_id(), &ada_user(), 70, true, true)
    );
}

#[tokio::test]
async fn the_menu_button_and_default_rights_are_set() {
    let (home, far) = fakes(Arc::default()).await;
    let client = client(&home, &far).await;
    let ada = PeerId::User(ADA);
    let app = MenuButton::WebApp {
        text: "Open".into(),
        url: "https://example.com/app".into(),
    };

    assert_eq!(client.menu_button(None).await.unwrap(), MenuButton::Commands);
    assert_eq!(client.menu_button(Some(ada)).await.unwrap(), app);
    let asked = requests::<functions::bots::GetBotMenuButton>(&home);
    assert_eq!(
        (&asked[0].user_id, &asked[1].user_id),
        (&enums::InputUser::Empty, &ada_user())
    );

    client.set_menu_button(Some(ada), &app).await.unwrap();
    client.set_menu_button(None, &MenuButton::Default).await.unwrap();
    client.set_menu_button(None, &MenuButton::Commands).await.unwrap();
    let set = requests::<functions::bots::SetBotMenuButton>(&home);
    assert_eq!(
        set.iter().map(|set| (&set.user_id, &set.button)).collect::<Vec<_>>(),
        [
            (&ada_user(), &app.to_raw()),
            (&enums::InputUser::Empty, &enums::BotMenuButton::Default),
            (&enums::InputUser::Empty, &enums::BotMenuButton::Commands),
        ]
    );
    assert_eq!(MenuButton::from_raw(&app.to_raw()), app);
    assert_eq!(
        MenuButton::from_raw(&enums::BotMenuButton::Default),
        MenuButton::Default
    );

    let rights = AdminRights {
        delete_messages: true,
        ..AdminRights::default()
    };
    client.set_default_admin_rights(rights, false).await.unwrap();
    client
        .set_default_admin_rights(AdminRights::default(), true)
        .await
        .unwrap();
    assert_eq!(
        requests::<functions::bots::SetBotGroupDefaultAdminRights>(&home)[0].admin_rights,
        rights.to_raw().into()
    );
    assert_eq!(
        requests::<functions::bots::SetBotBroadcastDefaultAdminRights>(&home)[0].admin_rights,
        AdminRights::default().to_raw().into()
    );
}

#[tokio::test]
async fn web_apps_are_answered() {
    let (home, far) = fakes(Arc::default()).await;
    let client = client(&home, &far).await;
    let id = client
        .answer_web_app_query("q1", InlineArticle::article("a", "Done", "Booked"))
        .await
        .unwrap();
    assert_eq!(id, Some(inline_id()));
    let request = &requests::<functions::messages::SendWebViewResultMessage>(&home)[0];
    assert_eq!(request.bot_query_id, "q1");
    let enums::InputBotInlineResult::InputBotInlineResult(result) = &request.result else {
        panic!("not an article")
    };
    assert_eq!((result.id.as_str(), result.title.as_deref()), ("a", Some("Done")));
}
