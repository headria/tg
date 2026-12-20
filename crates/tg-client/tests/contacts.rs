//! Contacts, users and the account's profile, against a fake data centre.

mod common;

use common::*;
use tg_client::{Client, NewContact, PeerId, PeerKind, UserStatus};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const GRACE: i64 = 7;
/// Has the phone number 15550001.
const NEW: i64 = 8;
const CLUB: i64 = 77;
/// How many peers the account blocked.
const BLOCKED: i32 = 150;
/// How many groups the account shares with Ada.
const COMMON: i64 = 130;

fn hash(id: i64) -> i64 {
    id * 7
}

/// A user with a name, perhaps a phone number and a username, and a status.
fn user(id: i64, name: &str, phone: Option<&str>, username: Option<&str>, status: enums::UserStatus) -> enums::User {
    const ACCESS_HASH: u32 = 1 << 0;
    const FIRST_NAME: u32 = 1 << 1;
    const USERNAME: u32 = 1 << 3;
    const PHONE: u32 = 1 << 4;
    const STATUS: u32 = 1 << 6;
    let mut flags = ACCESS_HASH | FIRST_NAME | STATUS;
    if phone.is_some() {
        flags |= PHONE;
    }
    if username.is_some() {
        flags |= USERNAME;
    }
    let mut bytes = Vec::new();
    0xb1b8cc83u32.serialize(&mut bytes);
    flags.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    hash(id).serialize(&mut bytes);
    name.serialize(&mut bytes);
    if let Some(username) = username {
        username.serialize(&mut bytes);
    }
    if let Some(phone) = phone {
        phone.serialize(&mut bytes);
    }
    status.serialize(&mut bytes);
    enums::User::from_bytes(&bytes).unwrap()
}

fn online() -> enums::UserStatus {
    types::UserStatusOnline { expires: 1_700_000_300 }.into()
}

fn offline() -> enums::UserStatus {
    types::UserStatusOffline {
        was_online: 1_600_000_000,
    }
    .into()
}

