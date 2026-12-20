//! Profile music, profile tabs and polls that take new answers, against a
//! fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, InputMessage, NewPoll, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 300;
/// How many songs Ada keeps on her profile.
const SONGS: i64 = 130;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn song(id: i64) -> enums::Document {
    types::Document {
        id,
        access_hash: id * 2,
        file_reference: vec![1],
        date: 1,
        mime_type: "audio/mpeg".into(),
        size: 4000,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes: vec![
            types::DocumentAttributeAudio {
                voice: false,
                duration: 180,
                title: Some(format!("Song {id}")),
                performer: Some("Ada".into()),
                waveform: None,
            }
            .into(),
            types::DocumentAttributeFilename {
                file_name: "song.mp3".into(),
            }
            .into(),
        ],
    }
    .into()
}

fn music(count: i64, documents: Vec<enums::Document>) -> Vec<Action> {
    result(enums::users::SavedMusic::from(types::users::SavedMusic {
        count: count as i32,
        documents,
    }))
}

fn empty_updates() -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::users::GetSavedMusic>() {
            let request = functions::users::GetSavedMusic::from_bytes(&call.query).unwrap();
            if request.id
                != (types::InputUser {
                    user_id: ADA,
                    access_hash: ADA * 7,
                })
                .into()
            {
                // A count that the pages don't bear out.
                return music(5, Vec::new());
            }
            let start = request.offset as i64;
            let end = (start + request.limit as i64).min(SONGS);
            let mut documents: Vec<_> = (start..end).map(song).collect();
            // One that is gone still takes up its place.
            if start == 0 {
                documents[1] = types::DocumentEmpty { id: 1 }.into();
            }
            music(SONGS, documents)
        } else if call.is::<functions::users::GetSavedMusicByID>() {
            let request = functions::users::GetSavedMusicByID::from_bytes(&call.query).unwrap();
            let documents = request
                .documents
                .iter()
                .map(|document| match document {
                    enums::InputDocument::InputDocument(document) => song(document.id),
                    enums::InputDocument::Empty => panic!("an empty document"),
                })
                .collect();
            music(SONGS, documents)
        } else if call.is::<functions::account::GetSavedMusicIds>() {
            result(enums::account::SavedMusicIds::from(types::account::SavedMusicIds {
                ids: vec![3, 1, 2],
            }))
        } else if call.is::<functions::account::SaveMusic>()
            || call.is::<functions::messages::ReportMusicListen>()
            || call.is::<functions::account::SetMainProfileTab>()
            || call.is::<functions::channels::SetMainProfileTab>()
        {
            result(true)
        } else if call.is::<functions::messages::AddPollAnswer>() || call.is::<functions::messages::DeletePollAnswer>()
        {
            empty_updates()
        } else if call.is::<functions::messages::SendMedia>() {
            let request = functions::messages::SendMedia::from_bytes(&call.query).unwrap();
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    types::UpdateMessageID {
                        id: 3,
                        random_id: request.random_id,
                    }
                    .into(),
                    types::UpdateNewMessage {
                        message: fake_message(3, types::PeerUser { user_id: ADA }.into(), 9, ""),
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
    session.user_id = Some(ME);
    session.peers = vec![
        known(PeerId::User(ADA), PeerKind::User),
        known(PeerId::User(8), PeerKind::User),
        known(PeerId::Channel(NEWS), PeerKind::Broadcast),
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

fn input_song(id: i64) -> enums::InputDocument {
    types::InputDocument {
        id,
        access_hash: id * 2,
        file_reference: vec![1],
    }
    .into()
}

#[tokio::test]
async fn profile_music_is_listed_and_kept() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    let mut songs = client.profile_music(ada);
    let mut ids = Vec::new();
    while let Some(song) = songs.next().await.unwrap() {
        ids.push(song.id);
    }
    assert!(songs.next().await.unwrap().is_none());
    // All but the one that is gone, each once.
    assert_eq!(ids, (0..SONGS).filter(|&id| id != 1).collect::<Vec<_>>());
    let pages = requests::<functions::users::GetSavedMusic>(&dc);
    assert_eq!(
        pages.iter().map(|page| (page.offset, page.limit)).collect::<Vec<_>>(),
        [(0, 100), (100, 100)]
    );
    assert_eq!(
        pages[0].id,
        types::InputUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );

    let mut few = client.profile_music(ada).limit(3);
    assert!(few.next().await.unwrap().is_some());
    assert_eq!(requests::<functions::users::GetSavedMusic>(&dc)[2].limit, 3);
    let mut many = client.profile_music(ada).limit(150);
    assert!(many.next().await.unwrap().is_some());
    assert_eq!(requests::<functions::users::GetSavedMusic>(&dc)[3].limit, 100);

    // An empty page ends the list, whatever the count says.
    let mut none = client.profile_music(PeerId::User(8));
    assert!(none.next().await.unwrap().is_none());
    assert!(none.next().await.unwrap().is_none());
    assert_eq!(requests::<functions::users::GetSavedMusic>(&dc).len(), 5);

    let found = client.profile_music_by_id(ada, &[input_song(42)]).await.unwrap();
    let song = &found[0];
    assert_eq!(
        (song.id, song.title.as_deref(), song.performer.as_deref(), song.duration),
        (42, Some("Song 42"), Some("Ada"), 180)
    );
    assert_eq!((song.mime_type.as_str(), song.size), ("audio/mpeg", 4000));
    assert_eq!(song.input_document(), input_song(42));
    assert!(!song.file_id().is_empty());
    assert_eq!(
        requests::<functions::users::GetSavedMusicByID>(&dc)[0].documents,
        [input_song(42)]
    );

    assert_eq!(client.profile_music_ids().await.unwrap(), [3, 1, 2]);
    client.add_profile_music(input_song(7), None).await.unwrap();
    client
        .add_profile_music(input_song(8), Some(input_song(7)))
        .await
        .unwrap();
    client.remove_profile_music(input_song(7)).await.unwrap();
    let saves = requests::<functions::account::SaveMusic>(&dc);
    assert_eq!(
        saves
            .iter()
            .map(|save| (save.unsave, save.id.clone(), save.after_id.clone()))
            .collect::<Vec<_>>(),
        [
            (false, input_song(7), None),
            (false, input_song(8), Some(input_song(7))),
            (true, input_song(7), None)
        ]
    );

    client.report_music_listen(input_song(8), 95).await.unwrap();
    let listened = &requests::<functions::messages::ReportMusicListen>(&dc)[0];
    assert_eq!((&listened.id, listened.listened_duration), (&input_song(8), 95));

    client
        .set_main_profile_tab(None, enums::ProfileTab::Music)
        .await
        .unwrap();
    client
        .set_main_profile_tab(Some(PeerId::Channel(NEWS)), enums::ProfileTab::Gifts)
        .await
        .unwrap();
    assert_eq!(
        requests::<functions::account::SetMainProfileTab>(&dc)[0].tab,
        enums::ProfileTab::Music
    );
    let channel = &requests::<functions::channels::SetMainProfileTab>(&dc)[0];
    assert_eq!(channel.tab, enums::ProfileTab::Gifts);
    assert_eq!(
        channel.channel,
        types::InputChannel {
            channel_id: NEWS,
            access_hash: NEWS * 7
        }
        .into()
    );
}

#[tokio::test]
async fn polls_take_and_lose_answers() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    let poll = NewPoll::new("Lunch?", ["Soup"])
        .open_answers()
        .no_revoting()
        .hide_results_until_close()
        .subscribers_only();
    client
        .send_message(ada, InputMessage::default().poll(poll))
        .await
        .unwrap();
    client
        .send_message(ada, InputMessage::default().poll(NewPoll::new("Plain?", ["Yes"])))
        .await
        .unwrap();
    let flags = |request: &functions::messages::SendMedia| {
        let enums::InputMedia::Poll(media) = &request.media else {
            panic!("not a poll");
        };
        let enums::Poll::Poll(poll) = &media.poll;
        (
            poll.open_answers,
            poll.revoting_disabled,
            poll.hide_results_until_close,
            poll.subscribers_only,
        )
    };
    let sent = requests::<functions::messages::SendMedia>(&dc);
    assert_eq!(flags(&sent[0]), (true, true, true, true));
    assert_eq!(flags(&sent[1]), (false, false, false, false));

    client.add_poll_answer(ada, 3, "Salad").await.unwrap();
    let added = &requests::<functions::messages::AddPollAnswer>(&dc)[0];
    assert_eq!(added.msg_id, 3);
    assert_eq!(
        added.answer,
        types::InputPollAnswer {
            text: types::TextWithEntities {
                text: "Salad".into(),
                entities: Vec::new()
            }
            .into(),
            media: None
        }
        .into()
    );
    client.delete_poll_answer(ada, 3, b"1").await.unwrap();
    let deleted = &requests::<functions::messages::DeletePollAnswer>(&dc)[0];
    assert_eq!((deleted.msg_id, deleted.option.as_slice()), (3, b"1".as_slice()));
    assert_eq!(
        deleted.peer,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );
}
