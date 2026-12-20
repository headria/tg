//! Emoji statuses, birthdays, colors and usernames, against a fake data
//! centre.

mod common;

use common::*;
use tg_client::{Birthday, CachedPeer, Client, EmojiStatus, PeerId, PeerKind, ProfileColor, SessionData};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn updates() -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

fn collectible() -> enums::EmojiStatus {
    types::EmojiStatusCollectible {
        collectible_id: 77,
        document_id: 8,
        title: "Lucky cat".into(),
        slug: "LuckyCat-1".into(),
        pattern_document_id: 9,
        center_color: 1,
        edge_color: 2,
        pattern_color: 3,
        text_color: 4,
        until: Some(50),
    }
    .into()
}

fn statuses(list: Vec<enums::EmojiStatus>) -> Vec<Action> {
    result(enums::account::EmojiStatuses::from(types::account::EmojiStatuses {
        hash: 1,
        statuses: list,
    }))
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::account::GetDefaultEmojiStatuses>() {
            statuses(vec![
                types::EmojiStatus {
                    document_id: 6,
                    until: None,
                }
                .into(),
                enums::EmojiStatus::Empty,
            ])
        } else if call.is::<functions::account::GetRecentEmojiStatuses>() {
            statuses(vec![types::EmojiStatus {
                document_id: 7,
                until: Some(40),
            }
            .into()])
        } else if call.is::<functions::account::GetCollectibleEmojiStatuses>() {
            statuses(vec![collectible()])
        } else if call.is::<functions::contacts::GetBirthdays>() {
            result(enums::contacts::ContactBirthdays::from(
                types::contacts::ContactBirthdays {
                    contacts: vec![types::ContactBirthday {
                        contact_id: ADA,
                        birthday: types::Birthday {
                            day: 10,
                            month: 12,
                            year: Some(1815),
                        }
                        .into(),
                    }
                    .into()],
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::channels::CheckUsername>() {
            let request = functions::channels::CheckUsername::from_bytes(&call.query).unwrap();
            match request.username.as_str() {
                "taken" => vec![Action::Error(400, "USERNAME_OCCUPIED")],
                "bad!" => vec![Action::Error(400, "USERNAME_INVALID")],
                "flood" => vec![Action::Error(400, "CHANNELS_ADMIN_PUBLIC_TOO_MUCH")],
                _ => vec![Action::Result(true.to_bytes())],
            }
        } else if call.is::<functions::channels::UpdateEmojiStatus>() || call.is::<functions::channels::UpdateColor>() {
            updates()
        } else if call.is::<functions::account::UpdateEmojiStatus>()
            || call.is::<functions::account::ClearRecentEmojiStatuses>()
            || call.is::<functions::account::UpdateBirthday>()
            || call.is::<functions::account::UpdatePersonalChannel>()
            || call.is::<functions::account::UpdateColor>()
            || call.is::<functions::channels::UpdateUsername>()
        {
            vec![Action::Result(true.to_bytes())]
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![CachedPeer {
        id: PeerId::Channel(NEWS),
        kind: PeerKind::Broadcast,
        access_hash: Some(31),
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

fn news() -> enums::InputChannel {
    types::InputChannel {
        channel_id: NEWS,
        access_hash: 31,
    }
    .into()
}

#[tokio::test]
async fn emoji_statuses_are_listed_and_set() {
    let dc = fake().await;
    let client = client(&dc).await;

    assert_eq!(client.default_emoji_statuses().await.unwrap(), [EmojiStatus::emoji(6)]);
    let recent = client.recent_emoji_statuses().await.unwrap();
    assert_eq!(
        recent,
        [EmojiStatus::Emoji {
            document_id: 7,
            until: Some(40)
        }]
    );
    assert_eq!(recent[0].until(), Some(40));
    let owned = client.collectible_emoji_statuses().await.unwrap();
    assert_eq!(
        owned,
        [EmojiStatus::Collectible {
            collectible_id: 77,
            document_id: 8,
            title: "Lucky cat".into(),
            slug: "LuckyCat-1".into(),
            until: Some(50),
        }]
    );
    assert_eq!(owned[0].until(), Some(50));

    client.set_emoji_status(Some(&recent[0])).await.unwrap();
    client.set_emoji_status(Some(&owned[0])).await.unwrap();
    client.set_emoji_status(None).await.unwrap();
    let set = requests::<functions::account::UpdateEmojiStatus>(&dc);
    assert_eq!(
        set.into_iter().map(|set| set.emoji_status).collect::<Vec<_>>(),
        [
            types::EmojiStatus {
                document_id: 7,
                until: Some(40)
            }
            .into(),
            types::InputEmojiStatusCollectible {
                collectible_id: 77,
                until: Some(50)
            }
            .into(),
            enums::EmojiStatus::Empty,
        ]
    );
    client.clear_recent_emoji_statuses().await.unwrap();
    assert_eq!(requests::<functions::account::ClearRecentEmojiStatuses>(&dc).len(), 1);

    client
        .set_chat_emoji_status(PeerId::Channel(NEWS), Some(&EmojiStatus::emoji(6)))
        .await
        .unwrap();
    let chat = &requests::<functions::channels::UpdateEmojiStatus>(&dc)[0];
    assert_eq!(chat.channel, news());
    assert_eq!(
        chat.emoji_status,
        types::EmojiStatus {
            document_id: 6,
            until: None
        }
        .into()
    );
}

#[tokio::test]
async fn the_profile_is_changed() {
    let dc = fake().await;
    let client = client(&dc).await;

    let birthday = Birthday {
        day: 29,
        month: 2,
        year: Some(2000),
    };
    client.set_birthday(Some(birthday)).await.unwrap();
    client.set_birthday(None).await.unwrap();
    let set = requests::<functions::account::UpdateBirthday>(&dc);
    assert_eq!(set[0].birthday, Some(birthday.to_raw()));
    assert_eq!(
        set[0].birthday,
        Some(
            types::Birthday {
                day: 29,
                month: 2,
                year: Some(2000)
            }
            .into()
        )
    );
    assert_eq!(set[1].birthday, None);
    assert_eq!(
        client.contact_birthdays().await.unwrap(),
        [(
            PeerId::User(ADA),
            Birthday {
                day: 10,
                month: 12,
                year: Some(1815)
            }
        )]
    );

    client.set_personal_channel(Some(PeerId::Channel(NEWS))).await.unwrap();
    client.set_personal_channel(None).await.unwrap();
    let channels = requests::<functions::account::UpdatePersonalChannel>(&dc);
    assert_eq!(
        (&channels[0].channel, &channels[1].channel),
        (&news(), &enums::InputChannel::Empty)
    );

    let color = ProfileColor {
        color: Some(3),
        background_emoji_id: Some(9),
    };
    client.set_profile_color(color, true).await.unwrap();
    client.set_profile_color(ProfileColor::default(), false).await.unwrap();
    client
        .set_profile_color(
            ProfileColor {
                color: Some(1),
                background_emoji_id: None,
            },
            false,
        )
        .await
        .unwrap();
    let colors = requests::<functions::account::UpdateColor>(&dc);
    assert!(colors[0].for_profile);
    assert_eq!(
        colors[0].color,
        Some(
            types::PeerColor {
                color: Some(3),
                background_emoji_id: Some(9)
            }
            .into()
        )
    );
    assert_eq!((colors[1].for_profile, &colors[1].color), (false, &None));
    assert_eq!(
        colors[2].color,
        Some(
            types::PeerColor {
                color: Some(1),
                background_emoji_id: None
            }
            .into()
        )
    );

    client.set_chat_color(PeerId::Channel(NEWS), color, true).await.unwrap();
    let chat = &requests::<functions::channels::UpdateColor>(&dc)[0];
    assert_eq!(
        (&chat.channel, chat.for_profile, chat.color, chat.background_emoji_id),
        (&news(), true, Some(3), Some(9))
    );

    let news_id = PeerId::Channel(NEWS);
    assert!(client.check_chat_username(news_id, "@free").await.unwrap());
    assert!(!client.check_chat_username(news_id, "taken").await.unwrap());
    assert!(!client.check_chat_username(news_id, "bad!").await.unwrap());
    assert!(client.check_chat_username(news_id, "flood").await.is_err());
    assert_eq!(requests::<functions::channels::CheckUsername>(&dc)[0].username, "free");
    client.set_chat_username(news_id, "@news").await.unwrap();
    let renamed = &requests::<functions::channels::UpdateUsername>(&dc)[0];
    assert_eq!((&renamed.channel, renamed.username.as_str()), (&news(), "news"));
}

#[tokio::test]
async fn the_session_is_exported_as_a_string() {
    let dc = fake().await;
    let client = client(&dc).await;
    let text = client.export_session_string().await.unwrap();
    let (session, api_id) = SessionData::from_session_string(&text).unwrap();
    assert_eq!(api_id, Some(API_ID));
    assert_eq!(
        (session.dc_id, session.user_id, session.bot),
        (Some(2), Some(ME), false)
    );
    assert_eq!(session.auth_keys[&2], key(2));
}
