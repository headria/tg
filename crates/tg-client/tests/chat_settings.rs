//! Chat settings, against a fake data centre.

mod common;

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;

use common::password::PasswordServer;
use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, SendAs};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const NEWS: i64 = 300;
const TALK: i64 = 301;
const OTHER: i64 = 302;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn updates() -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        // What changed, for the client's own updates.
        updates: vec![types::UpdateChannel { channel_id: TALK }.into()],
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

fn chats(chats: Vec<enums::Chat>) -> Vec<Action> {
    result(enums::messages::Chats::from(types::messages::Chats { chats }))
}

async fn fake() -> FakeDc {
    let password = PasswordServer::new("hunter2");
    // Each history request has more to do once, then is done.
    let left = Arc::new(AtomicI32::new(0));
    FakeDc::start(2, move |call| {
        if call.is::<functions::channels::ToggleSlowMode>()
            || call.is::<functions::messages::SetHistoryTTL>()
            || call.is::<functions::messages::ToggleNoForwards>()
            || call.is::<functions::channels::ToggleSignatures>()
            || call.is::<functions::channels::ToggleJoinToSend>()
            || call.is::<functions::channels::ToggleJoinRequest>()
            || call.is::<functions::channels::TogglePreHistoryHidden>()
            || call.is::<functions::channels::ToggleParticipantsHidden>()
            || call.is::<functions::channels::ToggleAntiSpam>()
        {
            updates()
        } else if call.is::<functions::channels::GetSendAs>() {
            result(enums::channels::SendAsPeers::from(types::channels::SendAsPeers {
                peers: vec![
                    types::SendAsPeer {
                        premium_required: false,
                        peer: types::PeerUser { user_id: ME }.into(),
                    }
                    .into(),
                    types::SendAsPeer {
                        premium_required: true,
                        peer: types::PeerChannel { channel_id: NEWS }.into(),
                    }
                    .into(),
                ],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::SaveDefaultSendAs>()
            || call.is::<functions::channels::SetDiscussionGroup>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::channels::GetChannelRecommendations>() {
            let request = functions::channels::GetChannelRecommendations::from_bytes(&call.query).unwrap();
            let title = if request.channel.is_some() {
                "Like news"
            } else {
                "For you"
            };
            chats(vec![fake_channel(OTHER, hash(OTHER), title, "other", false)])
        } else if call.is::<functions::messages::GetOnlines>() {
            result(enums::ChatOnlines::from(types::ChatOnlines { onlines: 42 }))
        } else if call.is::<functions::channels::GetGroupsForDiscussion>() {
            chats(vec![
                fake_channel(TALK, hash(TALK), "Talk", "talk", true),
                fake_group(20, "Old group", 3),
                enums::Chat::Empty(types::ChatEmpty { id: 21 }),
            ])
        } else if call.is::<functions::channels::GetAdminedPublicChannels>() {
            result(enums::messages::Chats::from(types::messages::ChatsSlice {
                count: 10,
                chats: vec![fake_channel(NEWS, hash(NEWS), "News", "news", false)],
            }))
        } else if call.is::<functions::messages::UnpinAllMessages>()
            || call.is::<functions::channels::DeleteParticipantHistory>()
        {
            let offset = left.fetch_add(1, Ordering::SeqCst) % 2 == 0;
            result(enums::messages::AffectedHistory::from(
                types::messages::AffectedHistory {
                    pts: 0,
                    pts_count: 0,
                    offset: if offset { 5 } else { 0 },
                },
            ))
        } else if call.is::<functions::updates::GetState>() {
            result(enums::updates::State::from(types::updates::State {
                pts: 1,
                qts: 0,
                date: 1,
                seq: 0,
                unread_count: 0,
            }))
        } else if call.is::<functions::account::GetPassword>() {
            result(password.password())
        } else if call.is::<functions::messages::EditChatCreator>() {
            let request = functions::messages::EditChatCreator::from_bytes(&call.query).unwrap();
            match password.verify(&request.password) {
                Ok(()) => updates(),
                Err(name) => vec![Action::Error(400, name)],
            }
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
        known(PeerId::Channel(NEWS), PeerKind::Broadcast),
        known(PeerId::Channel(TALK), PeerKind::Megagroup),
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

fn channel(id: i64) -> enums::InputChannel {
    types::InputChannel {
        channel_id: id,
        access_hash: hash(id),
    }
    .into()
}

fn peer(id: i64) -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: id,
        access_hash: hash(id),
    }
    .into()
}

#[tokio::test]
async fn settings_are_changed() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);
    let talk = PeerId::Channel(TALK);

    client.set_slow_mode(talk, 30).await.unwrap();
    let slow = &requests::<functions::channels::ToggleSlowMode>(&dc)[0];
    assert_eq!((&slow.channel, slow.seconds), (&channel(TALK), 30));

    client.set_chat_ttl(PeerId::User(ADA), 86_400).await.unwrap();
    let ttl = &requests::<functions::messages::SetHistoryTTL>(&dc)[0];
    assert_eq!(ttl.period, 86_400);
    assert_eq!(
        ttl.peer,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: hash(ADA)
        }
        .into()
    );

    client.set_protected_content(news, true).await.unwrap();
    client.set_protected_content(news, false).await.unwrap();
    let protected = requests::<functions::messages::ToggleNoForwards>(&dc);
    assert_eq!(
        (&protected[0].peer, protected[0].enabled, protected[1].enabled),
        (&peer(NEWS), true, false)
    );

    client.set_signatures(news, true, false).await.unwrap();
    client.set_signatures(news, false, true).await.unwrap();
    let signatures = requests::<functions::channels::ToggleSignatures>(&dc);
    assert_eq!(
        signatures
            .iter()
            .map(|set| (set.signatures_enabled, set.profiles_enabled))
            .collect::<Vec<_>>(),
        [(true, false), (false, true)]
    );
    assert_eq!(signatures[0].channel, channel(NEWS));

    client.set_join_to_send(talk, true).await.unwrap();
    client.set_join_requests(talk, true).await.unwrap();
    client.set_history_hidden(talk, true).await.unwrap();
    client.set_members_hidden(talk, true).await.unwrap();
    client.set_anti_spam(talk, true).await.unwrap();
    client.set_anti_spam(talk, false).await.unwrap();
    let joins = &requests::<functions::channels::ToggleJoinToSend>(&dc)[0];
    assert_eq!((&joins.channel, joins.enabled), (&channel(TALK), true));
    let asks = &requests::<functions::channels::ToggleJoinRequest>(&dc)[0];
    assert_eq!((&asks.channel, asks.enabled), (&channel(TALK), true));
    let hidden = &requests::<functions::channels::TogglePreHistoryHidden>(&dc)[0];
    assert_eq!((&hidden.channel, hidden.enabled), (&channel(TALK), true));
    let members = &requests::<functions::channels::ToggleParticipantsHidden>(&dc)[0];
    assert_eq!((&members.channel, members.enabled), (&channel(TALK), true));
    let spam = requests::<functions::channels::ToggleAntiSpam>(&dc);
    assert_eq!(
        (&spam[0].channel, spam[0].enabled, spam[1].enabled),
        (&channel(TALK), true, false)
    );

    // Only channels and supergroups have most of them.
    assert!(client.set_slow_mode(PeerId::User(ADA), 10).await.is_err());
}

#[tokio::test]
async fn chats_are_found_and_linked() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);
    let talk = PeerId::Channel(TALK);
    let names = |chats: Vec<CachedPeer>| chats.into_iter().map(|chat| chat.name).collect::<Vec<_>>();

    assert_eq!(
        client.send_as_chats(talk).await.unwrap(),
        [
            SendAs {
                chat: PeerId::User(ME),
                premium_required: false
            },
            SendAs {
                chat: news,
                premium_required: true
            },
        ]
    );
    assert_eq!(requests::<functions::channels::GetSendAs>(&dc)[0].peer, peer(TALK));
    client.set_send_as(talk, news).await.unwrap();
    let send_as = &requests::<functions::messages::SaveDefaultSendAs>(&dc)[0];
    assert_eq!((&send_as.peer, &send_as.send_as), (&peer(TALK), &peer(NEWS)));

    assert_eq!(names(client.similar_channels(Some(news)).await.unwrap()), ["Like news"]);
    assert_eq!(names(client.similar_channels(None).await.unwrap()), ["For you"]);
    let asked = requests::<functions::channels::GetChannelRecommendations>(&dc);
    assert_eq!((&asked[0].channel, &asked[1].channel), (&Some(channel(NEWS)), &None));

    assert_eq!(client.online_count(talk).await.unwrap(), 42);
    assert_eq!(requests::<functions::messages::GetOnlines>(&dc)[0].peer, peer(TALK));

    let candidates = client.discussion_group_candidates().await.unwrap();
    assert_eq!(
        candidates.iter().map(|chat| chat.id).collect::<Vec<_>>(),
        [talk, PeerId::Chat(20)]
    );
    client.set_discussion_group(news, Some(talk)).await.unwrap();
    client.set_discussion_group(news, None).await.unwrap();
    let linked = requests::<functions::channels::SetDiscussionGroup>(&dc);
    assert_eq!(
        (&linked[0].broadcast, &linked[0].group),
        (&channel(NEWS), &channel(TALK))
    );
    assert_eq!(linked[1].group, enums::InputChannel::Empty);

    assert_eq!(names(client.owned_public_chats().await.unwrap()), ["News"]);
}

#[tokio::test]
async fn history_is_cleared_until_done() {
    let dc = fake().await;
    let client = client(&dc).await;
    let talk = PeerId::Channel(TALK);

    client.unpin_all_messages(talk, Some(9)).await.unwrap();
    let unpins = requests::<functions::messages::UnpinAllMessages>(&dc);
    assert_eq!(unpins.len(), 2);
    assert_eq!((&unpins[1].peer, unpins[1].top_msg_id), (&peer(TALK), Some(9)));

    client.delete_member_history(talk, PeerId::User(ADA)).await.unwrap();
    let deletes = requests::<functions::channels::DeleteParticipantHistory>(&dc);
    assert_eq!(deletes.len(), 2);
    assert_eq!(deletes[1].channel, channel(TALK));
    assert_eq!(
        deletes[1].participant,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: hash(ADA)
        }
        .into()
    );
}

