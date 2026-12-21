//! Dialogs, chats and members, against a fake data centre.

mod common;

use common::*;
use tg_client::{AdminRights, Client, Error, FullChat, MemberFilter, MemberStatus, PeerId, PeerKind, Permissions};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
/// A user who is in no chat.
const STRANGER: i64 = 6;
/// A supergroup, `@club`.
const CLUB: i64 = 77;
/// A basic group.
const GROUP: i64 = 33;
/// The fake's chat list: users 1 to this, each with one message.
const DIALOGS: i64 = 150;
/// How many members the supergroup has.
const MEMBERS: i32 = 450;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn updates_with_chat(chat: enums::Chat) -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: vec![chat],
        date: 1_700_000_000,
        seq: 0,
    }
    .into()
}

/// A page of the chat list, after the dialog with `offset_peer`.
fn dialogs_page(request: &functions::messages::GetDialogs) -> Vec<u8> {
    let after = match &request.offset_peer {
        enums::InputPeer::User(user) => {
            assert_eq!(user.access_hash, hash(user.user_id), "the offset peer has its hash");
            user.user_id
        }
        enums::InputPeer::Empty => 0,
        other => panic!("an offset peer the fake doesn't list: {other:?}"),
    };
    let ids: Vec<i64> = (after + 1..=DIALOGS).take(request.limit as usize).collect();
    let page: enums::messages::Dialogs = types::messages::DialogsSlice {
        count: DIALOGS as i32,
        topics: None,
        dialogs: ids
            .iter()
            .map(|id| {
                let mut bytes = Vec::new();
                0xfc89f7f3u32.serialize(&mut bytes);
                // Pinned for the first, archived for the second.
                let flags: u32 = match id {
                    1 => 1 << 2,
                    2 => 1 << 4,
                    _ => 0,
                };
                flags.serialize(&mut bytes);
                PeerId::User(*id).to_peer().serialize(&mut bytes);
                (*id as i32 * 10).serialize(&mut bytes);
                for count in [0, 0, *id as i32 % 3, 0, 0, 0] {
                    count.serialize(&mut bytes);
                }
                no_notify_settings(&mut bytes);
                if *id == 2 {
                    1i32.serialize(&mut bytes);
                }
                enums::Dialog::from_bytes(&bytes).unwrap()
            })
            .collect(),
        messages: ids
            .iter()
            .map(|id| {
                fake_message(
                    *id as i32 * 10,
                    PeerId::User(*id).to_peer(),
                    2_000_000_000 - *id as i32,
                    &format!("hi from {id}"),
                )
            })
            .collect(),
        chats: Vec::new(),
        users: ids
            .iter()
            .map(|id| fake_user(*id, hash(*id), &format!("User {id}"), &format!("user{id}")))
            .collect(),
    }
    .into();
    page.to_bytes()
}

fn channel_full() -> Vec<u8> {
    const PARTICIPANTS_COUNT: u32 = 1 << 0;
    const PINNED: u32 = 1 << 5;
    const LINKED: u32 = 1 << 14;
    let mut full = Vec::new();
    0xc4c4dd40u32.serialize(&mut full);
    (PARTICIPANTS_COUNT | PINNED | LINKED).serialize(&mut full);
    0u32.serialize(&mut full);
    CLUB.serialize(&mut full);
    "A club for testing".serialize(&mut full);
    MEMBERS.serialize(&mut full);
    for read in [0i32, 0, 0] {
        read.serialize(&mut full);
    }
    0x2331b22du32.serialize(&mut full);
    0i64.serialize(&mut full);
    no_notify_settings(&mut full);
    Vec::<enums::BotInfo>::new().serialize(&mut full);
    9i32.serialize(&mut full);
    88i64.serialize(&mut full);
    1i32.serialize(&mut full);
    chat_full(full, fake_channel(CLUB, hash(CLUB), "Club", "club", true))
}

