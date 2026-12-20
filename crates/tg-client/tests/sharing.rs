//! Folder links, boosts and business connections, against fake data
//! centres.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::dispatcher::{BusinessConnection, BusinessMessage};
use tg_client::{CachedPeer, Client, FolderLinkInfo, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Cursor, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 300;
const TALK: i64 = 301;
/// How many boosts the fake has.
const BOOSTS: usize = 120;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn channel(id: i64) -> enums::Peer {
    types::PeerChannel { channel_id: id }.into()
}

fn updates(updates: Vec<enums::Update>) -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }))
}

fn invite(url: &str) -> enums::ExportedChatlistInvite {
    types::ExportedChatlistInvite {
        title: "Ours".into(),
        url: url.into(),
        peers: vec![channel(NEWS), channel(TALK)],
    }
    .into()
}

fn boost(n: usize) -> enums::Boost {
    types::Boost {
        gift: false,
        giveaway: false,
        unclaimed: false,
        id: format!("b{n}"),
        user_id: Some(ADA),
        giveaway_msg_id: None,
        date: 1,
        expires: 2,
        used_gift_slug: None,
        multiplier: None,
        stars: None,
    }
    .into()
}

fn my_boosts() -> Vec<Action> {
    result(enums::premium::MyBoosts::from(types::premium::MyBoosts {
        my_boosts: vec![
            types::MyBoost {
                slot: 1,
                peer: Some(channel(NEWS)),
                date: 3,
                expires: 4,
                cooldown_until_date: Some(5),
            }
            .into(),
            types::MyBoost {
                slot: 2,
                peer: None,
                date: 3,
                expires: 4,
                cooldown_until_date: None,
            }
            .into(),
        ],
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn folder() -> enums::DialogFilter {
    types::DialogFilterChatlist {
        has_my_invites: true,
        title_noanimate: false,
        id: 3,
        title: types::TextWithEntities {
            text: "Ours".into(),
            entities: Vec::new(),
        }
        .into(),
        emoticon: None,
        color: None,
        pinned_peers: Vec::new(),
        include_peers: Vec::new(),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::chatlists::ExportChatlistInvite>() {
            result(enums::chatlists::ExportedChatlistInvite::from(
                types::chatlists::ExportedChatlistInvite {
                    filter: folder(),
                    invite: invite("https://t.me/addlist/abc"),
                },
            ))
        } else if call.is::<functions::chatlists::EditExportedInvite>() {
            result(invite("https://t.me/addlist/abc"))
        } else if call.is::<functions::chatlists::GetExportedInvites>() {
            result(enums::chatlists::ExportedInvites::from(
                types::chatlists::ExportedInvites {
                    invites: vec![invite("https://t.me/addlist/abc"), invite("https://t.me/addlist/def")],
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::chatlists::CheckChatlistInvite>() {
            let request = functions::chatlists::CheckChatlistInvite::from_bytes(&call.query).unwrap();
            if request.slug == "abc" {
                result(enums::chatlists::ChatlistInvite::from(
                    types::chatlists::ChatlistInviteAlready {
                        filter_id: 3,
                        missing_peers: vec![channel(TALK)],
                        already_peers: vec![channel(NEWS)],
                        chats: Vec::new(),
                        users: Vec::new(),
                    },
                ))
            } else {
                result(enums::chatlists::ChatlistInvite::from(
                    types::chatlists::ChatlistInvite {
                        title_noanimate: false,
                        title: types::TextWithEntities {
                            text: "Theirs".into(),
                            entities: Vec::new(),
                        }
                        .into(),
                        emoticon: Some("📚".into()),
                        peers: vec![channel(NEWS)],
                        chats: Vec::new(),
                        users: Vec::new(),
                    },
                ))
            }
        } else if call.is::<functions::chatlists::JoinChatlistInvite>()
            || call.is::<functions::chatlists::JoinChatlistUpdates>()
            || call.is::<functions::chatlists::LeaveChatlist>()
        {
            updates(Vec::new())
        } else if call.is::<functions::chatlists::DeleteExportedInvite>()
            || call.is::<functions::chatlists::HideChatlistUpdates>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::chatlists::GetChatlistUpdates>() {
            result(enums::chatlists::ChatlistUpdates::from(
                types::chatlists::ChatlistUpdates {
                    missing_peers: vec![channel(TALK)],
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::chatlists::GetLeaveChatlistSuggestions>() {
            result(vec![channel(NEWS)])
        } else if call.is::<functions::premium::GetBoostsStatus>() {
            result(enums::premium::BoostsStatus::from(types::premium::BoostsStatus {
                my_boost: true,
                level: 2,
                current_level_boosts: 10,
                boosts: 14,
                gift_boosts: Some(1),
                next_level_boosts: Some(20),
                premium_audience: None,
                boost_url: "https://t.me/boost/news".into(),
                prepaid_giveaways: None,
                my_boost_slots: Some(vec![1]),
            }))
        } else if call.is::<functions::premium::GetBoostsList>() {
            let request = functions::premium::GetBoostsList::from_bytes(&call.query).unwrap();
            if request.gifts {
                // Two gift boosts, then an empty page that still names a next one.
                let (boosts, next) = match request.offset.as_str() {
                    "" => (vec![boost(1), boost(2)], "x"),
                    "x" => (Vec::new(), "y"),
                    _ => panic!("read past the end"),
                };
                return result(enums::premium::BoostsList::from(types::premium::BoostsList {
                    count: 2,
                    boosts,
                    next_offset: Some(next.into()),
                    users: Vec::new(),
                }));
            }
            let start: usize = if request.offset.is_empty() {
                0
            } else {
                request.offset.parse().unwrap()
            };
            let end = (start + request.limit as usize).min(BOOSTS);
            result(enums::premium::BoostsList::from(types::premium::BoostsList {
                count: BOOSTS as i32,
                boosts: (start..end).map(boost).collect(),
                next_offset: (end < BOOSTS).then(|| end.to_string()),
                users: Vec::new(),
            }))
        } else if call.is::<functions::premium::GetUserBoosts>() {
            result(enums::premium::BoostsList::from(types::premium::BoostsList {
                count: 1,
                boosts: vec![boost(7)],
                next_offset: None,
                users: Vec::new(),
            }))
        } else if call.is::<functions::premium::GetMyBoosts>() || call.is::<functions::premium::ApplyBoost>() {
            my_boosts()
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
        access_hash: Some(hash(id.id())),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }
}

fn peers() -> Vec<CachedPeer> {
    vec![
        known(PeerId::Channel(NEWS), PeerKind::Broadcast),
        known(PeerId::Channel(TALK), PeerKind::Megagroup),
        known(PeerId::User(ADA), PeerKind::User),
    ]
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = peers();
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
async fn folders_are_shared_by_links() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);
    let talk = PeerId::Channel(TALK);

    let (folder, link) = client.create_folder_link(3, "Ours", &[news, talk]).await.unwrap();
    assert!(folder.shared);
    assert_eq!(
        (folder.id, link.slug(), link.chats.as_slice()),
        (3, "abc", &[news, talk][..])
    );
    assert_eq!(link.title, "Ours");
    let made = &requests::<functions::chatlists::ExportChatlistInvite>(&dc)[0];
    assert_eq!((made.title.as_str(), made.peers.len()), ("Ours", 2));
    assert_eq!(made.chatlist, types::InputChatlistDialogFilter { filter_id: 3 }.into());

    client
        .edit_folder_link(3, "https://t.me/addlist/abc", Some("Mine"), None)
        .await
        .unwrap();
    client.edit_folder_link(3, "abc", None, Some(&[news])).await.unwrap();
    let edits = requests::<functions::chatlists::EditExportedInvite>(&dc);
    assert_eq!(
        (edits[0].slug.as_str(), edits[0].title.as_deref()),
        ("abc", Some("Mine"))
    );
    assert_eq!(edits[0].peers, None);
    assert_eq!(
        (edits[1].title.as_ref(), edits[1].peers.as_ref().map(Vec::len)),
        (None, Some(1))
    );

    let links = client.folder_links(3).await.unwrap();
    assert_eq!(links.iter().map(|link| link.slug()).collect::<Vec<_>>(), ["abc", "def"]);
    client.delete_folder_link(3, "https://t.me/addlist/def").await.unwrap();
    assert_eq!(
        requests::<functions::chatlists::DeleteExportedInvite>(&dc)[0].slug,
        "def"
    );

    assert_eq!(
        client.check_folder_link("t.me/addlist/abc").await.unwrap(),
        FolderLinkInfo::Added {
            folder_id: 3,
            missing: vec![talk],
            joined: vec![news],
        }
    );
    assert_eq!(
        client.check_folder_link("xyz").await.unwrap(),
        FolderLinkInfo::New {
            title: "Theirs".into(),
            emoticon: Some("📚".into()),
            chats: vec![news],
        }
    );
    client
        .join_folder_link("https://t.me/addlist/xyz", &[news])
        .await
        .unwrap();
    let joined = &requests::<functions::chatlists::JoinChatlistInvite>(&dc)[0];
    assert_eq!((joined.slug.as_str(), joined.peers.len()), ("xyz", 1));

    assert_eq!(client.folder_updates(3).await.unwrap(), [talk]);
    client.join_folder_updates(3, &[talk]).await.unwrap();
    assert_eq!(
        requests::<functions::chatlists::JoinChatlistUpdates>(&dc)[0]
            .peers
            .len(),
        1
    );
    client.hide_folder_updates(3).await.unwrap();
    assert_eq!(client.leave_folder_suggestions(3).await.unwrap(), [news]);
    client.leave_folder(3, &[news, talk]).await.unwrap();
    assert_eq!(requests::<functions::chatlists::LeaveChatlist>(&dc)[0].peers.len(), 2);
    assert_eq!(requests::<functions::chatlists::HideChatlistUpdates>(&dc).len(), 1);
}

#[tokio::test]
async fn boosts_are_listed_and_given() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    let status = client.boost_status(news).await.unwrap();
    assert_eq!(
        (
            status.level,
            status.boosts,
            status.current_level_boosts,
            status.next_level_boosts
        ),
        (2, 14, 10, Some(20))
    );
    assert_eq!(
        (status.gift_boosts, status.url.as_str()),
        (Some(1), "https://t.me/boost/news")
    );
    assert!(status.boosted);
    assert_eq!(status.my_slots, [1]);

    let mut all = client.boosts(news, false);
    let mut ids = Vec::new();
    while let Some(boost) = all.next().await.unwrap() {
        assert_eq!((boost.chat, boost.user), (news, Some(PeerId::User(ADA))));
        ids.push(boost.id);
    }
    assert_eq!(ids.len(), BOOSTS);
    assert_eq!(ids[100], "b100");
    let mut gifts = client.boosts(news, true).limit(3);
    assert!(gifts.next().await.unwrap().is_some());
    assert!(gifts.next().await.unwrap().is_some());
    assert!(gifts.next().await.unwrap().is_none());
    assert!(gifts.next().await.unwrap().is_none());
    let pages = requests::<functions::premium::GetBoostsList>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset.as_str(), page.limit, page.gifts))
            .collect::<Vec<_>>(),
        [("", 100, false), ("100", 100, false), ("", 3, true), ("x", 1, true)]
    );

    let theirs = client.user_boosts(news, PeerId::User(ADA)).await.unwrap();
    assert_eq!(theirs[0].id, "b7");
    let mine = client.my_boosts().await.unwrap();
    assert_eq!(
        (mine[0].slot, mine[0].chat, mine[0].cooldown_until),
        (1, Some(news), Some(5))
    );
    assert_eq!((mine[1].slot, mine[1].chat), (2, None));
    client.boost(news, Some(&[2])).await.unwrap();
    client.boost(news, None).await.unwrap();
    let applied = requests::<functions::premium::ApplyBoost>(&dc);
    assert_eq!(
        (applied[0].slots.as_deref(), applied[1].slots.as_deref()),
        (Some(&[2][..]), None)
    );
}

const TICKET: &[u8] = b"business ticket";
const WRAPPER: u32 = 0xdd289f8e;

/// A request wrapped for a business connection: its id and the request.
fn unwrap_business(query: &[u8]) -> Option<(String, Vec<u8>)> {
    if query[..4] != WRAPPER.to_le_bytes() {
        return None;
    }
    let mut cursor = Cursor::new(&query[4..]);
    let id = String::deserialize(&mut cursor).unwrap();
    let rest = query.len() - cursor.remaining();
    Some((id, query[rest..].to_vec()))
}

/// The answer to a request made for a business account. Its updates are
/// the account's, which the bot's own updates must not take in.
fn for_business(request: &[u8], id: i32) -> Vec<Action> {
    let constructor = u32::from_le_bytes(request[..4].try_into().unwrap());
    if constructor == functions::messages::DeleteMessages::CONSTRUCTOR_ID {
        return result(enums::messages::AffectedMessages::from(
            types::messages::AffectedMessages { pts: 11, pts_count: 1 },
        ));
    }
    let account_update = |message| -> enums::Update {
        types::UpdateBotNewBusinessMessage {
            connection_id: "conn".into(),
            message,
            reply_to_message: None,
            qts: 1,
        }
        .into()
    };
    if constructor == functions::messages::AddChatUser::CONSTRUCTOR_ID {
        // The updates come inside the answer.
        let message = fake_message(id, types::PeerChat { chat_id: 20 }.into(), 1_700_000_000, "");
        return result(enums::messages::InvitedUsers::from(types::messages::InvitedUsers {
            updates: types::Updates {
                updates: vec![account_update(message)],
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }
            .into(),
            missing_invitees: Vec::new(),
        }));
    }
    let text = if constructor == functions::messages::SendMessage::CONSTRUCTOR_ID {
        functions::messages::SendMessage::from_bytes(request).unwrap().message
    } else {
        String::new()
    };
    let message = fake_message(id, types::PeerUser { user_id: ADA }.into(), 1_700_000_000, &text);
    updates(vec![account_update(message)])
}

fn authorization() -> Vec<u8> {
    // auth.authorization with userEmpty: the client only needs the call to work.
    let mut out = Vec::new();
    0x2ea2c0d4u32.serialize(&mut out);
    0u32.serialize(&mut out);
    0xd3bc4b7au32.serialize(&mut out);
    ME.serialize(&mut out);
    out
}

#[tokio::test]
async fn business_connections_wrap_requests_and_go_to_their_data_centre() {
    type Log = Arc<Mutex<Vec<String>>>;
    let log: Log = Arc::default();
    let seen = log.clone();
    let home = FakeDc::start(2, move |call| {
        if let Some((id, request)) = unwrap_business(&call.query) {
            seen.lock().unwrap().push(format!("dc2 {id}"));
            return for_business(&request, 70);
        }
        if call.is::<functions::account::GetBotBusinessConnection>() {
            seen.lock().unwrap().push("dc2 lookup".into());
            return updates(vec![types::UpdateBotBusinessConnect {
                connection: types::BotBusinessConnection {
                    disabled: false,
                    connection_id: "far".into(),
                    user_id: ADA,
                    dc_id: 4,
                    date: 1,
                    rights: None,
                }
                .into(),
                qts: 0,
            }
            .into()]);
        }
        if call.is::<functions::updates::GetState>() {
            return result(enums::updates::State::from(types::updates::State {
                pts: 10,
                qts: 0,
                date: 1,
                seq: 0,
                unread_count: 0,
            }));
        }
        if call.is::<functions::auth::ExportAuthorization>() {
            let exported: enums::auth::ExportedAuthorization = types::auth::ExportedAuthorization {
                id: 9,
                bytes: TICKET.to_vec(),
            }
            .into();
            return vec![Action::Result(exported.to_bytes())];
        }
        panic!("an unexpected request on DC 2");
    })
    .await;
    let seen = log.clone();
    let mut authorized = false;
    let far = FakeDc::start(4, move |call| {
        if call.is::<functions::auth::ImportAuthorization>() {
            // Signing in there is the bot's own: not wrapped.
            authorized = true;
            return vec![Action::Result(authorization())];
        }
        let (id, request) = unwrap_business(&call.query).expect("a business request");
        if !authorized {
            return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
        }
        seen.lock().unwrap().push(format!("dc4 {id}"));
        for_business(&request, 80)
    })
    .await;
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(ME);
    session.peers = peers();
    let client = Client::connect(config(&[(2, &home), (4, &far)]), session)
        .await
        .unwrap();
    let ada = PeerId::User(ADA);
    let waiting = {
        let client = client.clone();
        tokio::spawn(async move { client.next_update().await })
    };
    eventually("the update state is fetched", || {
        !requests::<functions::updates::GetState>(&home).is_empty()
    })
    .await;

    let here = BusinessConnection {
        id: "conn".into(),
        user: ada,
        dc_id: 2,
        date: 1,
        disabled: false,
        rights: None,
    };
    let business = client.business(&here);
    assert_eq!(business.business_connection_id(), Some("conn"));
    assert_eq!(client.business_connection_id(), None);
    let sent = business.send_message(ada, "We're open").await.unwrap();
    assert_eq!((sent.id(), sent.text()), (70, "We're open"));
    let message = |connection_id: &str| BusinessMessage {
        connection_id: connection_id.into(),
        message: tg_client::Message::from(fake_message(1, types::PeerUser { user_id: ADA }.into(), 1, "hi")),
        reply_to: None,
    };
    // Known from the connection: no lookup.
    let again = client.business_for(&message("conn")).await.unwrap();
    assert_eq!(again.send_message(ada, "Still").await.unwrap().id(), 70);

    // Looked up by the bot itself, even from a business account's client.
    let far_connection = business.business_connection("far").await.unwrap();
    assert_eq!((far_connection.dc_id, far_connection.user), (4, ada));
    let far_business = client.business_for(&message("far")).await.unwrap();
    let sent = far_business.send_message(ada, "Hello").await.unwrap();
    assert_eq!(sent.id(), 80);
    assert_eq!(far_business.delete_messages(ada, &[80], true).await.unwrap(), 1);
    assert!(far_business
        .add_members(PeerId::Chat(20), &[ada])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        *log.lock().unwrap(),
        ["dc2 conn", "dc2 conn", "dc2 lookup", "dc4 far", "dc4 far", "dc4 far"]
    );
    // None of the account's updates reached the bot's.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!waiting.is_finished());
    waiting.abort();
}
