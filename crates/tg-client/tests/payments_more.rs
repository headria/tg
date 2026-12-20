//! More for Stars, gifts and stories, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    AlbumEdit, CachedPeer, Client, Collectible, ContactPhoto, ContactRequirement, GiveawayInfo, LiveStory, PeerId,
    PeerKind, ProgramOrder, ResaleQuery, StoryInteraction, StoryPrivacy, StorySearch,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const BOT: i64 = 600;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn no_updates() -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1,
        seq: 0,
    }
    .into()
}

fn connected() -> enums::payments::ConnectedStarRefBots {
    types::payments::ConnectedStarRefBots {
        count: 3,
        connected_bots: vec![types::ConnectedBotStarRef {
            revoked: false,
            url: "https://t.me/shopbot?start=_tgr_x".into(),
            date: 5,
            bot_id: BOT,
            commission_permille: 100,
            duration_months: Some(12),
            participants: 7,
            revenue: 70,
        }
        .into()],
        users: Vec::new(),
    }
    .into()
}

fn skipped(id: i32) -> enums::StoryItem {
    types::StoryItemSkipped {
        close_friends: false,
        live: false,
        id,
        date: 1,
        expire_date: 2,
    }
    .into()
}

fn album(id: i32, title: &str) -> enums::StoryAlbum {
    types::StoryAlbum {
        album_id: id,
        title: title.into(),
        icon_photo: None,
        icon_video: None,
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::payments::ConnectStarRefBot>()
            || call.is::<functions::payments::EditConnectedStarRefBot>()
            || call.is::<functions::payments::GetConnectedStarRefBots>()
        {
            result(connected())
        } else if call.is::<functions::payments::GetSuggestedStarRefBots>() {
            result(enums::payments::SuggestedStarRefBots::from(
                types::payments::SuggestedStarRefBots {
                    count: 1,
                    suggested_bots: vec![types::StarRefProgram {
                        bot_id: BOT,
                        commission_permille: 200,
                        duration_months: None,
                        end_date: None,
                        daily_revenue_per_user: None,
                    }
                    .into()],
                    users: Vec::new(),
                    next_offset: Some(String::new()),
                },
            ))
        } else if call.is::<functions::payments::GetGiveawayInfo>() {
            let request = functions::payments::GetGiveawayInfo::from_bytes(&call.query).unwrap();
            if request.msg_id == 1 {
                result(enums::payments::GiveawayInfo::from(types::payments::GiveawayInfo {
                    participating: true,
                    preparing_results: false,
                    start_date: 10,
                    joined_too_early_date: None,
                    admin_disallowed_chat_id: Some(NEWS),
                    disallowed_country: None,
                }))
            } else {
                result(enums::payments::GiveawayInfo::from(
                    types::payments::GiveawayInfoResults {
                        winner: true,
                        refunded: false,
                        start_date: 10,
                        gift_code_slug: None,
                        stars_prize: Some(500),
                        finish_date: 20,
                        winners_count: 3,
                        activated_count: None,
                    },
                ))
            }
        } else if call.is::<functions::payments::GetCurrencyRates>() {
            result(enums::payments::CurrencyRates::from(types::payments::CurrencyRates {
                rates: vec![types::CurrencyRate {
                    currency: "USD".into(),
                    rate: 1.5,
                }
                .into()],
            }))
        } else if call.is::<functions::payments::GetBankCardData>() {
            result(enums::payments::BankCardData::from(types::payments::BankCardData {
                title: "Bank".into(),
                open_urls: vec![types::BankCardOpenUrl {
                    url: "https://bank.example".into(),
                    name: "App".into(),
                }
                .into()],
            }))
        } else if call.is::<functions::payments::GetStarsTransactionsByID>() {
            result(enums::payments::StarsStatus::from(types::payments::StarsStatus {
                balance: types::StarsAmount { amount: 42, nanos: 0 }.into(),
                subscriptions: None,
                subscriptions_next_offset: None,
                subscriptions_missing_balance: None,
                history: None,
                next_offset: None,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::payments::GetResaleStarGiftsMerged>() {
            result(enums::payments::ResaleStarGifts::from(
                types::payments::ResaleStarGifts {
                    count: 4,
                    gifts: Vec::new(),
                    next_offset: Some("next".into()),
                    attributes: None,
                    attributes_hash: None,
                    chats: Vec::new(),
                    counters: None,
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::fragment::GetCollectibleInfo>() {
            result(enums::fragment::CollectibleInfo::from(
                types::fragment::CollectibleInfo {
                    purchase_date: 1,
                    currency: "USD".into(),
                    amount: 100,
                    crypto_currency: "TON".into(),
                    crypto_amount: 20,
                    url: "https://fragment.com/x".into(),
                },
            ))
        } else if call.is::<functions::users::GetRequirementsToContact>() {
            result(vec![
                enums::RequirementToContact::Empty,
                enums::RequirementToContact::Premium,
                types::RequirementToContactPaidMessages { stars_amount: 25 }.into(),
            ])
        } else if call.is::<functions::stories::GetAlbums>() {
            result(enums::stories::Albums::from(types::stories::Albums {
                hash: 1,
                albums: vec![album(1, "Trips"), album(2, "Food")],
            }))
        } else if call.is::<functions::stories::UpdateAlbum>() {
            let request = functions::stories::UpdateAlbum::from_bytes(&call.query).unwrap();
            result(album(request.album_id, request.title.as_deref().unwrap_or("same")))
        } else if call.is::<functions::stories::GetAlbumStories>() {
            result(enums::stories::Stories::from(types::stories::Stories {
                count: 2,
                stories: vec![skipped(5), types::StoryItemDeleted { id: 6 }.into()],
                pinned_to_top: None,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::stories::GetPeerMaxIDs>() {
            result(vec![
                enums::RecentStory::from(types::RecentStory {
                    live: true,
                    max_id: Some(9),
                }),
                types::RecentStory {
                    live: false,
                    max_id: None,
                }
                .into(),
            ])
        } else if call.is::<functions::stories::GetStoryReactionsList>() {
            result(enums::stories::StoryReactionsList::from(
                types::stories::StoryReactionsList {
                    count: 3,
                    reactions: vec![
                        types::StoryReaction {
                            peer_id: types::PeerUser { user_id: ADA }.into(),
                            date: 4,
                            reaction: types::ReactionEmoji {
                                emoticon: "🔥".into()
                            }
                            .into(),
                        }
                        .into(),
                        types::StoryReactionPublicForward {
                            message: fake_message(8, types::PeerChannel { channel_id: NEWS }.into(), 5, "look"),
                        }
                        .into(),
                        types::StoryReactionPublicRepost {
                            peer_id: types::PeerChannel { channel_id: NEWS }.into(),
                            story: skipped(3),
                        }
                        .into(),
                    ],
                    chats: Vec::new(),
                    users: Vec::new(),
                    next_offset: None,
                },
            ))
        } else if call.is::<functions::stories::SearchPosts>() {
            result(enums::stories::FoundStories::from(types::stories::FoundStories {
                count: 1,
                stories: vec![types::FoundStory {
                    peer: types::PeerChannel { channel_id: NEWS }.into(),
                    story: skipped(11),
                }
                .into()],
                next_offset: Some("2".into()),
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::stories::StartLive>() {
            result(no_updates())
        } else if call.is::<functions::photos::UploadContactProfilePhoto>() {
            result(enums::photos::Photo::from(types::photos::Photo {
                photo: types::PhotoEmpty { id: 0 }.into(),
                users: Vec::new(),
            }))
        } else if call.is::<tg_tl::functions::upload::SaveFilePart>() {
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
        (PeerId::User(BOT), PeerKind::Bot, BOT),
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

#[tokio::test]
async fn stars_and_gifts() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    let joined = client.join_affiliate_program(news, PeerId::User(BOT)).await.unwrap();
    assert_eq!(joined.total, 3);
    let program = &joined.programs[0];
    assert_eq!(
        (
            program.bot_id,
            program.commission_permille,
            program.participants,
            program.revenue
        ),
        (BOT, 100, 7, 70)
    );
    client.leave_affiliate_program(news, &program.url).await.unwrap();
    assert!(requests::<functions::payments::EditConnectedStarRefBot>(&dc)[0].revoked);
    client
        .joined_affiliate_programs(news, Some((5, "l")), 10)
        .await
        .unwrap();
    client.joined_affiliate_programs(news, None, 10).await.unwrap();
    let pages = requests::<functions::payments::GetConnectedStarRefBots>(&dc);
    assert_eq!(
        (pages[0].offset_date, pages[0].offset_link.as_deref()),
        (Some(5), Some("l"))
    );
    assert_eq!((pages[1].offset_date, pages[1].offset_link.clone()), (None, None));

    for order in [ProgramOrder::Default, ProgramOrder::Revenue, ProgramOrder::Date] {
        let suggested = client.suggested_affiliate_programs(news, order, "", 5).await.unwrap();
        assert_eq!(suggested.programs[0].commission_permille, 200);
        assert_eq!(suggested.next_offset, None);
    }
    let orders = requests::<functions::payments::GetSuggestedStarRefBots>(&dc);
    assert_eq!(
        orders
            .iter()
            .map(|o| (o.order_by_revenue, o.order_by_date))
            .collect::<Vec<_>>(),
        [(false, false), (true, false), (false, true)]
    );

    assert!(matches!(
        client.giveaway_info(news, 1).await.unwrap(),
        GiveawayInfo::Running {
            participating: true,
            admin_of: Some(NEWS),
            ..
        }
    ));
    assert!(matches!(
        client.giveaway_info(news, 2).await.unwrap(),
        GiveawayInfo::Finished {
            winner: true,
            stars: Some(500),
            winners_count: 3,
            ..
        }
    ));

    assert_eq!(client.currency_rates().await.unwrap(), [("USD".to_owned(), 1.5)]);
    let card = client.bank_card("4242").await.unwrap();
    assert_eq!(card.open_urls, [("App".to_owned(), "https://bank.example".to_owned())]);

    let (balance, history) = client
        .stars_transactions_by_id(news, &[("t1", false), ("t2", true)], false)
        .await
        .unwrap();
    assert_eq!((balance.amount, history.len()), (42, 0));
    assert_eq!(
        requests::<functions::payments::GetStarsTransactionsByID>(&dc)[0].id,
        [
            types::InputStarsTransaction {
                refund: false,
                id: "t1".into()
            }
            .into(),
            types::InputStarsTransaction {
                refund: true,
                id: "t2".into()
            }
            .into(),
        ]
    );

    let resale = client
        .resale_gifts_of(
            &[1, 2],
            ResaleQuery {
                sort_by_price: true,
                descending: true,
                ..ResaleQuery::default()
            },
            "",
            10,
        )
        .await
        .unwrap();
    assert_eq!((resale.total, resale.next_offset.as_deref()), (4, Some("next")));
    let merged = &requests::<functions::payments::GetResaleStarGiftsMerged>(&dc)[0];
    assert!(merged.sort_by_price && merged.sort_desc && !merged.sort_by_num);
    assert_eq!(merged.gift_ids, [1, 2]);

    client
        .collectible_info(&Collectible::Username("@ada".into()))
        .await
        .unwrap();
    client
        .collectible_info(&Collectible::Phone("+888".into()))
        .await
        .unwrap();
    let asked = requests::<functions::fragment::GetCollectibleInfo>(&dc);
    assert_eq!(
        asked[0].collectible,
        types::InputCollectibleUsername { username: "ada".into() }.into()
    );
    assert_eq!(
        asked[1].collectible,
        types::InputCollectiblePhone { phone: "888".into() }.into()
    );

    assert_eq!(
        client
            .contact_requirements(&[PeerId::User(ADA), PeerId::User(BOT), PeerId::User(ADA)])
            .await
            .unwrap(),
        [
            ContactRequirement::None,
            ContactRequirement::Premium,
            ContactRequirement::PaidMessages(25)
        ]
    );
}

#[tokio::test]
async fn stories() {
    let dc = fake().await;
    let client = client(&dc).await;
    let news = PeerId::Channel(NEWS);

    let albums = client.story_albums(news).await.unwrap();
    assert_eq!(
        albums.iter().map(|a| (a.id, a.title.as_str())).collect::<Vec<_>>(),
        [(1, "Trips"), (2, "Food")]
    );
    let edited = client
        .edit_story_album(
            news,
            2,
            AlbumEdit {
                title: Some("Meals".into()),
                add: Some(vec![7]),
                ..AlbumEdit::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((edited.id, edited.title.as_str()), (2, "Meals"));
    let edit = &requests::<functions::stories::UpdateAlbum>(&dc)[0];
    assert_eq!(
        (edit.add_stories.clone(), edit.delete_stories.clone()),
        (Some(vec![7]), None)
    );

    let stories = client.album_stories(news, 1, 0, 10).await.unwrap();
    assert_eq!(stories.iter().map(|s| s.id).collect::<Vec<_>>(), [5]);

    let latest = client.latest_stories(&[news, PeerId::User(ADA)]).await.unwrap();
    assert_eq!(
        latest.iter().map(|s| (s.max_id, s.live)).collect::<Vec<_>>(),
        [(Some(9), true), (None, false)]
    );

    let found = client
        .story_interactions(PeerId::User(ME), 1, None, true, None, 10)
        .await
        .unwrap();
    assert_eq!(found.total, 3);
    assert!(matches!(
        &found.interactions[0],
        StoryInteraction::Reaction {
            peer: PeerId::User(ADA),
            date: 4,
            reaction: Some(_)
        }
    ));
    assert!(matches!(&found.interactions[1], StoryInteraction::Forward(message) if message.id() == 8));
    assert!(matches!(&found.interactions[2], StoryInteraction::Repost(story) if story.id == 3 && story.chat == news));

    let search = StorySearch::Hashtag {
        tag: "#cats".into(),
        chat: Some(news),
    };
    let result = client.search_stories(&search, "", 10).await.unwrap();
    assert_eq!((result.stories[0].id, result.stories[0].chat), (11, news));
    assert_eq!(result.next_offset.as_deref(), Some("2"));
    let sent = &requests::<functions::stories::SearchPosts>(&dc)[0];
    assert_eq!(sent.hashtag.as_deref(), Some("cats"));
    assert!(sent.peer.is_some() && sent.area.is_none());

    let live = LiveStory {
        caption: String::new(),
        entities: Vec::new(),
        privacy: StoryPrivacy::everyone(),
        pinned: true,
        noforwards: false,
        rtmp: true,
        messages_enabled: Some(true),
        paid_messages_stars: None,
    };
    client.start_live_story(news, live).await.unwrap();
    let started = &requests::<functions::stories::StartLive>(&dc)[0];
    assert!(started.pinned && started.rtmp_stream && !started.noforwards);
    assert_eq!(started.caption, None);
    assert_eq!(started.messages_enabled, Some(true));
    assert!(!started.privacy_rules.is_empty());

    assert_eq!(
        client
            .set_contact_photo(PeerId::User(ADA), ContactPhoto::None, true, false)
            .await
            .unwrap(),
        None
    );
    let upload = &requests::<functions::photos::UploadContactProfilePhoto>(&dc)[0];
    assert!(upload.suggest && !upload.save);
    assert!(upload.file.is_none() && upload.video.is_none());
}