fn ada() -> enums::User {
    user(ADA, "Ada", None, Some("ada"), online())
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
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

fn photo(id: i64) -> types::Photo {
    types::Photo {
        has_stickers: false,
        id,
        access_hash: id * 3,
        file_reference: vec![9],
        date: 1_700_000_000,
        sizes: Vec::new(),
        video_sizes: None,
        dc_id: 2,
    }
}

fn user_id(input: &enums::InputUser) -> i64 {
    match input {
        enums::InputUser::InputUserSelf => ME,
        enums::InputUser::InputUser(user) => {
            assert_eq!(
                user.access_hash,
                hash(user.user_id),
                "the user is named with their hash"
            );
            user.user_id
        }
        other => panic!("a user the fake doesn't know: {other:?}"),
    }
}

async fn dc() -> FakeDc {
    FakeDc::start(2, move |call| {
        let query = &call.query;
        let is = |id: u32| query[..4] == id.to_le_bytes();
        if is(functions::contacts::ResolveUsername::CONSTRUCTOR_ID) {
            result(enums::contacts::ResolvedPeer::from(types::contacts::ResolvedPeer {
                peer: PeerId::User(ADA).to_peer(),
                chats: Vec::new(),
                users: vec![ada()],
            }))
        } else if is(functions::contacts::GetContacts::CONSTRUCTOR_ID) {
            result(enums::contacts::Contacts::from(types::contacts::Contacts {
                contacts: vec![
                    types::Contact {
                        user_id: ADA,
                        mutual: true,
                    }
                    .into(),
                    types::Contact {
                        user_id: GRACE,
                        mutual: false,
                    }
                    .into(),
                ],
                saved_count: 0,
                users: vec![ada(), user(GRACE, "Grace", Some("15550007"), None, offline())],
            }))
        } else if is(functions::contacts::ImportContacts::CONSTRUCTOR_ID) {
            let request = functions::contacts::ImportContacts::from_bytes(query).unwrap();
            let mut imported = Vec::new();
            let mut retry = Vec::new();
            for contact in &request.contacts {
                let enums::InputContact::InputPhoneContact(contact) = contact;
                match contact.phone.as_str() {
                    "+15550001" => imported.push(
                        types::ImportedContact {
                            user_id: NEW,
                            client_id: contact.client_id,
                        }
                        .into(),
                    ),
                    "+15550003" => retry.push(contact.client_id),
                    _ => {}
                }
            }
            result(enums::contacts::ImportedContacts::from(
                types::contacts::ImportedContacts {
                    imported,
                    popular_invites: Vec::new(),
                    retry_contacts: retry,
                    users: vec![user(NEW, "New", Some("15550001"), None, offline())],
                },
            ))
        } else if is(functions::contacts::AddContact::CONSTRUCTOR_ID)
            || is(functions::contacts::DeleteContacts::CONSTRUCTOR_ID)
        {
            empty_updates()
        } else if is(functions::contacts::GetStatuses::CONSTRUCTOR_ID) {
            let statuses: Vec<enums::ContactStatus> = vec![types::ContactStatus {
                user_id: ADA,
                status: online(),
            }
            .into()];
            result(statuses)
        } else if is(functions::contacts::Search::CONSTRUCTOR_ID) {
            result(enums::contacts::Found::from(types::contacts::Found {
                my_results: vec![PeerId::User(ADA).to_peer()],
                results: vec![PeerId::Channel(CLUB).to_peer()],
                chats: vec![fake_channel(CLUB, hash(CLUB), "Ada's club", "adaclub", true)],
                users: vec![ada()],
            }))
        } else if is(functions::contacts::GetBlocked::CONSTRUCTOR_ID) {
            let request = functions::contacts::GetBlocked::from_bytes(query).unwrap();
            let blocked = (request.offset..BLOCKED)
                .take(request.limit as usize)
                .map(|i| {
                    types::PeerBlocked {
                        peer_id: PeerId::User(3000 + i as i64).to_peer(),
                        date: 1_600_000_000 + i,
                    }
                    .into()
                })
                .collect();
            result(enums::contacts::Blocked::from(types::contacts::BlockedSlice {
                count: BLOCKED,
                blocked,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if is(functions::contacts::Block::CONSTRUCTOR_ID)
            || is(functions::contacts::Unblock::CONSTRUCTOR_ID)
            || is(functions::account::UpdateStatus::CONSTRUCTOR_ID)
            || is(functions::upload::SaveFilePart::CONSTRUCTOR_ID)
        {
            result(true)
        } else if is(functions::users::GetUsers::CONSTRUCTOR_ID) {
            let request = functions::users::GetUsers::from_bytes(query).unwrap();
            let users: Vec<enums::User> = request
                .id
                .iter()
                .filter_map(|input| match user_id(input) {
                    ME => Some(user(ME, "Me", Some("15550000"), Some("me"), online())),
                    ADA => Some(ada()),
                    _ => None,
                })
                .collect();
            result(users)
        } else if is(functions::messages::GetCommonChats::CONSTRUCTOR_ID) {
            let request = functions::messages::GetCommonChats::from_bytes(query).unwrap();
            assert_eq!(user_id(&request.user_id), ADA);
            // Newest first, below `max_id`.
            let chats = (1..=COMMON)
                .rev()
                .filter(|id| request.max_id == 0 || *id < request.max_id)
                .take(request.limit as usize)
                .map(|id| fake_channel(id, hash(id), &format!("Chat {id}"), &format!("chat{id}"), true))
                .collect();
            result(enums::messages::Chats::from(types::messages::Chats { chats }))
        } else if is(functions::photos::GetUserPhotos::CONSTRUCTOR_ID) {
            result(enums::photos::Photos::from(types::photos::PhotosSlice {
                count: 2,
                photos: vec![photo(11).into(), photo(10).into()],
                users: Vec::new(),
            }))
        } else if is(functions::photos::UploadProfilePhoto::CONSTRUCTOR_ID) {
            result(enums::photos::Photo::from(types::photos::Photo {
                photo: photo(12).into(),
                users: Vec::new(),
            }))
        } else if is(functions::photos::DeletePhotos::CONSTRUCTOR_ID) {
            let request = functions::photos::DeletePhotos::from_bytes(query).unwrap();
            let ids: Vec<i64> = request
                .id
                .iter()
                .map(|photo| match photo {
                    enums::InputPhoto::InputPhoto(photo) => photo.id,
                    enums::InputPhoto::Empty => 0,
                })
                .collect();
            result(ids)
        } else if is(functions::account::UpdateProfile::CONSTRUCTOR_ID) {
            let request = functions::account::UpdateProfile::from_bytes(query).unwrap();
            let name = request.first_name.unwrap_or_else(|| "Me".into());
            result(user(ME, &name, None, None, online()))
        } else if is(functions::account::CheckUsername::CONSTRUCTOR_ID) {
            let request = functions::account::CheckUsername::from_bytes(query).unwrap();
            match request.username.as_str() {
                "taken" => vec![Action::Error(400, "USERNAME_OCCUPIED")],
                _ => result(true),
            }
        } else if is(functions::account::UpdateUsername::CONSTRUCTOR_ID) {
            let request = functions::account::UpdateUsername::from_bytes(query).unwrap();
            result(user(ME, "Me", None, Some(&request.username), online()))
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

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn contacts_come_with_their_status() {
    let dc = dc().await;
    let client = client(&dc).await;
    let contacts = client.contacts().await.unwrap();
    let summary: Vec<(PeerId, &str, bool, UserStatus)> = contacts
        .iter()
        .map(|contact| {
            (
                contact.user.id,
                contact.user.name.as_str(),
                contact.mutual,
                contact.status,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                PeerId::User(ADA),
                "Ada",
                true,
                UserStatus::Online { expires: 1_700_000_300 }
            ),
            (
                PeerId::User(GRACE),
                "Grace",
                false,
                UserStatus::Offline {
                    was_online: 1_600_000_000
                }
            ),
        ]
    );
    // Grace's number is in the cache now.
    assert_eq!(
        client.resolve_phone("+1 555 0007").await.unwrap().unwrap().id,
        PeerId::User(GRACE)
    );
    let statuses = client.contact_statuses().await.unwrap();
    assert_eq!(
        statuses,
        [(PeerId::User(ADA), UserStatus::Online { expires: 1_700_000_300 })]
    );
}

#[tokio::test]
async fn imported_numbers_line_up_with_the_users_who_have_them() {
    let dc = dc().await;
    let client = client(&dc).await;
    let found = client
        .import_contacts(&[
            NewContact::new("+15550002", "Nobody", ""),
            NewContact::new("+15550001", "New", "Person"),
            NewContact::new("+15550003", "Later", ""),
        ])
        .await
        .unwrap();
    let ids: Vec<Option<PeerId>> = found.iter().map(|peer| peer.as_ref().map(|peer| peer.id)).collect();
    assert_eq!(ids, [None, Some(PeerId::User(NEW)), None]);
    let [request] = &requests::<functions::contacts::ImportContacts>(&dc)[..] else {
        panic!("one import")
    };
    let enums::InputContact::InputPhoneContact(second) = &request.contacts[1];
    assert_eq!(
        (second.client_id, second.first_name.as_str(), second.last_name.as_str()),
        (1, "New", "Person")
    );

    client
        .add_contact(PeerId::User(NEW), "Newer", "", None, true)
        .await
        .unwrap();
    let [added] = &requests::<functions::contacts::AddContact>(&dc)[..] else {
        panic!("one contact added")
    };
    assert_eq!((user_id(&added.id), added.first_name.as_str()), (NEW, "Newer"));
    assert!(added.add_phone_privacy_exception);
    client.delete_contacts(&[PeerId::User(NEW)]).await.unwrap();
    assert_eq!(requests::<functions::contacts::DeleteContacts>(&dc)[0].id.len(), 1);
}

#[tokio::test]
async fn a_search_finds_own_contacts_first() {
    let dc = dc().await;
    let client = client(&dc).await;
    let found = client.search_contacts("ada", 10).await.unwrap();
    let found: Vec<(PeerId, PeerKind)> = found.iter().map(|peer| (peer.id, peer.kind)).collect();
    assert_eq!(
        found,
        [
            (PeerId::User(ADA), PeerKind::User),
            (PeerId::Channel(CLUB), PeerKind::Megagroup)
        ]
    );
}

#[tokio::test]
async fn blocked_peers_are_read_page_by_page() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("ada").await.unwrap();
    client.block(PeerId::User(ADA)).await.unwrap();
    client.unblock(PeerId::User(ADA)).await.unwrap();

    let blocked = client.blocked().await.unwrap();
    assert_eq!(blocked.len(), BLOCKED as usize);
    assert_eq!(blocked[0], (PeerId::User(3000), 1_600_000_000));
    assert_eq!(blocked[149].0, PeerId::User(3149));
    let pages: Vec<(i32, i32)> = requests::<functions::contacts::GetBlocked>(&dc)
        .iter()
        .map(|request| (request.offset, request.limit))
        .collect();
    assert_eq!(pages, [(0, 100), (100, 100)]);
}

#[tokio::test]
async fn users_and_what_they_share() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("ada").await.unwrap();

    let users = client
        .get_users(&[PeerId::User(ME), PeerId::User(ADA), PeerId::User(GRACE)])
        .await
        .unwrap_err();
    // Grace was never seen, so she can't be named.
    assert!(matches!(users, tg_client::Error::PeerNotCached(PeerId::User(GRACE))));
    let users = client.get_users(&[PeerId::User(ME), PeerId::User(ADA)]).await.unwrap();
    assert_eq!(users.iter().filter(|user| user.is_some()).count(), 2);
    assert_eq!(
        UserStatus::of(users[1].as_ref().unwrap()),
        UserStatus::Online { expires: 1_700_000_300 }
    );

    let common = client.common_chats(PeerId::User(ADA)).await.unwrap();
    assert_eq!(common.len(), COMMON as usize);
    assert_eq!(
        (common[0].id, common[129].id),
        (PeerId::Channel(130), PeerId::Channel(1))
    );
    let pages: Vec<i64> = requests::<functions::messages::GetCommonChats>(&dc)
        .iter()
        .map(|request| request.max_id)
        .collect();
    assert_eq!(pages, [0, 31]);

    let photos = client.profile_photos(PeerId::User(ADA)).await.unwrap();
    let ids: Vec<i64> = photos.iter().map(|photo| photo.id).collect();
    assert_eq!(ids, [11, 10]);
}

#[tokio::test]
async fn the_profile_is_changed() {
    let dc = dc().await;
    let client = client(&dc).await;
    let me = client
        .update_profile(Some("Renamed"), None, Some("a bio"))
        .await
        .unwrap();
    assert_eq!((me.id, me.name.as_str()), (PeerId::User(ME), "Renamed"));
    let [update] = &requests::<functions::account::UpdateProfile>(&dc)[..] else {
        panic!("one update")
    };
    assert_eq!(
        (
            update.first_name.as_deref(),
            update.last_name.as_deref(),
            update.about.as_deref()
        ),
        (Some("Renamed"), None, Some("a bio"))
    );

    assert!(!client.check_username("taken").await.unwrap());
    assert!(client.check_username("@free").await.unwrap());
    let me = client.set_username("@free").await.unwrap();
    assert_eq!(me.username.as_deref(), Some("free"));
    assert_eq!(requests::<functions::account::UpdateUsername>(&dc)[0].username, "free");

    let file = client.upload_bytes("me.jpg", vec![1; 100]).await.unwrap();
    let photo = client.set_profile_photo(file).await.unwrap();
    client.delete_profile_photos(&[photo]).await.unwrap();
    let [deleted] = &requests::<functions::photos::DeletePhotos>(&dc)[..] else {
        panic!("one deletion")
    };
    assert_eq!(
        deleted.id,
        [types::InputPhoto {
            id: 12,
            access_hash: 36,
            file_reference: vec![9]
        }
        .into()]
    );
    client.set_online(true).await.unwrap();
    assert!(!requests::<functions::account::UpdateStatus>(&dc)[0].offline);
}
