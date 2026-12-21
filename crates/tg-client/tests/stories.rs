//! Stories, against a fake data centre.

mod common;

use common::*;
use tg_client::dispatcher::{DeletedStory, Event};
use tg_client::{CachedPeer, Client, NewStory, PeerId, PeerKind, PrivacyRule, StoryEdit, StoryPrivacy, StoryViewer};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const CLUB: i64 = 77;
/// How many stories the fake keeps on the club's profile.
const PINNED: i32 = 130;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn input_ada() -> enums::InputUser {
    types::InputUser {
        user_id: ADA,
        access_hash: hash(ADA),
    }
    .into()
}

fn me() -> enums::Peer {
    types::PeerUser { user_id: ME }.into()
}

fn club() -> enums::Peer {
    types::PeerChannel { channel_id: CLUB }.into()
}

fn item(id: i32, caption: &str) -> enums::StoryItem {
    types::StoryItem {
        pinned: true,
        public: false,
        close_friends: false,
        min: false,
        noforwards: true,
        edited: false,
        contacts: true,
        selected_contacts: false,
        out: true,
        id,
        date: 1_700_000_000 + id,
        from_id: Some(types::PeerUser { user_id: ADA }.into()),
        fwd_from: None,
        expire_date: 1_700_086_400 + id,
        caption: Some(caption.into()),
        entities: None,
        media: Box::new(
            types::MessageMediaPhoto {
                spoiler: false,
                live_photo: false,
                photo: None,
                ttl_seconds: None,
                video: None,
            }
            .into(),
        ),
        media_areas: None,
        privacy: Some(vec![enums::PrivacyRule::PrivacyValueAllowContacts]),
        views: Some(
            types::StoryViews {
                has_viewers: true,
                views_count: 10,
                forwards_count: Some(2),
                reactions: None,
                reactions_count: Some(5),
                recent_viewers: None,
            }
            .into(),
        ),
        sent_reaction: None,
        albums: None,
        music: None,
    }
    .into()
}