fn group_full() -> Vec<u8> {
    let mut full = Vec::new();
    0x2633421bu32.serialize(&mut full);
    0u32.serialize(&mut full);
    GROUP.serialize(&mut full);
    String::new().serialize(&mut full);
    let participants: enums::ChatParticipants = types::ChatParticipants {
        chat_id: GROUP,
        participants: vec![
            types::ChatParticipantCreator {
                user_id: ME,
                rank: None,
            }
            .into(),
            types::ChatParticipantAdmin {
                user_id: ADA,
                inviter_id: ME,
                date: 1_650_000_000,
                rank: Some("helper".into()),
            }
            .into(),
            types::ChatParticipant {
                user_id: 1,
                inviter_id: ME,
                date: 1_660_000_000,
                rank: None,
            }
            .into(),
        ],
        version: 3,
    }
    .into();
    participants.serialize(&mut full);
    no_notify_settings(&mut full);
    chat_full(full, fake_group(GROUP, "Group", 3))
}

fn chat_full(full: Vec<u8>, chat: enums::Chat) -> Vec<u8> {
    let mut bytes = Vec::new();
    0xe5d7d19cu32.serialize(&mut bytes);
    bytes.extend(full);
    vec![chat].serialize(&mut bytes);
    vec![fake_user(ME, 1, "Me", "me"), fake_user(ADA, hash(ADA), "Ada", "ada")].serialize(&mut bytes);
    bytes
}

/// The supergroup's members: its creator, two admins, a restricted and a
/// banned member, and the rest plain members, with user ids from 2000.
fn participant(index: i32) -> enums::ChannelParticipant {
    let user_id = 2000 + index as i64;
    let none = types::ChatBannedRights {
        view_messages: false,
        send_messages: false,
        send_media: false,
        send_stickers: false,
        send_gifs: false,
        send_games: false,
        send_inline: false,
        embed_links: false,
        send_polls: false,
        change_info: false,
        invite_users: false,
        pin_messages: false,
        manage_topics: false,
        send_photos: false,
        send_videos: false,
        send_roundvideos: false,
        send_audios: false,
        send_voices: false,
        send_docs: false,
        send_plain: false,
        edit_rank: false,
        send_reactions: false,
        manage_linked_peers: false,
        until_date: 0,
    };
    match index {
        0 => types::ChannelParticipantCreator {
            user_id,
            admin_rights: AdminRights::all().to_raw().into(),
            rank: Some("founder".into()),
        }
        .into(),
        1 | 2 => types::ChannelParticipantAdmin {
            can_edit: true,
            is_self: false,
            user_id,
            inviter_id: None,
            promoted_by: 2000,
            date: 1_650_000_000,
            admin_rights: AdminRights::default().to_raw().into(),
            rank: None,
        }
        .into(),
        3 => types::ChannelParticipantBanned {
            left: false,
            peer: PeerId::User(user_id).to_peer(),
            kicked_by: 2000,
            date: 1_660_000_000,
            banned_rights: types::ChatBannedRights {
                send_media: true,
                ..none.clone()
            }
            .into(),
            rank: None,
        }
        .into(),
        4 => types::ChannelParticipantBanned {
            left: true,
            peer: PeerId::User(user_id).to_peer(),
            kicked_by: 2000,
            date: 1_660_000_000,
            banned_rights: types::ChatBannedRights {
                view_messages: true,
                ..none
            }
            .into(),
            rank: None,
        }
        .into(),
        _ => types::ChannelParticipant {
            user_id,
            date: 1_670_000_000,
            subscription_until_date: None,
            rank: None,
        }
        .into(),
    }
}

fn participants(request: &functions::channels::GetParticipants) -> Vec<u8> {
    let indexes: Vec<i32> = (request.offset..MEMBERS).take(request.limit as usize).collect();
    let page: enums::channels::ChannelParticipants = types::channels::ChannelParticipants {
        count: MEMBERS,
        participants: indexes.iter().map(|index| participant(*index)).collect(),
        chats: Vec::new(),
        users: indexes
            .iter()
            .map(|index| {
                let id = 2000 + *index as i64;
                fake_user(id, hash(id), &format!("Member {index}"), &format!("member{index}"))
            })
            .collect(),
    }
    .into();
    page.to_bytes()
}

