//! Updates in order, against the fake data centre.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::*;
use tg_client::{Client, Update, UpdateState};
use tg_tl::{enums, functions, types, Cursor, Deserializable, Serializable};

const ME: i64 = 1000;

fn signed_in_session() -> tg_client::SessionData {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session
}

fn message(id: i32) -> enums::Message {
    types::MessageEmpty {
        id,
        peer_id: Some(types::PeerUser { user_id: 5 }.into()),
    }
    .into()
}

fn new_message(id: i32, pts: i32) -> Vec<u8> {
    let update: enums::Updates = types::UpdateShort {
        update: types::UpdateNewMessage {
            message: message(id),
            pts,
            pts_count: 1,
        }
        .into(),
        date: 1_700_000_100,
    }
    .into();
    update.to_bytes()
}

fn state(pts: i32) -> types::updates::State {
    types::updates::State {
        pts,
        qts: 0,
        date: 1_700_000_000,
        seq: 0,
        unread_count: 0,
    }
}

fn difference(ids: Vec<i32>, pts: i32) -> Vec<u8> {
    let difference: enums::updates::Difference = types::updates::Difference {
        topics: None,
        new_messages: ids.into_iter().map(message).collect(),
        new_encrypted_messages: Vec::new(),
        other_updates: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
        state: state(pts).into(),
    }
    .into();
    difference.to_bytes()
}

fn id_of(update: &Update) -> i32 {
    match &update.update {
        enums::Update::NewMessage(new) => match &new.message {
            enums::Message::Empty(message) => message.id,
            other => panic!("not the fake's message: {other:?}"),
        },
        other => panic!("not a new message: {other:?}"),
    }
}

async fn next(client: &Client) -> Update {
    tokio::time::timeout(Duration::from_secs(5), client.next_update())
        .await
        .expect("an update in time")
        .expect("no error")
}

/// The `pts` that each `updates.getDifference` asked from.
type Asked = Arc<Mutex<Vec<i32>>>;

/// A fake whose state is at `pts` 10. `help.getNearestDc` makes it send
/// whatever `push` holds.
async fn dc(push: Vec<Vec<u8>>, result: Vec<u8>) -> (FakeDc, Asked) {
    let asked: Asked = Arc::default();
    let log = asked.clone();
    let dc = FakeDc::start(2, move |call| {
        if call.is::<functions::updates::GetState>() {
            vec![Action::Result(enums::updates::State::from(state(10)).to_bytes())]
        } else if call.is::<functions::updates::GetDifference>() {
            let mut fields = Cursor::new(&call.query[4..]);
            let _flags = u32::deserialize(&mut fields).unwrap();
            let pts = i32::deserialize(&mut fields).unwrap();
            log.lock().unwrap().push(pts);
            vec![Action::Result(difference(vec![11, 12], 12))]
        } else {
            let mut actions: Vec<Action> = push.iter().cloned().map(Action::Push).collect();
            actions.push(Action::Result(result.clone()));
            actions
        }
    })
    .await;
    (dc, asked)
}

#[tokio::test]
async fn updates_in_order_come_straight_away() {
    let (dc, asked) = dc(vec![new_message(11, 11), new_message(12, 12)], nearest_dc(2)).await;
    let client = Client::connect(config(&[(2, &dc)]), signed_in_session()).await.unwrap();
    // The first call learns where the updates stand.
    let first = tokio::spawn({
        let client = client.clone();
        async move { next(&client).await }
    });
    // Let it fetch the state before the updates arrive.
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    assert_eq!(id_of(&first.await.unwrap()), 11);
    assert_eq!(id_of(&next(&client).await), 12);
    assert!(asked.lock().unwrap().is_empty());
    assert_eq!(client.session().await.updates.unwrap().pts, 12);
}

#[tokio::test]
async fn a_lost_update_is_fetched_from_the_server() {
    // 11 never comes.
    let (dc, asked) = dc(vec![new_message(12, 12)], nearest_dc(2)).await;
    let client = Client::connect(config(&[(2, &dc)]), signed_in_session()).await.unwrap();
    let first = tokio::spawn({
        let client = client.clone();
        async move { next(&client).await }
    });
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    let started = Instant::now();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    // 12 waited for 11, which then came in the difference with 12 itself.
    assert_eq!(id_of(&first.await.unwrap()), 11);
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "it didn't wait for the gap to fill"
    );
    assert_eq!(id_of(&next(&client).await), 12);
    assert_eq!(*asked.lock().unwrap(), [10]);
    assert_eq!(client.session().await.updates.unwrap().pts, 12);
}

