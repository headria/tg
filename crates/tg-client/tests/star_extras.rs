//! Star subscriptions, deleting gifts, upgrade previews and gift values,
//! against a fake data centre.

mod common;

use common::*;
use tg_client::{CachedPeer, Client, GiftRef, GiftValue, PeerId, PeerKind, StarsSubscription, UpgradePreview};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const CLUB: i64 = 300;
/// How many subscriptions the fake holds; it lists them two by two.
const SUBSCRIPTIONS: usize = 5;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn subscription(n: usize) -> enums::StarsSubscription {
    types::StarsSubscription {
        canceled: n == 1,
        can_refulfill: n == 2,
        missing_balance: n == 2,
        bot_canceled: n == 3,
        id: format!("sub{n}"),
        peer: types::PeerChannel { channel_id: CLUB }.into(),
        until_date: 1000 + n as i32,
        pricing: types::StarsSubscriptionPricing {
            period: 2_592_000,
            amount: 10 * n as i64,
        }
        .into(),
        chat_invite_hash: (n == 0).then(|| "AbCd".into()),
        title: (n == 3).then(|| "Pro".into()),
        photo: None,
        invoice_slug: (n == 3).then(|| "inv".into()),
    }
    .into()
}

fn backdrop(id: i32) -> enums::StarGiftAttribute {
    types::StarGiftAttributeBackdrop {
        name: format!("Backdrop {id}"),
        backdrop_id: id,
        center_color: 1,
        edge_color: 2,
        pattern_color: 3,
        text_color: 4,
        rarity: enums::StarGiftAttributeRarity::Rare,
    }
    .into()
}

