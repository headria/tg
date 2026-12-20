//! Pinned and chosen dialogs, peer settings, member tags and reactions,
//! personal channels, contact notes and backdrops, against a fake data
//! centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, PeerSettings, ThemeBackdrop};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const BEN: i64 = 501;
/// Only the answers know this user: the cache doesn't.
const CY: i64 = 502;
const GROUP: i64 = 300;
const BLOG: i64 = 301;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn user(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

/// A dialog with this user, pinned or not, whose top message is `id * 10`.
fn dialog(id: i64, pinned: bool) -> enums::Dialog {
    let mut bytes = Vec::new();
    0xfc89f7f3u32.serialize(&mut bytes);
    let flags: u32 = if pinned { 1 << 2 } else { 0 };
    flags.serialize(&mut bytes);
    user(id).serialize(&mut bytes);
    (id as i32 * 10).serialize(&mut bytes);
    for count in [0, 0, 4, 0, 0, 0] {
        count.serialize(&mut bytes);
    }
    no_notify_settings(&mut bytes);
    enums::Dialog::from_bytes(&bytes).unwrap()
}

fn peer_dialogs(ids: &[i64], pinned: bool) -> enums::messages::PeerDialogs {
    let mut dialogs: Vec<enums::Dialog> = ids.iter().map(|id| dialog(*id, pinned)).collect();
    // A folder in the list is left out.
    dialogs.push(
        types::DialogFolder {
            pinned: true,
            folder: types::Folder {
                autofill_new_broadcasts: false,
                autofill_public_groups: false,
                autofill_new_correspondents: false,
                id: 1,
                title: "Archive".into(),
                photo: None,
            }
            .into(),
            peer: user(ADA),
            top_message: 1,
            unread_muted_peers_count: 0,
            unread_unmuted_peers_count: 0,
            unread_muted_messages_count: 0,
            unread_unmuted_messages_count: 0,
        }
        .into(),
    );
    types::messages::PeerDialogs {
        topics: None,
        dialogs,
        messages: ids
            .iter()
            .flat_map(|id| {
                // A message with the same id in another chat is not the top one.
                [
                    fake_message(*id as i32 * 10, user(ME + id), 5, "elsewhere"),
                    fake_message(*id as i32 * 10, user(*id), 5, &format!("top {id}")),
                ]
            })
            .collect(),
        chats: Vec::new(),
        users: vec![fake_user(CY, CY * 7, "Cy", "cy")],
        state: types::updates::State {
            pts: 1,
            qts: 0,
            date: 1,
            seq: 0,
            unread_count: 0,
        }
        .into(),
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

fn raw_settings() -> types::PeerSettings {
    types::PeerSettings {
        report_spam: true,
        add_contact: true,
        block_contact: true,
        share_contact: false,
        need_contacts_exception: true,
        report_geo: false,
        autoarchived: true,
        invite_members: false,
        request_chat_broadcast: true,
        business_bot_paused: true,
        business_bot_can_reply: false,
        spam: false,
        geo_distance: Some(250),
        request_chat_title: Some("News".into()),
        request_chat_date: Some(1700),
        business_bot_id: Some(77),
        business_bot_manage_url: Some("https://t.me/bot?manage".into()),
        charge_paid_message_stars: Some(15),
        registration_month: Some("03.2019".into()),
        phone_country: Some("DE".into()),
        name_change_date: Some(1600),
        photo_change_date: None,
        bot_inviter_id: Some(78),
        bot_owner_id: None,
    }
}

/// Ada's full profile, with a note on her.
fn full_ada() -> Vec<u8> {
    // The bare type: no constructor id.
    let mut bytes = Vec::new();
    0u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    ADA.serialize(&mut bytes);
    0x2441c84bu32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    no_notify_settings(&mut bytes);
    0i32.serialize(&mut bytes);
    let mut full = types::UserFull::from_bytes(&bytes).unwrap();
    full.note = Some(
        types::TextWithEntities {
            text: "met at the conf".into(),
            entities: vec![types::MessageEntityItalic { offset: 0, length: 3 }.into()],
        }
        .into(),
    );
    enums::users::UserFull::from(types::users::UserFull {
        full_user: full.into(),
        chats: Vec::new(),
        users: vec![fake_user(ADA, ADA * 7, "Ada", "ada")],
    })
    .to_bytes()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetPinnedDialogs>() {
            let request = functions::messages::GetPinnedDialogs::from_bytes(&call.query).unwrap();
            let ids: &[i64] = if request.folder_id == 1 { &[BEN] } else { &[ADA, CY] };
            result(peer_dialogs(ids, true))
        } else if call.is::<functions::messages::GetPeerDialogs>() {
            let request = functions::messages::GetPeerDialogs::from_bytes(&call.query).unwrap();
            let ids: Vec<i64> = request
                .peers
                .iter()
                .map(|peer| match peer {
                    enums::InputDialogPeer::InputDialogPeer(peer) => match &peer.peer {
                        enums::InputPeer::User(user) => user.user_id,
                        other => panic!("not a user: {other:?}"),
                    },
                    other => panic!("a folder: {other:?}"),
                })
                .collect();
            result(peer_dialogs(&ids, false))
        } else if call.is::<functions::messages::GetSavedDialogsByID>() {
            let request = functions::messages::GetSavedDialogsByID::from_bytes(&call.query).unwrap();
            let monoforum = request.parent_peer.is_some();
            let dialogs = request
                .ids
                .iter()
                .map(|peer| {
                    let enums::InputPeer::User(peer) = peer else {
                        panic!("not a user: {peer:?}");
                    };
                    let peer = user(peer.user_id);
                    if monoforum {
                        types::MonoForumDialog {
                            unread_mark: true,
                            nopaid_messages_exception: false,
                            peer,
                            top_message: 3,
                            read_inbox_max_id: 2,
                            read_outbox_max_id: 1,
                            unread_count: 6,
                            unread_reactions_count: 0,
                            draft: None,
                        }
                        .into()
                    } else {
                        types::SavedDialog {
                            pinned: true,
                            peer,
                            top_message: 3,
                        }
                        .into()
                    }
                })
                .collect();
            result(enums::messages::SavedDialogs::from(types::messages::SavedDialogs {
                dialogs,
                messages: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetPeerSettings>() {
            result(enums::messages::PeerSettings::from(types::messages::PeerSettings {
                settings: raw_settings().into(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetPersonalChannelHistory>() {
            let request = functions::messages::GetPersonalChannelHistory::from_bytes(&call.query).unwrap();
            let below = if request.max_id == 0 { 50 } else { request.max_id };
            let messages = (request.min_id + 1..below)
                .rev()
                .take(request.limit as usize)
                .map(|id| fake_message(id, types::PeerChannel { channel_id: BLOG }.into(), id, "post"))
                .collect();
            result(enums::messages::Messages::from(types::messages::Messages {
                messages,
                topics: Vec::new(),
                chats: vec![fake_channel(BLOG, BLOG * 7, "Blog", "blog", false)],
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetShareThemeBackdrops>() {
            result(enums::ShareThemeBackdrops::from(types::ShareThemeBackdrops {
                hash: 3,
                backdrops: vec![types::ShareThemeBackdropOption {
                    backdrop_id: 4,
                    name: "Dusk".into(),
                    center_color: 0x112233,
                    edge_color: 0x445566,
                    pattern_color: 0x778899,
                    text_color: 0xffffff,
                }
                .into()],
            }))
        } else if call.is::<functions::messages::GetChats>() {
            let request = functions::messages::GetChats::from_bytes(&call.query).unwrap();
            assert_eq!(request.id, [78, 77]);
            // Group 78 is gone: the answer leaves it out.
            result(enums::messages::Chats::from(types::messages::Chats {
                chats: vec![fake_group(77, "Family", 4)],
            }))
        } else if call.is::<functions::channels::GetChannels>() {
            result(enums::messages::Chats::from(types::messages::ChatsSlice {
                count: 2,
                chats: vec![
                    fake_channel(BLOG, BLOG * 7, "Blog", "blog", false),
                    fake_channel(GROUP, GROUP * 7, "Group", "group", true),
                ],
            }))
        } else if call.is::<functions::users::GetFullUser>() {
            vec![Action::Result(full_ada())]
        } else if call.is::<functions::messages::EditChatParticipantRank>()
            || call.is::<functions::messages::DeleteParticipantReaction>()
        {
            result(no_updates())
        } else if call.is::<functions::messages::DeleteParticipantReactions>()
            || call.is::<functions::contacts::UpdateContactNote>()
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

fn cached(id: PeerId, kind: PeerKind) -> CachedPeer {
    let hash = match id {
        PeerId::User(id) | PeerId::Channel(id) | PeerId::Chat(id) => id * 7,
    };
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
    session.user_id = Some(ME);
    session.peers = vec![
        cached(PeerId::User(ADA), PeerKind::User),
        cached(PeerId::User(BEN), PeerKind::User),
        cached(PeerId::Channel(GROUP), PeerKind::Megagroup),
        cached(PeerId::Channel(BLOG), PeerKind::Broadcast),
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

fn input_user_peer(id: i64) -> enums::InputPeer {
    types::InputPeerUser {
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

fn input_user(id: i64) -> enums::InputUser {
    types::InputUser {
        user_id: id,
        access_hash: id * 7,
    }
    .into()
}

#[tokio::test]
async fn pinned_and_chosen_dialogs() {
    let dc = fake().await;
    let client = client(&dc).await;

    let pinned = client.pinned_dialogs(0).await.unwrap();
    assert_eq!(
        pinned
            .iter()
            .map(|d| (
                d.id(),
                d.pinned(),
                d.unread_count(),
                d.last_message.as_ref().map(|m| m.text().to_owned())
            ))
            .collect::<Vec<_>>(),
        [
            (PeerId::User(ADA), true, 4, Some("top 500".to_owned())),
            // Known from the answer alone.
            (PeerId::User(CY), true, 4, Some("top 502".to_owned())),
        ]
    );
    assert_eq!(pinned[1].chat.access_hash, Some(CY * 7));
    let archived = client.pinned_dialogs(1).await.unwrap();
    assert_eq!(archived.iter().map(|d| d.id()).collect::<Vec<_>>(), [PeerId::User(BEN)]);
    assert_eq!(
        requests::<functions::messages::GetPinnedDialogs>(&dc)
            .iter()
            .map(|r| r.folder_id)
            .collect::<Vec<_>>(),
        [0, 1]
    );

    let chosen = client
        .dialogs_of(&[PeerId::User(BEN), PeerId::User(ADA)])
        .await
        .unwrap();
    assert_eq!(
        chosen.iter().map(|d| (d.id(), d.pinned())).collect::<Vec<_>>(),
        [(PeerId::User(BEN), false), (PeerId::User(ADA), false)]
    );
    assert_eq!(
        requests::<functions::messages::GetPeerDialogs>(&dc)[0].peers,
        vec![
            types::InputDialogPeer {
                peer: input_user_peer(BEN)
            }
            .into(),
            types::InputDialogPeer {
                peer: input_user_peer(ADA)
            }
            .into(),
        ]
    );
}

#[tokio::test]
async fn saved_dialogs_by_chat() {
    let dc = fake().await;
    let client = client(&dc).await;

    let saved = client.saved_dialogs_of(None, &[PeerId::User(ADA)]).await.unwrap();
    assert_eq!(
        saved
            .iter()
            .map(|d| (d.chat, d.pinned, d.unread_count))
            .collect::<Vec<_>>(),
        [(PeerId::User(ADA), true, 0)]
    );
    assert_eq!(
        requests::<functions::messages::GetSavedDialogsByID>(&dc)[0].parent_peer,
        None
    );

    let direct = client
        .saved_dialogs_of(Some(PeerId::Channel(GROUP)), &[PeerId::User(ADA), PeerId::User(BEN)])
        .await
        .unwrap();
    assert_eq!(
        direct
            .iter()
            .map(|d| (d.chat, d.unread_count, d.unread_mark))
            .collect::<Vec<_>>(),
        [(PeerId::User(ADA), 6, true), (PeerId::User(BEN), 6, true)]
    );
    let asked = &requests::<functions::messages::GetSavedDialogsByID>(&dc)[1];
    assert_eq!(asked.parent_peer, Some(input_group()));
    assert_eq!(asked.ids, [input_user_peer(ADA), input_user_peer(BEN)]);
}

#[tokio::test]
async fn the_bar_at_the_top_of_a_chat() {
    let dc = fake().await;
    let client = client(&dc).await;

    let settings = client.peer_settings(PeerId::User(ADA)).await.unwrap();
    assert_eq!(
        settings,
        PeerSettings {
            report_spam: true,
            add_contact: true,
            block_contact: true,
            share_contact: false,
            need_contacts_exception: true,
            report_geo: false,
            autoarchived: true,
            invite_members: false,
            join_request: Some(("News".into(), 1700, true)),
            geo_distance: Some(250),
            business_bot: Some((PeerId::User(77), "https://t.me/bot?manage".into())),
            business_bot_paused: true,
            business_bot_can_reply: false,
            spam: false,
            paid_message_stars: Some(15),
            registration_month: Some("03.2019".into()),
            phone_country: Some("DE".into()),
            name_change_date: Some(1600),
            photo_change_date: None,
            bot_inviter: Some(PeerId::User(78)),
            bot_owner: None,
        }
    );
    assert_eq!(
        requests::<functions::messages::GetPeerSettings>(&dc)[0].peer,
        input_user_peer(ADA)
    );

    // The flags each say one thing.
    let mut raw = raw_settings();
    raw.request_chat_title = None;
    raw.business_bot_id = None;
    raw.share_contact = true;
    raw.report_geo = true;
    raw.invite_members = true;
    raw.business_bot_can_reply = true;
    raw.spam = true;
    raw.photo_change_date = Some(3);
    raw.bot_owner_id = Some(79);
    let other = PeerSettings::from_raw(&raw.into());
    assert_eq!((other.join_request, other.business_bot), (None, None));
    assert!(other.share_contact && other.report_geo && other.invite_members);
    assert!(other.business_bot_can_reply && other.spam);
    assert_eq!(
        (other.photo_change_date, other.bot_owner),
        (Some(3), Some(PeerId::User(79)))
    );
}

#[tokio::test]
async fn member_tags_and_reactions() {
    let dc = fake().await;
    let client = client(&dc).await;
    let group = PeerId::Channel(GROUP);
    let ada = PeerId::User(ADA);

    client.set_member_tag(group, ada, "mod").await.unwrap();
    let tag = &requests::<functions::messages::EditChatParticipantRank>(&dc)[0];
    assert_eq!(
        (tag.peer.clone(), tag.participant.clone(), tag.rank.as_str()),
        (input_group(), input_user_peer(ADA), "mod")
    );

    client.delete_member_reactions(group, ada, Some(9)).await.unwrap();
    let one = &requests::<functions::messages::DeleteParticipantReaction>(&dc)[0];
    assert_eq!(
        (one.peer.clone(), one.msg_id, one.participant.clone()),
        (input_group(), 9, input_user_peer(ADA))
    );
    assert!(requests::<functions::messages::DeleteParticipantReactions>(&dc).is_empty());
    client.delete_member_reactions(group, ada, None).await.unwrap();
    let all = &requests::<functions::messages::DeleteParticipantReactions>(&dc)[0];
    assert_eq!(
        (all.peer.clone(), all.participant.clone()),
        (input_group(), input_user_peer(ADA))
    );
    assert_eq!(requests::<functions::messages::DeleteParticipantReaction>(&dc).len(), 1);
}

#[tokio::test]
async fn chats_by_id() {
    let dc = fake().await;
    let client = client(&dc).await;

    let chats = client
        .get_chats(&[
            PeerId::Channel(GROUP),
            PeerId::Chat(78),
            PeerId::User(ADA),
            PeerId::Chat(77),
            PeerId::Channel(BLOG),
        ])
        .await
        .unwrap();
    let titles: Vec<Option<String>> = chats
        .iter()
        .map(|chat| {
            chat.as_ref().map(|chat| match chat {
                enums::Chat::Chat(chat) => chat.title.clone(),
                enums::Chat::Channel(channel) => channel.title.clone(),
                other => panic!("{other:?}"),
            })
        })
        .collect();
    assert_eq!(
        titles,
        [
            Some("Group".into()),
            None,
            None,
            Some("Family".into()),
            Some("Blog".into())
        ]
    );
    let asked = &requests::<functions::channels::GetChannels>(&dc)[0];
    assert_eq!(
        asked.id,
        [
            types::InputChannel {
                channel_id: GROUP,
                access_hash: GROUP * 7
            }
            .into(),
            types::InputChannel {
                channel_id: BLOG,
                access_hash: BLOG * 7
            }
            .into(),
        ]
    );

    // Only what is asked for is asked.
    assert_eq!(client.get_chats(&[PeerId::User(ADA)]).await.unwrap(), [None]);
    assert_eq!(requests::<functions::messages::GetChats>(&dc).len(), 1);
    assert_eq!(requests::<functions::channels::GetChannels>(&dc).len(), 1);
}

#[tokio::test]
async fn personal_channels_notes_and_backdrops() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    let posts = client.personal_channel_posts(ada, 3, 0, 0).await.unwrap();
    assert_eq!(posts.iter().map(|p| p.id()).collect::<Vec<_>>(), [49, 48, 47]);
    let posts = client.personal_channel_posts(ada, 10, 20, 17).await.unwrap();
    assert_eq!(posts.iter().map(|p| p.id()).collect::<Vec<_>>(), [19, 18]);
    let asked = &requests::<functions::messages::GetPersonalChannelHistory>(&dc)[1];
    assert_eq!(
        (
            asked.user_id.clone(),
            asked.limit,
            asked.max_id,
            asked.min_id,
            asked.hash
        ),
        (input_user(ADA), 10, 20, 17, 0)
    );

    let entities = vec![types::MessageEntityBold { offset: 0, length: 4 }.into()];
    client
        .set_contact_note(ada, "best friend", entities.clone())
        .await
        .unwrap();
    let note = &requests::<functions::contacts::UpdateContactNote>(&dc)[0];
    assert_eq!(
        (note.id.clone(), note.note.clone()),
        (
            input_user(ADA),
            types::TextWithEntities {
                text: "best friend".into(),
                entities
            }
            .into()
        )
    );
    let info = client.get_chat(ada).await.unwrap();
    assert_eq!(
        info.contact_note(),
        Some((
            "met at the conf".into(),
            vec![types::MessageEntityItalic { offset: 0, length: 3 }.into()]
        ))
    );

    assert_eq!(
        client.theme_backdrops().await.unwrap(),
        [ThemeBackdrop {
            id: 4,
            name: "Dusk".into(),
            center_color: 0x112233,
            edge_color: 0x445566,
            pattern_color: 0x778899,
            text_color: 0xffffff,
        }]
    );
}