fn invited(updates: enums::Updates, missing: &[i64]) -> Vec<Action> {
    result(enums::messages::InvitedUsers::from(types::messages::InvitedUsers {
        updates,
        missing_invitees: missing
            .iter()
            .map(|user_id| {
                types::MissingInvitee {
                    premium_would_allow_invite: false,
                    premium_required_for_pm: false,
                    user_id: *user_id,
                }
                .into()
            })
            .collect(),
    }))
}

fn joined(chat: enums::Chat) -> Vec<Action> {
    result(enums::messages::ChatInviteJoinResult::from(
        types::messages::ChatInviteJoinResultOk {
            updates: updates_with_chat(chat),
        },
    ))
}

fn empty_updates() -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }))
}

fn search_page(total: i32, request_limit: i32, offset_id: i32, peer: PeerId) -> Vec<u8> {
    // Messages with ids `total` down to 1 match.
    let newest = if offset_id == 0 { total } else { offset_id - 1 };
    let messages = (1..=newest)
        .rev()
        .take(request_limit as usize)
        .map(|id| fake_message(id, peer.to_peer(), 1_700_000_000 + id, "found"))
        .collect();
    let page: enums::messages::Messages = types::messages::MessagesSlice {
        inexact: false,
        count: total,
        next_rate: Some(500 + newest),
        offset_id_offset: None,
        search_flood: None,
        messages,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into();
    page.to_bytes()
}

async fn dc() -> FakeDc {
    FakeDc::start(2, move |call| {
        let query = &call.query;
        let is = |id: u32| query[..4] == id.to_le_bytes();
        if is(functions::contacts::ResolveUsername::CONSTRUCTOR_ID) {
            let request = functions::contacts::ResolveUsername::from_bytes(query).unwrap();
            let (peer, users, chats) = match request.username.as_str() {
                "ada" => (PeerId::User(ADA), vec![fake_user(ADA, hash(ADA), "Ada", "ada")], vec![]),
                "stranger" => (
                    PeerId::User(STRANGER),
                    vec![fake_user(STRANGER, hash(STRANGER), "Stranger", "stranger")],
                    vec![],
                ),
                "club" => (
                    PeerId::Channel(CLUB),
                    vec![],
                    vec![fake_channel(CLUB, hash(CLUB), "Club", "club", true)],
                ),
                _ => return vec![Action::Error(400, "USERNAME_NOT_OCCUPIED")],
            };
            result(enums::contacts::ResolvedPeer::from(types::contacts::ResolvedPeer {
                peer: peer.to_peer(),
                chats,
                users,
            }))
        } else if is(functions::messages::GetDialogs::CONSTRUCTOR_ID) {
            let request = functions::messages::GetDialogs::from_bytes(query).unwrap();
            vec![Action::Result(dialogs_page(&request))]
        } else if is(functions::channels::GetFullChannel::CONSTRUCTOR_ID) {
            vec![Action::Result(channel_full())]
        } else if is(functions::messages::GetFullChat::CONSTRUCTOR_ID) {
            vec![Action::Result(group_full())]
        } else if is(functions::channels::GetParticipants::CONSTRUCTOR_ID) {
            let request = functions::channels::GetParticipants::from_bytes(query).unwrap();
            vec![Action::Result(participants(&request))]
        } else if is(functions::channels::GetParticipant::CONSTRUCTOR_ID) {
            let request = functions::channels::GetParticipant::from_bytes(query).unwrap();
            match request.participant {
                enums::InputPeer::User(user) if user.user_id == ADA => result(
                    enums::channels::ChannelParticipant::from(types::channels::ChannelParticipant {
                        participant: participant(1),
                        chats: Vec::new(),
                        users: Vec::new(),
                    }),
                ),
                _ => vec![Action::Error(400, "USER_NOT_PARTICIPANT")],
            }
        } else if is(functions::channels::InviteToChannel::CONSTRUCTOR_ID) {
            invited(
                updates_with_chat(fake_channel(CLUB, hash(CLUB), "Club", "club", true)),
                &[STRANGER],
            )
        } else if is(functions::messages::CreateChat::CONSTRUCTOR_ID) {
            let request = functions::messages::CreateChat::from_bytes(query).unwrap();
            invited(updates_with_chat(fake_group(44, &request.title, 2)), &[])
        } else if is(functions::channels::CreateChannel::CONSTRUCTOR_ID) {
            let request = functions::channels::CreateChannel::from_bytes(query).unwrap();
            let chat = fake_channel(99, hash(99), &request.title, "new", request.megagroup);
            result(updates_with_chat(chat))
        } else if is(functions::messages::ImportChatInvite::CONSTRUCTOR_ID) {
            let request = functions::messages::ImportChatInvite::from_bytes(query).unwrap();
            match request.hash.as_str() {
                "AbC123" => joined(fake_channel(55, hash(55), "Private", "private", true)),
                _ => vec![Action::Error(400, "USER_ALREADY_PARTICIPANT")],
            }
        } else if is(functions::messages::CheckChatInvite::CONSTRUCTOR_ID) {
            result(enums::ChatInvite::from(types::ChatInviteAlready {
                chat: fake_channel(56, hash(56), "Known", "known", false),
            }))
        } else if is(functions::channels::JoinChannel::CONSTRUCTOR_ID) {
            joined(fake_channel(CLUB, hash(CLUB), "Club", "club", true))
        } else if is(functions::messages::ExportChatInvite::CONSTRUCTOR_ID) {
            result(enums::ExportedChatInvite::from(types::ChatInviteExported {
                revoked: false,
                permanent: true,
                request_needed: false,
                link: "https://t.me/+NewLink".into(),
                admin_id: ME,
                date: 1_700_000_000,
                start_date: None,
                expire_date: None,
                usage_limit: None,
                usage: None,
                requested: None,
                subscription_expired: None,
                title: None,
                subscription_pricing: None,
            }))
        } else if is(functions::messages::Search::CONSTRUCTOR_ID) {
            let request = functions::messages::Search::from_bytes(query).unwrap();
            vec![Action::Result(search_page(
                10,
                request.limit,
                request.offset_id,
                PeerId::Channel(CLUB),
            ))]
        } else if is(functions::messages::SearchGlobal::CONSTRUCTOR_ID) {
            let request = functions::messages::SearchGlobal::from_bytes(query).unwrap();
            vec![Action::Result(search_page(
                150,
                request.limit,
                request.offset_id,
                PeerId::User(ADA),
            ))]
        } else if is(functions::messages::EditChatAbout::CONSTRUCTOR_ID)
            || is(functions::messages::ToggleDialogPin::CONSTRUCTOR_ID)
            || is(functions::messages::EditChatAdmin::CONSTRUCTOR_ID)
            || is(functions::messages::MarkDialogUnread::CONSTRUCTOR_ID)
            || is(functions::contacts::Block::CONSTRUCTOR_ID)
            || is(functions::contacts::Unblock::CONSTRUCTOR_ID)
            || is(functions::account::UpdateNotifySettings::CONSTRUCTOR_ID)
        {
            result(true)
        } else if is(functions::channels::EditBanned::CONSTRUCTOR_ID)
            || is(functions::channels::EditAdmin::CONSTRUCTOR_ID)
            || is(functions::messages::DeleteChatUser::CONSTRUCTOR_ID)
            || is(functions::folders::EditPeerFolders::CONSTRUCTOR_ID)
            || is(functions::channels::LeaveChannel::CONSTRUCTOR_ID)
            || is(functions::channels::EditTitle::CONSTRUCTOR_ID)
            || is(functions::messages::SetHistoryTTL::CONSTRUCTOR_ID)
            || is(functions::messages::ToggleNoForwards::CONSTRUCTOR_ID)
        {
            empty_updates()
        } else {
            vec![Action::Result(nearest_dc(2))]
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

/// The requests of one kind that reached the fake, read back.
fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn the_chat_list_is_read_a_page_at_a_time() {
    let dc = dc().await;
    let client = client(&dc).await;
    let mut dialogs = client.dialogs();
    let mut all = Vec::new();
    while let Some(dialog) = dialogs.next().await.unwrap() {
        all.push(dialog);
    }
    let ids: Vec<PeerId> = all.iter().map(|dialog| dialog.id()).collect();
    assert_eq!(ids, (1..=DIALOGS).map(PeerId::User).collect::<Vec<_>>());

    let first = &all[0];
    assert_eq!(first.chat.name, "User 1");
    assert_eq!(first.chat.kind, PeerKind::User);
    assert_eq!(first.last_message.as_ref().unwrap().text(), "hi from 1");
    assert!(first.pinned() && !first.archived());
    assert!(all[1].archived());
    assert_eq!(all[4].unread_count(), 2);

    // The second page starts after the first's last chat and message.
    let pages: Vec<(i32, i32, i32)> = requests::<functions::messages::GetDialogs>(&dc)
        .iter()
        .map(|request| (request.offset_id, request.offset_date, request.limit))
        .collect();
    assert_eq!(pages, [(0, 0, 100), (1000, 2_000_000_000 - 100, 100)]);
    // Each chat can now be named.
    assert!(client.input_peer(PeerId::User(150)).await.is_ok());

    let mut archived = client.dialogs().archived().limit(3);
    while archived.next().await.unwrap().is_some() {}
    let last = requests::<functions::messages::GetDialogs>(&dc).pop().unwrap();
    assert_eq!((last.folder_id, last.limit), (Some(1), 3));
}

#[tokio::test]
async fn a_chat_is_described_in_full() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("club").await.unwrap();

    let club = client.get_chat(PeerId::Channel(CLUB)).await.unwrap();
    assert_eq!(club.chat.kind, PeerKind::Megagroup);
    assert_eq!(club.about.as_deref(), Some("A club for testing"));
    assert_eq!(club.members_count, Some(MEMBERS));
    assert_eq!(club.pinned_message_id, Some(9));
    assert_eq!(club.linked_chat, Some(PeerId::Channel(88)));
    assert!(matches!(club.full, FullChat::Channel(_)));

    let group = client.get_chat(PeerId::Chat(GROUP)).await.unwrap();
    assert_eq!((group.chat.name.as_str(), group.chat.kind), ("Group", PeerKind::Group));
    assert_eq!((group.about, group.members_count), (None, Some(3)));
}

#[tokio::test]
async fn a_supergroups_members_are_read_two_hundred_at_a_time() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("club").await.unwrap();

    let mut members = client.members(PeerId::Channel(CLUB));
    let mut all = Vec::new();
    while let Some(member) = members.next().await.unwrap() {
        all.push(member);
    }
    assert_eq!(all.len(), MEMBERS as usize);
    let statuses: Vec<MemberStatus> = all[..6].iter().map(|member| member.status).collect();
    use MemberStatus::*;
    assert_eq!(statuses, [Creator, Admin, Admin, Restricted, Banned, Member]);
    assert_eq!(all[0].rank.as_deref(), Some("founder"));
    assert_eq!(all[0].user.as_ref().unwrap().name, "Member 0");
    assert!(all[3].banned_rights.as_ref().unwrap().send_media);
    let pages: Vec<(i32, i32)> = requests::<functions::channels::GetParticipants>(&dc)
        .iter()
        .map(|request| (request.offset, request.limit))
        .collect();
    assert_eq!(pages, [(0, 200), (200, 200), (400, 200)]);

    let mut admins = client
        .members(PeerId::Channel(CLUB))
        .filter(MemberFilter::Admins)
        .limit(2);
    while admins.next().await.unwrap().is_some() {}
    let last = requests::<functions::channels::GetParticipants>(&dc).pop().unwrap();
    assert_eq!(
        (last.filter, last.limit),
        (enums::ChannelParticipantsFilter::ChannelParticipantsAdmins, 2)
    );
}

#[tokio::test]
async fn a_basic_groups_members_come_with_it() {
    let dc = dc().await;
    let client = client(&dc).await;
    let mut admins = client.members(PeerId::Chat(GROUP)).filter(MemberFilter::Admins);
    let mut found = Vec::new();
    while let Some(member) = admins.next().await.unwrap() {
        found.push((member.peer, member.status, member.rank));
    }
    assert_eq!(
        found,
        [
            (PeerId::User(ME), MemberStatus::Creator, None),
            (PeerId::User(ADA), MemberStatus::Admin, Some("helper".into()))
        ]
    );
    let ada = client.get_member(PeerId::Chat(GROUP), PeerId::User(ADA)).await.unwrap();
    assert_eq!(ada.unwrap().user.unwrap().name, "Ada");
}

#[tokio::test]
async fn one_member_is_asked_for_by_name() {
    let dc = dc().await;
    let client = client(&dc).await;
    for username in ["club", "ada", "stranger"] {
        client.resolve_username(username).await.unwrap();
    }
    let club = PeerId::Channel(CLUB);
    let ada = client.get_member(club, PeerId::User(ADA)).await.unwrap().unwrap();
    assert_eq!(ada.status, MemberStatus::Admin);
    assert_eq!(client.get_member(club, PeerId::User(STRANGER)).await.unwrap(), None);

    let error = client.members(PeerId::User(ADA)).next().await.unwrap_err();
    assert!(matches!(error, Error::WrongPeer { .. }), "{error:?}");
}

#[tokio::test]
async fn members_are_banned_restricted_and_promoted() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("club").await.unwrap();
    client.resolve_username("ada").await.unwrap();
    let (club, ada) = (PeerId::Channel(CLUB), PeerId::User(ADA));

    client.ban_member(club, ada, Some(1_800_000_000)).await.unwrap();
    client.unban_member(club, ada).await.unwrap();
    let text_only = Permissions {
        send_messages: true,
        ..Permissions::default()
    };
    client.restrict_member(club, ada, text_only, None).await.unwrap();
    let rights: Vec<types::ChatBannedRights> = requests::<functions::channels::EditBanned>(&dc)
        .into_iter()
        .map(|request| {
            assert_eq!(
                request.participant,
                types::InputPeerUser {
                    user_id: ADA,
                    access_hash: hash(ADA)
                }
                .into()
            );
            let enums::ChatBannedRights::ChatBannedRights(rights) = request.banned_rights;
            rights
        })
        .collect();
    assert!(rights[0].view_messages && rights[0].until_date == 1_800_000_000);
    assert!(!rights[1].view_messages && !rights[1].send_messages && !rights[1].send_media);
    assert!(!rights[2].send_plain && rights[2].send_media && !rights[2].view_messages);

    let rights = AdminRights {
        delete_messages: true,
        pin_messages: true,
        ..AdminRights::default()
    };
    client.promote_member(club, ada, rights, Some("mod")).await.unwrap();
    let [promoted] = &requests::<functions::channels::EditAdmin>(&dc)[..] else {
        panic!("one promotion")
    };
    let enums::ChatAdminRights::ChatAdminRights(raw) = &promoted.admin_rights;
    assert!(raw.delete_messages && raw.pin_messages && !raw.ban_users);
    assert_eq!(promoted.rank.as_deref(), Some("mod"));

    // A basic group bans by removing, and has no restrictions.
    client.ban_member(PeerId::Chat(GROUP), ada, None).await.unwrap();
    assert_eq!(requests::<functions::messages::DeleteChatUser>(&dc)[0].chat_id, GROUP);
    let error = client
        .restrict_member(PeerId::Chat(GROUP), ada, text_only, None)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::WrongPeer { .. }), "{error:?}");
}