fn update_story(peer: enums::Peer, story: enums::StoryItem) -> enums::Update {
    types::UpdateStory { peer, story }.into()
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

fn stories(stories: Vec<enums::StoryItem>) -> Vec<Action> {
    result(enums::stories::Stories::from(types::stories::Stories {
        count: stories.len() as i32,
        stories,
        pinned_to_top: None,
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn peer_stories(peer: enums::Peer, max_read_id: Option<i32>, stories: Vec<enums::StoryItem>) -> enums::PeerStories {
    types::PeerStories {
        peer,
        max_read_id,
        stories,
    }
    .into()
}

fn stealth() -> enums::StoriesStealthMode {
    types::StoriesStealthMode {
        active_until_date: None,
        cooldown_until_date: None,
    }
    .into()
}

/// The club's pinned stories older than `offset_id`, newest first.
fn pinned_page(offset_id: i32, limit: i32) -> Vec<enums::StoryItem> {
    let newest = if offset_id == 0 { PINNED } else { offset_id - 1 };
    (1..=newest).rev().take(limit as usize).map(|id| item(id, "")).collect()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::stories::SendStory>() {
            let request = functions::stories::SendStory::from_bytes(&call.query).unwrap();
            // Another story first, which the client must not take for this one.
            updates(vec![
                update_story(me(), item(8, "older")),
                types::UpdateStoryID {
                    id: 8,
                    random_id: request.random_id ^ 1,
                }
                .into(),
                types::UpdateStoryID {
                    id: 9,
                    random_id: request.random_id,
                }
                .into(),
                update_story(me(), item(9, "posted")),
            ])
        } else if call.is::<functions::stories::EditStory>() {
            let request = functions::stories::EditStory::from_bytes(&call.query).unwrap();
            updates(vec![
                update_story(me(), item(request.id + 1, "another")),
                update_story(me(), item(request.id, "edited")),
            ])
        } else if call.is::<functions::stories::GetPeerStories>() {
            let stories = vec![
                types::StoryItemDeleted { id: 2 }.into(),
                types::StoryItemSkipped {
                    close_friends: true,
                    live: false,
                    id: 3,
                    date: 1_700_000_003,
                    expire_date: 1_700_086_403,
                }
                .into(),
                item(4, "fresh"),
            ];
            result(enums::stories::PeerStories::from(types::stories::PeerStories {
                stories: peer_stories(club(), Some(3), stories),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::stories::GetStoriesByID>() {
            let request = functions::stories::GetStoriesByID::from_bytes(&call.query).unwrap();
            stories(
                request
                    .id
                    .iter()
                    .map(|id| match id {
                        404 => types::StoryItemDeleted { id: 404 }.into(),
                        id => item(*id, "by id"),
                    })
                    .collect(),
            )
        } else if call.is::<functions::stories::GetPinnedStories>() {
            let request = functions::stories::GetPinnedStories::from_bytes(&call.query).unwrap();
            stories(pinned_page(request.offset_id, request.limit))
        } else if call.is::<functions::stories::GetStoriesArchive>() {
            let request = functions::stories::GetStoriesArchive::from_bytes(&call.query).unwrap();
            let mut page = pinned_page(request.offset_id, request.limit);
            // The newest page was deleted since.
            if request.offset_id == 0 {
                for story in &mut page {
                    let enums::StoryItem::StoryItem(item) = story else {
                        unreachable!()
                    };
                    *story = types::StoryItemDeleted { id: item.id }.into();
                }
            }
            stories(page)
        } else if call.is::<functions::stories::GetAllStories>() {
            let request = functions::stories::GetAllStories::from_bytes(&call.query).unwrap();
            match (request.state.as_deref(), request.next) {
                (Some("page 1"), false) => result(enums::stories::AllStories::from(
                    types::stories::AllStoriesNotModified {
                        state: "page 1".into(),
                        stealth_mode: stealth(),
                    },
                )),
                (state, _) => {
                    let first = state.is_none();
                    result(enums::stories::AllStories::from(types::stories::AllStories {
                        has_more: first,
                        count: 2,
                        state: if first { "page 1" } else { "page 2" }.into(),
                        peer_stories: vec![if first {
                            peer_stories(club(), Some(4), vec![item(4, "")])
                        } else {
                            peer_stories(types::PeerUser { user_id: ADA }.into(), None, vec![item(1, "")])
                        }],
                        chats: Vec::new(),
                        users: Vec::new(),
                        stealth_mode: stealth(),
                    }))
                }
            }
        } else if call.is::<functions::stories::DeleteStories>() {
            let request = functions::stories::DeleteStories::from_bytes(&call.query).unwrap();
            result(request.id)
        } else if call.is::<functions::stories::TogglePinned>() {
            let request = functions::stories::TogglePinned::from_bytes(&call.query).unwrap();
            result(request.id[..1].to_vec())
        } else if call.is::<functions::stories::ReadStories>() {
            result(vec![3i32, 4])
        } else if call.is::<functions::stories::ExportStoryLink>() {
            result(enums::ExportedStoryLink::from(types::ExportedStoryLink {
                link: "https://t.me/club/s/4".into(),
            }))
        } else if call.is::<functions::stories::GetStoryViewsList>() {
            let request = functions::stories::GetStoryViewsList::from_bytes(&call.query).unwrap();
            let (views, next): (Vec<enums::StoryView>, _) = match request.offset.as_str() {
                "" => (
                    vec![
                        types::StoryView {
                            blocked: true,
                            blocked_my_stories_from: true,
                            user_id: ADA,
                            date: 5,
                            reaction: Some(
                                types::ReactionEmoji {
                                    emoticon: "👍".into()
                                }
                                .into(),
                            ),
                        }
                        .into(),
                        types::StoryViewPublicForward {
                            blocked: false,
                            blocked_my_stories_from: false,
                            message: fake_message(3, club(), 6, "look"),
                        }
                        .into(),
                    ],
                    Some("x".to_owned()),
                ),
                // Only a repost since deleted.
                "x" => (
                    vec![types::StoryViewPublicRepost {
                        blocked: false,
                        blocked_my_stories_from: false,
                        peer_id: club(),
                        story: types::StoryItemDeleted { id: 10 }.into(),
                    }
                    .into()],
                    Some("w".to_owned()),
                ),
                "w" => (
                    vec![types::StoryViewPublicRepost {
                        blocked: false,
                        blocked_my_stories_from: true,
                        peer_id: club(),
                        story: item(9, "again"),
                    }
                    .into()],
                    Some("y".to_owned()),
                ),
                _ => (Vec::new(), Some("z".to_owned())),
            };
            result(enums::stories::StoryViewsList::from(types::stories::StoryViewsList {
                count: 3,
                views_count: 3,
                forwards_count: 1,
                reactions_count: 1,
                views,
                chats: Vec::new(),
                users: Vec::new(),
                next_offset: next,
            }))
        } else if call.is::<functions::messages::SendMessage>() {
            let request = functions::messages::SendMessage::from_bytes(&call.query).unwrap();
            if request.message == "short" {
                result(enums::Updates::from(types::UpdateShortSentMessage {
                    out: true,
                    id: 51,
                    pts: 0,
                    pts_count: 0,
                    date: 1_700_000_000,
                    media: None,
                    entities: None,
                    ttl_period: None,
                }))
            } else {
                updates(vec![
                    types::UpdateMessageID {
                        id: 50,
                        random_id: request.random_id,
                    }
                    .into(),
                    types::UpdateNewMessage {
                        message: fake_message(50, types::PeerUser { user_id: ADA }.into(), 1, &request.message),
                        pts: 0,
                        pts_count: 0,
                    }
                    .into(),
                ])
            }
        } else if call.is::<functions::messages::SendMedia>() {
            let request = functions::messages::SendMedia::from_bytes(&call.query).unwrap();
            updates(vec![
                types::UpdateMessageID {
                    id: 52,
                    random_id: request.random_id,
                }
                .into(),
                types::UpdateNewMessage {
                    message: fake_message(52, types::PeerUser { user_id: ME }.into(), 1, ""),
                    pts: 0,
                    pts_count: 0,
                }
                .into(),
            ])
        } else if call.is::<functions::stories::SendReaction>() || call.is::<functions::stories::ActivateStealthMode>()
        {
            updates(Vec::new())
        } else if call.is::<functions::stories::TogglePinnedToTop>()
            || call.is::<functions::stories::IncrementStoryViews>()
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
        known(PeerId::Channel(CLUB), PeerKind::Broadcast),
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

fn photo() -> enums::InputFile {
    types::InputFile {
        id: 1,
        parts: 1,
        name: "story.jpg".into(),
        md5_checksum: String::new(),
    }
    .into()
}

#[tokio::test]
async fn stories_are_posted_and_edited() {
    let dc = fake().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);

    let story = NewStory::photo(photo())
        .markdown("**hi** there")
        .privacy(StoryPrivacy::Contacts {
            except: vec![PeerId::User(ADA)],
        })
        .period(12 * 3600)
        .pinned()
        .noforwards();
    let posted = client.send_story(me, story).await.unwrap();
    assert_eq!((posted.chat, posted.id, posted.caption.as_str()), (me, 9, "posted"));
    assert_eq!(posted.from, Some(PeerId::User(ADA)));
    assert_eq!(
        (posted.views, posted.forwards, posted.reactions),
        (Some(10), Some(2), Some(5))
    );
    assert!(posted.pinned && posted.contacts && posted.noforwards && posted.out && !posted.skipped);
    assert!(!posted.public && !posted.close_friends && !posted.edited);
    assert_eq!(posted.privacy, [PrivacyRule::AllowContacts]);
    assert!(posted.media.is_some());

    client
        .send_story(PeerId::Channel(CLUB), NewStory::photo(photo()))
        .await
        .unwrap();
    client
        .send_story(
            me,
            NewStory::video(photo(), 3.5, 720, 1280)
                .markdown("**bold**")
                .caption("plain")
                .privacy(StoryPrivacy::Selected(vec![PeerId::User(ADA)])),
        )
        .await
        .unwrap();
    client
        .send_story(me, NewStory::photo(photo()).privacy(StoryPrivacy::CloseFriends))
        .await
        .unwrap();
    // Someone the cache doesn't know can't be left out.
    let unknown = StoryPrivacy::Everyone {
        except: vec![PeerId::User(404)],
    };
    assert!(client
        .send_story(me, NewStory::photo(photo()).privacy(unknown))
        .await
        .is_err());

    let sent = requests::<functions::stories::SendStory>(&dc);
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0].peer, enums::InputPeer::InputPeerSelf);
    assert_eq!(sent[0].caption.as_deref(), Some("hi there"));
    assert_eq!(sent[0].entities.as_ref().map(Vec::len), Some(1));
    assert_eq!(
        sent[0].privacy_rules,
        [
            types::InputPrivacyValueDisallowUsers {
                users: vec![input_ada()]
            }
            .into(),
            enums::InputPrivacyRule::InputPrivacyValueAllowContacts,
        ]
    );
    assert_eq!(sent[0].period, Some(12 * 3600));
    assert!(sent[0].pinned && sent[0].noforwards);
    assert!(matches!(sent[0].media, enums::InputMedia::UploadedPhoto(_)));

    assert!(matches!(sent[1].peer, enums::InputPeer::Channel(_)));
    assert_eq!((sent[1].caption.as_ref(), sent[1].entities.as_ref()), (None, None));
    assert_eq!(
        sent[1].privacy_rules,
        [enums::InputPrivacyRule::InputPrivacyValueAllowAll]
    );
    assert_eq!(sent[1].period, None);
    assert!(!sent[1].pinned && !sent[1].noforwards);
    assert_ne!(sent[0].random_id, sent[1].random_id);

    assert_eq!(
        (sent[2].caption.as_deref(), sent[2].entities.as_ref()),
        (Some("plain"), None)
    );
    assert_eq!(
        sent[2].privacy_rules,
        [types::InputPrivacyValueAllowUsers {
            users: vec![input_ada()]
        }
        .into()]
    );
    let enums::InputMedia::UploadedDocument(video) = &sent[2].media else {
        panic!("not a video: {:?}", sent[2].media);
    };
    assert_eq!(video.mime_type, "video/mp4");
    assert!(!video.force_file);
    let [enums::DocumentAttribute::Video(attribute)] = video.attributes.as_slice() else {
        panic!("no video attribute");
    };
    assert_eq!((attribute.duration, attribute.w, attribute.h), (3.5, 720, 1280));
    assert!(attribute.supports_streaming);
    assert_eq!(
        sent[3].privacy_rules,
        [enums::InputPrivacyRule::InputPrivacyValueAllowCloseFriends]
    );

    let edited = client
        .edit_story(me, 9, StoryEdit::new().caption("").privacy(StoryPrivacy::everyone()))
        .await
        .unwrap();
    assert_eq!((edited.id, edited.caption.as_str()), (9, "edited"));
    client
        .edit_story(me, 9, StoryEdit::new().media(types::InputMediaEmpty {}))
        .await
        .unwrap();
    client
        .edit_story(me, 9, StoryEdit::new().html("<b>bold</b>"))
        .await
        .unwrap();
    let edits = requests::<functions::stories::EditStory>(&dc);
    assert_eq!((edits[0].id, edits[0].caption.as_deref()), (9, Some("")));
    assert_eq!(edits[0].entities, Some(Vec::new()), "the caption's formatting goes too");
    assert_eq!(
        edits[0].privacy_rules,
        Some(vec![enums::InputPrivacyRule::InputPrivacyValueAllowAll])
    );
    assert_eq!(edits[0].media, None);
    assert_eq!(
        (edits[1].caption.as_ref(), edits[1].privacy_rules.as_ref()),
        (None, None)
    );
    assert!(edits[1].media.is_some());
    assert_eq!(edits[2].caption.as_deref(), Some("bold"));
    assert_eq!(edits[2].entities.as_ref().map(Vec::len), Some(1));
}

#[tokio::test]
async fn stories_are_listed() {
    let dc = fake().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);

    let up = client.stories(club).await.unwrap();
    assert_eq!((up.chat, up.max_read_id), (club, Some(3)));
    assert_eq!(up.stories.len(), 2, "the deleted one is left out");
    let skipped = &up.stories[0];
    assert!(skipped.skipped && skipped.close_friends && skipped.media.is_none());
    assert_eq!(
        (skipped.id, skipped.date, skipped.expire_date),
        (3, 1_700_000_003, 1_700_086_403)
    );
    assert!(!up.stories[1].skipped);
    assert!(up.unread(), "story 4 is newer than 3");

    let by_id = client.stories_by_id(club, &[3, 404, 7]).await.unwrap();
    assert_eq!(by_id.iter().map(|story| story.id).collect::<Vec<_>>(), [3, 7]);
    assert!(by_id.iter().all(|story| story.chat == club && story.caption == "by id"));

    let mut pinned = client.pinned_stories(club);
    let mut ids = Vec::new();
    while let Some(story) = pinned.next().await.unwrap() {
        ids.push(story.id);
    }
    assert_eq!(ids, (1..=PINNED).rev().collect::<Vec<_>>());
    let pages = requests::<functions::stories::GetPinnedStories>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset_id, page.limit))
            .collect::<Vec<_>>(),
        [(0, 100), (31, 100)]
    );

    let mut archive = client.archived_stories(club).limit(5);
    let mut ids = Vec::new();
    while let Some(story) = archive.next().await.unwrap() {
        ids.push(story.id);
    }
    assert_eq!(ids, [125, 124, 123, 122, 121]);
    let pages = requests::<functions::stories::GetStoriesArchive>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset_id, page.limit))
            .collect::<Vec<_>>(),
        [(0, 5), (126, 5)]
    );

    let feed = client.all_stories(false).await.unwrap();
    assert_eq!((feed.count, feed.has_more, feed.state.as_str()), (2, true, "page 1"));
    assert_eq!(feed.chats[0].chat, club);
    assert!(!feed.chats[0].unread(), "everything is read");
    let more = client.more_stories(&feed).await.unwrap();
    assert_eq!(
        (more.has_more, more.chats[0].chat, more.chats[0].unread()),
        (false, PeerId::User(ADA), true)
    );
    assert_eq!(client.new_stories(&feed).await.unwrap(), None);
    let asked = requests::<functions::stories::GetAllStories>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|request| (request.state.clone(), request.next, request.hidden))
            .collect::<Vec<_>>(),
        [
            (None, false, false),
            (Some("page 1".into()), true, false),
            (Some("page 1".into()), false, false)
        ]
    );
    let hidden = client.all_stories(true).await.unwrap();
    assert!(hidden.hidden);
    assert!(requests::<functions::stories::GetAllStories>(&dc)[3].hidden);
}

