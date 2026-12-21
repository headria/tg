//! One-to-one call signalling and taking part in group calls, against a
//! fake data centre, with the test as the other side of each key exchange.

mod common;

use common::password::{prime, G};
use common::*;
use tg_client::secret_chat::key_fingerprint;
use tg_client::{
    CachedPeer, CallProtocol, CallRef, Client, GroupCallRef, HangUp, JoinCall, NewConference, PeerId, PeerKind,
    StreamChannel,
};
use tg_crypto::{dh, random_array, sha256};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const NEWS: i64 = 300;
const CALL: CallRef = CallRef {
    id: 61,
    access_hash: 62,
};
const GROUP_CALL: GroupCallRef = GroupCallRef {
    id: 71,
    access_hash: 72,
};

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn protocol() -> enums::PhoneCallProtocol {
    types::PhoneCallProtocol {
        udp_p2p: true,
        udp_reflector: true,
        min_layer: 65,
        max_layer: 92,
        library_versions: vec!["11.0.0".into()],
    }
    .into()
}

fn answer(call: enums::PhoneCall) -> Vec<Action> {
    result(enums::phone::PhoneCall::from(types::phone::PhoneCall {
        phone_call: call,
        users: Vec::new(),
    }))
}

fn waiting() -> enums::PhoneCall {
    types::PhoneCallWaiting {
        video: false,
        id: CALL.id,
        access_hash: CALL.access_hash,
        date: 1,
        admin_id: ME,
        participant_id: ADA,
        protocol: protocol(),
        receive_date: None,
    }
    .into()
}

fn ready(g_a_or_b: Vec<u8>, key_fingerprint: i64) -> types::PhoneCall {
    types::PhoneCall {
        p2p_allowed: true,
        video: true,
        conference_supported: false,
        id: CALL.id,
        access_hash: CALL.access_hash,
        date: 1,
        admin_id: ME,
        participant_id: ADA,
        g_a_or_b,
        key_fingerprint,
        protocol: protocol(),
        connections: vec![types::PhoneConnection {
            tcp: false,
            id: 9,
            ip: "1.2.3.4".into(),
            ipv6: String::new(),
            port: 443,
            peer_tag: vec![1],
        }
        .into()],
        start_date: 2,
        custom_parameters: Some(
            types::DataJSON {
                data: "{\"a\":1}".into(),
            }
            .into(),
        ),
    }
}

fn group_call() -> enums::GroupCall {
    types::GroupCall {
        join_muted: false,
        can_change_join_muted: false,
        join_date_asc: false,
        schedule_start_subscribed: false,
        can_start_video: false,
        record_video_active: false,
        rtmp_stream: false,
        listeners_hidden: false,
        conference: true,
        creator: true,
        messages_enabled: false,
        can_change_messages_enabled: false,
        min: false,
        id: GROUP_CALL.id,
        access_hash: GROUP_CALL.access_hash,
        participants_count: 1,
        title: None,
        stream_dc_id: None,
        record_start_date: None,
        schedule_date: None,
        unmuted_video_count: None,
        unmuted_video_limit: 30,
        version: 1,
        invite_link: None,
        send_paid_messages_stars: None,
        default_send_as: None,
    }
    .into()
}

fn updates(updates: Vec<enums::Update>) -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