#[tokio::test]
async fn chats_are_joined_by_link_or_username() {
    let dc = dc().await;
    let client = client(&dc).await;

    let private = client.join_chat("https://t.me/+AbC123").await.unwrap();
    assert_eq!((private.id, private.name.as_str()), (PeerId::Channel(55), "Private"));
    assert_eq!(requests::<functions::messages::ImportChatInvite>(&dc)[0].hash, "AbC123");

    // Already in it: the invite says which chat.
    let known = client.join_chat("t.me/joinchat/Old").await.unwrap();
    assert_eq!((known.id, known.kind), (PeerId::Channel(56), PeerKind::Broadcast));

    let club = client.join_chat("@club").await.unwrap();
    assert_eq!(club.id, PeerId::Channel(CLUB));
    let [join] = &requests::<functions::channels::JoinChannel>(&dc)[..] else {
        panic!("one join")
    };
    assert_eq!(
        join.channel,
        types::InputChannel {
            channel_id: CLUB,
            access_hash: hash(CLUB)
        }
        .into()
    );
    client.leave_chat(club.id).await.unwrap();
    assert_eq!(requests::<functions::channels::LeaveChannel>(&dc).len(), 1);
}

#[tokio::test]
async fn chats_are_created_and_filled() {
    let dc = dc().await;
    let client = client(&dc).await;
    for username in ["club", "ada", "stranger"] {
        client.resolve_username(username).await.unwrap();
    }

    let group = client.create_group("Friends", &[PeerId::User(ADA)]).await.unwrap();
    assert_eq!((group.id, group.name.as_str()), (PeerId::Chat(44), "Friends"));
    let supergroup = client.create_supergroup("Big", "about it").await.unwrap();
    assert_eq!(
        (supergroup.id, supergroup.kind),
        (PeerId::Channel(99), PeerKind::Megagroup)
    );
    let [created] = &requests::<functions::channels::CreateChannel>(&dc)[..] else {
        panic!("one channel created")
    };
    assert!(created.megagroup && !created.broadcast);
    assert_eq!(created.about, "about it");

    let missing = client
        .add_members(PeerId::Channel(CLUB), &[PeerId::User(ADA), PeerId::User(STRANGER)])
        .await
        .unwrap();
    assert_eq!(missing, [PeerId::User(STRANGER)]);
    assert_eq!(requests::<functions::channels::InviteToChannel>(&dc)[0].users.len(), 2);

    let link = client.export_invite_link(PeerId::Channel(CLUB), false).await.unwrap();
    assert_eq!(link, "https://t.me/+NewLink");
    client.set_chat_about(PeerId::Channel(CLUB), "new about").await.unwrap();
    client.set_chat_title(PeerId::Channel(CLUB), "New title").await.unwrap();
    assert_eq!(requests::<functions::channels::EditTitle>(&dc)[0].title, "New title");
    client.archive_chats(&[PeerId::Channel(CLUB)], true).await.unwrap();
    let [archive] = &requests::<functions::folders::EditPeerFolders>(&dc)[..] else {
        panic!("one archive")
    };
    let enums::InputFolderPeer::InputFolderPeer(folder) = &archive.folder_peers[0];
    assert_eq!(folder.folder_id, 1);
    client.pin_chat(PeerId::Channel(CLUB), true).await.unwrap();
}