#[tokio::test]
async fn stories_are_pinned_read_and_deleted() {
    let dc = fake().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);

    assert_eq!(client.pin_stories(club, &[4, 5], false).await.unwrap(), [4]);
    client.pin_stories_to_top(club, &[5, 4]).await.unwrap();
    assert_eq!(client.read_stories(club, 4).await.unwrap(), [3, 4]);
    client.view_stories(club, &[1, 2]).await.unwrap();
    assert_eq!(client.story_link(club, 4).await.unwrap(), "https://t.me/club/s/4");
    assert_eq!(client.delete_stories(club, &[4, 5]).await.unwrap(), [4, 5]);

    let pinned = &requests::<functions::stories::TogglePinned>(&dc)[0];
    assert_eq!((pinned.id.as_slice(), pinned.pinned), (&[4, 5][..], false));
    assert_eq!(requests::<functions::stories::TogglePinnedToTop>(&dc)[0].id, [5, 4]);
    assert_eq!(requests::<functions::stories::ReadStories>(&dc)[0].max_id, 4);
    assert_eq!(requests::<functions::stories::IncrementStoryViews>(&dc)[0].id, [1, 2]);
    assert_eq!(requests::<functions::stories::ExportStoryLink>(&dc)[0].id, 4);
    let deleted = &requests::<functions::stories::DeleteStories>(&dc)[0];
    assert_eq!(deleted.id, [4, 5]);
    assert!(matches!(deleted.peer, enums::InputPeer::Channel(_)));
}

