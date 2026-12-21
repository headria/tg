//! Scheduled messages, discussions, mentions, counts, translation, web
//! apps, albums and the admin log, against a fake data centre.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::{CachedPeer, Client, PeerId, PeerKind, WebAppOptions};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const BOT: i64 = 9;
const NEWS: i64 = 300;
const TALK: i64 = 301;
/// How many admin log events the fake has.
const EVENTS: i64 = 130;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn user(id: i64) -> enums::Peer {
    types::PeerUser { user_id: id }.into()
}

fn channel(id: i64) -> enums::Peer {
    types::PeerChannel { channel_id: id }.into()
}

fn message(id: i32, peer: enums::Peer, grouped_id: Option<i64>) -> enums::Message {
    let enums::Message::Message(mut message) = fake_message(id, peer, 1_700_000_000 + id, &format!("m{id}")) else {
        unreachable!()
    };
    message.grouped_id = grouped_id;
    message.into()
}

fn messages(list: Vec<enums::Message>) -> Vec<Action> {
    result(enums::messages::Messages::from(types::messages::Messages {
        messages: list,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn slice(count: i32, list: Vec<enums::Message>) -> Vec<Action> {
    result(enums::messages::Messages::from(types::messages::MessagesSlice {
        inexact: false,
        count,
        next_rate: None,
        offset_id_offset: None,
        search_flood: None,
        messages: list,
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn affected(offset: i32) -> Vec<Action> {
    result(enums::messages::AffectedHistory::from(
        types::messages::AffectedHistory {
            pts: 10,
            pts_count: 1,
            offset,
        },
    ))
}

fn no_updates() -> Vec<Action> {
    result(enums::Updates::from(types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
    }))
}

fn text(body: &str) -> enums::TextWithEntities {
    types::TextWithEntities {
        text: body.into(),
        entities: Vec::new(),
    }
    .into()
}

fn web_app(url: &str) -> Vec<Action> {
    result(enums::WebViewResult::from(types::WebViewResultUrl {
        fullsize: false,
        fullscreen: false,
        same_origin: false,
        query_id: Some(77),
        url: url.into(),
    }))
}

fn event(id: i64) -> enums::ChannelAdminLogEvent {
    types::ChannelAdminLogEvent {
        id,
        date: 1_700_000_000,
        user_id: ADA,
        action: types::ChannelAdminLogEventActionChangeTitle {
            prev_value: "old".into(),
            new_value: "new".into(),
        }
        .into(),
    }
    .into()
}

async fn fake() -> FakeDc {
    // Each chat's read and delete requests answer "more to do" once.
    let pending = Arc::new(Mutex::new(std::collections::HashSet::<u32>::new()));
    FakeDc::start(2, move |call| {
        let once = |id: u32| {
            if pending.lock().unwrap().insert(id) {
                affected(5)
            } else {
                affected(0)
            }
        };
        if call.is::<functions::messages::GetScheduledHistory>() {
            messages(vec![message(1, user(ADA), None), message(2, user(ADA), None)])
        } else if call.is::<functions::messages::SendScheduledMessages>()
            || call.is::<functions::messages::DeleteScheduledMessages>()
            || call.is::<functions::channels::DeleteHistory>()
            || call.is::<functions::messages::SendPaidReaction>()
        {
            no_updates()
        } else if call.is::<functions::messages::GetDiscussionMessage>() {
            result(enums::messages::DiscussionMessage::from(
                types::messages::DiscussionMessage {
                    messages: vec![
                        types::MessageEmpty { id: 0, peer_id: None }.into(),
                        message(40, channel(TALK), None),
                    ],
                    max_id: Some(45),
                    read_inbox_max_id: Some(43),
                    read_outbox_max_id: None,
                    unread_count: 2,
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::messages::ReadDiscussion>() {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::messages::ReadMentions>() {
            once(functions::messages::ReadMentions::CONSTRUCTOR_ID)
        } else if call.is::<functions::messages::ReadReactions>() {
            once(functions::messages::ReadReactions::CONSTRUCTOR_ID)
        } else if call.is::<functions::messages::DeleteHistory>() {
            once(functions::messages::DeleteHistory::CONSTRUCTOR_ID)
        } else if call.is::<functions::messages::GetMessagesViews>() {
            let replies: enums::MessageReplies = types::MessageReplies {
                comments: true,
                replies: 3,
                replies_pts: 1,
                recent_repliers: None,
                channel_id: Some(TALK),
                max_id: None,
                read_max_id: None,
            }
            .into();
            result(enums::messages::MessageViews::from(types::messages::MessageViews {
                views: vec![
                    types::MessageViews {
                        views: Some(100),
                        forwards: Some(4),
                        replies: Some(replies),
                    }
                    .into(),
                    types::MessageViews {
                        views: None,
                        forwards: None,
                        replies: None,
                    }
                    .into(),
                ],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::messages::GetHistory>() {
            let request = functions::messages::GetHistory::from_bytes(&call.query).unwrap();
            match request.peer {
                enums::InputPeer::Channel(_) => {
                    result(enums::messages::Messages::from(types::messages::ChannelMessages {
                        inexact: false,
                        pts: 1,
                        count: 1234,
                        offset_id_offset: None,
                        messages: vec![message(1, channel(NEWS), None)],
                        topics: Vec::new(),
                        chats: Vec::new(),
                        users: Vec::new(),
                    }))
                }
                enums::InputPeer::User(_) => slice(57, vec![message(1, user(ADA), None)]),
                _ => messages(vec![message(1, user(ME), None)]),
            }
        } else if call.is::<functions::messages::GetSearchCounters>() {
            let request = functions::messages::GetSearchCounters::from_bytes(&call.query).unwrap();
            let counters: Vec<enums::messages::SearchCounter> = request
                .filters
                .into_iter()
                .enumerate()
                .map(|(n, filter)| {
                    types::messages::SearchCounter {
                        inexact: false,
                        filter,
                        count: 10 * (n as i32 + 1),
                    }
                    .into()
                })
                .collect();
            result(counters)
        } else if call.is::<functions::messages::TranslateText>() {
            let request = functions::messages::TranslateText::from_bytes(&call.query).unwrap();
            let count = request
                .text
                .map_or_else(|| request.id.unwrap().len(), |text| text.len());
            result(enums::messages::TranslatedText::from(
                types::messages::TranslateResult {
                    result: (0..count).map(|n| text(&format!("hello {n}"))).collect(),
                },
            ))
        } else if call.is::<functions::messages::RequestWebView>() {
            web_app("https://app.example/chat")
        } else if call.is::<functions::messages::RequestSimpleWebView>() {
            web_app("https://app.example/simple")
        } else if call.is::<functions::messages::RequestMainWebView>() {
            web_app("https://app.example/main")
        } else if call.is::<functions::messages::RequestAppWebView>() {
            web_app("https://app.example/named")
        } else if call.is::<functions::channels::GetAdminLog>() {
            let request = functions::channels::GetAdminLog::from_bytes(&call.query).unwrap();
            let newest = if request.max_id == 0 {
                EVENTS
            } else {
                request.max_id - 1
            };
            result(enums::channels::AdminLogResults::from(
                types::channels::AdminLogResults {
                    events: (1..=newest).rev().take(request.limit as usize).map(event).collect(),
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::messages::GetReplies>() {
            let request = functions::messages::GetReplies::from_bytes(&call.query).unwrap();
            assert_eq!(request.msg_id, 40);
            messages(vec![message(42, channel(TALK), None), message(41, channel(TALK), None)])
        } else if call.is::<functions::messages::GetUnreadMentions>() {
            messages(vec![message(7, channel(TALK), None)])
        } else if call.is::<functions::messages::GetMessages>() {
            let request = functions::messages::GetMessages::from_bytes(&call.query).unwrap();
            let found = request
                .id
                .iter()
                .map(|id| {
                    let enums::InputMessage::ID(id) = id else {
                        panic!("not by id")
                    };
                    match id.id {
                        // An album of three, between messages of their own.
                        19..=21 => message(id.id, user(ADA), Some(555)),
                        25 => message(25, user(ADA), None),
                        id => types::MessageEmpty { id, peer_id: None }.into(),
                    }
                })
                .collect();
            messages(found)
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
    client_with(config(&[(2, dc)])).await
}

async fn client_with(config: tg_client::Config) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![
        known(PeerId::Channel(NEWS), PeerKind::Broadcast),
        known(PeerId::Channel(TALK), PeerKind::Megagroup),
        known(PeerId::User(ADA), PeerKind::User),
        known(PeerId::User(BOT), PeerKind::Bot),
    ];
    Client::connect(config, session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

#[tokio::test]
async fn scheduled_messages_discussions_and_threads() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);
    let news = PeerId::Channel(NEWS);
    let talk = PeerId::Channel(TALK);

    let scheduled = client.scheduled_messages(ada).await.unwrap();
    assert_eq!(scheduled.iter().map(|m| m.id()).collect::<Vec<_>>(), [1, 2]);
    client.send_scheduled_now(ada, &[1]).await.unwrap();
    client.delete_scheduled_messages(ada, &[2]).await.unwrap();
    assert_eq!(requests::<functions::messages::SendScheduledMessages>(&dc)[0].id, [1]);
    assert_eq!(requests::<functions::messages::DeleteScheduledMessages>(&dc)[0].id, [2]);

    let discussion = client.discussion(news, 12).await.unwrap();
    assert_eq!(discussion.messages.len(), 1, "empty messages are left out");
    assert_eq!(discussion.chat(), Some(talk));
    assert_eq!(
        (
            discussion.max_id,
            discussion.read_inbox_max_id,
            discussion.read_outbox_max_id,
            discussion.unread_count
        ),
        (Some(45), Some(43), None, 2)
    );
    assert_eq!(requests::<functions::messages::GetDiscussionMessage>(&dc)[0].msg_id, 12);
    client.read_discussion(talk, 40, 45).await.unwrap();
    let read = &requests::<functions::messages::ReadDiscussion>(&dc)[0];
    assert_eq!((read.msg_id, read.read_max_id), (40, 45));

    let mut replies = client.replies(talk, 40);
    let mut ids = Vec::new();
    while let Some(reply) = replies.next().await.unwrap() {
        ids.push(reply.id());
    }
    assert_eq!(ids, [42, 41]);
    let mut mentions = client.unread_mentions(talk, Some(3));
    assert_eq!(mentions.next().await.unwrap().map(|m| m.id()), Some(7));
    assert_eq!(
        requests::<functions::messages::GetUnreadMentions>(&dc)[0].top_msg_id,
        Some(3)
    );

    let album = client.media_group(ada, 20).await.unwrap();
    assert_eq!(album.iter().map(|m| m.id()).collect::<Vec<_>>(), [19, 20, 21]);
    let alone = client.media_group(ada, 25).await.unwrap();
    assert_eq!(alone.iter().map(|m| m.id()).collect::<Vec<_>>(), [25]);
    assert!(client.media_group(ada, 30).await.is_err());
    let asked = requests::<functions::messages::GetMessages>(&dc);
    assert_eq!(asked[0].id.len(), 19, "nine on each side");
    assert_eq!(asked[2].id.len(), 19);
    let near_start = client.media_group(ada, 3).await;
    assert!(near_start.is_err());
    assert_eq!(
        requests::<functions::messages::GetMessages>(&dc)[3].id.len(),
        12,
        "no ids below 1"
    );
}

#[tokio::test]
async fn reads_deletions_views_and_counts() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);
    let news = PeerId::Channel(NEWS);
    let talk = PeerId::Channel(TALK);

    client.read_mentions(talk, Some(3)).await.unwrap();
    client.read_reactions(ada, None).await.unwrap();
    client.delete_history(ada, true, false).await.unwrap();
    client.delete_history(news, true, false).await.unwrap();
    let mentions = requests::<functions::messages::ReadMentions>(&dc);
    assert_eq!(mentions.len(), 2, "asked again while more was left");
    assert_eq!(mentions[1].top_msg_id, Some(3));
    assert_eq!(requests::<functions::messages::ReadReactions>(&dc).len(), 2);
    let deleted = requests::<functions::messages::DeleteHistory>(&dc);
    assert_eq!(deleted.len(), 2);
    assert!(deleted[0].revoke && !deleted[0].just_clear);
    let channel = &requests::<functions::channels::DeleteHistory>(&dc)[0];
    assert!(channel.for_everyone);

    let views = client.message_views(news, &[12, 13], true).await.unwrap();
    assert_eq!(
        (views[0].views, views[0].forwards, views[0].replies),
        (Some(100), Some(4), Some(3))
    );
    assert_eq!(views[1], tg_client::MessageViews::default());
    assert!(requests::<functions::messages::GetMessagesViews>(&dc)[0].increment);

    assert_eq!(client.message_count(news).await.unwrap(), 1234);
    assert_eq!(client.message_count(ada).await.unwrap(), 57);
    assert_eq!(client.message_count(PeerId::User(ME)).await.unwrap(), 1);
    assert!(requests::<functions::messages::GetHistory>(&dc)
        .iter()
        .all(|request| request.limit == 1));

    let counts = client
        .search_counts(
            talk,
            &[
                enums::MessagesFilter::InputMessagesFilterPhotos,
                enums::MessagesFilter::InputMessagesFilterUrl,
            ],
        )
        .await
        .unwrap();
    assert_eq!(counts, [10, 20]);
}

#[tokio::test]
async fn translation_reactions_and_web_apps() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);
    let news = PeerId::Channel(NEWS);
    let bot = PeerId::User(BOT);

    let texts = vec![("hola".to_owned(), Vec::new()), ("adiós".to_owned(), Vec::new())];
    let translated = client.translate(&texts, "en").await.unwrap();
    assert_eq!(translated[1].0, "hello 1");
    let asked = &requests::<functions::messages::TranslateText>(&dc)[0];
    assert_eq!((asked.to_lang.as_str(), asked.peer.as_ref()), ("en", None));
    assert_eq!(asked.text.as_ref().map(Vec::len), Some(2));
    let translated = client.translate_messages(news, &[12], "de").await.unwrap();
    assert_eq!(translated, [("hello 0".to_owned(), Vec::new())]);
    let asked = &requests::<functions::messages::TranslateText>(&dc)[1];
    assert_eq!((asked.id.as_deref(), asked.text.as_ref()), (Some(&[12][..]), None));

    client.send_paid_reaction(news, 12, 5, true).await.unwrap();
    client.send_paid_reaction(news, 12, 1, false).await.unwrap();
    let paid = requests::<functions::messages::SendPaidReaction>(&dc);
    assert_eq!((paid[0].msg_id, paid[0].count), (12, 5));
    assert_eq!(paid[0].private, Some(enums::PaidReactionPrivacy::Anonymous));
    assert_eq!(paid[1].private, Some(enums::PaidReactionPrivacy::Default));
    assert_ne!(paid[0].random_id, paid[1].random_id);

    let options = WebAppOptions {
        url: Some("https://app.example/button".into()),
        start_param: Some("go".into()),
        theme_params: Some(r#"{"bg_color":"white"}"#.into()),
    };
    let app = client.web_app(bot, ada, options.clone()).await.unwrap();
    assert_eq!((app.url.as_str(), app.query_id), ("https://app.example/chat", Some(77)));
    client.web_app(bot, ada, WebAppOptions::default()).await.unwrap();
    let asked = requests::<functions::messages::RequestWebView>(&dc);
    assert_eq!(asked[0].url, options.url);
    assert_eq!(asked[0].start_param.as_deref(), Some("go"));
    assert!(!asked[0].from_bot_menu && asked[1].from_bot_menu);
    assert_eq!(asked[0].platform, "android");
    let Some(enums::DataJSON::DataJSON(theme)) = &asked[0].theme_params else {
        panic!("no theme");
    };
    assert_eq!(theme.data, r#"{"bg_color":"white"}"#);
    assert_eq!(asked[1].theme_params, None);

    let simple = client.simple_web_app(bot, WebAppOptions::default()).await.unwrap();
    assert_eq!(simple.url, "https://app.example/simple");
    client.simple_web_app(bot, options.clone()).await.unwrap();
    let asked = requests::<functions::messages::RequestSimpleWebView>(&dc);
    assert!(asked[0].from_side_menu && !asked[1].from_side_menu);
    assert_eq!(asked[1].url, options.url);
    let main = client.main_web_app(bot, ada, options.clone()).await.unwrap();
    assert_eq!(main.url, "https://app.example/main");
    assert_eq!(
        requests::<functions::messages::RequestMainWebView>(&dc)[0]
            .start_param
            .as_deref(),
        Some("go")
    );
    let named = client.named_web_app(bot, "shop", ada, true, options).await.unwrap();
    assert_eq!(named.url, "https://app.example/named");
    let asked = &requests::<functions::messages::RequestAppWebView>(&dc)[0];
    assert!(asked.write_allowed);
    let enums::InputBotApp::ShortName(app) = &asked.app else {
        panic!("not by name");
    };
    assert_eq!(app.short_name, "shop");
}

#[tokio::test]
async fn the_admin_log_is_read_page_by_page() {
    let dc = fake().await;
    let client = client(&dc).await;
    let talk = PeerId::Channel(TALK);

    let mut log = client.admin_log(talk);
    let mut ids = Vec::new();
    while let Some(event) = log.next().await.unwrap() {
        if ids.is_empty() {
            assert_eq!(event.user, PeerId::User(ADA));
            assert!(matches!(
                event.action,
                enums::ChannelAdminLogEventAction::ChangeTitle(_)
            ));
        }
        ids.push(event.id);
    }
    assert_eq!(ids, (1..=EVENTS).rev().collect::<Vec<_>>());
    let pages = requests::<functions::channels::GetAdminLog>(&dc);
    assert_eq!(
        pages.iter().map(|page| (page.max_id, page.limit)).collect::<Vec<_>>(),
        [(0, 100), (31, 100)]
    );

    let filter = types::ChannelAdminLogEventsFilter {
        join: true,
        leave: false,
        invite: false,
        ban: false,
        unban: false,
        kick: false,
        unkick: false,
        promote: false,
        demote: false,
        info: true,
        settings: false,
        pinned: false,
        edit: false,
        delete: false,
        group_call: false,
        invites: false,
        send: false,
        forums: false,
        sub_extend: false,
        edit_rank: false,
    };
    let mut some = client
        .admin_log(talk)
        .query("title")
        .filter(filter.clone())
        .admins(vec![PeerId::User(ADA)])
        .limit(3);
    let mut count = 0;
    while some.next().await.unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, 3);
    let asked = &requests::<functions::channels::GetAdminLog>(&dc)[2];
    assert_eq!((asked.q.as_str(), asked.limit), ("title", 3));
    assert_eq!(asked.events_filter, Some(filter.into()));
    assert_eq!(asked.admins.as_ref().map(Vec::len), Some(1));
    assert!(
        client.admin_log(PeerId::User(ADA)).next().await.is_err(),
        "only for channels"
    );
}

#[tokio::test]
async fn web_apps_open_for_the_configured_platform() {
    let dc = fake().await;
    let mut config = config(&[(2, &dc)]);
    config.platform = "tdesktop".into();
    let client = client_with(config).await;
    let (bot, ada) = (PeerId::User(BOT), PeerId::User(ADA));
    client.web_app(bot, ada, WebAppOptions::default()).await.unwrap();
    client.simple_web_app(bot, WebAppOptions::default()).await.unwrap();
    client.main_web_app(bot, ada, WebAppOptions::default()).await.unwrap();
    client
        .named_web_app(bot, "shop", ada, false, WebAppOptions::default())
        .await
        .unwrap();
    assert_eq!(
        requests::<functions::messages::RequestWebView>(&dc)[0].platform,
        "tdesktop"
    );
    assert_eq!(
        requests::<functions::messages::RequestSimpleWebView>(&dc)[0].platform,
        "tdesktop"
    );
    assert_eq!(
        requests::<functions::messages::RequestMainWebView>(&dc)[0].platform,
        "tdesktop"
    );
    assert_eq!(
        requests::<functions::messages::RequestAppWebView>(&dc)[0].platform,
        "tdesktop"
    );
}