#[tokio::test]
async fn searches_go_on_from_where_the_last_page_ended() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("club").await.unwrap();
    client.resolve_username("ada").await.unwrap();

    let mut found = client
        .search_messages(PeerId::Channel(CLUB), "found")
        .filter(enums::MessagesFilter::InputMessagesFilterPhotos)
        .from(PeerId::User(ADA))
        .limit(4);
    let mut ids = Vec::new();
    while let Some(message) = found.next().await.unwrap() {
        ids.push(message.id());
    }
    assert_eq!(ids, [10, 9, 8, 7]);
    let [search] = &requests::<functions::messages::Search>(&dc)[..] else {
        panic!("one search")
    };
    assert_eq!(search.q, "found");
    assert_eq!(search.filter, enums::MessagesFilter::InputMessagesFilterPhotos);
    assert!(matches!(&search.from_id, Some(enums::InputPeer::User(user)) if user.user_id == ADA));

    // Pages of a global search name the last message's chat and rate.
    let mut everywhere = client.search_global("found");
    let mut count = 0;
    while everywhere.next().await.unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 150);
    let pages = requests::<functions::messages::SearchGlobal>(&dc);
    assert_eq!(pages.len(), 2, "the second page is short: the end");
    assert_eq!((pages[0].offset_rate, pages[0].offset_id), (0, 0));
    assert_eq!(pages[0].offset_peer, enums::InputPeer::Empty);
    assert_eq!((pages[1].offset_rate, pages[1].offset_id), (650, 51));
    assert_eq!(
        pages[1].offset_peer,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: hash(ADA)
        }
        .into()
    );
}