#[tokio::test]
async fn a_request_s_result_fills_a_gap() {
    // The request's own result takes pts 11, and the pushed update 12.
    let sent: enums::Updates = types::UpdateShortSentMessage {
        out: true,
        id: 11,
        pts: 11,
        pts_count: 1,
        date: 1_700_000_100,
        media: None,
        entities: None,
        ttl_period: None,
    }
    .into();
    let (dc, asked) = dc(vec![new_message(12, 12)], sent.to_bytes()).await;
    let client = Client::connect(config(&[(2, &dc)]), signed_in_session()).await.unwrap();
    let first = tokio::spawn({
        let client = client.clone();
        async move { next(&client).await }
    });
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    let started = Instant::now();
    client
        .invoke_serialized(functions::help::GetNearestDc {}.to_bytes())
        .await
        .unwrap();

    assert_eq!(id_of(&first.await.unwrap()), 12);
    assert!(
        started.elapsed() < Duration::from_millis(400),
        "it waited for a gap that the result filled"
    );
    assert!(asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_saved_state_catches_up_on_what_was_missed() {
    let (dc, asked) = dc(Vec::new(), nearest_dc(2)).await;
    let mut config = config(&[(2, &dc)]);
    config.catch_up = true;
    let mut session = signed_in_session();
    session.updates = Some(UpdateState {
        pts: 10,
        qts: 0,
        date: 1_700_000_000,
        seq: 0,
        channels: Default::default(),
    });
    let client = Client::connect(config, session).await.unwrap();

    assert_eq!(id_of(&next(&client).await), 11);
    assert_eq!(id_of(&next(&client).await), 12);
    assert_eq!(*asked.lock().unwrap(), [10]);
    // There was no need to ask where things stand.
    assert!(!dc.calls().iter().any(|call| call.is::<functions::updates::GetState>()));
}

#[tokio::test]
async fn gaps_are_recovered_when_asked_for() {
    let (dc, asked) = dc(Vec::new(), nearest_dc(2)).await;
    let client = Client::connect(config(&[(2, &dc)]), signed_in_session()).await.unwrap();
    let first = tokio::spawn({
        let client = client.clone();
        async move { next(&client).await }
    });
    eventually("the state was fetched", || {
        dc.calls().iter().any(|call| call.is::<functions::updates::GetState>())
    })
    .await;
    // Nothing shows that anything was missed, so it would wait for long.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(asked.lock().unwrap().is_empty());

    client.recover_gaps();
    assert_eq!(id_of(&first.await.unwrap()), 11);
    assert_eq!(id_of(&next(&client).await), 12);
    assert_eq!(*asked.lock().unwrap(), [10]);
    assert_eq!(client.session().await.updates.unwrap().pts, 12);

    // A user's chat shares the updates outside channels; asked for before
    // anyone waits, it is fetched as the next wait starts.
    client.recover_gaps_in(&[tg_client::PeerId::User(5)]);
    let third = tokio::spawn({
        let client = client.clone();
        async move { next(&client).await }
    });
    assert_eq!(id_of(&third.await.unwrap()), 11);
    assert_eq!(id_of(&next(&client).await), 12);
    assert_eq!(*asked.lock().unwrap(), [10, 12]);

    // A channel whose place isn't known asks nothing.
    client.recover_gaps_in(&[tg_client::PeerId::Channel(77)]);
    let waiting = tokio::spawn({
        let client = client.clone();
        async move { client.next_update().await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    waiting.abort();
    assert_eq!(asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn recovering_everything_asks_every_known_channel_too() {
    const CHANNEL: i64 = 77;
    let channel_asks: Asked = Arc::default();
    let log = channel_asks.clone();
    let dc = FakeDc::start(2, move |call| {
        if call.is::<functions::updates::GetDifference>() {
            let empty = types::updates::DifferenceEmpty {
                date: 1_700_000_000,
                seq: 0,
            };
            vec![Action::Result(enums::updates::Difference::from(empty).to_bytes())]
        } else if call.is::<functions::updates::GetChannelDifference>() {
            let request = functions::updates::GetChannelDifference::from_bytes(&call.query).unwrap();
            assert_eq!(
                request.channel,
                types::InputChannel {
                    channel_id: CHANNEL,
                    access_hash: 0x55
                }
                .into()
            );
            log.lock().unwrap().push(request.pts);
            let difference = types::updates::ChannelDifference {
                r#final: true,
                pts: request.pts + 1,
                timeout: None,
                topics: None,
                new_messages: vec![types::MessageEmpty {
                    id: 50,
                    peer_id: Some(types::PeerChannel { channel_id: CHANNEL }.into()),
                }
                .into()],
                other_updates: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            };
            vec![Action::Result(
                enums::updates::ChannelDifference::from(difference).to_bytes(),
            )]
        } else {
            panic!("an unexpected request");
        }
    })
    .await;
    let mut config = config(&[(2, &dc)]);
    config.catch_up = true;
    let mut session = signed_in_session();
    session.updates = Some(UpdateState {
        pts: 10,
        qts: 0,
        date: 1_700_000_000,
        seq: 0,
        channels: [(CHANNEL, 100)].into(),
    });
    session.peers = vec![tg_client::CachedPeer {
        id: tg_client::PeerId::Channel(CHANNEL),
        kind: tg_client::PeerKind::Broadcast,
        access_hash: Some(0x55),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: "news".into(),
    }];
    let client = Client::connect(config, session).await.unwrap();
    client.recover_gaps();
    let update = next(&client).await;
    let enums::Update::NewChannelMessage(new) = &update.update else {
        panic!("not a channel message: {:?}", update.update);
    };
    assert!(matches!(&new.message, enums::Message::Empty(message) if message.id == 50));
    assert_eq!(*channel_asks.lock().unwrap(), [100]);
    assert_eq!(client.session().await.updates.unwrap().channels[&CHANNEL], 101);
}
