//! Invite links and join requests, against a fake data centre.

mod common;

use common::*;
use tg_client::dispatcher::Event;
use tg_client::{CachedPeer, Client, InviteLinkSettings, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const CLUB: i64 = 77;
/// How many links Ada made.
const LINKS: i32 = 250;
/// How many people wait to join, from user 100 on.
const REQUESTS: i64 = 130;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn invite(link: &str, admin: i64, date: i32) -> types::ChatInviteExported {
    types::ChatInviteExported {
        revoked: false,
        permanent: false,
        request_needed: false,
        link: link.to_owned(),
        admin_id: admin,
        date,
        start_date: None,
        expire_date: None,
        usage_limit: None,
        usage: None,
        requested: None,
        subscription_expired: None,
        title: None,
        subscription_pricing: None,
    }
}

fn one(invite: types::ChatInviteExported) -> enums::messages::ExportedChatInvite {
    types::messages::ExportedChatInvite {
        invite: invite.into(),
        users: Vec::new(),
    }
    .into()
}

fn no_updates() -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }
    .into()
}

/// Ada's links, newest first: link `i` is a day older than link `i - 1`.
fn ada_link(i: i32) -> types::ChatInviteExported {
    invite(&format!("https://t.me/+ada{i}"), ADA, 1_700_000_000 - i * 86_400)
}

fn the_club(peer: &enums::InputPeer) {
    assert_eq!(
        peer,
        &enums::InputPeer::from(types::InputPeerChannel {
            channel_id: CLUB,
            access_hash: hash(CLUB),
        })
    );
}

