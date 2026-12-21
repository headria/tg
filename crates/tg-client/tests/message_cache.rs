//! The message cache: what fills it, what empties it, and the replies and
//! button presses looked up in it, against a fake data centre.

mod common;

use std::time::Duration;

use common::*;
use tg_client::dispatcher::CallbackQuery;
use tg_client::{CachedPeer, Client, Message, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const NEWS: i64 = 700;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn ada() -> enums::Peer {
    types::PeerUser { user_id: ADA }.into()
}

fn news() -> enums::Peer {
    types::PeerChannel { channel_id: NEWS }.into()
}

/// A message that replies to `to`, in another chat if `chat` says one.
fn reply(id: i32, peer: enums::Peer, to: i32, chat: Option<enums::Peer>) -> enums::Message {
    let mut message = fake_message(id, peer, 1, "a reply");
    let enums::Message::Message(m) = &mut message else {
        unreachable!()
    };
    m.reply_to = Some(
        types::MessageReplyHeader {
            reply_to_scheduled: false,
            forum_topic: false,
            quote: false,
            reply_to_ephemeral: false,
            reply_to_msg_id: Some(to),
            reply_to_peer_id: chat,
            reply_from: None,
            reply_media: None,
            reply_to_top_id: None,
            quote_text: None,
            quote_entities: None,
            quote_offset: None,
            todo_item_id: None,
            poll_option: None,
            quote_rich: None,
        }
        .into(),
    );
    message
}

fn messages(list: Vec<enums::Message>) -> enums::messages::Messages {
    types::messages::Messages {
        messages: list,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into()
}

fn updates(list: Vec<enums::Update>) -> enums::Updates {
    types::Updates {
        updates: list,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }
    .into()
}

/// Answers messages.getMessages with "fetched N" for each id asked, and
/// with the message 9 for a reply's message; channels.getMessages with
/// "post N".
async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetMessages>() {
            let request = functions::messages::GetMessages::from_bytes(&call.query).unwrap();
            let list = request
                .id
                .iter()
                .map(|id| match id {
                    enums::InputMessage::ID(id) => fake_message(id.id, ada(), 1, &format!("fetched {}", id.id)),
                    enums::InputMessage::ReplyTo(_) => fake_message(9, ada(), 1, "the replied one"),
                    other => panic!("asked for {other:?}"),
                })
                .collect();
            result(messages(list))
        } else if call.is::<functions::channels::GetMessages>() {
            let request = functions::channels::GetMessages::from_bytes(&call.query).unwrap();
            let enums::InputMessage::ReplyTo(reply) = &request.id[0] else {
                panic!("not a reply");
            };
            result(messages(vec![fake_message(reply.id - 1, news(), 1, "post")]))
        } else if call.is::<functions::messages::EditMessage>() {
            let request = functions::messages::EditMessage::from_bytes(&call.query).unwrap();
            let edited = fake_message(request.id, ada(), 1, request.message.as_deref().unwrap_or("kept"));
            result(updates(vec![types::UpdateEditMessage {
                message: edited,
                pts: 0,
                pts_count: 0,
            }
            .into()]))
        } else if call.is::<functions::messages::GetHistory>() {
            result(messages(vec![
                fake_message(50, ada(), 1, "newest"),
                fake_message(49, ada(), 1, "older"),
            ]))
        } else if call.is::<functions::updates::GetState>() {
            result(enums::updates::State::from(types::updates::State {
                pts: 0,
                qts: 0,
                date: 1,
                seq: 0,
                unread_count: 0,
            }))
        } else if call.is::<functions::messages::DeleteMessages>() {
            result(enums::messages::AffectedMessages::from(
                types::messages::AffectedMessages { pts: 0, pts_count: 0 },
            ))
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
        }
    })
    .await
}

async fn client(dc: &FakeDc, size: usize) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = [
        (PeerId::User(ADA), PeerKind::User),
        (PeerId::Channel(NEWS), PeerKind::Broadcast),
    ]
    .into_iter()
    .map(|(id, kind)| CachedPeer {
        id,
        kind,
        access_hash: Some(7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    })
    .collect();
    let mut config = config(&[(2, dc)]);
    config.message_cache_size = size;
    Client::connect(config, session).await.unwrap()
}

fn count<R: RemoteCall + Identifiable>(dc: &FakeDc) -> usize {
    dc.calls().iter().filter(|call| call.is::<R>()).count()
}

fn text(message: Option<Message>) -> String {
    message.expect("a message").text().to_owned()
}

#[tokio::test]
async fn fetched_and_edited_messages_are_kept() {
    let dc = fake().await;
    let client = client(&dc, 2).await;
    let chat = PeerId::User(ADA);
    assert!(client.cached_message(chat, 1).is_none());

    client.get_messages(chat, &[1, 2]).await.unwrap();
    assert_eq!(text(client.cached_message(chat, 1)), "fetched 1");
    assert_eq!(text(client.cached_message(chat, 2)), "fetched 2");
    // Kept by chat: another chat's message 1 is not this one.
    assert!(client.cached_message(PeerId::Channel(NEWS), 1).is_none());

    client.edit_message(chat, 2, "changed").await.unwrap();
    assert_eq!(text(client.cached_message(chat, 2)), "changed");
    // Two at most: 1 was kept longest ago.
    client.get_messages(chat, &[3]).await.unwrap();
    assert!(client.cached_message(chat, 1).is_none());
    assert_eq!(text(client.cached_message(chat, 2)), "changed");
    assert_eq!(text(client.cached_message(chat, 3)), "fetched 3");
}