#[test]
fn story_updates_become_events() {
    let Event::Story(story) = Event::from_update(&update_story(club(), item(4, "new"))) else {
        panic!("not a story");
    };
    assert_eq!((story.chat, story.id), (PeerId::Channel(CLUB), 4));
    let gone = update_story(club(), types::StoryItemDeleted { id: 4 }.into());
    let Event::DeletedStory(deleted) = Event::from_update(&gone) else {
        panic!("not a deleted story");
    };
    assert_eq!(
        deleted,
        DeletedStory {
            chat: PeerId::Channel(CLUB),
            id: 4
        }
    );
}

#[tokio::test]
async fn viewers_are_listed_and_stealth_mode_turned_on() {
    let dc = fake().await;
    let client = client(&dc).await;

    let mut viewers = client.story_viewers(PeerId::User(ME), 4);
    let mut all = Vec::new();
    while let Some(viewer) = viewers.next().await.unwrap() {
        all.push(viewer);
    }
    assert_eq!(all.len(), 3);
    // An empty page ends it, even one that names a next.
    assert!(viewers.next().await.unwrap().is_none());
    assert_eq!(
        all[0],
        StoryViewer::View {
            user: PeerId::User(ADA),
            date: 5,
            reaction: Some(tg_client::Reaction::Emoji("👍".into())),
            blocked: true,
            hidden_from: true,
        }
    );
    let StoryViewer::Forward(forward) = &all[1] else {
        panic!("not a forward: {:?}", all[1])
    };
    assert_eq!((forward.id(), forward.text()), (3, "look"));
    let StoryViewer::Repost(repost) = &all[2] else {
        panic!("not a repost: {:?}", all[2])
    };
    assert_eq!((repost.id, repost.chat), (9, PeerId::Channel(CLUB)));

    let mut some = client
        .story_viewers(PeerId::Channel(CLUB), 7)
        .contacts()
        .reactions_first()
        .query("ad")
        .limit(1);
    assert!(some.next().await.unwrap().is_some());
    assert!(some.next().await.unwrap().is_none());
    let pages = requests::<functions::stories::GetStoryViewsList>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (
                page.offset.as_str(),
                page.limit,
                page.id,
                page.just_contacts,
                page.reactions_first
            ))
            .collect::<Vec<_>>(),
        [
            ("", 100, 4, false, false),
            ("x", 100, 4, false, false),
            ("w", 100, 4, false, false),
            ("y", 100, 4, false, false),
            ("", 1, 7, true, true)
        ]
    );
    assert_eq!((pages[0].q.as_deref(), pages[4].q.as_deref()), (None, Some("ad")));
    assert_eq!(pages[0].peer, enums::InputPeer::InputPeerSelf);

    client.activate_stealth_mode(true, false).await.unwrap();
    client.activate_stealth_mode(false, true).await.unwrap();
    let stealth = requests::<functions::stories::ActivateStealthMode>(&dc);
    assert_eq!(
        stealth.iter().map(|s| (s.past, s.future)).collect::<Vec<_>>(),
        [(true, false), (false, true)]
    );
}