fn ada_input() -> enums::InputUser {
    types::InputUser {
        user_id: ADA,
        access_hash: hash(ADA),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, move |call| {
        let query = &call.query;
        if call.is::<functions::messages::ExportChatInvite>() {
            let request = functions::messages::ExportChatInvite::from_bytes(query).unwrap();
            the_club(&request.peer);
            let mut made = invite("https://t.me/+new", ME, 1_700_000_000);
            made.title = request.title;
            made.expire_date = request.expire_date;
            made.usage_limit = request.usage_limit;
            made.request_needed = request.request_needed;
            result(enums::ExportedChatInvite::from(made))
        } else if call.is::<functions::messages::EditExportedChatInvite>() {
            let request = functions::messages::EditExportedChatInvite::from_bytes(query).unwrap();
            the_club(&request.peer);
            let mut edited = invite(&request.link, ME, 1_700_000_000);
            if request.revoked {
                edited.revoked = true;
                if request.link == "https://t.me/+main" {
                    edited.permanent = true;
                    let mut replacement = invite("https://t.me/+main2", ME, 1_700_000_100);
                    replacement.permanent = true;
                    return result(enums::messages::ExportedChatInvite::from(
                        types::messages::ExportedChatInviteReplaced {
                            invite: edited.into(),
                            new_invite: replacement.into(),
                            users: Vec::new(),
                        },
                    ));
                }
            } else {
                edited.title = request.title;
                edited.usage_limit = request.usage_limit;
                edited.request_needed = request.request_needed.unwrap_or(false);
            }
            result(one(edited))
        } else if call.is::<functions::messages::GetExportedChatInvite>() {
            let request = functions::messages::GetExportedChatInvite::from_bytes(query).unwrap();
            let mut found = invite(&request.link, ADA, 1_600_000_000);
            found.usage = Some(12);
            found.requested = Some(3);
            found.usage_limit = Some(50);
            result(one(found))
        } else if call.is::<functions::messages::GetExportedChatInvites>() {
            let request = functions::messages::GetExportedChatInvites::from_bytes(query).unwrap();
            the_club(&request.peer);
            assert_eq!(request.admin_id, ada_input());
            // The page starts after the link that the offset names.
            let start = match (&request.offset_date, &request.offset_link) {
                (Some(date), Some(link)) => {
                    let i: i32 = link.trim_start_matches("https://t.me/+ada").parse().unwrap();
                    assert_eq!(*date, ada_link(i).date, "the offset date is the link's");
                    i + 1
                }
                (None, None) => 0,
                other => panic!("half an offset: {other:?}"),
            };
            let invites = (start..LINKS.min(start + request.limit))
                .map(|i| {
                    let mut link = ada_link(i);
                    link.revoked = request.revoked;
                    link.into()
                })
                .collect();
            result(enums::messages::ExportedChatInvites::from(
                types::messages::ExportedChatInvites {
                    count: LINKS,
                    invites,
                    users: vec![fake_user(ADA, hash(ADA), "Ada", "ada")],
                },
            ))
        } else if call.is::<functions::messages::GetChatInviteImporters>() {
            let request = functions::messages::GetChatInviteImporters::from_bytes(query).unwrap();
            the_club(&request.peer);
            assert!(request.requested);
            assert_eq!(request.link.as_deref(), Some("https://t.me/+ask"));
            assert_eq!(request.q.as_deref(), Some("user"));
            let start = match &request.offset_user {
                enums::InputUser::Empty => {
                    assert_eq!(request.offset_date, 0);
                    100
                }
                enums::InputUser::InputUser(user) => {
                    assert_eq!(user.access_hash, hash(user.user_id), "the offset user has its hash");
                    assert_eq!(request.offset_date, 1_700_000_000 - user.user_id as i32);
                    user.user_id + 1
                }
                other => panic!("an offset user the fake doesn't list: {other:?}"),
            };
            let ids: Vec<i64> = (start..100 + REQUESTS).take(request.limit as usize).collect();
            result(enums::messages::ChatInviteImporters::from(
                types::messages::ChatInviteImporters {
                    count: REQUESTS as i32,
                    importers: ids
                        .iter()
                        .map(|id| {
                            types::ChatInviteImporter {
                                requested: true,
                                via_chatlist: false,
                                user_id: *id,
                                date: 1_700_000_000 - *id as i32,
                                about: (*id == 100).then(|| "let me in".to_owned()),
                                approved_by: None,
                            }
                            .into()
                        })
                        .collect(),
                    users: ids
                        .iter()
                        .map(|id| fake_user(*id, hash(*id), &format!("user {id}"), &format!("user{id}")))
                        .collect(),
                },
            ))
        } else if call.is::<functions::messages::HideChatJoinRequest>()
            || call.is::<functions::messages::HideAllChatJoinRequests>()
        {
            result(no_updates())
        } else if call.is::<functions::messages::DeleteExportedChatInvite>()
            || call.is::<functions::messages::DeleteRevokedExportedChatInvites>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::GetAdminsWithInvites>() {
            result(enums::messages::ChatAdminsWithInvites::from(
                types::messages::ChatAdminsWithInvites {
                    admins: vec![types::ChatAdminWithInvites {
                        admin_id: ADA,
                        invites_count: LINKS,
                        revoked_invites_count: 4,
                    }
                    .into()],
                    users: vec![fake_user(ADA, hash(ADA), "Ada", "ada")],
                },
            ))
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

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![
        known(PeerId::Channel(CLUB), PeerKind::Megagroup),
        known(PeerId::User(ADA), PeerKind::User),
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

#[tokio::test]
async fn links_are_made_edited_and_revoked() {
    let dc = fake().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);

    let made = client
        .create_invite_link(
            club,
            InviteLinkSettings::new()
                .title("friends")
                .expire_date(1_800_000_000)
                .usage_limit(10),
        )
        .await
        .unwrap();
    assert_eq!(made.link, "https://t.me/+new");
    assert_eq!(made.title.as_deref(), Some("friends"));
    assert_eq!((made.expire_date, made.usage_limit), (Some(1_800_000_000), Some(10)));
    assert_eq!(made.creator, PeerId::User(ME));
    assert!(!made.request_needed);
    let asking = client
        .create_invite_link(club, InviteLinkSettings::new().request_needed(true))
        .await
        .unwrap();
    assert!(asking.request_needed);
    assert_eq!(asking.title, None);

    let edited = client
        .edit_invite_link(club, "https://t.me/+new", InviteLinkSettings::new().usage_limit(0))
        .await
        .unwrap();
    assert_eq!(edited.usage_limit, Some(0));
    // Only what was set is sent.
    let edit = requests::<functions::messages::EditExportedChatInvite>(&dc).remove(0);
    assert_eq!(
        (edit.revoked, edit.title, edit.request_needed, edit.expire_date),
        (false, None, None, None)
    );

    let revoked = client.revoke_invite_link(club, "https://t.me/+new").await.unwrap();
    assert!(revoked.link.revoked);
    assert_eq!(revoked.replacement, None);
    let main = client.revoke_invite_link(club, "https://t.me/+main").await.unwrap();
    assert!(main.link.revoked && main.link.permanent);
    let replacement = main.replacement.unwrap();
    assert_eq!(replacement.link, "https://t.me/+main2");
    assert!(!replacement.revoked);

    let found = client.get_invite_link(club, "https://t.me/+x").await.unwrap();
    assert_eq!((found.joined, found.pending, found.usage_limit), (12, 3, Some(50)));
    assert_eq!(found.creator, PeerId::User(ADA));

    client.delete_invite_link(club, "https://t.me/+new").await.unwrap();
    client
        .delete_revoked_invite_links(club, PeerId::User(ADA))
        .await
        .unwrap();
    let deleted = requests::<functions::messages::DeleteRevokedExportedChatInvites>(&dc);
    assert_eq!(deleted[0].admin_id, ada_input());
    assert_eq!(
        requests::<functions::messages::DeleteExportedChatInvite>(&dc)[0].link,
        "https://t.me/+new"
    );

    let admins = client.invite_link_admins(club).await.unwrap();
    assert_eq!(admins.len(), 1);
    assert_eq!(
        (admins[0].admin, admins[0].links, admins[0].revoked_links),
        (PeerId::User(ADA), LINKS, 4)
    );
}

#[tokio::test]
async fn links_are_listed_page_by_page() {
    let dc = fake().await;
    let client = client(&dc).await;
    let mut links = client.invite_links(PeerId::Channel(CLUB), PeerId::User(ADA), true);
    let mut seen = Vec::new();
    while let Some(link) = links.next().await.unwrap() {
        assert!(link.revoked);
        seen.push(link.link);
    }
    assert_eq!(seen.len(), LINKS as usize);
    assert_eq!(seen[0], "https://t.me/+ada0");
    assert_eq!(seen[249], "https://t.me/+ada249");
    let pages = requests::<functions::messages::GetExportedChatInvites>(&dc);
    assert_eq!(pages.len(), 3);
    assert!(pages.iter().all(|page| page.revoked && page.limit == 100));

    // With a limit, no more is asked for than is needed.
    let mut links = client
        .invite_links(PeerId::Channel(CLUB), PeerId::User(ADA), false)
        .limit(30);
    let mut count = 0;
    while links.next().await.unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 30);
    let pages = requests::<functions::messages::GetExportedChatInvites>(&dc);
    assert_eq!((pages.len(), pages[3].limit, pages[3].revoked), (4, 30, false));
}

#[tokio::test]
async fn join_requests_are_listed_and_answered() {
    let dc = fake().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);
    let mut waiting = client.join_requests(club, Some("https://t.me/+ask")).search("user");
    let mut seen = Vec::new();
    while let Some(joiner) = waiting.next().await.unwrap() {
        seen.push(joiner);
    }
    assert_eq!(seen.len(), REQUESTS as usize);
    assert_eq!(seen[0].user, PeerId::User(100));
    assert_eq!(seen[0].about.as_deref(), Some("let me in"));
    assert!(seen.iter().all(|joiner| joiner.requested));
    // The users came along, so their names are known.
    assert_eq!(seen[129].peer.as_ref().unwrap().name, "user 229");
    assert_eq!(requests::<functions::messages::GetChatInviteImporters>(&dc).len(), 2);

    client.answer_join_request(club, PeerId::User(100), true).await.unwrap();
    client
        .answer_join_request(club, PeerId::User(101), false)
        .await
        .unwrap();
    let answers = requests::<functions::messages::HideChatJoinRequest>(&dc);
    assert!(answers[0].approved && !answers[1].approved);
    assert_eq!(
        answers[1].user_id,
        enums::InputUser::from(types::InputUser {
            user_id: 101,
            access_hash: hash(101)
        })
    );
    client
        .answer_all_join_requests(club, Some("https://t.me/+ask"), false)
        .await
        .unwrap();
    let all = requests::<functions::messages::HideAllChatJoinRequests>(&dc).remove(0);
    assert_eq!((all.approved, all.link.as_deref()), (false, Some("https://t.me/+ask")));
}

#[test]
fn a_join_request_reaches_the_dispatcher() {
    let mut link = invite("https://t.me/+ask", ADA, 1);
    link.request_needed = true;
    let update: enums::Update = types::UpdateBotChatInviteRequester {
        peer: PeerId::Channel(CLUB).to_peer(),
        date: 1_700_000_000,
        user_id: 42,
        about: "hi".into(),
        invite: link.into(),
        qts: 1,
        query_id: None,
    }
    .into();
    let Event::JoinRequest(request) = Event::from_update(&update) else {
        panic!("not a join request");
    };
    assert_eq!((request.chat, request.user), (PeerId::Channel(CLUB), PeerId::User(42)));
    assert_eq!(request.about, "hi");
    assert!(request.link.unwrap().request_needed);
}