#[tokio::test]
async fn ownership_is_transferred_with_the_password() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    assert!(client
        .transfer_chat_ownership(news, PeerId::User(ADA), "wrong")
        .await
        .is_err());
    client
        .transfer_chat_ownership(news, PeerId::User(ADA), "hunter2")
        .await
        .unwrap();
    let transfers = requests::<functions::messages::EditChatCreator>(&dc);
    assert_eq!(transfers.len(), 2);
    assert_eq!(transfers[1].peer, peer(NEWS));
    assert_eq!(
        transfers[1].user_id,
        types::InputUser {
            user_id: ADA,
            access_hash: hash(ADA)
        }
        .into()
    );
}

#[tokio::test]
async fn what_changed_comes_as_an_update() {
    let dc = fake().await;
    let client = client(&dc).await;
    let waiting = {
        let client = client.clone();
        tokio::spawn(async move { client.next_update().await })
    };
    eventually("the update state is fetched", || {
        !requests::<functions::updates::GetState>(&dc).is_empty()
    })
    .await;
    client.set_slow_mode(PeerId::Channel(TALK), 60).await.unwrap();
    let update = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("an update")
        .unwrap()
        .unwrap();
    assert_eq!(update.update, types::UpdateChannel { channel_id: TALK }.into());
    // Once only.
    let again = tokio::time::timeout(std::time::Duration::from_millis(300), client.next_update()).await;
    assert!(again.is_err(), "the same update twice: {again:?}");
}
