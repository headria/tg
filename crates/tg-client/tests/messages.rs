//! Messages, against a fake data centre that keeps a little chat.

mod common;

use std::time::Duration;

use common::*;
use tg_client::{Client, Error, InputMessage, PeerId};
use tg_tl::{enums, functions, types, Deserializable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 77;
/// How many messages the fake's chat history holds, with ids 1 to this.
const HISTORY: i32 = 250;

fn peer(input: &enums::InputPeer) -> enums::Peer {
    match input {
        enums::InputPeer::InputPeerSelf => PeerId::User(ME).to_peer(),
        enums::InputPeer::User(user) => PeerId::User(user.user_id).to_peer(),
        enums::InputPeer::Channel(channel) => PeerId::Channel(channel.channel_id).to_peer(),
        enums::InputPeer::Chat(chat) => PeerId::Chat(chat.chat_id).to_peer(),
        other => panic!("the fake doesn't know {other:?}"),
    }
}

/// A whole message from this account.
fn message(id: i32, peer: enums::Peer, text: &str, entities: Option<Vec<enums::MessageEntity>>) -> enums::Message {
    const OUT: u32 = 1 << 1;
    const ENTITIES: u32 = 1 << 7;
    const FROM_ID: u32 = 1 << 8;
    let mut bytes = Vec::new();
    0x7600b9d3u32.serialize(&mut bytes);
    (OUT | FROM_ID | if entities.is_some() { ENTITIES } else { 0 }).serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    PeerId::User(ME).to_peer().serialize(&mut bytes);
    peer.serialize(&mut bytes);
    1_700_000_000i32.serialize(&mut bytes);
    text.serialize(&mut bytes);
    if let Some(entities) = entities {
        entities.serialize(&mut bytes);
    }
    enums::Message::from_bytes(&bytes).unwrap()
}

fn user(id: i64, hash: i64, username: &str) -> enums::User {
    const ACCESS_HASH: u32 = 1 << 0;
    const FIRST_NAME: u32 = 1 << 1;
    const USERNAME: u32 = 1 << 3;
    let mut bytes = Vec::new();
    0xb1b8cc83u32.serialize(&mut bytes);
    (ACCESS_HASH | FIRST_NAME | USERNAME).serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    hash.serialize(&mut bytes);
    "Ada".serialize(&mut bytes);
    username.serialize(&mut bytes);
    enums::User::from_bytes(&bytes).unwrap()
}

fn channel(id: i64, hash: i64, username: &str) -> enums::Chat {
    const BROADCAST: u32 = 1 << 5;
    const USERNAME: u32 = 1 << 6;
    const ACCESS_HASH: u32 = 1 << 13;
    let mut bytes = Vec::new();
    0x7ad15240u32.serialize(&mut bytes);
    (BROADCAST | USERNAME | ACCESS_HASH).serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    hash.serialize(&mut bytes);
    "News".serialize(&mut bytes);
    username.serialize(&mut bytes);
    0x37c1011cu32.serialize(&mut bytes);
    1_600_000_000i32.serialize(&mut bytes);
    enums::Chat::from_bytes(&bytes).unwrap()
}

/// What the server makes of the entities that it was sent.
fn stored(entities: Option<Vec<enums::MessageEntity>>) -> Option<Vec<enums::MessageEntity>> {
    entities.map(|entities| {
        entities
            .into_iter()
            .map(|entity| match entity {
                enums::MessageEntity::InputMessageEntityMentionName(mention) => {
                    let enums::InputUser::InputUser(user) = mention.user_id else {
                        panic!("a mention of an unknown user")
                    };
                    types::MessageEntityMentionName {
                        offset: mention.offset,
                        length: mention.length,
                        user_id: user.user_id,
                    }
                    .into()
                }
                entity => entity,
            })
            .collect()
    })
}

fn updates(updates: Vec<enums::Update>) -> Vec<u8> {
    let updates: enums::Updates = types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }
    .into();
    updates.to_bytes()
}

