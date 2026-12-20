//! Notification settings, top peers and counts, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, NotifyScope, NotifySettings, PeerId, PeerKind, Sound, TopPeerCategory};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ADA: i64 = 6;
const SHOP: i64 = 5;
const TALK: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn settings(mute_until: i32) -> enums::PeerNotifySettings {
    types::PeerNotifySettings {
        show_previews: Some(true),
        silent: Some(false),
        mute_until: Some(mute_until),
        ios_sound: Some(enums::NotificationSound::Default),
        android_sound: Some(types::NotificationSoundRingtone { id: 3 }.into()),
        // The desktop's comes first, when there is one.
        other_sound: (mute_until == i32::MAX).then(|| types::NotificationSoundRingtone { id: 8 }.into()),
        stories_muted: Some(true),
        stories_hide_sender: Some(false),
        stories_ios_sound: Some(enums::NotificationSound::Default),
        stories_android_sound: None,
        stories_other_sound: None,
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::account::GetNotifySettings>() {
            result(settings(50))
        } else if call.is::<functions::account::UpdateNotifySettings>()
            || call.is::<functions::account::ResetNotifySettings>()
            || call.is::<functions::contacts::ResetTopPeerRating>()
            || call.is::<functions::contacts::ToggleTopPeers>()
        {
            result(true)
        } else if call.is::<functions::account::GetNotifyExceptions>() {
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    types::UpdateNotifySettings {
                        peer: types::NotifyPeer {
                            peer: types::PeerUser { user_id: ADA }.into(),
                        }
                        .into(),
                        notify_settings: settings(i32::MAX),
                    }
                    .into(),
                    // Not one chat's: left out.
                    types::UpdateNotifySettings {
                        peer: enums::NotifyPeer::NotifyUsers,
                        notify_settings: settings(0),
                    }
                    .into(),
                ],
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else if call.is::<functions::contacts::GetTopPeers>() {
            let request = functions::contacts::GetTopPeers::from_bytes(&call.query).unwrap();
            if request.limit == 0 {
                return result(enums::contacts::TopPeers::Disabled);
            }
            result(enums::contacts::TopPeers::from(types::contacts::TopPeers {
                categories: vec![
                    types::TopPeerCategoryPeers {
                        category: enums::TopPeerCategory::Correspondents,
                        count: 2,
                        peers: vec![
                            types::TopPeer {
                                peer: types::PeerUser { user_id: ADA }.into(),
                                rating: 2.5,
                            }
                            .into(),
                            types::TopPeer {
                                peer: types::PeerUser { user_id: SHOP }.into(),
                                rating: 0.5,
                            }
                            .into(),
                        ],
                    }
                    .into(),
                    types::TopPeerCategoryPeers {
                        category: enums::TopPeerCategory::BotsPM,
                        count: 9,
                        peers: Vec::new(),
                    }
                    .into(),
                ],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetDialogs>() {
            let request = functions::messages::GetDialogs::from_bytes(&call.query).unwrap();
            match request.folder_id {
                None => result(enums::messages::Dialogs::from(types::messages::DialogsSlice {
                    count: 42,
                    dialogs: Vec::new(),
                    messages: Vec::new(),
                    chats: Vec::new(),
                    users: Vec::new(),
                    topics: None,
                })),
                Some(1) => result(enums::messages::Dialogs::from(types::messages::Dialogs {
                    dialogs: Vec::new(),
                    messages: Vec::new(),
                    chats: Vec::new(),
                    users: Vec::new(),
                    topics: None,
                })),
                Some(_) => result(enums::messages::Dialogs::from(types::messages::DialogsNotModified {
                    count: 7,
                })),
            }
        } else if call.is::<functions::photos::GetUserPhotos>() {
            let request = functions::photos::GetUserPhotos::from_bytes(&call.query).unwrap();
            match request.user_id {
                enums::InputUser::InputUser(user) if user.user_id == SHOP => {
                    result(enums::photos::Photos::from(types::photos::PhotosSlice {
                        count: 12,
                        photos: Vec::new(),
                        users: Vec::new(),
                    }))
                }
                _ => result(enums::photos::Photos::from(types::photos::Photos {
                    photos: vec![enums::Photo::Empty(types::PhotoEmpty { id: 1 })],
                    users: Vec::new(),
                })),
            }
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

fn known(id: PeerId, kind: PeerKind) -> CachedPeer {
    CachedPeer {
        id,
        kind,
        access_hash: Some(id.id() * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(1000);
    session.peers = vec![
        known(PeerId::User(ADA), PeerKind::User),
        known(PeerId::User(SHOP), PeerKind::User),
        known(PeerId::Channel(TALK), PeerKind::Megagroup),
    ];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

#[tokio::test]
async fn notifications_are_read_and_set() {
    let dc = fake().await;
    let client = client(&dc).await;

    let read = client
        .notify_settings(NotifyScope::Chat(PeerId::User(ADA)))
        .await
        .unwrap();
    assert_eq!(
        read,
        NotifySettings {
            show_previews: Some(true),
            silent: Some(false),
            mute_until: Some(50),
            // The phone's, with no desktop sound.
            sound: Some(Sound::Ringtone(3)),
            stories_muted: Some(true),
            stories_hide_sender: Some(false),
            stories_sound: Some(Sound::Default),
        }
    );
    for scope in [
        NotifyScope::Topic(PeerId::Channel(TALK), 4),
        NotifyScope::Users,
        NotifyScope::Groups,
        NotifyScope::Channels,
    ] {
        client.notify_settings(scope).await.unwrap();
    }
    assert_eq!(
        requests::<functions::account::GetNotifySettings>(&dc)
            .into_iter()
            .map(|request| request.peer)
            .collect::<Vec<_>>(),
        [
            types::InputNotifyPeer { peer: ada() }.into(),
            types::InputNotifyForumTopic {
                peer: types::InputPeerChannel {
                    channel_id: TALK,
                    access_hash: TALK * 7
                }
                .into(),
                top_msg_id: 4
            }
            .into(),
            enums::InputNotifyPeer::InputNotifyUsers,
            enums::InputNotifyPeer::InputNotifyChats,
            enums::InputNotifyPeer::InputNotifyBroadcasts,
        ]
    );

    let sounds = NotifySettings {
        silent: Some(true),
        sound: Some(Sound::Local {
            title: "Bell".into(),
            data: "bell.ogg".into(),
        }),
        stories_sound: Some(Sound::Default),
        ..NotifySettings::default()
    };
    client.set_notify_settings(NotifyScope::Groups, &sounds).await.unwrap();
    client.mute_chat(PeerId::User(ADA), None).await.unwrap();
    client.mute_chat(PeerId::User(ADA), Some(99)).await.unwrap();
    client.unmute_chat(PeerId::User(ADA)).await.unwrap();
    let set = requests::<functions::account::UpdateNotifySettings>(&dc);
    assert_eq!(set[0].peer, enums::InputNotifyPeer::InputNotifyChats);
    assert_eq!(
        set[0].settings,
        types::InputPeerNotifySettings {
            show_previews: None,
            silent: Some(true),
            mute_until: None,
            sound: Some(
                types::NotificationSoundLocal {
                    title: "Bell".into(),
                    data: "bell.ogg".into()
                }
                .into()
            ),
            stories_muted: None,
            stories_hide_sender: None,
            stories_sound: Some(enums::NotificationSound::Default),
        }
        .into()
    );
    let mutes: Vec<_> = set[1..]
        .iter()
        .map(|request| {
            let enums::InputPeerNotifySettings::InputPeerNotifySettings(settings) = &request.settings;
            (request.peer.clone(), settings.mute_until, settings.silent)
        })
        .collect();
    let chat: enums::InputNotifyPeer = types::InputNotifyPeer { peer: ada() }.into();
    assert_eq!(
        mutes,
        [
            (chat.clone(), Some(i32::MAX), None),
            (chat.clone(), Some(99), None),
            (chat, Some(0), None)
        ]
    );

    client.reset_notify_settings().await.unwrap();
    assert_eq!(requests::<functions::account::ResetNotifySettings>(&dc).len(), 1);

    let exceptions = client.notify_exceptions(None).await.unwrap();
    assert_eq!(exceptions.len(), 1);
    assert_eq!(exceptions[0].0, PeerId::User(ADA));
    assert!(exceptions[0].1.is_muted_at(2_000_000_000));
    assert_eq!(exceptions[0].1.sound, Some(Sound::Ringtone(8)));
    client.notify_exceptions(Some(NotifyScope::Users)).await.unwrap();
    let asked = requests::<functions::account::GetNotifyExceptions>(&dc);
    assert_eq!(
        (&asked[0].peer, &asked[1].peer),
        (&None, &Some(enums::InputNotifyPeer::InputNotifyUsers))
    );
    assert!(!asked[0].compare_sound && !asked[0].compare_stories);
}

#[tokio::test]
async fn top_peers_and_counts() {
    let dc = fake().await;
    let client = client(&dc).await;

    let top = client
        .top_peers(&[TopPeerCategory::Correspondents, TopPeerCategory::BotsPm], 10)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(top.len(), 2);
    assert_eq!((top[0].category, top[0].count), (TopPeerCategory::Correspondents, 2));
    assert_eq!(top[0].peers, [(PeerId::User(ADA), 2.5), (PeerId::User(SHOP), 0.5)]);
    assert_eq!(
        (top[1].category, top[1].count, top[1].peers.len()),
        (TopPeerCategory::BotsPm, 9, 0)
    );
    assert_eq!(client.top_peers(&TopPeerCategory::ALL, 0).await.unwrap(), None);
    let asked = requests::<functions::contacts::GetTopPeers>(&dc);
    let flags = |request: &functions::contacts::GetTopPeers| {
        [
            request.correspondents,
            request.bots_pm,
            request.bots_inline,
            request.bots_app,
            request.bots_guestchat,
            request.phone_calls,
            request.forward_users,
            request.forward_chats,
            request.groups,
            request.channels,
        ]
    };
    assert_eq!(
        flags(&asked[0]),
        [true, true, false, false, false, false, false, false, false, false]
    );
    assert_eq!(flags(&asked[1]), [true; 10]);
    assert_eq!((asked[0].limit, asked[0].offset, asked[0].hash), (10, 0, 0));

    client
        .reset_top_peer(TopPeerCategory::Groups, PeerId::User(ADA))
        .await
        .unwrap();
    let reset = &requests::<functions::contacts::ResetTopPeerRating>(&dc)[0];
    assert_eq!(
        (&reset.category, &reset.peer),
        (&enums::TopPeerCategory::Groups, &ada())
    );
    client.set_top_peers_enabled(false).await.unwrap();
    client.set_top_peers_enabled(true).await.unwrap();
    assert_eq!(
        requests::<functions::contacts::ToggleTopPeers>(&dc)
            .iter()
            .map(|request| request.enabled)
            .collect::<Vec<_>>(),
        [false, true]
    );

    assert_eq!(client.dialogs_count(None).await.unwrap(), 42);
    assert_eq!(client.dialogs_count(Some(1)).await.unwrap(), 0);
    assert_eq!(client.dialogs_count(Some(2)).await.unwrap(), 7);
    let asked = requests::<functions::messages::GetDialogs>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|request| (request.folder_id, request.limit))
            .collect::<Vec<_>>(),
        [(None, 1), (Some(1), 1), (Some(2), 1)]
    );

    assert_eq!(client.profile_photos_count(PeerId::User(SHOP)).await.unwrap(), 12);
    assert_eq!(client.profile_photos_count(PeerId::User(ADA)).await.unwrap(), 1);
    assert_eq!(requests::<functions::photos::GetUserPhotos>(&dc)[0].limit, 1);
}
