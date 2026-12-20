//! Group calls, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, GroupCallRef, PeerId, PeerKind};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const GROUP: i64 = 20;
const ADA: i64 = 6;
const CALL: GroupCallRef = GroupCallRef {
    id: 77,
    access_hash: 78,
};

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn call(title: &str) -> enums::GroupCall {
    types::GroupCall {
        join_muted: true,
        can_change_join_muted: true,
        join_date_asc: false,
        schedule_start_subscribed: true,
        can_start_video: false,
        record_video_active: true,
        rtmp_stream: false,
        listeners_hidden: true,
        conference: false,
        creator: true,
        messages_enabled: false,
        can_change_messages_enabled: false,
        min: false,
        id: CALL.id,
        access_hash: CALL.access_hash,
        participants_count: 3,
        title: Some(title.into()),
        stream_dc_id: None,
        record_start_date: Some(40),
        schedule_date: Some(1000),
        unmuted_video_count: None,
        unmuted_video_limit: 30,
        version: 5,
        invite_link: Some("https://t.me/talk?voicechat=x".into()),
        send_paid_messages_stars: None,
        default_send_as: None,
    }
    .into()
}

fn member(id: i64, muted: bool) -> enums::GroupCallParticipant {
    types::GroupCallParticipant {
        muted,
        left: false,
        can_self_unmute: !muted,
        just_joined: id == ADA,
        versioned: false,
        min: false,
        muted_by_you: false,
        volume_by_admin: false,
        is_self: id == 1000,
        video_joined: false,
        peer: types::PeerUser { user_id: id }.into(),
        date: 10,
        active_date: Some(12),
        source: 1,
        volume: (id == ADA).then_some(5000),
        about: Some("hi".into()),
        raise_hand_rating: (id == ADA).then_some(1),
        video: None,
        presentation: None,
        paid_stars_total: None,
    }
    .into()
}

fn updated(call: enums::GroupCall) -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates: vec![types::UpdateGroupCall {
            live_story: false,
            peer: Some(types::PeerChat { chat_id: GROUP }.into()),
            call,
        }
        .into()],
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }))
}