#[tokio::test]
async fn a_chat_does_things_itself() {
    let dc = dc().await;
    let client = client(&dc).await;
    let club = client.resolve_username("club").await.unwrap().unwrap();
    let ada = client.resolve_username("ada").await.unwrap().unwrap();
    let input_club: enums::InputChannel = types::InputChannel {
        channel_id: CLUB,
        access_hash: hash(CLUB),
    }
    .into();
    let input_ada: enums::InputPeer = types::InputPeerUser {
        user_id: ADA,
        access_hash: hash(ADA),
    }
    .into();

    club.archive(&client).await.unwrap();
    club.unarchive(&client).await.unwrap();
    let folders: Vec<i32> = requests::<functions::folders::EditPeerFolders>(&dc)
        .into_iter()
        .map(|request| {
            let enums::InputFolderPeer::InputFolderPeer(folder) = &request.folder_peers[0];
            folder.folder_id
        })
        .collect();
    assert_eq!(folders, [1, 0]);

    club.set_title(&client, "Renamed").await.unwrap();
    assert_eq!(requests::<functions::channels::EditTitle>(&dc)[0].title, "Renamed");
    club.set_description(&client, "About").await.unwrap();
    assert_eq!(requests::<functions::messages::EditChatAbout>(&dc)[0].about, "About");
    club.set_ttl(&client, 86_400).await.unwrap();
    assert_eq!(requests::<functions::messages::SetHistoryTTL>(&dc)[0].period, 86_400);
    club.set_protected_content(&client, true).await.unwrap();
    assert!(requests::<functions::messages::ToggleNoForwards>(&dc)[0].enabled);

    club.ban_member(&client, ada.id, None).await.unwrap();
    club.unban_member(&client, ada.id).await.unwrap();
    club.restrict_member(&client, ada.id, Permissions::default(), Some(9))
        .await
        .unwrap();
    let banned = requests::<functions::channels::EditBanned>(&dc);
    assert_eq!(banned.len(), 3);
    assert!(banned
        .iter()
        .all(|request| request.channel == input_club && request.participant == input_ada));
    club.promote_member(&client, ada.id, AdminRights::default(), None)
        .await
        .unwrap();
    assert_eq!(requests::<functions::channels::EditAdmin>(&dc)[0].channel, input_club);

    // The fake answers for Ada with an admin, and for anyone else with none.
    let member = club.get_member(&client, ada.id).await.unwrap().unwrap();
    assert_eq!(member.status, tg_client::MemberStatus::Admin);
    assert!(club.get_member(&client, PeerId::User(STRANGER)).await.is_err());
    let missing = club.add_members(&client, &[ada.id]).await.unwrap();
    assert_eq!(missing, [PeerId::User(STRANGER)]);
    assert_eq!(club.export_invite_link(&client).await.unwrap(), "https://t.me/+NewLink");
    assert!(requests::<functions::messages::ExportChatInvite>(&dc)[0].legacy_revoke_permanent);

    assert_eq!(club.join(&client).await.unwrap().id, club.id);
    assert_eq!(requests::<functions::channels::JoinChannel>(&dc)[0].channel, input_club);
    club.leave(&client).await.unwrap();
    assert_eq!(
        requests::<functions::channels::LeaveChannel>(&dc)[0].channel,
        input_club
    );
    let error = ada.join(&client).await.unwrap_err();
    assert!(matches!(error, Error::WrongPeer { .. }), "{error:?}");

    club.mark_unread(&client, true).await.unwrap();
    assert!(requests::<functions::messages::MarkDialogUnread>(&dc)[0].unread);
    club.mute(&client, None).await.unwrap();
    club.unmute(&client).await.unwrap();
    assert_eq!(requests::<functions::account::UpdateNotifySettings>(&dc).len(), 2);
    ada.block(&client).await.unwrap();
    ada.unblock(&client).await.unwrap();
    assert_eq!(requests::<functions::contacts::Block>(&dc)[0].id, input_ada);
    assert_eq!(requests::<functions::contacts::Unblock>(&dc)[0].id, input_ada);
}
