//! Saved GIFs, effects, screenshot notices, post search, story views and
//! usernames, against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, Reaction};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 6;
const BOT: i64 = 7;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn document(id: i64, attributes: Vec<enums::DocumentAttribute>) -> enums::Document {
    types::Document {
        id,
        access_hash: id * 3,
        file_reference: vec![id as u8],
        date: 1_700_000_000,
        mime_type: "video/mp4".into(),
        size: 1000 + id,
        thumbs: None,
        video_thumbs: None,
        dc_id: 2,
        attributes,
    }
    .into()
}

fn gif(id: i64) -> enums::Document {
    document(
        id,
        vec![
            types::DocumentAttributeAnimated {}.into(),
            types::DocumentAttributeVideo {
                round_message: false,
                supports_streaming: true,
                nosound: true,
                duration: 2.5,
                w: 320,
                h: 240,
                preload_prefix_size: None,
                video_start_ts: None,
                video_codec: None,
            }
            .into(),
        ],
    )
}

fn sticker(id: i64) -> enums::Document {
    document(
        id,
        vec![types::DocumentAttributeSticker {
            mask: false,
            alt: "🎉".into(),
            stickerset: enums::InputStickerSet::Empty,
            mask_coords: None,
        }
        .into()],
    )
}

fn post(id: i32, channel: i64, date: i32) -> enums::Message {
    fake_message(id, types::PeerChannel { channel_id: channel }.into(), date, "#rust")
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::messages::GetSavedGifs>() {
            result(enums::messages::SavedGifs::from(types::messages::SavedGifs {
                hash: 1,
                gifs: vec![gif(1), types::DocumentEmpty { id: 2 }.into(), document(3, Vec::new())],
            }))
        } else if call.is::<functions::messages::SaveGif>()
            || call.is::<functions::stories::TogglePeerStoriesHidden>()
            || call.is::<functions::account::ToggleUsername>()
            || call.is::<functions::bots::ToggleUsername>()
            || call.is::<functions::channels::ToggleUsername>()
            || call.is::<functions::account::ReorderUsernames>()
            || call.is::<functions::bots::ReorderUsernames>()
            || call.is::<functions::channels::ReorderUsernames>()
            || call.is::<functions::channels::DeactivateAllUsernames>()
        {
            result(true)
        } else if call.is::<functions::messages::GetAvailableEffects>() {
            result(enums::messages::AvailableEffects::from(
                types::messages::AvailableEffects {
                    hash: 1,
                    effects: vec![
                        types::AvailableEffect {
                            premium_required: true,
                            id: 50,
                            emoticon: "🎉".into(),
                            static_icon_id: Some(51),
                            effect_sticker_id: 52,
                            effect_animation_id: Some(53),
                        }
                        .into(),
                        types::AvailableEffect {
                            premium_required: false,
                            id: 60,
                            emoticon: "👍".into(),
                            static_icon_id: None,
                            effect_sticker_id: 99,
                            effect_animation_id: None,
                        }
                        .into(),
                    ],
                    documents: vec![sticker(40), sticker(52)],
                },
            ))
        } else if call.is::<functions::messages::SendScreenshotNotification>() {
            let request = functions::messages::SendScreenshotNotification::from_bytes(&call.query).unwrap();
            result(enums::Updates::from(types::Updates {
                updates: vec![
                    types::UpdateMessageID {
                        id: 77,
                        random_id: request.random_id,
                    }
                    .into(),
                    types::UpdateNewMessage {
                        message: fake_message(77, types::PeerUser { user_id: ADA }.into(), 5, ""),
                        pts: 0,
                        pts_count: 0,
                    }
                    .into(),
                ],
                users: Vec::new(),
                chats: Vec::new(),
                date: 5,
                seq: 0,
            }))
        } else if call.is::<functions::channels::SearchPosts>() {
            let request = functions::channels::SearchPosts::from_bytes(&call.query).unwrap();
            // Two pages, then nothing.
            let (messages, next_rate) = match request.offset_rate {
                // A full page, ending in another channel.
                0 => (
                    (0..100)
                        .map(|n| post(200 - n, if n == 99 { 301 } else { NEWS }, 300 - n))
                        .collect(),
                    Some(800),
                ),
                800 => (vec![post(3, NEWS, 30)], None),
                _ => (Vec::new(), None),
            };
            result(enums::messages::Messages::from(types::messages::MessagesSlice {
                inexact: false,
                count: 3,
                next_rate,
                offset_id_offset: None,
                search_flood: None,
                messages,
                topics: Vec::new(),
                chats: vec![
                    fake_channel(NEWS, NEWS * 7, "News", "news", false),
                    fake_channel(301, 301 * 7, "Other", "other", false),
                ],
                users: Vec::new(),
            }))
        } else if call.is::<functions::channels::CheckSearchPostsFlood>() {
            result(enums::SearchPostsFlood::from(types::SearchPostsFlood {
                query_is_free: true,
                total_daily: 10,
                remains: 4,
                wait_till: Some(500),
                stars_amount: 25,
            }))
        } else if call.is::<functions::stories::GetStoriesViews>() {
            result(enums::stories::StoryViews::from(types::stories::StoryViews {
                views: vec![
                    types::StoryViews {
                        has_viewers: true,
                        views_count: 30,
                        forwards_count: Some(2),
                        reactions: Some(vec![types::ReactionCount {
                            chosen_order: None,
                            reaction: types::ReactionEmoji { emoticon: "❤".into() }.into(),
                            count: 4,
                        }
                        .into()]),
                        reactions_count: Some(4),
                        recent_viewers: Some(vec![ADA]),
                    }
                    .into(),
                    types::StoryViews {
                        has_viewers: false,
                        views_count: 1,
                        forwards_count: None,
                        reactions: None,
                        reactions_count: None,
                        recent_viewers: None,
                    }
                    .into(),
                ],
                users: Vec::new(),
            }))
        } else if call.is::<functions::stories::CanSendStory>() {
            result(enums::stories::CanSendStoryCount::from(
                types::stories::CanSendStoryCount { count_remains: 3 },
            ))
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
        known(PeerId::User(BOT), PeerKind::User),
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

fn input_peer(id: PeerId) -> enums::InputPeer {
    match id {
        PeerId::Channel(channel_id) => types::InputPeerChannel {
            channel_id,
            access_hash: channel_id * 7,
        }
        .into(),
        _ => types::InputPeerUser {
            user_id: id.id(),
            access_hash: id.id() * 7,
        }
        .into(),
    }
}

#[tokio::test]
async fn gifs_effects_and_screenshots() {
    let dc = fake().await;
    let client = client(&dc).await;

    let gifs = client.saved_gifs().await.unwrap();
    assert_eq!(gifs.len(), 2, "an empty document is left out");
    let first = &gifs[0];
    assert_eq!(
        (
            first.id,
            first.mime_type.as_str(),
            first.size,
            first.duration,
            first.width,
            first.height
        ),
        (1, "video/mp4", 1001, Some(2.5), Some(320), Some(240))
    );
    assert_eq!((gifs[1].id, gifs[1].duration, gifs[1].width), (3, None, None));
    assert_eq!(
        first.input_document(),
        types::InputDocument {
            id: 1,
            access_hash: 3,
            file_reference: vec![1]
        }
        .into()
    );
    let file_id = first.file_id();
    let parsed = tg_client::FileId::parse(&file_id).unwrap();
    assert_eq!(parsed.to_string(), file_id);

    client.save_gif(first.input_document(), true).await.unwrap();
    client.save_gif(first.input_document(), false).await.unwrap();
    first.save(&client, true).await.unwrap();
    assert_eq!(
        requests::<functions::messages::SaveGif>(&dc)
            .iter()
            .map(|request| request.unsave)
            .collect::<Vec<_>>(),
        [false, true, false]
    );

    let effects = client.message_effects().await.unwrap();
    assert_eq!(
        effects
            .iter()
            .map(|effect| (
                effect.id,
                effect.emoji.as_str(),
                effect.premium_required,
                effect.static_icon_id,
                effect.animation_id
            ))
            .collect::<Vec<_>>(),
        [(50, "🎉", true, Some(51), Some(53)), (60, "👍", false, None, None)]
    );
    assert_eq!(effects[0].sticker.as_ref().map(|sticker| sticker.id), Some(52));
    assert!(effects[1].sticker.is_none(), "not among the documents");

    let notice = client
        .send_screenshot_notification(PeerId::User(ADA), 12)
        .await
        .unwrap();
    assert_eq!(notice.id(), 77);
    let asked = &requests::<functions::messages::SendScreenshotNotification>(&dc)[0];
    assert_eq!(asked.peer, input_peer(PeerId::User(ADA)));
    let enums::InputReplyTo::Message(reply) = &asked.reply_to else {
        panic!("not a reply to a message")
    };
    assert_eq!((reply.reply_to_msg_id, reply.top_msg_id), (12, None));
}

#[tokio::test]
async fn posts_are_searched_across_channels() {
    let dc = fake().await;
    let client = client(&dc).await;

    let mut posts = client.search_hashtag_posts("#rust");
    let mut found = Vec::new();
    while let Some(post) = posts.next().await.unwrap() {
        found.push((post.chat(), post.id()));
    }
    assert_eq!(found.len(), 101);
    assert_eq!(found[0], (Some(PeerId::Channel(NEWS)), 200));
    assert_eq!(found[99], (Some(PeerId::Channel(301)), 101));
    assert_eq!(found[100], (Some(PeerId::Channel(NEWS)), 3));
    let pages = requests::<functions::channels::SearchPosts>(&dc);
    assert_eq!(pages[0].hashtag.as_deref(), Some("rust"), "without its #");
    assert_eq!(pages[0].query, None);
    assert_eq!(
        (pages[0].offset_rate, &pages[0].offset_peer, pages[0].offset_id),
        (0, &enums::InputPeer::Empty, 0)
    );
    // The next page starts after the last post, in its channel.
    assert_eq!(
        (pages[1].offset_rate, &pages[1].offset_peer, pages[1].offset_id),
        (800, &input_peer(PeerId::Channel(301)), 101)
    );

    let mut words = client.search_posts("rust news").limit(1);
    assert!(words.next().await.unwrap().is_some());
    let asked = requests::<functions::channels::SearchPosts>(&dc);
    let last = asked.last().unwrap();
    assert_eq!(
        (last.hashtag.as_deref(), last.query.as_deref(), last.limit),
        (None, Some("rust news"), 1)
    );

    let limits = client.post_search_limits(Some("rust news")).await.unwrap();
    assert_eq!(
        (
            limits.free,
            limits.total_daily,
            limits.remaining,
            limits.wait_until,
            limits.stars
        ),
        (true, 10, 4, Some(500), 25)
    );
    client.post_search_limits(None).await.unwrap();
    let asked = requests::<functions::channels::CheckSearchPostsFlood>(&dc);
    assert_eq!(
        (asked[0].query.as_deref(), asked[1].query.as_deref()),
        (Some("rust news"), None)
    );
}

#[tokio::test]
async fn story_tools_and_usernames() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    let views = client.story_views(news, &[1, 2]).await.unwrap();
    assert_eq!(
        (
            views[0].views,
            views[0].forwards,
            views[0].reactions_count,
            views[0].has_viewers
        ),
        (30, Some(2), Some(4), true)
    );
    assert_eq!(views[0].recent_viewers, [PeerId::User(ADA)]);
    assert_eq!(views[0].reactions.len(), 1);
    assert_eq!(
        (&views[0].reactions[0].reaction, views[0].reactions[0].count),
        (&Reaction::Emoji("❤".into()), 4)
    );
    assert_eq!(
        (views[1].views, views[1].has_viewers, views[1].reactions.len()),
        (1, false, 0)
    );
    assert_eq!(requests::<functions::stories::GetStoriesViews>(&dc)[0].id, [1, 2]);

    client.hide_chat_stories(news, true).await.unwrap();
    client.hide_chat_stories(news, false).await.unwrap();
    let hidden = requests::<functions::stories::TogglePeerStoriesHidden>(&dc);
    assert_eq!(
        hidden
            .iter()
            .map(|request| (request.peer.clone(), request.hidden))
            .collect::<Vec<_>>(),
        [(input_peer(news), true), (input_peer(news), false)]
    );
    assert_eq!(client.can_post_stories(news).await.unwrap(), 3);
    assert_eq!(
        requests::<functions::stories::CanSendStory>(&dc)[0].peer,
        input_peer(news)
    );

    client
        .set_username_active(PeerId::User(ME), "@mine", false)
        .await
        .unwrap();
    client
        .set_username_active(PeerId::User(BOT), "helper", true)
        .await
        .unwrap();
    client.set_username_active(news, "news_extra", true).await.unwrap();
    let mine = &requests::<functions::account::ToggleUsername>(&dc)[0];
    assert_eq!((mine.username.as_str(), mine.active), ("mine", false));
    let bot = &requests::<functions::bots::ToggleUsername>(&dc)[0];
    assert_eq!(
        (bot.username.as_str(), bot.active, &bot.bot),
        (
            "helper",
            true,
            &types::InputUser {
                user_id: BOT,
                access_hash: BOT * 7
            }
            .into()
        )
    );
    let channel = &requests::<functions::channels::ToggleUsername>(&dc)[0];
    assert_eq!(
        (channel.username.as_str(), channel.active, &channel.channel),
        (
            "news_extra",
            true,
            &types::InputChannel {
                channel_id: NEWS,
                access_hash: NEWS * 7
            }
            .into()
        )
    );

    client.reorder_usernames(PeerId::User(ME), &["@b", "a"]).await.unwrap();
    client.reorder_usernames(PeerId::User(BOT), &["c"]).await.unwrap();
    client.reorder_usernames(news, &["d", "e"]).await.unwrap();
    assert_eq!(
        requests::<functions::account::ReorderUsernames>(&dc)[0].order,
        ["b", "a"]
    );
    assert_eq!(requests::<functions::bots::ReorderUsernames>(&dc)[0].order, ["c"]);
    assert_eq!(
        requests::<functions::channels::ReorderUsernames>(&dc)[0].order,
        ["d", "e"]
    );

    client.deactivate_all_usernames(news).await.unwrap();
    assert_eq!(
        requests::<functions::channels::DeactivateAllUsernames>(&dc)[0].channel,
        types::InputChannel {
            channel_id: NEWS,
            access_hash: NEWS * 7
        }
        .into()
    );
}
