//! The newsfeed, "For You" and sponsored messages, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    AdReportResult, CachedPeer, Client, FeedItem, FeedPosition, FeedSettings, HiddenChannel, InterestCategory, PeerId,
    PeerKind,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const NEWS: i64 = 300;
/// How many posts the fake's feed holds.
const POSTS: i32 = 150;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn news() -> enums::Peer {
    types::PeerChannel { channel_id: NEWS }.into()
}

fn settings() -> enums::FeedSettings {
    types::FeedSettings {
        exclude_archive: true,
        open_added: false,
        expanded_view: true,
        filter_ids: vec![2, 3],
        for_you_translate_to_lang: Some("en".into()),
        for_you_do_not_translate_langs: Some(vec!["de".into()]),
    }
    .into()
}

/// Post n has id n and date n: the newest has the highest.
fn post(id: i32) -> enums::Message {
    fake_message(id, news(), id, &format!("post {id}"))
}

fn position(id: i32) -> enums::FeedPosition {
    types::FeedPosition {
        date: id,
        peer: news(),
        id,
    }
    .into()
}

fn sponsored() -> enums::messages::SponsoredMessages {
    types::messages::SponsoredMessages {
        posts_between: Some(10),
        start_delay: None,
        between_delay: None,
        first_after_posts: Some(3),
        messages: vec![types::SponsoredMessage {
            recommended: true,
            can_report: true,
            random_id: vec![1, 2],
            url: "https://t.me/shop".into(),
            title: "Shop".into(),
            message: "Buy now".into(),
            entities: Some(vec![types::MessageEntityBold { offset: 0, length: 3 }.into()]),
            photo: None,
            media: None,
            color: None,
            button_text: "Open".into(),
            sponsor_info: Some("Shop Ltd".into()),
            additional_info: None,
            min_display_duration: Some(5),
            max_display_duration: Some(30),
        }
        .into()],
        chats: Vec::new(),
        users: Vec::new(),
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::feed::GetFeed>() {
            let request = functions::feed::GetFeed::from_bytes(&call.query).unwrap();
            if request.filter_id == 9 {
                return result(enums::feed::FeedMessages::from(types::feed::FeedMessagesNotModified {
                    settings: settings(),
                }));
            }
            let below = match &request.offset_position {
                Some(enums::FeedPosition::FeedPosition(position)) => position.id,
                None => POSTS + 1,
            };
            let messages = (1..below).rev().take(request.limit as usize).map(post).collect();
            result(enums::feed::FeedMessages::from(types::feed::FeedMessages {
                settings: settings(),
                max_position: None,
                min_position: None,
                read_max_position: Some(position(140)),
                messages,
                chats: vec![fake_channel(NEWS, NEWS * 7, "News", "news", false)],
                users: Vec::new(),
            }))
        } else if call.is::<functions::feed::GetForYou>() {
            result(enums::feed::ForYouFeed::from(types::feed::ForYouFeed {
                items: vec![
                    types::FeedItemMessage { message: post(5) }.into(),
                    types::FeedItemMessageGroup {
                        messages: vec![post(6), post(7)],
                    }
                    .into(),
                    enums::FeedItem::InterestCategories,
                ],
                chats: Vec::new(),
                users: Vec::new(),
                recommendation_id: Some(99),
            }))
        } else if call.is::<functions::feed::GetInterestCategories>() {
            result(enums::feed::InterestCategories::from(types::feed::InterestCategories {
                categories: vec![
                    types::feed::InterestCategory {
                        id: 1,
                        title: "Science".into(),
                        emoji: Some("🔬".into()),
                        emoji_document_id: None,
                    }
                    .into(),
                    types::feed::InterestCategory {
                        id: 2,
                        title: "Sport".into(),
                        emoji: None,
                        emoji_document_id: Some(77),
                    }
                    .into(),
                ],
                selected: vec![2],
            }))
        } else if call.is::<functions::feed::GetSettings>()
            || call.is::<functions::feed::SetSelectedTab>()
            || call.is::<functions::feed::SetExpandedView>()
            || call.is::<functions::feed::SetForYouSettings>()
        {
            result(settings())
        } else if call.is::<functions::feed::TranslatePosts>() {
            result(enums::messages::TranslatedText::from(
                types::messages::TranslateResult {
                    result: vec![types::TextWithEntities {
                        text: "Nachricht".into(),
                        entities: Vec::new(),
                    }
                    .into()],
                },
            ))
        } else if call.is::<functions::feed::GetHiddenChannels>() {
            let request = functions::feed::GetHiddenChannels::from_bytes(&call.query).unwrap();
            let (items, next) = match request.offset.as_str() {
                // A page with no next is the last, though it has channels.
                "" if request.query.is_none() => (vec![(302, 12)], ""),
                "" => (vec![(NEWS, 10)], "p2"),
                "p2" => (vec![(301, 11)], "p3"),
                _ => (Vec::new(), "p4"),
            };
            result(enums::feed::HiddenChannels::from(types::feed::HiddenChannels {
                count: 2,
                items: items
                    .into_iter()
                    .map(|(channel_id, hidden_at)| {
                        types::feed::HiddenChannel {
                            peer: types::PeerChannel { channel_id }.into(),
                            hidden_at,
                        }
                        .into()
                    })
                    .collect(),
                chats: Vec::new(),
                users: Vec::new(),
                next_offset: next.into(),
            }))
        } else if call.is::<functions::feed::GetSponsoredMessages>()
            || call.is::<functions::messages::GetSponsoredMessages>()
        {
            result(sponsored())
        } else if call.is::<functions::messages::ReportSponsoredMessage>() {
            let request = functions::messages::ReportSponsoredMessage::from_bytes(&call.query).unwrap();
            match request.option.as_slice() {
                [] => result(enums::channels::SponsoredMessageReportResult::from(
                    types::channels::SponsoredMessageReportResultChooseOption {
                        title: "Why?".into(),
                        options: vec![types::SponsoredMessageReportOption {
                            text: "Spam".into(),
                            option: vec![7],
                        }
                        .into()],
                    },
                )),
                [7] => result(enums::channels::SponsoredMessageReportResult::Reported),
                _ => result(enums::channels::SponsoredMessageReportResult::AdsHidden),
            }
        } else if call.is::<functions::feed::ReadFeed>() || call.is::<functions::channels::RestrictSponsoredMessages>()
        {
            result(enums::Updates::from(types::Updates {
                updates: Vec::new(),
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else if call.is::<functions::feed::SetInterestCategories>()
            || call.is::<functions::feed::LikePost>()
            || call.is::<functions::feed::DislikePost>()
            || call.is::<functions::feed::SetChannelHidden>()
            || call.is::<functions::messages::ReportFeedEvents>()
            || call.is::<functions::messages::ViewSponsoredMessage>()
            || call.is::<functions::messages::ClickSponsoredMessage>()
            || call.is::<functions::account::ToggleSponsoredMessages>()
        {
            result(true)
        } else {
            panic!("an unexpected request");
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![CachedPeer {
        id: PeerId::Channel(NEWS),
        kind: PeerKind::Broadcast,
        access_hash: Some(NEWS * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn input_news() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: NEWS,
        access_hash: NEWS * 7,
    }
    .into()
}

fn at(id: i32) -> FeedPosition {
    FeedPosition {
        date: id,
        chat: PeerId::Channel(NEWS),
        message_id: id,
    }
}

fn the_settings() -> FeedSettings {
    FeedSettings {
        exclude_archive: true,
        open_added: false,
        expanded_view: true,
        folders: vec![2, 3],
        translate_to: Some("en".into()),
        do_not_translate: vec!["de".into()],
    }
}

#[tokio::test]
async fn the_feed_is_read_page_by_page() {
    let dc = fake().await;
    let client = client(&dc).await;

    let mut feed = client.newsfeed(2);
    assert_eq!(feed.settings(), None);
    let mut ids = Vec::new();
    while let Some(post) = feed.next().await.unwrap() {
        ids.push(post.id());
    }
    assert_eq!(ids, (1..=POSTS).rev().collect::<Vec<_>>());
    assert_eq!(feed.settings(), Some(&the_settings()));
    assert_eq!(feed.read_max_position(), Some(at(140)));
    let pages = requests::<functions::feed::GetFeed>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.filter_id, page.offset_position.clone(), page.limit))
            .collect::<Vec<_>>(),
        [(2, None, 100), (2, Some(position(51)), 100)]
    );

    let mut few = client.newsfeed(0).offset(at(10)).limit(3);
    let mut ids = Vec::new();
    while let Some(post) = few.next().await.unwrap() {
        ids.push(post.id());
    }
    assert_eq!(ids, [9, 8, 7]);
    let asked = &requests::<functions::feed::GetFeed>(&dc)[2];
    assert_eq!((asked.offset_position.clone(), asked.limit), (Some(position(10)), 3));

    let mut many = client.newsfeed(0).limit(150);
    assert!(many.next().await.unwrap().is_some());
    assert_eq!(requests::<functions::feed::GetFeed>(&dc)[3].limit, 100);

    // Nothing new: the settings still come.
    let mut unchanged = client.newsfeed(9);
    assert!(unchanged.next().await.unwrap().is_none());
    assert!(unchanged.next().await.unwrap().is_none());
    assert_eq!(unchanged.settings(), Some(&the_settings()));
    assert_eq!(requests::<functions::feed::GetFeed>(&dc).len(), 5);

    client.read_newsfeed(2, at(150)).await.unwrap();
    let read = &requests::<functions::feed::ReadFeed>(&dc)[0];
    assert_eq!((read.filter_id, &read.max_position), (2, &position(150)));
}

#[tokio::test]
async fn for_you_and_its_settings() {
    let dc = fake().await;
    let client = client(&dc).await;
    let channel = PeerId::Channel(NEWS);

    let for_you = client.for_you(Some("rust"), 20, true).await.unwrap();
    assert_eq!(for_you.recommendation_id, Some(99));
    let [FeedItem::Post(single), FeedItem::Group(group), FeedItem::InterestCategories] = for_you.items.as_slice()
    else {
        panic!("not the items: {:?}", for_you.items);
    };
    assert_eq!(single.id(), 5);
    assert_eq!(group.iter().map(|post| post.id()).collect::<Vec<_>>(), [6, 7]);
    client.for_you(None, 5, false).await.unwrap();
    let asked = requests::<functions::feed::GetForYou>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|request| (request.refresh, request.query.as_deref(), request.limit))
            .collect::<Vec<_>>(),
        [(true, Some("rust"), 20), (false, None, 5)]
    );

    assert_eq!(
        client.interest_categories().await.unwrap(),
        [
            InterestCategory {
                id: 1,
                title: "Science".into(),
                emoji: Some("🔬".into()),
                emoji_document_id: None,
                selected: false,
            },
            InterestCategory {
                id: 2,
                title: "Sport".into(),
                emoji: None,
                emoji_document_id: Some(77),
                selected: true,
            }
        ]
    );
    client.set_interest_categories(&[1, 2]).await.unwrap();
    assert_eq!(
        requests::<functions::feed::SetInterestCategories>(&dc)[0].category_ids,
        [1, 2]
    );

    client.rate_feed_post(channel, 5, true).await.unwrap();
    client.rate_feed_post(channel, 6, false).await.unwrap();
    let liked = &requests::<functions::feed::LikePost>(&dc)[0];
    let disliked = &requests::<functions::feed::DislikePost>(&dc)[0];
    assert_eq!((&liked.peer, liked.msg_id), (&input_news(), 5));
    assert_eq!((&disliked.peer, disliked.msg_id), (&input_news(), 6));

    let event: enums::InputFeedEvent = types::InputFeedEvent {
        peer: input_news(),
        msg_id: 5,
        action: "view".into(),
        surface: "for_you".into(),
        recommendation_id: Some(99),
        recommendation_rank: None,
        recommendation_role: None,
        kind: None,
        duration_ms: None,
        event_time: None,
        random_id: None,
    }
    .into();
    client.report_feed_events(vec![event.clone()]).await.unwrap();
    assert_eq!(
        requests::<functions::messages::ReportFeedEvents>(&dc)[0].events,
        [event]
    );

    assert_eq!(client.feed_settings().await.unwrap(), the_settings());
    client.set_feed_opens_on_added(true).await.unwrap();
    client.set_feed_expanded(false).await.unwrap();
    client.set_for_you_translation(Some("fr"), &["de", "it"]).await.unwrap();
    client.set_for_you_translation(None, &[]).await.unwrap();
    assert!(requests::<functions::feed::SetSelectedTab>(&dc)[0].open_added);
    assert!(!requests::<functions::feed::SetExpandedView>(&dc)[0].expanded_view);
    let translations = requests::<functions::feed::SetForYouSettings>(&dc);
    assert_eq!(
        translations
            .iter()
            .map(|request| (
                request.translate_to_lang.clone(),
                request.do_not_translate_langs.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (Some("fr".to_owned()), Some(vec!["de".to_owned(), "it".to_owned()])),
            (None, Some(Vec::new()))
        ]
    );

    let translated = client.translate_feed_posts(&[(channel, 5)], "de").await.unwrap();
    assert_eq!(translated, [("Nachricht".to_owned(), Vec::new())]);
    let asked = &requests::<functions::feed::TranslatePosts>(&dc)[0];
    assert_eq!(asked.to_lang, "de");
    assert_eq!(
        asked.posts,
        [types::InputFeedPost {
            peer: input_news(),
            msg_id: 5
        }
        .into()]
    );

    let mut hidden = client.hidden_feed_channels(Some("news"));
    let mut all = Vec::new();
    while let Some(channel) = hidden.next().await.unwrap() {
        all.push(channel);
    }
    assert!(hidden.next().await.unwrap().is_none());
    assert_eq!(
        all,
        [
            HiddenChannel {
                chat: channel,
                hidden_at: 10
            },
            HiddenChannel {
                chat: PeerId::Channel(301),
                hidden_at: 11
            }
        ]
    );
    let pages = requests::<functions::feed::GetHiddenChannels>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.query.as_deref(), page.offset.as_str()))
            .collect::<Vec<_>>(),
        [(Some("news"), ""), (Some("news"), "p2"), (Some("news"), "p3")]
    );

    let mut all = client.hidden_feed_channels(None);
    assert_eq!(
        all.next().await.unwrap().map(|hidden| hidden.chat),
        Some(PeerId::Channel(302))
    );
    assert!(all.next().await.unwrap().is_none());
    assert_eq!(requests::<functions::feed::GetHiddenChannels>(&dc).len(), 4);

    client.set_feed_channel_hidden(channel, true).await.unwrap();
    let toggled = &requests::<functions::feed::SetChannelHidden>(&dc)[0];
    assert!(toggled.hidden);
    assert_eq!(
        toggled.channel,
        types::InputChannel {
            channel_id: NEWS,
            access_hash: NEWS * 7
        }
        .into()
    );
}

#[tokio::test]
async fn ads_are_read_seen_and_reported() {
    let dc = fake().await;
    let client = client(&dc).await;
    let channel = PeerId::Channel(NEWS);

    let ads = client.sponsored_messages(channel, Some(12)).await.unwrap();
    assert_eq!(
        (ads.posts_between, ads.first_after_posts, ads.start_delay),
        (Some(10), Some(3), None)
    );
    let ad = &ads.messages[0];
    assert_eq!(
        (ad.random_id.as_slice(), ad.title.as_str(), ad.button_text.as_str()),
        (&[1u8, 2][..], "Shop", "Open")
    );
    assert_eq!(
        (ad.url.as_str(), ad.sponsor_info.as_deref()),
        ("https://t.me/shop", Some("Shop Ltd"))
    );
    assert_eq!((ad.min_display_duration, ad.max_display_duration), (Some(5), Some(30)));
    assert!(ad.recommended && ad.can_report);
    assert_eq!(ad.html(), "<b>Buy</b> now");
    let asked = &requests::<functions::messages::GetSponsoredMessages>(&dc)[0];
    assert_eq!((&asked.peer, asked.msg_id), (&input_news(), Some(12)));

    let feed_ads = client.feed_sponsored_messages(true).await.unwrap();
    assert_eq!(feed_ads.messages.len(), 1);
    assert!(requests::<functions::feed::GetSponsoredMessages>(&dc)[0].for_you);

    client.view_sponsored_message(&ad.random_id).await.unwrap();
    assert_eq!(
        requests::<functions::messages::ViewSponsoredMessage>(&dc)[0].random_id,
        [1, 2]
    );
    client
        .click_sponsored_message(&ad.random_id, true, false)
        .await
        .unwrap();
    let click = &requests::<functions::messages::ClickSponsoredMessage>(&dc)[0];
    assert_eq!(
        (click.media, click.fullscreen, click.random_id.as_slice()),
        (true, false, &[1u8, 2][..])
    );

    assert_eq!(
        client.report_sponsored_message(&ad.random_id, &[]).await.unwrap(),
        AdReportResult::ChooseOption {
            title: "Why?".into(),
            options: vec![("Spam".into(), vec![7])]
        }
    );
    assert_eq!(
        client.report_sponsored_message(&ad.random_id, &[7]).await.unwrap(),
        AdReportResult::Reported
    );
    assert_eq!(
        client.report_sponsored_message(&ad.random_id, &[8]).await.unwrap(),
        AdReportResult::AdsHidden
    );

    client.set_sponsored_messages_enabled(false).await.unwrap();
    assert!(!requests::<functions::account::ToggleSponsoredMessages>(&dc)[0].enabled);
    client.restrict_sponsored_messages(channel, true).await.unwrap();
    assert!(requests::<functions::channels::RestrictSponsoredMessages>(&dc)[0].restricted);
}
