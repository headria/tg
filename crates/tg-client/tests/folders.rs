//! Chat folders, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, Folder, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const CLUB: i64 = 77;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn title(text: &str) -> enums::TextWithEntities {
    types::TextWithEntities {
        text: text.into(),
        entities: Vec::new(),
    }
    .into()
}

fn ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: hash(ADA),
    }
    .into()
}

fn club() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: CLUB,
        access_hash: hash(CLUB),
    }
    .into()
}

fn work() -> types::DialogFilter {
    types::DialogFilter {
        contacts: true,
        non_contacts: false,
        groups: false,
        broadcasts: false,
        bots: true,
        exclude_muted: true,
        exclude_read: true,
        exclude_archived: false,
        title_noanimate: false,
        id: 2,
        title: title("Work"),
        emoticon: Some("💼".into()),
        color: Some(3),
        pinned_peers: vec![club()],
        include_peers: vec![club(), enums::InputPeer::InputPeerSelf],
        exclude_peers: vec![ada()],
    }
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetDialogFilters>() {
            let shared = types::DialogFilterChatlist {
                has_my_invites: true,
                title_noanimate: false,
                id: 3,
                title: title("Shared"),
                emoticon: None,
                color: None,
                pinned_peers: Vec::new(),
                include_peers: vec![club()],
            };
            result(enums::messages::DialogFilters::from(types::messages::DialogFilters {
                tags_enabled: false,
                filters: vec![enums::DialogFilter::Default, work().into(), shared.into()],
            }))
        } else if call.is::<functions::messages::GetSuggestedDialogFilters>() {
            let suggested: Vec<enums::DialogFilterSuggested> = vec![types::DialogFilterSuggested {
                filter: work().into(),
                description: "Chats about work".into(),
            }
            .into()];
            result(suggested)
        } else if call.is::<functions::chatlists::ExportChatlistInvite>() {
            let shared = types::DialogFilterChatlist {
                has_my_invites: true,
                title_noanimate: false,
                id: 4,
                title: title("Shared now"),
                emoticon: None,
                color: None,
                pinned_peers: Vec::new(),
                include_peers: vec![club()],
            };
            result(enums::chatlists::ExportedChatlistInvite::from(
                types::chatlists::ExportedChatlistInvite {
                    filter: shared.into(),
                    invite: types::ExportedChatlistInvite {
                        title: "Ours".into(),
                        url: "https://t.me/addlist/abc".into(),
                        peers: vec![types::PeerChannel { channel_id: CLUB }.into()],
                    }
                    .into(),
                },
            ))
        } else if call.is::<functions::messages::UpdateDialogFilter>()
            || call.is::<functions::messages::UpdateDialogFiltersOrder>()
            || call.is::<functions::messages::ToggleDialogFilterTags>()
        {
            vec![Action::Result(true.to_bytes())]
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
async fn folders_are_listed() {
    let dc = fake().await;
    let client = client(&dc).await;
    let folders = client.folders().await.unwrap();
    assert_eq!(folders.len(), 2, "all chats is left out");
    let work = &folders[0];
    assert_eq!(
        (work.id, work.title.as_str(), work.emoticon.as_deref(), work.color),
        (2, "Work", Some("💼"), Some(3))
    );
    assert_eq!(work.included, [PeerId::Channel(CLUB), PeerId::User(ME)]);
    assert_eq!(
        (work.pinned.as_slice(), work.excluded.as_slice()),
        (&[PeerId::Channel(CLUB)][..], &[PeerId::User(ADA)][..])
    );
    assert!(work.contacts && work.bots && !work.groups && !work.non_contacts && !work.broadcasts);
    assert!(work.exclude_muted && work.exclude_read && !work.exclude_archived);
    assert!(!work.shared);
    let shared = &folders[1];
    assert!(shared.shared);
    assert_eq!(
        (shared.id, shared.included.as_slice()),
        (3, &[PeerId::Channel(CLUB)][..])
    );

    assert_eq!(client.free_folder_id().await.unwrap(), Some(4));
    let suggested = client.suggested_folders().await.unwrap();
    assert_eq!(suggested.len(), 1);
    assert_eq!(
        (suggested[0].0.title.as_str(), suggested[0].1.as_str()),
        ("Work", "Chats about work")
    );
}

#[tokio::test]
async fn folders_are_saved_deleted_and_ordered() {
    let dc = fake().await;
    let client = client(&dc).await;

    let mut folder = Folder::new(4, "Friends");
    folder.included = vec![PeerId::User(ADA), PeerId::User(ME)];
    folder.excluded = vec![PeerId::Channel(CLUB)];
    folder.pinned = vec![PeerId::User(ADA)];
    folder.groups = true;
    folder.exclude_read = true;
    folder.emoticon = Some("🎉".into());
    client.save_folder(&folder).await.unwrap();
    let mut shared = Folder::new(5, "Shared");
    shared.shared = true;
    shared.included = vec![PeerId::Channel(CLUB)];
    client.save_folder(&shared).await.unwrap();
    client.delete_folder(4).await.unwrap();
    // The folders of all chats and the archive aren't the user's to change.
    assert!(client.save_folder(&Folder::new(1, "Archive")).await.is_err());
    // Nor a folder with a chat that the cache doesn't know.
    let mut unknown = Folder::new(6, "?");
    unknown.included = vec![PeerId::User(404)];
    assert!(client.save_folder(&unknown).await.is_err());

    let saved = requests::<functions::messages::UpdateDialogFilter>(&dc);
    assert_eq!(saved.len(), 3);
    let Some(enums::DialogFilter::DialogFilter(filter)) = &saved[0].filter else {
        panic!("not a folder: {:?}", saved[0].filter);
    };
    assert_eq!((saved[0].id, filter.id), (4, 4));
    assert_eq!(filter.title, title("Friends"));
    assert_eq!(filter.include_peers, [ada(), enums::InputPeer::InputPeerSelf]);
    assert_eq!(
        (filter.exclude_peers.as_slice(), filter.pinned_peers.as_slice()),
        (&[club()][..], &[ada()][..])
    );
    assert!(filter.groups && filter.exclude_read && !filter.contacts);
    assert_eq!(filter.emoticon.as_deref(), Some("🎉"));
    let Some(enums::DialogFilter::Chatlist(list)) = &saved[1].filter else {
        panic!("not a shared folder");
    };
    assert_eq!(list.include_peers, [club()]);
    assert_eq!((saved[2].id, &saved[2].filter), (4, &None));

    client.reorder_folders(&[5, 2, 3]).await.unwrap();
    assert_eq!(
        requests::<functions::messages::UpdateDialogFiltersOrder>(&dc)[0].order,
        [5, 2, 3]
    );
    client.show_folder_tags(true).await.unwrap();
    assert!(requests::<functions::messages::ToggleDialogFilterTags>(&dc)[0].enabled);
}

/// The lists of the folder that each save sent: included, pinned, excluded.
fn saved_lists(dc: &FakeDc) -> Vec<(usize, usize, usize, Option<i32>)> {
    requests::<functions::messages::UpdateDialogFilter>(dc)
        .iter()
        .filter_map(|saved| match &saved.filter {
            Some(enums::DialogFilter::DialogFilter(filter)) => Some((
                filter.include_peers.len(),
                filter.pinned_peers.len(),
                filter.exclude_peers.len(),
                filter.color,
            )),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_folder_changes_and_saves_itself() {
    let dc = fake().await;
    let client = client(&dc).await;
    let (ada, club) = (PeerId::User(ADA), PeerId::Channel(CLUB));
    let mut folder = Folder::new(4, "Friends");

    folder.include_chat(&client, ada).await.unwrap();
    folder.include_chat(&client, ada).await.unwrap();
    assert_eq!(folder.included, [ada]);
    // Pinned: in the folder, so no longer among those included by name.
    folder.pin_chat(&client, ada).await.unwrap();
    folder.pin_chat(&client, ada).await.unwrap();
    assert_eq!((folder.included.len(), folder.pinned.as_slice()), (0, &[ada][..]));
    folder.include_chat(&client, ada).await.unwrap();
    assert!(folder.included.is_empty());
    folder.exclude_chat(&client, ada).await.unwrap();
    folder.exclude_chat(&client, ada).await.unwrap();
    assert_eq!((folder.pinned.len(), folder.excluded.as_slice()), (0, &[ada][..]));
    // Included again, it is no longer kept out.
    folder.include_chat(&client, ada).await.unwrap();
    assert_eq!((folder.included.as_slice(), folder.excluded.len()), (&[ada][..], 0));
    folder.exclude_chat(&client, ada).await.unwrap();
    assert_eq!((folder.included.len(), folder.excluded.as_slice()), (0, &[ada][..]));
    folder.pin_chat(&client, ada).await.unwrap();
    assert_eq!((folder.pinned.as_slice(), folder.excluded.len()), (&[ada][..], 0));
    folder.include_chat(&client, club).await.unwrap();
    folder.remove_chat(&client, ada).await.unwrap();
    assert_eq!((folder.included.as_slice(), folder.pinned.len()), (&[club][..], 0));
    folder.exclude_chat(&client, ada).await.unwrap();
    folder.remove_chat(&client, ada).await.unwrap();
    assert!(folder.excluded.is_empty());
    folder.update_color(&client, Some(2)).await.unwrap();
    folder.save(&client).await.unwrap();

    assert_eq!(
        saved_lists(&dc),
        [
            (1, 0, 0, None),
            (1, 0, 0, None),
            (0, 1, 0, None),
            (0, 1, 0, None),
            (0, 1, 0, None),
            (0, 0, 1, None),
            (0, 0, 1, None),
            (1, 0, 0, None),
            (0, 0, 1, None),
            (0, 1, 0, None),
            (1, 1, 0, None),
            (1, 0, 0, None),
            (1, 0, 1, None),
            (1, 0, 0, None),
            (1, 0, 0, Some(2)),
            (1, 0, 0, Some(2)),
        ]
    );

    let link = folder.create_invite_link(&client, "Ours", &[club]).await.unwrap();
    assert_eq!(link.url, "https://t.me/addlist/abc");
    assert!(folder.shared && folder.title == "Shared now");
    let asked = &requests::<functions::chatlists::ExportChatlistInvite>(&dc)[0];
    assert_eq!(
        (asked.title.as_str(), asked.peers.as_slice()),
        ("Ours", &[self::club()][..])
    );
    folder.delete(&client).await.unwrap();
    let deleted = requests::<functions::messages::UpdateDialogFilter>(&dc).pop().unwrap();
    assert_eq!((deleted.id, deleted.filter), (4, None));
}
