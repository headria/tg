//! More for channels, contacts and communities, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, CommunityLink, LinkRequest, Nearby, PeerId, PeerKind, TakeoutScope};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const NEWS: i64 = 300;
const HUB: i64 = 310;
const GROUP: i64 = 320;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn no_updates(updates: Vec<enums::Update>) -> enums::Updates {
    types::Updates {
        updates,
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }
    .into()
}

fn user_peer(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

fn channel_peer(id: i64) -> enums::Peer {
    types::PeerChannel { channel_id: id }.into()
}

/// Whether `call` is `R` sent inside a takeout session: after the
/// wrapper's constructor id and the session's id.
fn in_takeout<R: Identifiable>(call: &Call) -> bool {
    call.is::<functions::InvokeWithTakeout<functions::help::GetConfig>>()
        && call.query.get(12..16) == Some(&R::CONSTRUCTOR_ID.to_le_bytes()[..])
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::account::InitTakeoutSession>() {
            result(enums::account::Takeout::from(types::account::Takeout { id: 77 }))
        } else if call.is::<functions::channels::ExportMessageLink>() {
            result(enums::ExportedMessageLink::from(types::ExportedMessageLink {
                link: "https://t.me/news/5".into(),
                html: "<blockquote/>".into(),
            }))
        } else if call.is::<functions::channels::GetInactiveChannels>() {
            result(enums::messages::InactiveChats::from(types::messages::InactiveChats {
                dates: vec![11, 12],
                chats: vec![
                    fake_channel(NEWS, NEWS * 7, "News", "news", false),
                    fake_channel(GROUP, GROUP * 7, "Group", "group", true),
                ],
                users: Vec::new(),
            }))
        } else if in_takeout::<functions::channels::GetLeftChannels>(call) {
            result(enums::messages::Chats::from(types::messages::ChatsSlice {
                count: 5,
                chats: vec![fake_channel(GROUP, GROUP * 7, "Group", "group", true)],
            }))
        } else if call.is::<functions::contacts::ExportContactToken>() {
            result(enums::ExportedContactToken::from(types::ExportedContactToken {
                url: "https://t.me/contact/abc".into(),
                expires: 77,
            }))
        } else if call.is::<functions::contacts::ExportNoPaidMessagesToken>() {
            result(enums::ExportedNoPaidMessagesToken::from(
                types::ExportedNoPaidMessagesToken {
                    token: "free".into(),
                    url: "https://t.me/m/free".into(),
                    expires: None,
                },
            ))
        } else if call.is::<functions::contacts::GetLocated>() {
            result(no_updates(vec![
                types::UpdatePeerLocated {
                    peers: vec![
                        types::PeerSelfLocated { expires: 9 }.into(),
                        types::PeerLocated {
                            peer: user_peer(ADA),
                            expires: 8,
                            distance: 120,
                        }
                        .into(),
                    ],
                }
                .into(),
                types::UpdatePeerLocated {
                    peers: vec![types::PeerLocated {
                        peer: channel_peer(GROUP),
                        expires: 7,
                        distance: 300,
                    }
                    .into()],
                }
                .into(),
            ]))
        } else if in_takeout::<functions::contacts::GetSaved>(call) {
            result(vec![enums::SavedContact::from(types::SavedPhoneContact {
                phone: "+1555".into(),
                first_name: "Ada".into(),
                last_name: "L".into(),
                date: 3,
            })])
        } else if call.is::<functions::contacts::GetSponsoredPeers>() {
            let request = functions::contacts::GetSponsoredPeers::from_bytes(&call.query).unwrap();
            if request.q.is_empty() {
                result(enums::contacts::SponsoredPeers::Empty)
            } else {
                result(enums::contacts::SponsoredPeers::from(types::contacts::SponsoredPeers {
                    peers: vec![types::SponsoredPeer {
                        random_id: vec![1, 2],
                        peer: channel_peer(NEWS),
                        sponsor_info: Some("Ad".into()),
                        additional_info: None,
                    }
                    .into()],
                    chats: Vec::new(),
                    users: Vec::new(),
                }))
            }
        } else if call.is::<functions::contacts::GetContactIDs>() {
            result(vec![1i32, 2])
        } else if call.is::<functions::communities::GetPeerLinkRequests>() {
            let request = functions::communities::GetPeerLinkRequests::from_bytes(&call.query).unwrap();
            result(enums::communities::PeerLinkRequests::from(
                types::communities::PeerLinkRequests {
                    total_count: 2,
                    requests: vec![types::CommunityPeerRequest {
                        visible: true,
                        peer: channel_peer(GROUP),
                        requested_by: ADA,
                        date: 4,
                    }
                    .into()],
                    next_offset: Some(if request.offset.is_empty() { "1" } else { "" }.into()),
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::communities::GetParticipantJoinedChats>() {
            result(enums::communities::ParticipantJoinedChats::from(
                types::communities::ParticipantJoinedChats {
                    creator_chat_ids: vec![GROUP],
                    joined_chat_ids: vec![NEWS],
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::communities::GetJoinedCommunities>() {
            result(enums::messages::Chats::from(types::messages::Chats {
                chats: vec![fake_channel(HUB, HUB * 7, "Hub", "hub", true)],
            }))
        } else if call.is::<functions::channels::ConvertToGigagroup>()
            || call.is::<functions::communities::ToggleCommunityCollapsedInDialogs>()
        {
            result(no_updates(Vec::new()))
        } else if call.is::<functions::channels::SetStickers>()
            || call.is::<functions::channels::SetEmojiStickers>()
            || call.is::<functions::channels::ReportSpam>()
            || call.is::<functions::contacts::SetBlocked>()
            || call.is::<functions::contacts::DeleteByPhones>()
            || call.is::<functions::communities::TogglePeerLinkRequestApproval>()
            || call.is::<functions::communities::ToggleAllPeerLinkRequestApproval>()
            || call.is::<functions::communities::TogglePeerLink>()
            || call.is::<functions::communities::ToggleParticipantBanned>()
        {
            result(true)
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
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
        (PeerId::Channel(HUB), PeerKind::Megagroup, HUB),
        (PeerId::Channel(GROUP), PeerKind::Megagroup, GROUP),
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

fn input_channel(id: i64) -> enums::InputChannel {
    types::InputChannel {
        channel_id: id,
        access_hash: id * 7,
    }
    .into()
}

fn input_user_peer(id: i64) -> enums::InputPeer {
    types::InputPeerUser {
        user_id: id,
        access_hash: id * 7,
    }
    .into()
}

#[tokio::test]
async fn channels() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    let link = client.message_link(news, 5, true, false).await.unwrap();
    assert_eq!(link.link, "https://t.me/news/5");
    let asked = &requests::<functions::channels::ExportMessageLink>(&dc)[0];
    assert_eq!((asked.grouped, asked.thread, asked.id), (true, false, 5));
    assert_eq!(asked.channel, input_channel(NEWS));

    let inactive = client.inactive_chats().await.unwrap();
    assert_eq!(
        inactive.iter().map(|chat| chat.last_active).collect::<Vec<_>>(),
        [11, 12]
    );
    let takeout = client.start_takeout(TakeoutScope::default()).await.unwrap();
    assert_eq!(takeout.left_channels(0).await.unwrap().len(), 1);

    let group = PeerId::Channel(GROUP);
    client.convert_to_broadcast_group(group).await.unwrap();
    client
        .set_group_sticker_set(group, Some("https://t.me/addstickers/cats"))
        .await
        .unwrap();
    client.set_group_sticker_set(group, None).await.unwrap();
    client.set_group_emoji_set(group, Some("smiles")).await.unwrap();
    let sets = requests::<functions::channels::SetStickers>(&dc);
    assert_eq!(
        sets[0].stickerset,
        types::InputStickerSetShortName {
            short_name: "cats".into()
        }
        .into()
    );
    assert_eq!(sets[1].stickerset, enums::InputStickerSet::Empty);
    assert_eq!(
        requests::<functions::channels::SetEmojiStickers>(&dc)[0].stickerset,
        types::InputStickerSetShortName {
            short_name: "smiles".into()
        }
        .into()
    );

    client
        .report_member_spam(group, PeerId::User(ADA), &[3, 4])
        .await
        .unwrap();
    let report = &requests::<functions::channels::ReportSpam>(&dc)[0];
    assert_eq!(report.participant, input_user_peer(ADA));
    assert_eq!(report.id, [3, 4]);
}

#[tokio::test]
async fn contacts() {
    let dc = fake().await;
    let client = client(&dc).await;

    let token = client.export_contact_token().await.unwrap();
    assert_eq!((token.token.as_str(), token.expires), ("abc", Some(77)));
    let free = client.export_free_messages_token(true, false).await.unwrap();
    assert_eq!((free.token.as_str(), free.expires), ("free", None));
    let asked = &requests::<functions::contacts::ExportNoPaidMessagesToken>(&dc)[0];
    assert!(asked.temporary && !asked.revoke);

    let nearby = client.nearby(1.5, 2.5, Some(60), false).await.unwrap();
    assert_eq!(
        nearby,
        [
            Nearby {
                peer: PeerId::User(ADA),
                distance: 120,
                expires: 8
            },
            Nearby {
                peer: PeerId::Channel(GROUP),
                distance: 300,
                expires: 7
            },
        ]
    );
    assert_eq!(
        requests::<functions::contacts::GetLocated>(&dc)[0].self_expires,
        Some(60)
    );

    let takeout = client.start_takeout(TakeoutScope::default()).await.unwrap();
    let saved = takeout.saved_phone_contacts().await.unwrap();
    assert_eq!((saved[0].phone.as_str(), saved[0].date), ("+1555", 3));
    assert!(client.sponsored_peers("").await.unwrap().is_empty());
    let ads = client.sponsored_peers("cats").await.unwrap();
    assert_eq!(
        (ads[0].peer, ads[0].random_id.clone(), ads[0].sponsor_info.as_deref()),
        (PeerId::Channel(NEWS), vec![1, 2], Some("Ad"))
    );
    assert_eq!(client.contact_ids().await.unwrap(), [1, 2]);

    client
        .set_blocked(&[PeerId::User(ADA), PeerId::Channel(NEWS)], 10, true)
        .await
        .unwrap();
    let blocked = &requests::<functions::contacts::SetBlocked>(&dc)[0];
    assert!(blocked.my_stories_from);
    assert_eq!(blocked.limit, 10);
    assert_eq!(blocked.id.len(), 2);

    client.delete_contacts_by_phone(&["+1555"]).await.unwrap();
    assert_eq!(
        requests::<functions::contacts::DeleteByPhones>(&dc)[0].phones,
        ["+1555"]
    );
}

#[tokio::test]
async fn communities() {
    let dc = fake().await;
    let client = client(&dc).await;
    let hub = PeerId::Channel(HUB);
    let group = PeerId::Channel(GROUP);

    let joined = client.joined_communities().await.unwrap();
    assert_eq!(joined.iter().map(|chat| chat.id).collect::<Vec<_>>(), [hub]);

    let chats = client.member_chats(hub, PeerId::User(ADA)).await.unwrap();
    assert_eq!((chats.created, chats.joined), (vec![GROUP], vec![NEWS]));

    let first = client.link_requests(hub, "", 10).await.unwrap();
    assert_eq!(
        first.requests,
        [LinkRequest {
            peer: group,
            requested_by: ADA,
            date: 4,
            visible: true
        }]
    );
    assert_eq!((first.total, first.next_offset.as_deref()), (2, Some("1")));
    assert_eq!(client.link_requests(hub, "1", 10).await.unwrap().next_offset, None);

    client.answer_link_request(hub, group, true).await.unwrap();
    client.answer_link_request(hub, group, false).await.unwrap();
    let answers = requests::<functions::communities::TogglePeerLinkRequestApproval>(&dc);
    assert_eq!(answers.iter().map(|a| a.reject).collect::<Vec<_>>(), [false, true]);
    assert_eq!(answers[0].community, input_channel(HUB));
    client.answer_all_link_requests(hub, false).await.unwrap();
    assert!(requests::<functions::communities::ToggleAllPeerLinkRequestApproval>(&dc)[0].reject);

    for link in [CommunityLink::Visible, CommunityLink::Hidden, CommunityLink::Deleted] {
        client.set_community_link(hub, group, link).await.unwrap();
    }
    let links = requests::<functions::communities::TogglePeerLink>(&dc);
    assert_eq!(
        links
            .iter()
            .map(|l| (l.visible, l.hidden, l.deleted))
            .collect::<Vec<_>>(),
        [(true, false, false), (false, true, false), (false, false, true)]
    );

    client.ban_from_community(hub, PeerId::User(ADA), true).await.unwrap();
    client.ban_from_community(hub, PeerId::User(ADA), false).await.unwrap();
    let bans = requests::<functions::communities::ToggleParticipantBanned>(&dc);
    assert_eq!(bans.iter().map(|b| b.unban).collect::<Vec<_>>(), [false, true]);

    client.collapse_community(hub, true).await.unwrap();
    assert!(requests::<functions::communities::ToggleCommunityCollapsedInDialogs>(&dc)[0].collapsed);
}