fn sent(id: i32, random_id: i64, message: enums::Message) -> [enums::Update; 2] {
    [
        types::UpdateMessageID { id, random_id }.into(),
        types::UpdateNewMessage {
            message,
            pts: 0,
            pts_count: 0,
        }
        .into(),
    ]
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn photo(id: i64) -> enums::MessageMedia {
    types::MessageMediaPhoto {
        spoiler: false,
        live_photo: false,
        photo: Some(
            types::Photo {
                has_stickers: false,
                id,
                access_hash: id * 10,
                file_reference: vec![1, 2, 3],
                date: 1_700_000_000,
                sizes: Vec::new(),
                video_sizes: None,
                dc_id: 2,
            }
            .into(),
        ),
        ttl_seconds: None,
        video: None,
    }
    .into()
}

fn history_slice(offset_id: i32, limit: i32) -> Vec<u8> {
    let newest = if offset_id == 0 { HISTORY } else { offset_id - 1 };
    let messages = (1..=newest)
        .rev()
        .take(limit as usize)
        .map(|id| message(id, PeerId::User(ADA).to_peer(), &format!("message {id}"), None))
        .collect();
    let slice: enums::messages::Messages = types::messages::MessagesSlice {
        inexact: false,
        count: HISTORY,
        next_rate: None,
        offset_id_offset: None,
        search_flood: None,
        messages,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into();
    slice.to_bytes()
}

fn messages(ids: &[i32]) -> Vec<u8> {
    let messages: enums::messages::Messages = types::messages::Messages {
        messages: ids
            .iter()
            .filter(|id| **id <= HISTORY)
            .map(|id| message(*id, PeerId::Channel(NEWS).to_peer(), "news", None))
            .chain([types::MessageEmpty { id: 999, peer_id: None }.into()])
            .collect(),
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into();
    messages.to_bytes()
}

fn ids(id: &[enums::InputMessage]) -> Vec<i32> {
    id.iter()
        .map(|id| match id {
            enums::InputMessage::ID(id) => id.id,
            other => panic!("not by id: {other:?}"),
        })
        .collect()
}

/// The fake: it knows `@ada` and the channel `@news`, keeps a history of
/// 250 messages, and answers what the client sends.
async fn dc() -> FakeDc {
    let mut next_id = 100;
    let mut next_id = move || {
        next_id += 1;
        next_id
    };
    FakeDc::start(2, move |call| {
        let query = &call.query;
        if call.is::<functions::contacts::ResolveUsername>() {
            let request = functions::contacts::ResolveUsername::from_bytes(query).unwrap();
            let (peer, users, chats) = match request.username.as_str() {
                "ada" => (PeerId::User(ADA), vec![user(ADA, 55, "ada")], vec![]),
                "news" => (PeerId::Channel(NEWS), vec![], vec![channel(NEWS, 777, "news")]),
                _ => return vec![Action::Error(400, "USERNAME_NOT_OCCUPIED")],
            };
            result(enums::contacts::ResolvedPeer::from(types::contacts::ResolvedPeer {
                peer: peer.to_peer(),
                chats,
                users,
            }))
        } else if call.is::<functions::messages::SendMessage>() {
            let request = functions::messages::SendMessage::from_bytes(query).unwrap();
            let id = next_id();
            if request.message.starts_with("short") {
                return result(enums::Updates::from(types::UpdateShortSentMessage {
                    out: true,
                    id,
                    pts: 0,
                    pts_count: 0,
                    date: 1_700_000_000,
                    media: None,
                    entities: None,
                    ttl_period: None,
                }));
            }
            let message = message(id, peer(&request.peer), &request.message, stored(request.entities));
            vec![Action::Result(updates(sent(id, request.random_id, message).into()))]
        } else if call.is::<functions::messages::SendMedia>() {
            let request = functions::messages::SendMedia::from_bytes(query).unwrap();
            let id = next_id();
            let message = message(id, peer(&request.peer), &request.message, stored(request.entities));
            vec![Action::Result(updates(sent(id, request.random_id, message).into()))]
        } else if call.is::<functions::upload::SaveFilePart>() {
            result(true)
        } else if call.is::<functions::messages::UploadMedia>() {
            result(photo(next_id() as i64))
        } else if call.is::<functions::messages::SendMultiMedia>() {
            let request = functions::messages::SendMultiMedia::from_bytes(query).unwrap();
            let mut all = Vec::new();
            for single in request.multi_media {
                let enums::InputSingleMedia::InputSingleMedia(single) = single;
                let id = next_id();
                let message = message(id, peer(&request.peer), &single.message, None);
                all.extend(sent(id, single.random_id, message));
            }
            vec![Action::Result(updates(all))]
        } else if call.is::<functions::messages::EditMessage>() {
            let request = functions::messages::EditMessage::from_bytes(query).unwrap();
            let edited = types::UpdateEditMessage {
                message: message(
                    request.id,
                    peer(&request.peer),
                    request.message.as_deref().unwrap_or_default(),
                    stored(request.entities),
                ),
                pts: 0,
                pts_count: 0,
            };
            vec![Action::Result(updates(vec![edited.into()]))]
        } else if call.is::<functions::messages::ForwardMessages>() {
            let request = functions::messages::ForwardMessages::from_bytes(query).unwrap();
            let mut all = Vec::new();
            for (id, random_id) in request.id.iter().zip(&request.random_id) {
                // Message 404 was deleted, and isn't forwarded.
                if *id != 404 {
                    let new_id = next_id();
                    let text = format!("forwarded {id}");
                    all.extend(sent(
                        new_id,
                        *random_id,
                        message(new_id, peer(&request.to_peer), &text, None),
                    ));
                }
            }
            vec![Action::Result(updates(all))]
        } else if call.is::<functions::messages::DeleteMessages>() {
            let request = functions::messages::DeleteMessages::from_bytes(query).unwrap();
            // Message 404 is already gone.
            let deleted = request.id.iter().filter(|id| **id != 404).count() as i32;
            result(enums::messages::AffectedMessages::from(
                types::messages::AffectedMessages {
                    pts: 10 + deleted,
                    pts_count: deleted,
                },
            ))
        } else if call.is::<functions::messages::UpdatePinnedMessage>()
            || call.is::<functions::messages::SendReaction>()
        {
            vec![Action::Result(updates(Vec::new()))]
        } else if call.is::<functions::messages::ReadHistory>() {
            result(enums::messages::AffectedMessages::from(
                types::messages::AffectedMessages { pts: 10, pts_count: 0 },
            ))
        } else if call.is::<functions::messages::GetBotCallbackAnswer>() {
            let request = functions::messages::GetBotCallbackAnswer::from_bytes(query).unwrap();
            let pressed = String::from_utf8(request.data.unwrap_or_default()).unwrap();
            result(enums::messages::BotCallbackAnswer::from(
                types::messages::BotCallbackAnswer {
                    alert: false,
                    has_url: false,
                    native_ui: false,
                    message: Some(format!("pressed {pressed} on {}", request.msg_id)),
                    url: None,
                    cache_time: 0,
                },
            ))
        } else if call.is::<functions::updates::GetState>() {
            result(enums::updates::State::from(types::updates::State {
                pts: 10,
                qts: 0,
                date: 1_700_000_000,
                seq: 0,
                unread_count: 0,
            }))
        } else if call.is::<functions::messages::GetHistory>() {
            let request = functions::messages::GetHistory::from_bytes(query).unwrap();
            vec![Action::Result(history_slice(request.offset_id, request.limit))]
        } else if call.is::<functions::channels::GetMessages>() {
            let request = functions::channels::GetMessages::from_bytes(query).unwrap();
            vec![Action::Result(messages(&ids(&request.id)))]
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
fn requests<R: RemoteCall + Deserializable + tg_tl::Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn a_sent_message_comes_back_as_stored() {
    let dc = dc().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);

    let message = InputMessage::markdown("**hello** there")
        .reply_to(7)
        .silent()
        .no_webpage();
    let sent = client.send_message(me, message).await.unwrap();
    assert_eq!((sent.id(), sent.text(), sent.chat()), (101, "hello there", Some(me)));
    assert_eq!(sent.html(), "<b>hello</b> there");
    assert!(sent.outgoing());

    let [request] = &requests::<functions::messages::SendMessage>(&dc)[..] else {
        panic!("one message sent")
    };
    assert_eq!(request.peer, enums::InputPeer::InputPeerSelf);
    assert_eq!(request.message, "hello there");
    assert_eq!(
        request.entities,
        Some(vec![types::MessageEntityBold { offset: 0, length: 5 }.into()])
    );
    assert!(request.silent && request.no_webpage);
    let Some(enums::InputReplyTo::Message(reply)) = &request.reply_to else {
        panic!("a reply")
    };
    assert_eq!((reply.reply_to_msg_id, reply.top_msg_id), (7, None));
    // Each message has a random id of its own, so that a retry isn't sent twice.
    client.send_message(me, "again").await.unwrap();
    let sent = requests::<functions::messages::SendMessage>(&dc);
    assert_ne!(sent[0].random_id, sent[1].random_id);
}

#[tokio::test]
async fn a_short_answer_is_made_whole() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("ada").await.unwrap();

    let message = InputMessage::html("short <i>and</i> sweet").reply_to(3);
    let sent = client.send_message(PeerId::User(ADA), message).await.unwrap();
    assert_eq!(sent.id(), 101);
    assert_eq!(sent.chat(), Some(PeerId::User(ADA)));
    assert_eq!(sent.sender(), Some(PeerId::User(ME)));
    assert_eq!(sent.text(), "short and sweet");
    assert_eq!(sent.html(), "short <i>and</i> sweet");
    assert_eq!(sent.reply_to_message_id(), Some(3));
    assert!(sent.outgoing());
}

#[tokio::test]
async fn a_mention_by_name_needs_the_users_hash() {
    let dc = dc().await;
    let client = client(&dc).await;
    let message = || InputMessage::markdown("hi [Ada](tg://user?id=5)");

    let error = client.send_message(PeerId::User(ME), message()).await.unwrap_err();
    assert!(matches!(error, Error::PeerNotCached(PeerId::User(ADA))), "{error:?}");
    assert!(requests::<functions::messages::SendMessage>(&dc).is_empty());

    client.resolve_username("ada").await.unwrap();
    let sent = client.send_message(PeerId::User(ME), message()).await.unwrap();
    let [request] = &requests::<functions::messages::SendMessage>(&dc)[..] else {
        panic!("one message sent")
    };
    assert_eq!(
        request.entities,
        Some(vec![types::InputMessageEntityMentionName {
            offset: 3,
            length: 3,
            user_id: types::InputUser {
                user_id: ADA,
                access_hash: 55
            }
            .into(),
        }
        .into()])
    );
    assert_eq!(sent.html(), "hi <a href=\"tg://user?id=5\">Ada</a>");
}

#[tokio::test]
async fn a_file_is_uploaded_and_sent_with_its_caption() {
    let dc = dc().await;
    let client = client(&dc).await;
    let dir = std::env::temp_dir().join(format!("tg-messages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("report.pdf");
    std::fs::write(&path, vec![7u8; 1000]).unwrap();

    let sent = client
        .send_document(PeerId::User(ME), &path, InputMessage::html("the <b>report</b>"))
        .await
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(sent.text(), "the report");

    assert_eq!(requests::<functions::upload::SaveFilePart>(&dc).len(), 1);
    let [request] = &requests::<functions::messages::SendMedia>(&dc)[..] else {
        panic!("one message sent")
    };
    assert_eq!(request.message, "the report");
    let enums::InputMedia::UploadedDocument(document) = &request.media else {
        panic!("not a document: {:?}", request.media)
    };
    assert_eq!(document.mime_type, "application/pdf");
    assert_eq!(
        document.attributes,
        vec![types::DocumentAttributeFilename {
            file_name: "report.pdf".into()
        }
        .into()]
    );
    let enums::InputFile::InputFile(file) = &document.file else {
        panic!("a small file")
    };
    assert_eq!((file.parts, file.name.as_str()), (1, "report.pdf"));
}

#[tokio::test]
async fn media_are_sent_by_kind() {
    let dc = dc().await;
    let client = client(&dc).await;
    let dir = std::env::temp_dir().join(format!("tg-media-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| {
        let path = dir.join(name);
        std::fs::write(&path, vec![7u8; 100]).unwrap();
        path
    };
    let me = PeerId::User(ME);
    let video = tg_client::VideoInfo {
        duration: 2.5,
        width: 640,
        height: 360,
        supports_streaming: true,
    };
    let music = tg_client::AudioInfo {
        duration: 200,
        title: Some("Song".into()),
        performer: Some("Band".into()),
    };
    client.send_audio(me, file("song.mp3"), music, "listen").await.unwrap();
    client.send_voice(me, file("note.ogg"), 4, "").await.unwrap();
    client.send_video(me, file("clip.mp4"), video, "watch").await.unwrap();
    client.send_video_note(me, file("round.mp4"), 9, 240).await.unwrap();
    client.send_animation(me, file("loop.mp4"), video, "").await.unwrap();
    client.send_sticker(me, file("cat.webp"), "🐱").await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    let sent: Vec<_> = requests::<functions::messages::SendMedia>(&dc)
        .into_iter()
        .map(|request| {
            let enums::InputMedia::UploadedDocument(document) = request.media else {
                panic!("not a document: {:?}", request.media)
            };
            assert!(!document.force_file);
            (request.message, document)
        })
        .collect();
    let video_attribute = |round: bool, streaming: bool, duration: f64, w: i32, h: i32| -> enums::DocumentAttribute {
        types::DocumentAttributeVideo {
            round_message: round,
            supports_streaming: streaming,
            nosound: false,
            duration,
            w,
            h,
            preload_prefix_size: None,
            video_start_ts: None,
            video_codec: None,
        }
        .into()
    };
    let name =
        |name: &str| -> enums::DocumentAttribute { types::DocumentAttributeFilename { file_name: name.into() }.into() };
    assert_eq!(
        sent.iter()
            .map(|(text, document)| (text.as_str(), document.mime_type.as_str()))
            .collect::<Vec<_>>(),
        [
            ("listen", "audio/mpeg"),
            ("", "audio/ogg"),
            ("watch", "video/mp4"),
            ("", "video/mp4"),
            ("", "video/mp4"),
            ("", "image/webp"),
        ]
    );
    assert_eq!(
        sent[0].1.attributes,
        [
            types::DocumentAttributeAudio {
                voice: false,
                duration: 200,
                title: Some("Song".into()),
                performer: Some("Band".into()),
                waveform: None,
            }
            .into(),
            name("song.mp3"),
        ]
    );
    assert_eq!(
        sent[1].1.attributes,
        [types::DocumentAttributeAudio {
            voice: true,
            duration: 4,
            title: None,
            performer: None,
            waveform: None,
        }
        .into()]
    );
    assert_eq!(
        sent[2].1.attributes,
        [video_attribute(false, true, 2.5, 640, 360), name("clip.mp4")]
    );
    assert!(!sent[2].1.nosound_video);
    assert_eq!(sent[3].1.attributes, [video_attribute(true, false, 9.0, 240, 240)]);
    assert_eq!(
        sent[4].1.attributes,
        [
            video_attribute(false, true, 2.5, 640, 360),
            types::DocumentAttributeAnimated {}.into(),
            name("loop.mp4"),
        ]
    );
    assert!(sent[4].1.nosound_video);
    assert_eq!(
        sent[5].1.attributes,
        [
            types::DocumentAttributeSticker {
                mask: false,
                alt: "🐱".into(),
                stickerset: enums::InputStickerSet::Empty,
                mask_coords: None,
            }
            .into(),
            name("cat.webp"),
        ]
    );
}

#[tokio::test]
async fn an_album_stores_its_uploads_first() {
    let dc = dc().await;
    let client = client(&dc).await;
    let mut album = Vec::new();
    for caption in ["one", "two"] {
        let file = client.upload_bytes("photo.jpg", vec![1; 100]).await.unwrap();
        album.push(InputMessage::text(caption).photo(file));
    }
    album[0] = album[0].clone().silent();

    let sent = client.send_album(PeerId::User(ME), album).await.unwrap();
    let texts: Vec<&str> = sent.iter().map(|message| message.text()).collect();
    assert_eq!(texts, ["one", "two"]);

    assert_eq!(requests::<functions::messages::UploadMedia>(&dc).len(), 2);
    let [request] = &requests::<functions::messages::SendMultiMedia>(&dc)[..] else {
        panic!("one album sent")
    };
    assert!(request.silent);
    let stored: Vec<i64> = request
        .multi_media
        .iter()
        .map(|single| {
            let enums::InputSingleMedia::InputSingleMedia(single) = single;
            match &single.media {
                enums::InputMedia::Photo(photo) => match &photo.id {
                    enums::InputPhoto::InputPhoto(photo) => photo.id,
                    enums::InputPhoto::Empty => panic!("an empty photo"),
                },
                other => panic!("not a stored photo: {other:?}"),
            }
        })
        .collect();
    // The photos as `messages.uploadMedia` stored them.
    assert_eq!(stored, [101, 102]);
}

#[tokio::test]
async fn an_edit_returns_the_message_as_it_now_is() {
    let dc = dc().await;
    let client = client(&dc).await;
    let edited = client
        .edit_message(PeerId::User(ME), 42, InputMessage::markdown("now `code`"))
        .await
        .unwrap();
    assert_eq!((edited.id(), edited.markdown().as_str()), (42, "now `code`"));
}

#[tokio::test]
async fn forwarded_messages_line_up_with_their_ids() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("ada").await.unwrap();
    let forwarded = client
        .forward_messages(PeerId::User(ME), PeerId::User(ADA), &[1, 404, 2])
        .await
        .unwrap();
    let texts: Vec<Option<&str>> = forwarded
        .iter()
        .map(|message| message.as_ref().map(|message| message.text()))
        .collect();
    assert_eq!(texts, [Some("forwarded 1"), None, Some("forwarded 2")]);
}

#[tokio::test]
async fn a_deletion_takes_its_place_among_the_updates() {
    let dc = dc().await;
    let client = client(&dc).await;
    // The updates start from the server's state, pts 10.
    let waiting = {
        let client = client.clone();
        tokio::spawn(async move { client.next_update().await })
    };
    eventually("the update state is fetched", || {
        !requests::<functions::updates::GetState>(&dc).is_empty()
    })
    .await;

    assert_eq!(
        client.delete_messages(PeerId::User(ME), &[3, 4], true).await.unwrap(),
        2
    );
    let [request] = &requests::<functions::messages::DeleteMessages>(&dc)[..] else {
        panic!("one deletion")
    };
    assert_eq!((request.revoke, &request.id[..]), (true, &[3, 4][..]));

    let update = tokio::time::timeout(Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let enums::Update::DeleteMessages(deleted) = update.update else {
        panic!("not a deletion: {:?}", update.update)
    };
    assert_eq!((deleted.messages, deleted.pts, deleted.pts_count), (vec![3, 4], 12, 2));
    // In order, so nothing had to be fetched.
    assert!(requests::<functions::updates::GetDifference>(&dc).is_empty());
}

#[tokio::test]
async fn history_is_read_a_page_at_a_time() {
    let dc = dc().await;
    let client = client(&dc).await;
    client.resolve_username("ada").await.unwrap();

    let mut history = client.history(PeerId::User(ADA));
    let mut ids = Vec::new();
    while let Some(message) = history.next().await.unwrap() {
        ids.push(message.id());
    }
    assert_eq!(ids, (1..=HISTORY).rev().collect::<Vec<_>>());
    let pages: Vec<(i32, i32)> = requests::<functions::messages::GetHistory>(&dc)
        .iter()
        .map(|request| (request.offset_id, request.limit))
        .collect();
    assert_eq!(pages, [(0, 100), (151, 100), (51, 100)]);

    // A limit asks for no more than it needs.
    let mut history = client.history(PeerId::User(ADA)).limit(120).offset_id(200);
    let mut count = 0;
    while let Some(message) = history.next().await.unwrap() {
        assert!(message.id() < 200);
        count += 1;
    }
    assert_eq!(count, 120);
    let pages: Vec<(i32, i32)> = requests::<functions::messages::GetHistory>(&dc)[3..]
        .iter()
        .map(|request| (request.offset_id, request.limit))
        .collect();
    assert_eq!(pages, [(200, 100), (100, 20)]);
}

#[tokio::test]
async fn messages_are_fetched_from_a_channel_in_the_order_asked() {
    let dc = dc().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);
    let error = client.get_messages(news, &[1]).await.unwrap_err();
    assert!(matches!(error, Error::PeerNotCached(_)), "{error:?}");

    client.resolve_username("news").await.unwrap();
    let found = client.get_messages(news, &[300, 2, 1]).await.unwrap();
    let ids: Vec<Option<i32>> = found.iter().map(|m| m.as_ref().map(|m| m.id())).collect();
    assert_eq!(ids, [None, Some(2), Some(1)]);
    let [request] = &requests::<functions::channels::GetMessages>(&dc)[..] else {
        panic!("one request")
    };
    assert_eq!(
        request.channel,
        types::InputChannel {
            channel_id: NEWS,
            access_hash: 777
        }
        .into()
    );
}

#[tokio::test]
async fn a_message_does_things_in_its_own_chat() {
    let dc = dc().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);
    let message = client.send_message(me, "hello").await.unwrap();
    assert_eq!(message.id(), 101);

    let reply = message.reply_text(&client, "a reply").await.unwrap();
    assert_eq!((reply.id(), reply.text(), reply.chat()), (102, "a reply", Some(me)));
    let request = requests::<functions::messages::SendMessage>(&dc).pop().unwrap();
    assert_eq!(request.peer, enums::InputPeer::InputPeerSelf);
    let Some(enums::InputReplyTo::Message(to)) = &request.reply_to else {
        panic!("not a reply")
    };
    assert_eq!(to.reply_to_msg_id, 101);
    message
        .reply(&client, InputMessage::markdown("**bold**"))
        .await
        .unwrap();
    assert_eq!(requests::<functions::messages::SendMessage>(&dc).len(), 3);

    let edited = message.edit_text(&client, "changed").await.unwrap();
    assert_eq!((edited.id(), edited.text()), (101, "changed"));

    client.resolve_username("ada").await.unwrap();
    let forwarded = message.forward(&client, PeerId::User(ADA)).await.unwrap().unwrap();
    assert_eq!(forwarded.text(), "forwarded 101");
    let request = requests::<functions::messages::ForwardMessages>(&dc).pop().unwrap();
    assert_eq!(
        (request.from_peer, &request.id[..]),
        (enums::InputPeer::InputPeerSelf, &[101][..])
    );
    assert_ne!(request.to_peer, enums::InputPeer::InputPeerSelf);
    let copy = message.copy(&client, me).await.unwrap();
    assert_eq!(copy.text(), "hello");

    message.pin(&client, true).await.unwrap();
    message.unpin(&client).await.unwrap();
    let pins = requests::<functions::messages::UpdatePinnedMessage>(&dc);
    let pins: Vec<_> = pins.iter().map(|pin| (pin.id, pin.silent, pin.unpin)).collect();
    assert_eq!(pins, [(101, true, false), (101, false, true)]);

    message.react(&client, &["👍".into()], true).await.unwrap();
    let reaction = requests::<functions::messages::SendReaction>(&dc).pop().unwrap();
    assert_eq!((reaction.msg_id, reaction.big), (101, true));

    message.read(&client).await.unwrap();
    assert_eq!(
        requests::<functions::messages::ReadHistory>(&dc).pop().unwrap().max_id,
        101
    );

    // Buttons by row and column; only those with callback data press.
    let mut with_buttons = message.clone();
    if let enums::Message::Message(raw) = &mut with_buttons.raw {
        raw.reply_markup = Some(tg_client::keyboard::inline([
            vec![tg_client::keyboard::InlineButton::callback("A", "a")],
            vec![
                tg_client::keyboard::InlineButton::callback("B", "b"),
                tg_client::keyboard::InlineButton::url("Site", "https://example.com"),
            ],
        ]));
    }
    let answer = with_buttons.click(&client, 1, 0).await.unwrap();
    assert_eq!(answer.message.as_deref(), Some("pressed b on 101"));
    assert_eq!(
        with_buttons.click(&client, 0, 0).await.unwrap().message.as_deref(),
        Some("pressed a on 101")
    );
    for (row, column) in [(1, 1), (2, 0), (0, 1)] {
        assert!(matches!(
            with_buttons.click(&client, row, column).await,
            Err(Error::Unexpected(_))
        ));
    }
    assert!(matches!(message.click(&client, 0, 0).await, Err(Error::Unexpected(_))));
    assert_eq!(requests::<functions::messages::GetBotCallbackAnswer>(&dc).len(), 2);

    // Nothing to download.
    assert!(message.download(&client).await.unwrap().is_none());
    let path = std::env::temp_dir().join(format!("tg-nothing-{}", std::process::id()));
    assert!(message.download_to(&client, &path).await.unwrap().is_none());
    assert!(!path.exists());

    assert!(message.delete(&client, true).await.unwrap());
    let request = requests::<functions::messages::DeleteMessages>(&dc).pop().unwrap();
    assert_eq!((request.revoke, &request.id[..]), (true, &[101][..]));
    let gone = tg_client::Message::from(self::message(404, me.to_peer(), "gone", None));
    assert!(!gone.delete(&client, false).await.unwrap());

    // A message that doesn't say its chat can't do any of it.
    let lost = tg_client::Message::from(enums::Message::from(types::MessageEmpty { id: 9, peer_id: None }));
    assert!(matches!(lost.reply_text(&client, "x").await, Err(Error::Unexpected(_))));
    assert!(matches!(lost.delete(&client, false).await, Err(Error::Unexpected(_))));
}

#[tokio::test]
async fn plain_strings_take_the_client_s_parse_mode() {
    let dc = dc().await;
    let mut config = config(&[(2, &dc)]);
    config.parse_mode = Some(tg_client::text::ParseMode::Html);
    config.no_webpage = true;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    let client = Client::connect(config, session).await.unwrap();
    let me = PeerId::User(ME);
    let bold = |offset, length| -> enums::MessageEntity { types::MessageEntityBold { offset, length }.into() };

    let sent = client.send_message(me, "<b>hi</b> there").await.unwrap();
    assert_eq!(sent.text(), "hi there");
    let request = requests::<functions::messages::SendMessage>(&dc).pop().unwrap();
    assert_eq!(
        (request.message.as_str(), request.entities),
        ("hi there", Some(vec![bold(0, 2)]))
    );
    assert!(request.no_webpage);

    // Said to be plain, it stays as it is.
    client
        .send_message(me, InputMessage::text("<b>as is</b>"))
        .await
        .unwrap();
    let request = requests::<functions::messages::SendMessage>(&dc).pop().unwrap();
    assert_eq!((request.message.as_str(), request.entities), ("<b>as is</b>", None));
    // As does a message formatted its own way.
    client
        .send_message(me, InputMessage::markdown("**own**"))
        .await
        .unwrap();
    let request = requests::<functions::messages::SendMessage>(&dc).pop().unwrap();
    assert_eq!(
        (request.message.as_str(), request.entities),
        ("own", Some(vec![bold(0, 3)]))
    );

    // Edits and bound replies too.
    let edited = client.edit_message(me, 42, String::from("<b>now</b>")).await.unwrap();
    assert_eq!(edited.text(), "now");
    let request = requests::<functions::messages::EditMessage>(&dc).pop().unwrap();
    assert_eq!(request.entities, Some(vec![bold(0, 3)]));
    assert!(request.no_webpage);
    sent.reply(&client, "<b>re</b>").await.unwrap();
    let request = requests::<functions::messages::SendMessage>(&dc).pop().unwrap();
    assert_eq!(request.message, "re");

    // Edits of only the buttons or only the media leave the text alone.
    let buttons = tg_client::keyboard::inline([vec![tg_client::keyboard::InlineButton::callback("go", "1")]]);
    client
        .edit_message_reply_markup(me, 42, Some(buttons.clone()))
        .await
        .unwrap();
    let request = requests::<functions::messages::EditMessage>(&dc).pop().unwrap();
    assert_eq!((request.message, request.entities, request.media), (None, None, None));
    assert_eq!((request.id, request.reply_markup), (42, Some(buttons.clone())));
    assert!(!request.no_webpage);
    edited.edit_reply_markup(&client, None).await.unwrap();
    let request = requests::<functions::messages::EditMessage>(&dc).pop().unwrap();
    assert_eq!((request.message, request.reply_markup), (None, None));
    let photo: enums::InputMedia = types::InputMediaPhotoExternal {
        spoiler: false,
        url: "https://example.com/a.jpg".to_owned(),
        ttl_seconds: None,
    }
    .into();
    edited
        .edit_media(&client, photo.clone(), Some(buttons.clone()))
        .await
        .unwrap();
    let request = requests::<functions::messages::EditMessage>(&dc).pop().unwrap();
    assert_eq!(
        (request.message, request.media, request.reply_markup),
        (None, Some(photo), Some(buttons))
    );
    edited.edit_caption(&client, "cap").await.unwrap();
    let request = requests::<functions::messages::EditMessage>(&dc).pop().unwrap();
    assert_eq!(request.message.as_deref(), Some("cap"));

    // Without a parse mode, strings go as they are.
    let plain = self::client(&dc).await;
    plain.send_message(me, "<b>hi</b>").await.unwrap();
    let request = requests::<functions::messages::SendMessage>(&dc).pop().unwrap();
    assert_eq!((request.message.as_str(), request.no_webpage), ("<b>hi</b>", false));
    assert!(InputMessage::from("x").default_formatting && !InputMessage::text("x").default_formatting);
    assert_eq!(
        tg_client::text::ParseMode::Markdown.parse("**a**"),
        ("a".to_owned(), vec![bold(0, 1)])
    );

    // An album's captions.
    let photo = |caption: &str| InputMessage {
        default_formatting: true,
        ..InputMessage::text(caption).media(types::InputMediaEmpty {})
    };
    client
        .send_album(me, vec![photo("<b>one</b>"), photo("two")])
        .await
        .unwrap();
    let request = requests::<functions::messages::SendMultiMedia>(&dc).pop().unwrap();
    let enums::InputSingleMedia::InputSingleMedia(first) = &request.multi_media[0];
    assert_eq!(
        (first.message.as_str(), first.entities.clone()),
        ("one", Some(vec![bold(0, 3)]))
    );
}