/// The group's full info, with its call.
fn full_group() -> Vec<u8> {
    let mut out = Vec::new();
    types::messages::ChatFull::CONSTRUCTOR_ID.serialize(&mut out);
    types::ChatFull::CONSTRUCTOR_ID.serialize(&mut out);
    (1u32 << 12).serialize(&mut out);
    GROUP.serialize(&mut out);
    "".serialize(&mut out);
    types::ChatParticipantsForbidden::CONSTRUCTOR_ID.serialize(&mut out);
    0u32.serialize(&mut out);
    GROUP.serialize(&mut out);
    no_notify_settings(&mut out);
    CALL.to_raw().serialize(&mut out);
    vec![fake_group(GROUP, "Talk", 3)].serialize(&mut out);
    Vec::<enums::User>::new().serialize(&mut out);
    out
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call_| {
        if call_.is::<functions::messages::GetFullChat>() {
            vec![Action::Result(full_group())]
        } else if call_.is::<functions::phone::GetGroupCall>() {
            result(enums::phone::GroupCall::from(types::phone::GroupCall {
                call: call("Weekly"),
                participants: Vec::new(),
                participants_next_offset: String::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call_.is::<functions::phone::GetGroupParticipants>() {
            let request = functions::phone::GetGroupParticipants::from_bytes(&call_.query).unwrap();
            let other = request.call == GroupCallRef { id: 99, access_hash: 1 }.to_raw();
            let (participants, next) = match request.offset.as_str() {
                // A page with no next is the last, though it is full.
                "" if other => (vec![member(8, true)], ""),
                "" => (vec![member(1000, false), member(ADA, true)], "p2"),
                "p2" => (vec![member(8, true)], "p3"),
                // An empty page ends it, even one that names a next.
                _ => (Vec::new(), "p4"),
            };
            result(enums::phone::GroupParticipants::from(types::phone::GroupParticipants {
                count: 3,
                participants,
                next_offset: next.into(),
                chats: Vec::new(),
                users: Vec::new(),
                version: 5,
            }))
        } else if call_.is::<functions::phone::CreateGroupCall>() {
            updated(call("New"))
        } else if call_.is::<functions::phone::DiscardGroupCall>() {
            updated(
                types::GroupCallDiscarded {
                    id: CALL.id,
                    access_hash: CALL.access_hash,
                    duration: 600,
                }
                .into(),
            )
        } else if call_.is::<functions::phone::ExportGroupCallInvite>() {
            let request = functions::phone::ExportGroupCallInvite::from_bytes(&call_.query).unwrap();
            result(enums::phone::ExportedGroupCallInvite::from(
                types::phone::ExportedGroupCallInvite {
                    link: format!("https://t.me/talk?voicechat={}", request.can_self_unmute),
                },
            ))
        } else if call_.is::<functions::phone::StartScheduledGroupCall>()
            || call_.is::<functions::phone::EditGroupCallTitle>()
            || call_.is::<functions::phone::ToggleGroupCallSettings>()
            || call_.is::<functions::phone::InviteToGroupCall>()
            || call_.is::<functions::phone::ToggleGroupCallRecord>()
            || call_.is::<functions::phone::ToggleGroupCallStartSubscription>()
            || call_.is::<functions::phone::EditGroupCallParticipant>()
        {
            updated(call("Weekly"))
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
        access_hash: (kind == PeerKind::User).then_some(id.id() * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(1000);
    session.peers = vec![
        known(PeerId::User(ADA), PeerKind::User),
        known(PeerId::User(8), PeerKind::User),
        known(PeerId::Chat(GROUP), PeerKind::Group),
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
async fn a_call_is_read_with_its_members() {
    let dc = fake().await;
    let client = client(&dc).await;

    let found = client.chat_group_call(PeerId::Chat(GROUP)).await.unwrap();
    assert_eq!(found, Some(CALL));

    let info = client.group_call(CALL).await.unwrap();
    assert_eq!(
        (info.id, info.access_hash, info.title.as_deref()),
        (77, 78, Some("Weekly"))
    );
    assert_eq!(info.reference(), CALL);
    assert_eq!(
        (
            info.participants_count,
            info.schedule_date,
            info.record_start_date,
            info.version,
            info.ended_after
        ),
        (3, Some(1000), Some(40), 5, None)
    );
    assert!(info.join_muted && info.can_change_join_muted && info.schedule_start_subscribed);
    assert!(info.record_video && info.listeners_hidden && !info.rtmp_stream);
    assert_eq!(info.invite_link.as_deref(), Some("https://t.me/talk?voicechat=x"));
    let asked = &requests::<functions::phone::GetGroupCall>(&dc)[0];
    assert_eq!((&asked.call, asked.limit), (&CALL.to_raw(), 0));

    let mut members = client.group_call_members(CALL);
    let mut all = Vec::new();
    while let Some(member) = members.next().await.unwrap() {
        all.push(member);
    }
    assert!(members.next().await.unwrap().is_none());
    assert_eq!(
        all.iter().map(|member| member.peer).collect::<Vec<_>>(),
        [PeerId::User(1000), PeerId::User(ADA), PeerId::User(8)]
    );
    assert!(all[0].is_self && !all[0].muted && all[0].can_self_unmute && !all[0].raised_hand);
    let ada = &all[1];
    assert!(ada.muted && !ada.can_self_unmute && ada.raised_hand && ada.just_joined && !ada.is_self);
    assert_eq!(
        (ada.volume, ada.date, ada.active_date, ada.about.as_deref()),
        (Some(5000), 10, Some(12), Some("hi"))
    );
    assert!(!ada.video && !ada.screen && !ada.left && !ada.muted_by_you);
    let pages = requests::<functions::phone::GetGroupParticipants>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset.as_str(), page.limit))
            .collect::<Vec<_>>(),
        [("", 100), ("p2", 100), ("p3", 100)]
    );

    let mut one = client.group_call_members(CALL).limit(1);
    assert!(one.next().await.unwrap().is_some());
    assert!(one.next().await.unwrap().is_none());
    assert_eq!(requests::<functions::phone::GetGroupParticipants>(&dc)[3].limit, 1);

    let mut many = client.group_call_members(CALL).limit(150);
    assert!(many.next().await.unwrap().is_some());
    assert_eq!(requests::<functions::phone::GetGroupParticipants>(&dc)[4].limit, 100);

    let other = GroupCallRef { id: 99, access_hash: 1 };
    let mut short = client.group_call_members(other);
    assert!(short.next().await.unwrap().is_some());
    assert!(short.next().await.unwrap().is_none());
    assert_eq!(requests::<functions::phone::GetGroupParticipants>(&dc).len(), 6);
}

#[tokio::test]
async fn a_call_is_run_by_an_admin() {
    let dc = fake().await;
    let client = client(&dc).await;
    let group = PeerId::Chat(GROUP);

    let created = client
        .create_group_call(group, Some("New"), Some(2000), true)
        .await
        .unwrap();
    assert_eq!((created.reference(), created.title.as_deref()), (CALL, Some("New")));
    let asked = &requests::<functions::phone::CreateGroupCall>(&dc)[0];
    assert_eq!(
        asked.peer,
        enums::InputPeer::Chat(types::InputPeerChat { chat_id: GROUP })
    );
    assert_eq!(
        (asked.title.as_deref(), asked.schedule_date, asked.rtmp_stream),
        (Some("New"), Some(2000), true)
    );
    client.create_group_call(group, None, None, false).await.unwrap();
    let again = &requests::<functions::phone::CreateGroupCall>(&dc)[1];
    assert_ne!(asked.random_id, again.random_id);
    assert_eq!(
        (again.title.as_deref(), again.schedule_date, again.rtmp_stream),
        (None, None, false)
    );

    client.start_scheduled_group_call(CALL).await.unwrap();
    assert_eq!(
        requests::<functions::phone::StartScheduledGroupCall>(&dc)[0].call,
        CALL.to_raw()
    );
    client.set_group_call_title(CALL, "Renamed").await.unwrap();
    assert_eq!(
        requests::<functions::phone::EditGroupCallTitle>(&dc)[0].title,
        "Renamed"
    );

    client.set_group_call_join_muted(CALL, false).await.unwrap();
    client.reset_group_call_invite(CALL).await.unwrap();
    let settings = requests::<functions::phone::ToggleGroupCallSettings>(&dc);
    assert_eq!(
        settings
            .iter()
            .map(|request| (request.reset_invite_hash, request.join_muted))
            .collect::<Vec<_>>(),
        [(false, Some(false)), (true, None)]
    );

    client.invite_to_group_call(CALL, &[PeerId::User(ADA)]).await.unwrap();
    assert_eq!(
        requests::<functions::phone::InviteToGroupCall>(&dc)[0].users,
        [types::InputUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()]
    );
    assert_eq!(
        client.group_call_invite_link(CALL, true).await.unwrap(),
        "https://t.me/talk?voicechat=true"
    );
    assert_eq!(
        client.group_call_invite_link(CALL, false).await.unwrap(),
        "https://t.me/talk?voicechat=false"
    );

    client.record_group_call(CALL, Some("Notes")).await.unwrap();
    client.record_group_call(CALL, None).await.unwrap();
    let recorded = requests::<functions::phone::ToggleGroupCallRecord>(&dc);
    assert_eq!(
        recorded
            .iter()
            .map(|request| (request.start, request.title.clone()))
            .collect::<Vec<_>>(),
        [(true, Some("Notes".to_owned())), (false, None)]
    );

    client.subscribe_to_group_call(CALL, true).await.unwrap();
    assert!(requests::<functions::phone::ToggleGroupCallStartSubscription>(&dc)[0].subscribed);

    let ada = PeerId::User(ADA);
    client.mute_call_member(CALL, ada, true).await.unwrap();
    client.set_call_member_volume(CALL, ada, 50_000).await.unwrap();
    client.set_call_member_volume(CALL, ada, 0).await.unwrap();
    client.lower_call_member_hand(CALL, ada).await.unwrap();
    let edits = requests::<functions::phone::EditGroupCallParticipant>(&dc);
    assert_eq!(
        edits
            .iter()
            .map(|edit| (edit.muted, edit.volume, edit.raise_hand))
            .collect::<Vec<_>>(),
        [
            (Some(true), None, None),
            (None, Some(20_000), None),
            (None, Some(1), None),
            (None, None, Some(false))
        ]
    );
    assert_eq!(
        edits[0].participant,
        types::InputPeerUser {
            user_id: ADA,
            access_hash: ADA * 7
        }
        .into()
    );

    client.end_group_call(CALL).await.unwrap();
    assert_eq!(
        requests::<functions::phone::DiscardGroupCall>(&dc)[0].call,
        CALL.to_raw()
    );
}

#[test]
fn an_ended_call_says_how_long_it_was() {
    let ended = tg_client::GroupCall::from_raw(
        &types::GroupCallDiscarded {
            id: 1,
            access_hash: 2,
            duration: 600,
        }
        .into(),
    );
    assert_eq!(
        (ended.id, ended.access_hash, ended.ended_after, ended.title),
        (1, 2, Some(600), None)
    );
}
