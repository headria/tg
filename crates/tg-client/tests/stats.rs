//! Statistics, against fake data centres: the home one sends channel
//! statistics to another.

mod common;

use common::*;
use tg_client::{
    CachedPeer, Client, PeerId, PeerKind, PostInteractions, PublicForward, StatsGraph, StatsValue, TopAdmin, TopPoster,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const NEWS: i64 = 300;
const TALK: i64 = 301;
const TICKET: &[u8] = b"stats ticket";

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn value(current: f64, previous: f64) -> enums::StatsAbsValueAndPrev {
    types::StatsAbsValueAndPrev { current, previous }.into()
}

fn ready(json: &str) -> enums::StatsGraph {
    types::StatsGraph {
        json: types::DataJSON { data: json.into() }.into(),
        zoom_token: Some(format!("zoom-{json}")),
    }
    .into()
}

fn pending(token: &str) -> enums::StatsGraph {
    types::StatsGraphAsync { token: token.into() }.into()
}

fn period() -> enums::StatsDateRangeDays {
    types::StatsDateRangeDays {
        min_date: 100,
        max_date: 200,
    }
    .into()
}

fn channel_stats() -> Vec<Action> {
    result(enums::stats::BroadcastStats::from(types::stats::BroadcastStats {
        period: period(),
        followers: value(1200.0, 1000.0),
        views_per_post: value(300.0, 250.0),
        shares_per_post: value(4.0, 3.0),
        reactions_per_post: value(20.0, 10.0),
        views_per_story: value(50.0, 40.0),
        shares_per_story: value(1.0, 2.0),
        reactions_per_story: value(5.0, 6.0),
        enabled_notifications: types::StatsPercentValue {
            part: 300.0,
            total: 1200.0,
        }
        .into(),
        growth_graph: ready("growth"),
        followers_graph: ready("followers"),
        mute_graph: ready("mute"),
        top_hours_graph: ready("hours"),
        interactions_graph: pending("later"),
        iv_interactions_graph: types::StatsGraphError {
            error: "no data".into(),
        }
        .into(),
        views_by_source_graph: ready("sources"),
        new_followers_by_source_graph: ready("new"),
        languages_graph: ready("languages"),
        reactions_by_emotion_graph: ready("emotions"),
        story_interactions_graph: ready("stories"),
        story_reactions_by_emotion_graph: ready("story emotions"),
        recent_posts_interactions: vec![
            types::PostInteractionCountersMessage {
                msg_id: 7,
                views: 100,
                forwards: 2,
                reactions: 9,
            }
            .into(),
            types::PostInteractionCountersStory {
                story_id: 3,
                views: 40,
                forwards: 1,
                reactions: 4,
            }
            .into(),
        ],
    }))
}

fn group_stats() -> Vec<Action> {
    result(enums::stats::MegagroupStats::from(types::stats::MegagroupStats {
        period: period(),
        members: value(80.0, 70.0),
        messages: value(900.0, 950.0),
        viewers: value(60.0, 55.0),
        posters: value(20.0, 25.0),
        growth_graph: ready("growth"),
        members_graph: ready("members"),
        new_members_by_source_graph: ready("new"),
        languages_graph: ready("languages"),
        messages_graph: ready("messages"),
        actions_graph: ready("actions"),
        top_hours_graph: ready("hours"),
        weekdays_graph: ready("weekdays"),
        top_posters: vec![types::StatsGroupTopPoster {
            user_id: 5,
            messages: 300,
            avg_chars: 42,
        }
        .into()],
        top_admins: vec![types::StatsGroupTopAdmin {
            user_id: 6,
            deleted: 1,
            kicked: 2,
            banned: 3,
        }
        .into()],
        top_inviters: vec![types::StatsGroupTopInviter {
            user_id: 7,
            invitations: 12,
        }
        .into()],
        users: Vec::new(),
    }))
}

fn post_stats() -> enums::StatsGraph {
    ready("views")
}

fn forwards(offset: &str) -> Vec<Action> {
    let (forwards, next): (Vec<enums::PublicForward>, _) = match offset {
        "" => (
            vec![types::PublicForwardMessage {
                message: fake_message(44, types::PeerChannel { channel_id: 900 }.into(), 1, "shared"),
            }
            .into()],
            Some("1".to_owned()),
        ),
        "1" => (
            vec![types::PublicForwardStory {
                peer: types::PeerUser { user_id: 5 }.into(),
                story: types::StoryItemDeleted { id: 1 }.into(),
            }
            .into()],
            Some("2".to_owned()),
        ),
        "2" => (
            vec![types::PublicForwardMessage {
                message: fake_message(45, types::PeerChannel { channel_id: 901 }.into(), 2, "again"),
            }
            .into()],
            Some("3".to_owned()),
        ),
        _ => (Vec::new(), Some("4".to_owned())),
    };
    result(enums::stats::PublicForwards::from(types::stats::PublicForwards {
        count: 2,
        forwards,
        next_offset: next,
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn authorization() -> Vec<u8> {
    let mut out = Vec::new();
    0x2ea2c0d4u32.serialize(&mut out);
    0u32.serialize(&mut out);
    0xd3bc4b7au32.serialize(&mut out);
    ME.serialize(&mut out);
    out
}

async fn fakes() -> (FakeDc, FakeDc) {
    let home = FakeDc::start(2, |call| {
        if call.is::<functions::stats::GetBroadcastStats>()
            || call.is::<functions::stats::GetMessageStats>()
            || call.is::<functions::stats::GetMessagePublicForwards>()
        {
            vec![Action::Error(303, "STATS_MIGRATE_4")]
        } else if call.is::<functions::stats::GetMegagroupStats>() {
            group_stats()
        } else if call.is::<functions::stats::GetStoryStats>() {
            result(enums::stats::StoryStats::from(types::stats::StoryStats {
                views_graph: ready("story views"),
                reactions_by_emotion_graph: pending("story reactions"),
            }))
        } else if call.is::<functions::stats::GetStoryPublicForwards>() {
            let request = functions::stats::GetStoryPublicForwards::from_bytes(&call.query).unwrap();
            forwards(&request.offset)
        } else if call.is::<functions::stats::LoadAsyncGraph>() {
            result(ready("home graph"))
        } else if call.is::<functions::stats::GetPollStats>() {
            vec![Action::Error(400, "MSG_ID_INVALID")]
        } else if call.is::<functions::auth::ExportAuthorization>() {
            result(enums::auth::ExportedAuthorization::from(
                types::auth::ExportedAuthorization {
                    id: 9,
                    bytes: TICKET.to_vec(),
                },
            ))
        } else {
            panic!("an unexpected request on DC 2");
        }
    })
    .await;
    let mut authorized = false;
    let far = FakeDc::start(4, move |call| {
        if call.is::<functions::auth::ImportAuthorization>() {
            authorized = true;
            return vec![Action::Result(authorization())];
        }
        if !authorized {
            return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
        }
        if call.is::<functions::stats::GetBroadcastStats>() {
            channel_stats()
        } else if call.is::<functions::stats::GetMessageStats>() {
            result(enums::stats::MessageStats::from(types::stats::MessageStats {
                views_graph: post_stats(),
                reactions_by_emotion_graph: ready("reactions"),
            }))
        } else if call.is::<functions::stats::LoadAsyncGraph>() {
            let request = functions::stats::LoadAsyncGraph::from_bytes(&call.query).unwrap();
            result(ready(&format!("{} {:?}", request.token, request.x)))
        } else if call.is::<functions::stats::GetMessagePublicForwards>() {
            let request = functions::stats::GetMessagePublicForwards::from_bytes(&call.query).unwrap();
            forwards(&request.offset)
        } else {
            panic!("an unexpected request on DC 4");
        }
    })
    .await;
    (home, far)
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

async fn client(home: &FakeDc, far: &FakeDc) -> Client {
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(ME);
    session.peers = vec![
        known(PeerId::Channel(NEWS), PeerKind::Broadcast),
        known(PeerId::Channel(TALK), PeerKind::Megagroup),
    ];
    Client::connect(config(&[(2, home), (4, far)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn graph(json: &str) -> StatsGraph {
    StatsGraph::Ready {
        json: json.into(),
        zoom_token: Some(format!("zoom-{json}")),
    }
}

#[tokio::test]
async fn channel_stats_come_from_their_data_centre() {
    let (home, far) = fakes().await;
    let client = client(&home, &far).await;
    let news = PeerId::Channel(NEWS);

    let stats = client.channel_stats(news, true).await.unwrap();
    assert_eq!((stats.dc_id, stats.period), (4, (100, 200)));
    assert_eq!(
        stats.followers,
        StatsValue {
            current: 1200.0,
            previous: 1000.0
        }
    );
    assert_eq!(
        [
            stats.views_per_post,
            stats.shares_per_post,
            stats.reactions_per_post,
            stats.views_per_story,
            stats.shares_per_story,
            stats.reactions_per_story
        ]
        .map(|value| (value.current, value.previous)),
        [
            (300.0, 250.0),
            (4.0, 3.0),
            (20.0, 10.0),
            (50.0, 40.0),
            (1.0, 2.0),
            (5.0, 6.0)
        ]
    );
    assert_eq!(stats.notifications_enabled, 25.0);
    assert_eq!(
        [
            &stats.growth_graph,
            &stats.followers_graph,
            &stats.mute_graph,
            &stats.top_hours_graph,
            &stats.views_by_source_graph,
            &stats.new_followers_by_source_graph,
            &stats.languages_graph,
            &stats.reactions_by_emotion_graph,
            &stats.story_interactions_graph,
            &stats.story_reactions_by_emotion_graph,
        ],
        [
            &graph("growth"),
            &graph("followers"),
            &graph("mute"),
            &graph("hours"),
            &graph("sources"),
            &graph("new"),
            &graph("languages"),
            &graph("emotions"),
            &graph("stories"),
            &graph("story emotions"),
        ]
    );
    assert_eq!(stats.interactions_graph, StatsGraph::Pending { token: "later".into() });
    assert_eq!(stats.instant_view_graph, StatsGraph::Error("no data".into()));
    assert_eq!(
        stats.recent_posts,
        [
            PostInteractions {
                id: 7,
                story: false,
                views: 100,
                forwards: 2,
                reactions: 9
            },
            PostInteractions {
                id: 3,
                story: true,
                views: 40,
                forwards: 1,
                reactions: 4
            },
        ]
    );
    let asked = &requests::<functions::stats::GetBroadcastStats>(&far)[0];
    assert!(asked.dark);
    assert_eq!(
        asked.channel,
        types::InputChannel {
            channel_id: NEWS,
            access_hash: NEWS * 7
        }
        .into()
    );

    // Its graphs load where it came from.
    assert_eq!(
        client.load_stats_graph(stats.dc_id, "later", Some(5)).await.unwrap(),
        graph("later Some(5)")
    );
    assert_eq!(
        client.load_stats_graph(2, "here", None).await.unwrap(),
        graph("home graph")
    );
    assert_eq!(requests::<functions::stats::LoadAsyncGraph>(&home)[0].token, "here");

    let post = client.post_stats(news, 7, false).await.unwrap();
    assert_eq!(
        (post.dc_id, &post.views_graph, &post.reactions_by_emotion_graph),
        (4, &graph("views"), &graph("reactions"))
    );
    let asked = &requests::<functions::stats::GetMessageStats>(&far)[0];
    assert_eq!((asked.msg_id, asked.dark), (7, false));

    let mut shares = client.post_public_forwards(news, 7);
    let mut all = Vec::new();
    while let Some(forward) = shares.next().await.unwrap() {
        all.push(forward);
    }
    // The story was deleted since.
    let [PublicForward::Message(first), PublicForward::Message(second)] = &all[..] else {
        panic!("not two messages: {all:?}")
    };
    assert_eq!((first.id(), first.text()), (44, "shared"));
    assert_eq!((second.id(), second.text()), (45, "again"));
    assert!(shares.next().await.unwrap().is_none());
    assert!(shares.next().await.unwrap().is_none());
    let pages = requests::<functions::stats::GetMessagePublicForwards>(&far);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset.as_str(), page.msg_id, page.limit))
            .collect::<Vec<_>>(),
        [("", 7, 100), ("1", 7, 100), ("2", 7, 100), ("3", 7, 100)]
    );

    // Other errors stay errors.
    assert!(client.post_stats(PeerId::User(5), 1, false).await.is_err());
}

#[tokio::test]
async fn group_and_story_stats_are_read_here() {
    let (home, far) = fakes().await;
    let client = client(&home, &far).await;
    let talk = PeerId::Channel(TALK);

    let stats = client.group_stats(talk, false).await.unwrap();
    assert_eq!((stats.dc_id, stats.period), (2, (100, 200)));
    assert_eq!(
        [stats.members, stats.messages, stats.viewers, stats.posters].map(|value| (value.current, value.previous)),
        [(80.0, 70.0), (900.0, 950.0), (60.0, 55.0), (20.0, 25.0)]
    );
    assert_eq!(
        [
            &stats.growth_graph,
            &stats.members_graph,
            &stats.new_members_by_source_graph,
            &stats.languages_graph,
            &stats.messages_graph,
            &stats.actions_graph,
            &stats.top_hours_graph,
            &stats.weekdays_graph,
        ],
        [
            &graph("growth"),
            &graph("members"),
            &graph("new"),
            &graph("languages"),
            &graph("messages"),
            &graph("actions"),
            &graph("hours"),
            &graph("weekdays"),
        ]
    );
    assert_eq!(
        stats.top_posters,
        [TopPoster {
            user: PeerId::User(5),
            messages: 300,
            average_chars: 42
        }]
    );
    assert_eq!(
        stats.top_admins,
        [TopAdmin {
            user: PeerId::User(6),
            deleted: 1,
            kicked: 2,
            banned: 3
        }]
    );
    assert_eq!(stats.top_inviters, [(PeerId::User(7), 12)]);
    assert!(!requests::<functions::stats::GetMegagroupStats>(&home)[0].dark);

    let story = client.story_stats(PeerId::Channel(NEWS), 3, true).await.unwrap();
    assert_eq!((story.dc_id, &story.views_graph), (2, &graph("story views")));
    assert_eq!(
        story.reactions_by_emotion_graph,
        StatsGraph::Pending {
            token: "story reactions".into()
        }
    );
    let asked = &requests::<functions::stats::GetStoryStats>(&home)[0];
    assert_eq!((asked.id, asked.dark), (3, true));

    let mut shares = client.story_public_forwards(PeerId::Channel(NEWS), 3).limit(1);
    assert!(matches!(shares.next().await.unwrap(), Some(PublicForward::Message(_))));
    assert!(shares.next().await.unwrap().is_none());
    let asked = &requests::<functions::stats::GetStoryPublicForwards>(&home)[0];
    assert_eq!((asked.id, asked.limit), (3, 1));
    assert!(far.calls().is_empty());
}