#[tokio::test]
async fn a_thousand_are_kept_by_default() {
    let dc = fake().await;
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    let client = Client::connect(config(&[(2, &dc)]), session).await.unwrap();
    let ids: Vec<i32> = (1..=1001).collect();
    client.get_messages(PeerId::User(ADA), &ids).await.unwrap();
    assert!(client.cached_message(PeerId::User(ADA), 1).is_none());
    assert!(client.cached_message(PeerId::User(ADA), 2).is_some());
    assert!(client.cached_message(PeerId::User(ADA), 1001).is_some());
}

#[tokio::test]
async fn history_pages_are_kept() {
    let dc = fake().await;
    let client = client(&dc, 10).await;
    let mut history = client.history(PeerId::User(ADA));
    assert_eq!(history.next().await.unwrap().unwrap().id(), 50);
    assert_eq!(text(client.cached_message(PeerId::User(ADA), 49)), "older");
}

#[tokio::test]
async fn no_cache_keeps_nothing() {
    let dc = fake().await;
    let client = client(&dc, 0).await;
    client.get_messages(PeerId::User(ADA), &[1]).await.unwrap();
    assert!(client.cached_message(PeerId::User(ADA), 1).is_none());
}

#[tokio::test]
async fn a_reply_finds_its_message_in_the_cache_first() {
    let dc = fake().await;
    let client = client(&dc, 10).await;
    let chat = PeerId::User(ADA);
    client.get_messages(chat, &[4]).await.unwrap();

    let answer = Message::from(reply(5, ada(), 4, None));
    assert_eq!(text(answer.replied(&client).await.unwrap()), "fetched 4");
    assert_eq!(count::<functions::messages::GetMessages>(&dc), 1);

    // Not kept: asked for by the reply, and kept from then on.
    let answer = Message::from(reply(10, ada(), 9, None));
    assert_eq!(text(client.replied_message(&answer).await.unwrap()), "the replied one");
    let asked = functions::messages::GetMessages::from_bytes(&dc.calls().last().unwrap().query).unwrap();
    assert_eq!(asked.id, [types::InputMessageReplyTo { id: 10 }.into()]);
    assert_eq!(text(client.cached_message(chat, 9)), "the replied one");
    client.replied_message(&answer).await.unwrap();
    assert_eq!(count::<functions::messages::GetMessages>(&dc), 2);

    // A reply to a message in another chat is looked for there.
    client.get_messages(chat, &[30]).await.unwrap();
    let elsewhere = Message::from(reply(31, news(), 30, Some(ada())));
    assert_eq!(text(elsewhere.replied(&client).await.unwrap()), "fetched 30");
    // In a channel, through channels.getMessages.
    let post = Message::from(reply(21, news(), 20, None));
    assert_eq!(text(post.replied(&client).await.unwrap()), "post");
    assert_eq!(count::<functions::channels::GetMessages>(&dc), 1);
    assert_eq!(text(client.cached_message(PeerId::Channel(NEWS), 20)), "post");

    // A message that replies to nothing.
    let plain = Message::from(fake_message(40, ada(), 1, "hi"));
    assert!(plain.replied(&client).await.unwrap().is_none());
    assert_eq!(count::<functions::messages::GetMessages>(&dc), 3);
    assert_eq!(count::<functions::channels::GetMessages>(&dc), 1);
}

#[tokio::test]
async fn a_button_press_finds_its_message() {
    let dc = fake().await;
    let client = client(&dc, 10).await;
    let mut query = CallbackQuery {
        id: 1,
        user: PeerId::User(ADA),
        chat: Some(PeerId::User(ADA)),
        message_id: Some(6),
        inline_message_id: None,
        data: None,
        game: None,
        chat_instance: 0,
    };
    assert_eq!(text(query.message(&client).await.unwrap()), "fetched 6");
    assert_eq!(text(client.callback_message(&query).await.unwrap()), "fetched 6");
    assert_eq!(count::<functions::messages::GetMessages>(&dc), 1);
    query.chat = None;
    assert!(query.message(&client).await.unwrap().is_none());
    query.chat = Some(PeerId::User(ADA));
    query.message_id = None;
    assert!(query.message(&client).await.unwrap().is_none());
    assert_eq!(count::<functions::messages::GetMessages>(&dc), 1);

    // It edits its message: only the buttons, only the media, the caption.
    assert!(
        query.edit_message_reply_markup(&client, None).await.is_err(),
        "no message named"
    );
    query.message_id = Some(6);
    query.edit_message_reply_markup(&client, None).await.unwrap();
    let media: enums::InputMedia = types::InputMediaPhotoExternal {
        spoiler: false,
        url: "https://example.com/a.jpg".to_owned(),
        ttl_seconds: None,
    }
    .into();
    query.edit_message_media(&client, media.clone(), None).await.unwrap();
    query.edit_message_caption(&client, "cap").await.unwrap();
    let edits: Vec<_> = dc
        .calls()
        .iter()
        .filter(|call| call.is::<functions::messages::EditMessage>())
        .map(|call| functions::messages::EditMessage::from_bytes(&call.query).unwrap())
        .map(|edit| (edit.id, edit.message, edit.media))
        .collect();
    assert_eq!(
        edits,
        [
            (6, None, None),
            (6, None, Some(media)),
            (6, Some("cap".to_owned()), None)
        ]
    );
}

#[tokio::test]
async fn deleted_messages_are_forgotten() {
    let dc = fake().await;
    let client = client(&dc, 10).await;
    let chat = PeerId::User(ADA);
    client.get_messages(chat, &[1, 2]).await.unwrap();
    client.delete_messages(chat, &[1], true).await.unwrap();
    // The deletion goes in order with the updates, so it is seen there.
    let _ = tokio::time::timeout(Duration::from_secs(2), client.next_update()).await;
    assert!(client.cached_message(chat, 1).is_none());
    assert!(client.cached_message(chat, 2).is_some());
}