fn price(date: i32, upgrade_stars: i64) -> enums::StarGiftUpgradePrice {
    types::StarGiftUpgradePrice { date, upgrade_stars }.into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::payments::GetStarsSubscriptions>() {
            let request = functions::payments::GetStarsSubscriptions::from_bytes(&call.query).unwrap();
            let start: usize = match request.offset.as_str() {
                "" => 0,
                offset => offset.parse().unwrap(),
            };
            let end = (start + 2).min(SUBSCRIPTIONS);
            let next = if request.missing_balance {
                // A next offset with no subscriptions ends it too.
                Some("99".to_owned())
            } else if end < SUBSCRIPTIONS {
                Some(end.to_string())
            } else {
                // The last page says no more with an empty offset.
                Some(String::new())
            };
            let subscriptions = if request.missing_balance {
                if start == 0 {
                    vec![subscription(2)]
                } else {
                    Vec::new()
                }
            } else {
                (start..end).map(subscription).collect()
            };
            result(enums::payments::StarsStatus::from(types::payments::StarsStatus {
                balance: types::StarsAmount { amount: 5, nanos: 0 }.into(),
                subscriptions: Some(subscriptions),
                subscriptions_next_offset: next,
                subscriptions_missing_balance: (start == 0).then_some(20),
                history: None,
                next_offset: None,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::payments::GetStarGiftUpgradePreview>() {
            result(enums::payments::StarGiftUpgradePreview::from(
                types::payments::StarGiftUpgradePreview {
                    sample_attributes: vec![backdrop(1)],
                    prices: vec![price(100, 50), price(200, 40)],
                    next_prices: vec![price(300, 30)],
                },
            ))
        } else if call.is::<functions::payments::GetStarGiftUpgradeAttributes>() {
            result(enums::payments::StarGiftUpgradeAttributes::from(
                types::payments::StarGiftUpgradeAttributes {
                    attributes: vec![backdrop(1), backdrop(2)],
                },
            ))
        } else if call.is::<functions::payments::GetUniqueStarGiftValueInfo>() {
            let request = functions::payments::GetUniqueStarGiftValueInfo::from_bytes(&call.query).unwrap();
            let full = request.slug == "Cake-1";
            result(enums::payments::UniqueStarGiftValueInfo::from(
                types::payments::UniqueStarGiftValueInfo {
                    last_sale_on_fragment: full,
                    value_is_average: full,
                    currency: "USD".into(),
                    value: 1999,
                    initial_sale_date: 10,
                    initial_sale_stars: 500,
                    initial_sale_price: 750,
                    last_sale_date: full.then_some(20),
                    last_sale_price: full.then_some(1500),
                    floor_price: full.then_some(1200),
                    average_price: full.then_some(1600),
                    listed_count: full.then_some(7),
                    fragment_listed_count: full.then_some(3),
                    fragment_listed_url: full.then(|| "https://fragment.com/gifts/cake".into()),
                },
            ))
        } else if call.is::<functions::payments::ChangeStarsSubscription>()
            || call.is::<functions::payments::FulfillStarsSubscription>()
            || call.is::<functions::payments::BotCancelStarsSubscription>()
            || call.is::<functions::payments::DeleteStarGift>()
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
        (PeerId::User(ADA), PeerKind::User, ADA * 7),
        (PeerId::Channel(CLUB), PeerKind::Broadcast, CLUB * 7),
        (PeerId::User(ME), PeerKind::User, ME * 7),
    ]
    .into_iter()
    .map(|(id, kind, hash)| CachedPeer {
        id,
        kind,
        access_hash: Some(hash),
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

fn input_club() -> enums::InputPeer {
    types::InputPeerChannel {
        channel_id: CLUB,
        access_hash: CLUB * 7,
    }
    .into()
}

#[tokio::test]
async fn subscriptions_are_read_page_by_page() {
    let dc = fake().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);

    let mut all = client.stars_subscriptions(me);
    assert_eq!(all.missing_stars(), None);
    let mut found = Vec::new();
    while let Some(subscription) = all.next().await.unwrap() {
        found.push(subscription);
    }
    assert_eq!(
        found.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["sub0", "sub1", "sub2", "sub3", "sub4"]
    );
    // Later pages, which leave it out, don't forget it.
    assert_eq!(all.missing_stars(), Some(20));
    assert!(all.next().await.unwrap().is_none());
    assert_eq!(
        requests::<functions::payments::GetStarsSubscriptions>(&dc)
            .iter()
            .map(|r| (r.offset.clone(), r.missing_balance))
            .collect::<Vec<_>>(),
        [("".into(), false), ("2".into(), false), ("4".into(), false)]
    );
    assert_eq!(
        found[0],
        StarsSubscription {
            id: "sub0".into(),
            chat: PeerId::Channel(CLUB),
            until_date: 1000,
            stars: 0,
            period: 2_592_000,
            canceled: false,
            bot_canceled: false,
            can_refulfill: false,
            missing_balance: false,
            invite_hash: Some("AbCd".into()),
            title: None,
            photo: None,
            invoice_slug: None,
        }
    );
    assert!(found[1].canceled && !found[1].can_refulfill);
    assert!(found[2].can_refulfill && found[2].missing_balance && found[2].stars == 20);
    assert!(found[3].bot_canceled);
    assert_eq!(
        (found[3].title.as_deref(), found[3].invoice_slug.as_deref()),
        (Some("Pro"), Some("inv"))
    );

    let mut ended = client.stars_subscriptions(me).missing_balance();
    let mut ids = Vec::new();
    while let Some(subscription) = ended.next().await.unwrap() {
        ids.push(subscription.id);
    }
    assert_eq!(ids, ["sub2"]);
    // An empty page ends it, though it has a next offset.
    assert!(ended.next().await.unwrap().is_none());
    let asked = &requests::<functions::payments::GetStarsSubscriptions>(&dc)[3..];
    assert_eq!(
        asked
            .iter()
            .map(|r| (r.offset.clone(), r.missing_balance))
            .collect::<Vec<_>>(),
        [("".into(), true), ("99".into(), true)]
    );
}

#[tokio::test]
async fn subscriptions_are_cancelled_and_renewed() {
    let dc = fake().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);

    client.cancel_stars_subscription(club, "sub1", true).await.unwrap();
    client.cancel_stars_subscription(club, "sub1", false).await.unwrap();
    let changes = requests::<functions::payments::ChangeStarsSubscription>(&dc);
    assert_eq!(
        changes
            .iter()
            .map(|c| (c.peer.clone(), c.subscription_id.as_str(), c.canceled))
            .collect::<Vec<_>>(),
        [(input_club(), "sub1", Some(true)), (input_club(), "sub1", Some(false))]
    );

    client.renew_stars_subscription(club, "sub2").await.unwrap();
    let renewed = &requests::<functions::payments::FulfillStarsSubscription>(&dc)[0];
    assert_eq!(
        (renewed.peer.clone(), renewed.subscription_id.as_str()),
        (input_club(), "sub2")
    );

    client
        .cancel_user_subscription(PeerId::User(ADA), "charge9", false)
        .await
        .unwrap();
    client
        .cancel_user_subscription(PeerId::User(ADA), "charge9", true)
        .await
        .unwrap();
    let cancels = requests::<functions::payments::BotCancelStarsSubscription>(&dc);
    let ada: enums::InputUser = types::InputUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into();
    assert_eq!(
        cancels
            .iter()
            .map(|c| (c.restore, c.user_id.clone(), c.charge_id.as_str()))
            .collect::<Vec<_>>(),
        [(false, ada.clone(), "charge9"), (true, ada, "charge9")]
    );
}

#[tokio::test]
async fn gifts_are_deleted_previewed_and_valued() {
    let dc = fake().await;
    let client = client(&dc).await;

    client.delete_gift(&GiftRef::Message(5)).await.unwrap();
    assert_eq!(
        requests::<functions::payments::DeleteStarGift>(&dc)[0].stargift,
        types::InputSavedStarGiftUser { msg_id: 5 }.into()
    );

    assert_eq!(
        client.gift_upgrade_preview(77).await.unwrap(),
        UpgradePreview {
            sample_attributes: vec![backdrop(1)],
            prices: vec![(100, 50), (200, 40)],
            next_prices: vec![(300, 30)],
        }
    );
    assert_eq!(
        requests::<functions::payments::GetStarGiftUpgradePreview>(&dc)[0].gift_id,
        77
    );
    assert_eq!(
        client.gift_upgrade_variants(78).await.unwrap(),
        [backdrop(1), backdrop(2)]
    );
    assert_eq!(
        requests::<functions::payments::GetStarGiftUpgradeAttributes>(&dc)[0].gift_id,
        78
    );

    assert_eq!(
        client.unique_gift_value("Cake-1").await.unwrap(),
        GiftValue {
            currency: "USD".into(),
            value: 1999,
            value_is_average: true,
            initial_sale_date: 10,
            initial_sale_stars: 500,
            initial_sale_price: 750,
            last_sale: Some((20, 1500)),
            last_sale_on_fragment: true,
            floor_price: Some(1200),
            average_price: Some(1600),
            listed_count: Some(7),
            fragment_listed: Some((3, "https://fragment.com/gifts/cake".into())),
        }
    );
    let bare = client.unique_gift_value("Cake-2").await.unwrap();
    assert_eq!(
        (bare.last_sale, bare.fragment_listed, bare.value_is_average),
        (None, None, false)
    );
    assert_eq!(
        requests::<functions::payments::GetUniqueStarGiftValueInfo>(&dc)[1].slug,
        "Cake-2"
    );
}