#[tokio::test]
async fn a_story_does_things_itself() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);
    let story = tg_client::Story::from_raw(ada, &item(4, "cap")).unwrap();
    let ada_peer = client.input_peer(ada).await.unwrap();
    let to_story: enums::InputReplyTo = types::InputReplyToStory {
        peer: ada_peer.clone(),
        story_id: 4,
    }
    .into();

    let reply = story.reply_text(&client, "nice").await.unwrap();
    assert_eq!((reply.id(), reply.text()), (50, "nice"));
    let sent = &requests::<functions::messages::SendMessage>(&dc)[0];
    assert_eq!((&sent.peer, sent.reply_to.as_ref()), (&ada_peer, Some(&to_story)));
    // The short answer is filled in with the story it replies to.
    let short = story.reply(&client, "short").await.unwrap();
    let enums::Message::Message(raw) = &short.raw else {
        panic!("not a message")
    };
    assert_eq!(
        raw.reply_to,
        Some(
            types::MessageReplyStoryHeader {
                peer: types::PeerUser { user_id: ADA }.into(),
                story_id: 4
            }
            .into()
        )
    );
    assert_eq!(short.reply_to_message_id(), None);

    let me = PeerId::User(ME);
    assert_eq!(story.forward(&client, me).await.unwrap().id(), 52);
    let media = &requests::<functions::messages::SendMedia>(&dc)[0];
    assert_eq!(
        media.media,
        types::InputMediaStory {
            peer: ada_peer.clone(),
            id: 4
        }
        .into()
    );
    assert_eq!(media.peer, client.input_peer(me).await.unwrap());

    story.react(&client, Some("🔥".into())).await.unwrap();
    let reacted = &requests::<functions::stories::SendReaction>(&dc)[0];
    assert_eq!((reacted.story_id, reacted.add_to_recent), (4, true));
    assert!(story.delete(&client).await.unwrap());
    assert_eq!(requests::<functions::stories::DeleteStories>(&dc)[0].id, [4]);
    story.pin(&client, true).await.unwrap();
    assert!(requests::<functions::stories::TogglePinned>(&dc)[0].pinned);
    story.read(&client).await.unwrap();
    assert_eq!(requests::<functions::stories::ReadStories>(&dc)[0].max_id, 4);
    story.view(&client).await.unwrap();
    assert_eq!(requests::<functions::stories::IncrementStoryViews>(&dc)[0].id, [4]);
    assert_eq!(story.link(&client).await.unwrap(), "https://t.me/club/s/4");
    story.edit(&client, StoryEdit::default()).await.unwrap();
    let edit = &requests::<functions::stories::EditStory>(&dc)[0];
    assert_eq!((edit.id, &edit.peer), (4, &ada_peer));

    // Copied: posted again as this account's own, with its photo and caption.
    assert!(story.copy(&client, me).await.is_err(), "the fake story has no photo");
    let mut with_photo = story.clone();
    with_photo.media = Some(
        types::MessageMediaPhoto {
            spoiler: false,
            live_photo: false,
            photo: Some(
                types::Photo {
                    has_stickers: false,
                    id: 77,
                    access_hash: 78,
                    file_reference: vec![1, 2],
                    date: 0,
                    sizes: Vec::new(),
                    video_sizes: None,
                    dc_id: 2,
                }
                .into(),
            ),
            ttl_seconds: None,
            video: None,
        }
        .into(),
    );
    let copied = with_photo.copy(&client, me).await.unwrap();
    assert_eq!(copied.id, 9);
    let sent = requests::<functions::stories::SendStory>(&dc).pop().unwrap();
    let enums::InputMedia::Photo(photo) = &sent.media else {
        panic!("a photo")
    };
    assert_eq!(
        photo.id,
        types::InputPhoto {
            id: 77,
            access_hash: 78,
            file_reference: vec![1, 2]
        }
        .into()
    );
    assert_eq!(
        (sent.caption.as_deref(), sent.peer.clone()),
        (Some("cap"), client.input_peer(me).await.unwrap())
    );
}