fn connection(presentation: bool, params: &str) -> enums::Update {
    types::UpdateGroupCallConnection {
        presentation,
        params: types::DataJSON { data: params.into() }.into(),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetDhConfig>() {
            result(enums::messages::DhConfig::from(types::messages::DhConfig {
                g: G,
                p: prime(),
                version: 1,
                random: vec![0x33; 256],
            }))
        } else if call.is::<functions::phone::RequestCall>() || call.is::<functions::phone::AcceptCall>() {
            answer(waiting())
        } else if call.is::<functions::phone::ConfirmCall>() {
            let confirm = functions::phone::ConfirmCall::from_bytes(&call.query).unwrap();
            answer(ready(confirm.g_a, confirm.key_fingerprint).into())
        } else if call.is::<functions::phone::GetCallConfig>() {
            result(enums::DataJSON::from(types::DataJSON { data: "{}".into() }))
        } else if call.is::<functions::phone::DiscardCall>()
            || call.is::<functions::phone::SetCallRating>()
            || call.is::<functions::phone::LeaveGroupCall>()
            || call.is::<functions::phone::LeaveGroupCallPresentation>()
            || call.is::<functions::phone::SendGroupCallMessage>()
            || call.is::<functions::phone::DeleteGroupCallMessages>()
            || call.is::<functions::phone::DeleteGroupCallParticipantMessages>()
            || call.is::<functions::phone::InviteConferenceCallParticipant>()
            || call.is::<functions::phone::DeclineConferenceCallInvite>()
            || call.is::<functions::phone::DeleteConferenceCallParticipants>()
            || call.is::<functions::phone::SendConferenceCallBroadcast>()
        {
            updates(Vec::new())
        } else if call.is::<functions::phone::JoinGroupCall>() {
            updates(vec![connection(true, "screen"), connection(false, "{\"transport\":1}")])
        } else if call.is::<functions::phone::JoinGroupCallPresentation>() {
            updates(vec![connection(false, "voice"), connection(true, "{\"screen\":1}")])
        } else if call.is::<functions::phone::CreateConferenceCall>() {
            updates(vec![
                types::UpdateGroupCall {
                    live_story: false,
                    peer: None,
                    call: group_call(),
                }
                .into(),
                connection(false, "{\"conference\":1}"),
            ])
        } else if call.is::<functions::phone::GetGroupCallChainBlocks>() {
            updates(vec![
                types::UpdateGroupCallChainBlocks {
                    call: GROUP_CALL.to_raw(),
                    sub_chain_id: 0,
                    blocks: vec![vec![9]],
                    next_offset: 0,
                }
                .into(),
                types::UpdateGroupCallChainBlocks {
                    call: GROUP_CALL.to_raw(),
                    sub_chain_id: 1,
                    blocks: vec![vec![1], vec![2]],
                    next_offset: 2,
                }
                .into(),
            ])
        } else if call.is::<functions::phone::CheckGroupCall>() {
            result(vec![5i32])
        } else if call.is::<functions::phone::GetGroupCallJoinAs>() {
            result(enums::phone::JoinAsPeers::from(types::phone::JoinAsPeers {
                peers: vec![
                    types::PeerUser { user_id: ME }.into(),
                    types::PeerChannel { channel_id: NEWS }.into(),
                ],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::phone::GetGroupCallStreamChannels>() {
            result(enums::phone::GroupCallStreamChannels::from(
                types::phone::GroupCallStreamChannels {
                    channels: vec![types::GroupCallStreamChannel {
                        channel: 1,
                        scale: 2,
                        last_timestamp_ms: 3,
                    }
                    .into()],
                },
            ))
        } else if call.is::<functions::phone::GetGroupCallStreamRtmpUrl>() {
            result(enums::phone::GroupCallStreamRtmpUrl::from(
                types::phone::GroupCallStreamRtmpUrl {
                    url: "rtmps://x".into(),
                    key: "k".into(),
                },
            ))
        } else if call.is::<functions::phone::GetGroupCallStars>() {
            result(enums::phone::GroupCallStars::from(types::phone::GroupCallStars {
                total_stars: 70,
                top_donors: vec![
                    types::GroupCallDonor {
                        top: true,
                        my: false,
                        peer_id: Some(types::PeerUser { user_id: ADA }.into()),
                        stars: 50,
                    }
                    .into(),
                    types::GroupCallDonor {
                        top: false,
                        my: true,
                        peer_id: None,
                        stars: 20,
                    }
                    .into(),
                ],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::phone::ReceivedCall>()
            || call.is::<functions::phone::SaveCallDebug>()
            || call.is::<functions::phone::SaveCallLog>()
            || call.is::<functions::phone::SendSignalingData>()
            || call.is::<functions::phone::SaveDefaultGroupCallJoinAs>()
            || call.is::<functions::phone::SaveDefaultSendAs>()
            || call.is::<functions::phone::SendGroupCallEncryptedMessage>()
            || call.is::<functions::upload::SaveFilePart>()
        {
            result(true)
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            )
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = [
        (PeerId::User(ADA), PeerKind::User, ADA),
        (PeerId::Channel(NEWS), PeerKind::Broadcast, NEWS),
    ]
    .into_iter()
    .map(|(id, kind, n)| CachedPeer {
        id,
        kind,
        access_hash: Some(n * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    })
    .collect();
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn our_protocol() -> CallProtocol {
    CallProtocol {
        library_versions: vec!["11.0.0".into()],
        ..CallProtocol::default()
    }
}

#[tokio::test]
async fn calling() {
    let dc = fake().await;
    let client = client(&dc).await;

    let outgoing = client
        .request_call(PeerId::User(ADA), true, our_protocol())
        .await
        .unwrap();
    assert_eq!((outgoing.call, outgoing.user_id, outgoing.video), (CALL, ADA, true));
    let asked = &requests::<functions::phone::RequestCall>(&dc)[0];
    assert!(asked.video);
    assert_eq!(asked.protocol, protocol());
    assert!(matches!(asked.user_id, enums::InputUser::InputUser(ref user) if user.user_id == ADA));

    // The other side accepts.
    let b = random_array::<256>();
    let g_b = dh::public_value(G, &prime(), &b).unwrap();
    let key = client.confirm_call(outgoing, &g_b).await.unwrap();
    let confirm = &requests::<functions::phone::ConfirmCall>(&dc)[0];
    // The public value is the one whose hash went first.
    assert_eq!(sha256(&[&confirm.g_a]).to_vec(), asked.g_a_hash);
    let theirs = dh::exchange(G, &prime(), &confirm.g_a, &b).unwrap();
    assert_eq!(key.key, theirs.key);
    assert_eq!(key.fingerprint, key_fingerprint(&theirs.key));
    assert_eq!(confirm.key_fingerprint, key.fingerprint);
    assert_eq!(key.key_hash, sha256(&[&theirs.key, &confirm.g_a]));
    // The other side shows the same emoji, from the hash it works out.
    let their_hash = sha256(&[&theirs.key, &confirm.g_a]);
    assert_eq!(key.emoji(), tg_client::call_emoji::key_emoji(&their_hash));
    assert_eq!(
        (key.call, key.outgoing, key.p2p_allowed, key.video),
        (CALL, true, true, true)
    );
    assert_eq!(key.connections.len(), 1);
    assert_eq!(key.custom_parameters.as_deref(), Some("{\"a\":1}"));
    assert!(!format!("{key:?}").contains(&format!("{:?}", &key.key[..4])));
}

#[tokio::test]
async fn answering() {
    let dc = fake().await;
    let client = client(&dc).await;

    let a = random_array::<256>();
    let g_a = dh::public_value(G, &prime(), &a).unwrap();
    let requested = types::PhoneCallRequested {
        video: false,
        id: CALL.id,
        access_hash: CALL.access_hash,
        date: 1,
        admin_id: ADA,
        participant_id: ME,
        g_a_hash: sha256(&[&g_a]).to_vec(),
        protocol: protocol(),
    };
    client.received_call(CALL).await.unwrap();
    assert_eq!(requests::<functions::phone::ReceivedCall>(&dc)[0].peer, CALL.to_raw());

    let incoming = client.accept_call(&requested, our_protocol()).await.unwrap();
    assert_eq!((incoming.call, incoming.user_id), (CALL, ADA));
    let accept = &requests::<functions::phone::AcceptCall>(&dc)[0];
    assert_eq!(
        (accept.peer.clone(), accept.protocol.clone()),
        (CALL.to_raw(), protocol())
    );
    let theirs = dh::exchange(G, &prime(), &accept.g_b, &a).unwrap();
    let fingerprint = key_fingerprint(&theirs.key);

    // A public value that isn't the one hashed, or another key, is refused.
    let other_secret = random_array::<256>();
    let other = dh::public_value(G, &prime(), &other_secret).unwrap();
    let other_key = dh::exchange(G, &prime(), &accept.g_b, &other_secret).unwrap().key;
    assert!(incoming
        .clone()
        .finish(ready(other, key_fingerprint(&other_key)))
        .is_err());
    assert!(incoming.clone().finish(ready(g_a.clone(), fingerprint ^ 1)).is_err());
    let mut elsewhere = ready(g_a.clone(), fingerprint);
    elsewhere.id += 1;
    assert!(incoming.clone().finish(elsewhere).is_err());

    let key = incoming.finish(ready(g_a.clone(), fingerprint)).unwrap();
    assert_eq!(key.key, theirs.key);
    assert_eq!(key.key_hash, sha256(&[&theirs.key, &g_a]));
    assert!(!key.outgoing);
}

#[tokio::test]
async fn after_the_call() {
    let dc = fake().await;
    let client = client(&dc).await;

    client.hang_up(CALL, HangUp::Busy, 0, 0, false).await.unwrap();
    client
        .hang_up(CALL, HangUp::ToConference("talk".into()), 30, 8, true)
        .await
        .unwrap();
    let ended = requests::<functions::phone::DiscardCall>(&dc);
    assert!(matches!(ended[0].reason, enums::PhoneCallDiscardReason::Busy));
    assert!(matches!(ended[1].reason, enums::PhoneCallDiscardReason::MigrateConferenceCall(ref r) if r.slug == "talk"));
    assert_eq!(
        (ended[1].duration, ended[1].connection_id, ended[1].video),
        (30, 8, true)
    );
    for (reason, raw) in [
        (HangUp::Missed, enums::PhoneCallDiscardReason::Missed),
        (HangUp::Disconnect, enums::PhoneCallDiscardReason::Disconnect),
        (HangUp::HangUp, enums::PhoneCallDiscardReason::Hangup),
    ] {
        client.hang_up(CALL, reason, 0, 0, false).await.unwrap();
        assert_eq!(
            requests::<functions::phone::DiscardCall>(&dc).last().unwrap().reason,
            raw
        );
    }

    client.rate_call(CALL, 4, "fine", true).await.unwrap();
    let rated = &requests::<functions::phone::SetCallRating>(&dc)[0];
    assert_eq!(
        (rated.rating, rated.comment.as_str(), rated.user_initiative),
        (4, "fine", true)
    );
    client.save_call_debug(CALL, "{\"x\":1}").await.unwrap();
    assert_eq!(
        requests::<functions::phone::SaveCallDebug>(&dc)[0].debug,
        types::DataJSON {
            data: "{\"x\":1}".into()
        }
        .into()
    );
    client.save_call_log(CALL, b"log".to_vec()).await.unwrap();
    assert_eq!(requests::<functions::upload::SaveFilePart>(&dc)[0].bytes, b"log");
    client.send_call_signaling(CALL, vec![1, 2]).await.unwrap();
    assert_eq!(requests::<functions::phone::SendSignalingData>(&dc)[0].data, [1, 2]);
    assert_eq!(client.call_config().await.unwrap(), "{}");
}

#[tokio::test]
async fn group_calls() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    let join = JoinCall {
        join_as: Some(news),
        muted: true,
        invite_hash: Some("speak".into()),
        ..JoinCall::default()
    };
    let params = client.join_group_call(GROUP_CALL, "{\"ufrag\":1}", join).await.unwrap();
    assert_eq!(params, "{\"transport\":1}");
    let joined = &requests::<functions::phone::JoinGroupCall>(&dc)[0];
    assert_eq!(
        (joined.muted, joined.video_stopped, joined.invite_hash.as_deref()),
        (true, false, Some("speak"))
    );
    assert!(matches!(joined.join_as, enums::InputPeer::Channel(ref c) if c.channel_id == NEWS));
    assert_eq!((joined.public_key, joined.block.as_ref()), (None, None));
    let conference = JoinCall {
        conference: Some(([3; 32], vec![4])),
        ..JoinCall::default()
    };
    client.join_group_call(GROUP_CALL, "{}", conference).await.unwrap();
    let joined = &requests::<functions::phone::JoinGroupCall>(&dc)[1];
    assert_eq!(joined.join_as, enums::InputPeer::InputPeerSelf);
    assert_eq!(
        (joined.public_key, joined.block.clone()),
        (Some([3; 32]), Some(vec![4]))
    );

    assert_eq!(
        client.start_screen_share(GROUP_CALL, "{}").await.unwrap(),
        "{\"screen\":1}"
    );
    client.stop_screen_share(GROUP_CALL).await.unwrap();
    client.leave_group_call(GROUP_CALL, 77).await.unwrap();
    assert_eq!(requests::<functions::phone::LeaveGroupCall>(&dc)[0].source, 77);
    assert_eq!(client.check_group_call(GROUP_CALL, &[5, 6]).await.unwrap(), [5]);

    assert_eq!(
        client.group_call_join_as(news).await.unwrap(),
        [PeerId::User(ME), PeerId::Channel(NEWS)]
    );
    client.set_default_join_as(news, PeerId::Channel(NEWS)).await.unwrap();
    client
        .set_default_call_send_as(GROUP_CALL, PeerId::Channel(NEWS))
        .await
        .unwrap();
    assert_eq!(
        client.stream_channels(GROUP_CALL).await.unwrap(),
        [StreamChannel {
            channel: 1,
            scale: 2,
            last_timestamp_ms: 3
        }]
    );
    assert_eq!(
        client.stream_rtmp_url(news, true, false).await.unwrap(),
        ("rtmps://x".to_owned(), "k".to_owned())
    );
    let asked = &requests::<functions::phone::GetGroupCallStreamRtmpUrl>(&dc)[0];
    assert_eq!((asked.revoke, asked.live_story), (true, false));

    let (total, donors) = client.group_call_stars(GROUP_CALL).await.unwrap();
    assert_eq!(total, 70);
    assert_eq!(
        donors
            .iter()
            .map(|d| (d.peer, d.stars, d.top, d.me))
            .collect::<Vec<_>>(),
        [(Some(PeerId::User(ADA)), 50, true, false), (None, 20, false, true)]
    );

    client
        .send_group_call_message(GROUP_CALL, "hi", Vec::new(), Some(5), Some(news))
        .await
        .unwrap();
    let sent = &requests::<functions::phone::SendGroupCallMessage>(&dc)[0];
    assert_eq!(sent.allow_paid_stars, Some(5));
    assert!(sent.send_as.is_some());
    assert!(matches!(sent.message, enums::TextWithEntities::TextWithEntities(ref t) if t.text == "hi"));
    client
        .delete_group_call_messages(GROUP_CALL, &[1, 2], true)
        .await
        .unwrap();
    let deleted = &requests::<functions::phone::DeleteGroupCallMessages>(&dc)[0];
    assert_eq!((deleted.messages.clone(), deleted.report_spam), (vec![1, 2], true));
    client
        .delete_group_call_member_messages(GROUP_CALL, PeerId::User(ADA), false)
        .await
        .unwrap();
    let wiped = &requests::<functions::phone::DeleteGroupCallParticipantMessages>(&dc)[0];
    assert!(matches!(wiped.participant, enums::InputPeer::User(ref u) if u.user_id == ADA));
    client.send_group_call_encrypted(GROUP_CALL, vec![8]).await.unwrap();
    assert_eq!(
        requests::<functions::phone::SendGroupCallEncryptedMessage>(&dc)[0].encrypted_message,
        [8]
    );
}

#[tokio::test]
async fn conference_calls() {
    let dc = fake().await;
    let client = client(&dc).await;

    let (call, params) = client
        .create_conference_call(NewConference {
            muted: true,
            video_stopped: true,
            join: Some(([1; 32], vec![2], "{}".into())),
        })
        .await
        .unwrap();
    assert_eq!((call.id, call.access_hash), (GROUP_CALL.id, GROUP_CALL.access_hash));
    assert_eq!(params.as_deref(), Some("{\"conference\":1}"));
    let made = &requests::<functions::phone::CreateConferenceCall>(&dc)[0];
    assert_eq!((made.muted, made.video_stopped, made.join), (true, true, true));
    assert_eq!((made.public_key, made.block.clone()), (Some([1; 32]), Some(vec![2])));
    client.create_conference_call(NewConference::default()).await.unwrap();
    let made = &requests::<functions::phone::CreateConferenceCall>(&dc)[1];
    assert_eq!((made.join, made.public_key, made.params.is_none()), (false, None, true));

    client
        .invite_to_conference(GROUP_CALL, PeerId::User(ADA), true)
        .await
        .unwrap();
    assert!(requests::<functions::phone::InviteConferenceCallParticipant>(&dc)[0].video);
    client.decline_conference_invite(12).await.unwrap();
    assert_eq!(
        requests::<functions::phone::DeclineConferenceCallInvite>(&dc)[0].msg_id,
        12
    );
    client
        .remove_conference_members(GROUP_CALL, &[ADA], vec![3], true, false)
        .await
        .unwrap();
    let removed = &requests::<functions::phone::DeleteConferenceCallParticipants>(&dc)[0];
    assert_eq!(
        (
            removed.ids.clone(),
            removed.block.clone(),
            removed.only_left,
            removed.kick
        ),
        (vec![ADA], vec![3], true, false)
    );
    client.send_conference_block(GROUP_CALL, vec![4]).await.unwrap();
    assert_eq!(
        requests::<functions::phone::SendConferenceCallBroadcast>(&dc)[0].block,
        [4]
    );
    assert_eq!(
        client.conference_blocks(GROUP_CALL, 1, 0, 10).await.unwrap(),
        (vec![vec![1], vec![2]], 2)
    );
    let asked = &requests::<functions::phone::GetGroupCallChainBlocks>(&dc)[0];
    assert_eq!((asked.sub_chain_id, asked.offset, asked.limit), (1, 0, 10));
}
