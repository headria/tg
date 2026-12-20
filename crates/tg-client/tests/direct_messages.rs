//! A channel's direct messages and suggested posts, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, InputMessage, PeerId, PeerKind, StarsAmount, SuggestedPost, UpdateState};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn news() -> enums::Peer {
    types::PeerChannel { channel_id: NEWS }.into()
}

fn ada() -> enums::Peer {
    types::PeerUser { user_id: ADA }.into()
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

/// A message in the channel's direct messages, in the chat with Ada.
fn direct(id: i32, text: &str) -> enums::Message {
    let mut message = fake_message(id, news(), 100 + id, text);
    if let enums::Message::Message(message) = &mut message {
        message.saved_peer_id = Some(ada());
        message.paid_message_stars = Some(10);
        message.suggested_post = Some(
            types::SuggestedPost {
                accepted: false,
                rejected: false,
                price: Some(types::StarsAmount { amount: 250, nanos: 0 }.into()),
                schedule_date: Some(5000),
            }
            .into(),
        );
    }
    message
}

fn dialog(peer: enums::Peer, top: i32) -> enums::SavedDialog {
    types::MonoForumDialog {
        unread_mark: true,
        nopaid_messages_exception: true,
        peer,
        top_message: top,
        read_inbox_max_id: 3,
        read_outbox_max_id: 4,
        unread_count: 2,
        unread_reactions_count: 0,
        draft: None,
    }
    .into()
}

async fn fake() -> FakeDc {
    let mut deleted = 0;
    FakeDc::start(2, move |call| {
        if call.is::<functions::messages::SendMessage>() {
            let request = functions::messages::SendMessage::from_bytes(&call.query).unwrap();
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    types::UpdateMessageID {
                        id: 9,
                        random_id: request.random_id,
                    }
                    .into(),
                    types::UpdateNewMessage {
                        message: direct(9, &request.message),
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
        } else if call.is::<functions::messages::GetSavedDialogs>() {
            result(enums::messages::SavedDialogs::from(types::messages::SavedDialogs {
                dialogs: vec![dialog(ada(), 7)],
                messages: vec![direct(7, "hello")],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetSavedHistory>() {
            result(enums::messages::Messages::from(types::messages::Messages {
                messages: vec![direct(7, "hello"), direct(6, "hi")],
                topics: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::DeleteSavedHistory>() {
            // Two rounds: the first leaves some behind.
            deleted += 1;
            let request = functions::messages::DeleteSavedHistory::from_bytes(&call.query).unwrap();
            // The channel's own sequence, which the account's must not take
            // in, though it would fit; then the account's, rounds 3 and 4.
            let pts = if request.parent_peer.is_some() {
                20
            } else {
                19 + deleted
            };
            result(enums::messages::AffectedHistory::from(
                types::messages::AffectedHistory {
                    pts,
                    pts_count: 1,
                    offset: if deleted % 2 == 1 { 5 } else { 0 },
                },
            ))
        } else if call.is::<functions::updates::GetState>() {
            result(enums::updates::State::from(types::updates::State {
                pts: 19,
                qts: 0,
                date: 1,
                seq: 0,
                unread_count: 0,
            }))
        } else if call.is::<functions::messages::ReadMessageContents>() {
            result(enums::messages::AffectedMessages::from(
                types::messages::AffectedMessages { pts: 21, pts_count: 2 },
            ))
        } else if call.is::<functions::account::GetPaidMessagesRevenue>() {
            result(enums::account::PaidMessagesRevenue::from(
                types::account::PaidMessagesRevenue { stars_amount: 420 },
            ))
        } else if call.is::<functions::messages::ReadSavedHistory>()
            || call.is::<functions::account::ToggleNoPaidMessagesException>()
        {
            result(true)
        } else if call.is::<functions::channels::UpdatePaidMessagesPrice>()
            || call.is::<functions::messages::ToggleSuggestedPostApproval>()
        {
            empty_updates()
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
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
    session.updates = Some(UpdateState {
        pts: 19,
        qts: 0,
        date: 1,
        seq: 0,
        channels: Default::default(),
    });
    session.peers = vec![
        known(PeerId::User(ADA), PeerKind::User),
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

async fn wait_for_pts(client: &Client, pts: i32) {
    for _ in 0..500 {
        if client.session().await.updates.map(|state| state.pts) == Some(pts) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the update state never reached {pts}");
}

fn input_ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

fn input_news() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: NEWS,
        access_hash: NEWS * 7,
    }
    .into()
}

#[tokio::test]
async fn messages_are_sent_and_suggested_in_direct_messages() {
    let dc = fake().await;
    let client = client(&dc).await;
    let channel = PeerId::Channel(NEWS);

    let message = InputMessage::text("for Ada").direct_chat(input_ada());
    let sent = client.send_message(channel, message).await.unwrap();
    assert_eq!(
        (sent.id(), sent.saved_from(), sent.paid_stars()),
        (9, Some(PeerId::User(ADA)), Some(10))
    );
    assert_eq!(
        sent.suggested_post(),
        Some(SuggestedPost {
            price: Some(StarsAmount::stars(250)),
            schedule_date: Some(5000),
            accepted: false,
            rejected: false,
        })
    );
    let asked = &requests::<functions::messages::SendMessage>(&dc)[0];
    assert_eq!(
        asked.reply_to,
        Some(
            types::InputReplyToMonoForum {
                monoforum_peer_id: input_ada()
            }
            .into()
        )
    );
    assert_eq!((asked.allow_paid_stars, &asked.suggested_post), (None, &None));

    // A reply in the chat names it too; a suggestion pays its price.
    let post = SuggestedPost::new().price(StarsAmount::stars(250)).schedule(5000);
    let message = InputMessage::text("a post")
        .reply_to(7)
        .direct_chat(input_ada())
        .paid_stars(30)
        .suggest_post(post);
    client.send_message(channel, message).await.unwrap();
    let asked = &requests::<functions::messages::SendMessage>(&dc)[1];
    let Some(enums::InputReplyTo::Message(reply)) = &asked.reply_to else {
        panic!("not a reply: {:?}", asked.reply_to);
    };
    assert_eq!(
        (reply.reply_to_msg_id, &reply.monoforum_peer_id),
        (7, &Some(input_ada()))
    );
    assert_eq!(asked.allow_paid_stars, Some(30));
    assert_eq!(
        asked.suggested_post,
        Some(
            types::SuggestedPost {
                accepted: false,
                rejected: false,
                price: Some(types::StarsAmount { amount: 250, nanos: 0 }.into()),
                schedule_date: Some(5000),
            }
            .into()
        )
    );
    // Without a chat, a plain message replies to nothing.
    client.send_message(channel, "plain").await.unwrap();
    assert_eq!(requests::<functions::messages::SendMessage>(&dc)[2].reply_to, None);

    client.approve_suggested_post(channel, 9, Some(6000)).await.unwrap();
    client
        .decline_suggested_post(channel, 9, Some("not now"))
        .await
        .unwrap();
    client.decline_suggested_post(channel, 9, None).await.unwrap();
    let answers = requests::<functions::messages::ToggleSuggestedPostApproval>(&dc);
    assert_eq!(
        answers
            .iter()
            .map(|answer| (
                answer.reject,
                answer.msg_id,
                answer.schedule_date,
                answer.reject_comment.as_deref()
            ))
            .collect::<Vec<_>>(),
        [
            (false, 9, Some(6000), None),
            (true, 9, None, Some("not now")),
            (true, 9, None, None)
        ]
    );
    assert_eq!(answers[0].peer, input_news());
}

#[tokio::test]
async fn direct_chats_are_listed_read_and_cleared() {
    let dc = fake().await;
    let client = client(&dc).await;
    let channel = PeerId::Channel(NEWS);

    client.set_direct_messages(channel, true, 10).await.unwrap();
    client.set_direct_messages(channel, false, 0).await.unwrap();
    client.set_message_price(channel, 5).await.unwrap();
    let prices = requests::<functions::channels::UpdatePaidMessagesPrice>(&dc);
    assert_eq!(
        prices
            .iter()
            .map(|price| (price.broadcast_messages_allowed, price.send_paid_messages_stars))
            .collect::<Vec<_>>(),
        [(true, 10), (false, 0), (false, 5)]
    );

    let mut chats = client.direct_chats(channel);
    let chat = chats.next().await.unwrap().unwrap();
    assert!(chats.next().await.unwrap().is_none());
    assert_eq!(chat.chat, PeerId::User(ADA));
    assert_eq!(chat.top_message.as_ref().map(|message| message.text()), Some("hello"));
    assert_eq!(
        (chat.unread_count, chat.read_inbox_max_id, chat.read_outbox_max_id),
        (2, 3, 4)
    );
    assert!(chat.unread_mark && chat.free_messages && !chat.pinned);
    let listed = &requests::<functions::messages::GetSavedDialogs>(&dc)[0];
    assert_eq!(listed.parent_peer, Some(input_news()));
    // Saved Messages' own list has no parent.
    client.saved_dialogs().next().await.unwrap();
    assert_eq!(
        requests::<functions::messages::GetSavedDialogs>(&dc)[1].parent_peer,
        None
    );

    let mut history = client.direct_chat_history(channel, PeerId::User(ADA));
    let mut texts = Vec::new();
    while let Some(message) = history.next().await.unwrap() {
        texts.push(message.text().to_owned());
    }
    assert_eq!(texts, ["hello", "hi"]);
    client.saved_history(PeerId::User(ADA)).next().await.unwrap();
    let pages = requests::<functions::messages::GetSavedHistory>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.parent_peer.clone(), page.peer.clone()))
            .collect::<Vec<_>>(),
        [(Some(input_news()), input_ada()), (None, input_ada())]
    );

    client.read_direct_chat(channel, PeerId::User(ADA), 7).await.unwrap();
    let read = &requests::<functions::messages::ReadSavedHistory>(&dc)[0];
    assert_eq!(
        (&read.parent_peer, &read.peer, read.max_id),
        (&input_news(), &input_ada(), 7)
    );

    // Updates are taken in as they are read.
    let reader = tokio::spawn({
        let client = client.clone();
        async move { while client.next_update().await.is_ok() {} }
    });
    client.delete_direct_chat(channel, PeerId::User(ADA)).await.unwrap();
    // Two numbers on from 19, which fits only if the deletion took none.
    client.read_message_contents(PeerId::User(ADA), &[1]).await.unwrap();
    wait_for_pts(&client, 21).await;
    client.delete_saved_history(PeerId::User(ADA)).await.unwrap();
    wait_for_pts(&client, 23).await;
    reader.abort();
    let deletes = requests::<functions::messages::DeleteSavedHistory>(&dc);
    assert_eq!(
        deletes
            .iter()
            .map(|delete| (delete.parent_peer.clone(), delete.peer.clone(), delete.max_id))
            .collect::<Vec<_>>(),
        [
            (Some(input_news()), input_ada(), 0),
            (Some(input_news()), input_ada(), 0),
            (None, input_ada(), 0),
            (None, input_ada(), 0)
        ]
    );

    client
        .allow_free_messages(PeerId::User(ADA), Some(channel), true, true)
        .await
        .unwrap();
    client
        .allow_free_messages(PeerId::User(ADA), None, false, false)
        .await
        .unwrap();
    let toggles = requests::<functions::account::ToggleNoPaidMessagesException>(&dc);
    assert_eq!(
        toggles
            .iter()
            .map(|toggle| (
                toggle.refund_charged,
                toggle.require_payment,
                toggle.parent_peer.clone()
            ))
            .collect::<Vec<_>>(),
        [(true, false, Some(input_news())), (false, true, None)]
    );
    assert_eq!(
        toggles[0].user_id,
        types::InputUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );

    assert_eq!(
        client
            .paid_messages_revenue(PeerId::User(ADA), Some(channel))
            .await
            .unwrap(),
        420
    );
    client.paid_messages_revenue(PeerId::User(ADA), None).await.unwrap();
    let revenue = requests::<functions::account::GetPaidMessagesRevenue>(&dc);
    assert_eq!(
        (revenue[0].parent_peer.clone(), revenue[1].parent_peer.clone()),
        (Some(input_news()), None)
    );
}
