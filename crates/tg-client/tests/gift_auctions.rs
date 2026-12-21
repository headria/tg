//! Gift auctions, offers and crafting, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    AuctionBid, AuctionRef, AuctionRound, AuctionState, BidLevel, CachedPeer, Client, Gift, GiftOptions, GiftRef,
    PeerId, PeerKind, StarsAmount,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;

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

fn auctioned(id: i64) -> enums::StarGift {
    types::StarGift {
        limited: true,
        sold_out: false,
        birthday: false,
        require_premium: false,
        limited_per_user: false,
        peer_color_available: false,
        auction: true,
        new: true,
        id,
        sticker: types::DocumentEmpty { id: 9 }.into(),
        stars: 500,
        availability_remains: Some(10),
        availability_total: Some(100),
        availability_resale: None,
        convert_stars: 0,
        first_sale_date: None,
        last_sale_date: None,
        upgrade_stars: None,
        resell_min_stars: None,
        title: Some("Crown".into()),
        released_by: None,
        per_user_total: None,
        per_user_remains: None,
        locked_until_date: None,
        auction_slug: Some("crown".into()),
        gifts_per_round: Some(10),
        auction_start_date: Some(100),
        upgrade_variants: None,
        background: None,
    }
    .into()
}

fn unique(slug: &str) -> enums::StarGift {
    types::StarGiftUnique {
        require_premium: false,
        resale_ton_only: false,
        theme_available: false,
        burned: false,
        crafted: true,
        onchain_sale: false,
        fixed_sale: false,
        my_sale: false,
        offer_min_amount: None,
        fee_bps: None,
        id: 501,
        gift_id: 1,
        title: "Cake".into(),
        slug: slug.into(),
        num: 42,
        owner_id: Some(types::PeerUser { user_id: ME }.into()),
        owner_name: None,
        owner_address: None,
        attributes: Vec::new(),
        availability_issued: 300,
        availability_total: 1000,
        gift_address: None,
        resell_amount: None,
        released_by: None,
        value_amount: None,
        value_currency: None,
        value_usd_amount: None,
        theme_peer: None,
        peer_color: None,
        host_id: None,
        offer_min_stars: Some(80),
        craft_chance_permille: Some(250),
    }
    .into()
}

fn saved(gift: enums::StarGift, msg_id: i32) -> enums::SavedStarGift {
    types::SavedStarGift {
        name_hidden: false,
        unsaved: false,
        refunded: false,
        can_upgrade: false,
        pinned_to_top: false,
        upgrade_separate: false,
        from_id: None,
        date: 1,
        gift,
        message: None,
        msg_id: Some(msg_id),
        saved_id: None,
        convert_stars: None,
        upgrade_stars: None,
        can_export_at: None,
        transfer_stars: None,
        can_transfer_at: None,
        can_resell_at: None,
        collection_id: None,
        prepaid_upgrade_hash: None,
        drop_original_details_stars: None,
        gift_num: None,
        can_craft_at: None,
    }
    .into()
}

fn running() -> enums::StarGiftAuctionState {
    types::StarGiftAuctionState {
        version: 7,
        start_date: 100,
        end_date: 900,
        min_bid_amount: 500,
        bid_levels: vec![types::AuctionBidLevel {
            pos: 1,
            amount: 1200,
            date: 150,
        }
        .into()],
        top_bidders: vec![ADA],
        next_round_at: 400,
        last_gift_num: 30,
        gifts_left: 70,
        current_round: 3,
        total_rounds: 10,
        rounds: vec![
            types::StarGiftAuctionRound { num: 1, duration: 60 }.into(),
            types::StarGiftAuctionRoundExtendable {
                num: 2,
                duration: 120,
                extend_top: 3,
                extend_window: 30,
            }
            .into(),
        ],
    }
    .into()
}

fn my_bid() -> enums::StarGiftAuctionUserState {
    types::StarGiftAuctionUserState {
        returned: false,
        bid_amount: Some(700),
        bid_date: Some(160),
        min_bid_amount: Some(750),
        bid_peer: Some(types::PeerUser { user_id: ADA }.into()),
        acquired_count: 1,
    }
    .into()
}

fn invoice() -> enums::Invoice {
    types::Invoice {
        test: false,
        name_requested: false,
        phone_requested: false,
        email_requested: false,
        shipping_address_requested: false,
        flexible: false,
        phone_to_provider: false,
        email_to_provider: false,
        recurring: false,
        currency: "XTR".into(),
        prices: Vec::new(),
        max_tip_amount: None,
        suggested_tip_amounts: None,
        terms_url: None,
        subscription_period: None,
    }
    .into()
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::payments::GetStarGiftAuctionState>() {
            let request = functions::payments::GetStarGiftAuctionState::from_bytes(&call.query).unwrap();
            let state = match (&request.auction, request.version) {
                (_, 7) => enums::StarGiftAuctionState::NotModified,
                (enums::InputStarGiftAuction::Slug(_), _) => types::StarGiftAuctionStateFinished {
                    start_date: 100,
                    end_date: 900,
                    average_price: 1500,
                    listed_count: Some(4),
                    fragment_listed_count: Some(2),
                    fragment_listed_url: Some("https://fragment.com/gifts/crown".into()),
                }
                .into(),
                _ => running(),
            };
            result(enums::payments::StarGiftAuctionState::from(
                types::payments::StarGiftAuctionState {
                    gift: auctioned(3),
                    state,
                    user_state: my_bid(),
                    timeout: 15,
                    users: Vec::new(),
                    chats: Vec::new(),
                },
            ))
        } else if call.is::<functions::payments::GetStarGiftActiveAuctions>() {
            result(enums::payments::StarGiftActiveAuctions::from(
                types::payments::StarGiftActiveAuctions {
                    auctions: vec![types::StarGiftActiveAuctionState {
                        gift: auctioned(3),
                        state: running(),
                        user_state: my_bid(),
                    }
                    .into()],
                    users: Vec::new(),
                    chats: Vec::new(),
                },
            ))
        } else if call.is::<functions::payments::GetStarGiftAuctionAcquiredGifts>() {
            result(enums::payments::StarGiftAuctionAcquiredGifts::from(
                types::payments::StarGiftAuctionAcquiredGifts {
                    gifts: vec![types::StarGiftAuctionAcquiredGift {
                        name_hidden: true,
                        peer: types::PeerUser { user_id: ADA }.into(),
                        date: 300,
                        bid_amount: 1300,
                        round: 2,
                        pos: 4,
                        message: Some(
                            types::TextWithEntities {
                                text: "for you".into(),
                                entities: vec![types::MessageEntityBold { offset: 0, length: 3 }.into()],
                            }
                            .into(),
                        ),
                        gift_num: Some(12),
                    }
                    .into()],
                    users: Vec::new(),
                    chats: Vec::new(),
                },
            ))
        } else if call.is::<functions::payments::GetPaymentForm>() {
            result(enums::payments::PaymentForm::from(
                types::payments::PaymentFormStarGift {
                    form_id: 77,
                    invoice: invoice(),
                },
            ))
        } else if call.is::<functions::payments::SendStarsForm>() {
            result(enums::payments::PaymentResult::from(types::payments::PaymentResult {
                updates: no_updates(),
            }))
        } else if call.is::<functions::payments::GetCraftStarGifts>() {
            let request = functions::payments::GetCraftStarGifts::from_bytes(&call.query).unwrap();
            let (gifts, next) = match request.offset.as_str() {
                "" => (vec![saved(unique("cake-1"), 11)], Some("p2".to_owned())),
                _ => (vec![saved(unique("cake-2"), 12)], None),
            };
            result(enums::payments::SavedStarGifts::from(types::payments::SavedStarGifts {
                count: 2,
                chat_notifications_enabled: None,
                gifts,
                next_offset: next,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::account::UpdateEmojiStatus>() {
            result(true)
        } else if call.is::<functions::payments::SendStarGiftOffer>()
            || call.is::<functions::payments::ResolveStarGiftOffer>()
            || call.is::<functions::payments::CraftStarGift>()
        {
            result(no_updates())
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
    session.peers = vec![known(PeerId::User(ADA), PeerKind::User)];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn input_ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

#[tokio::test]
async fn auctions_are_read_and_bid_in() {
    let dc = fake().await;
    let client = client(&dc).await;

    let auction = client.gift_auction(AuctionRef::Gift(3), 0).await.unwrap();
    assert_eq!(
        (auction.gift.id, auction.gift.auction_slug.as_deref(), auction.timeout),
        (3, Some("crown"), Some(15))
    );
    assert_eq!(
        auction.state,
        AuctionState::Running {
            version: 7,
            start_date: 100,
            end_date: 900,
            min_bid: 500,
            levels: vec![BidLevel {
                position: 1,
                amount: 1200,
                date: 150
            }],
            top_bidders: vec![PeerId::User(ADA)],
            next_round_at: 400,
            last_gift_number: 30,
            gifts_left: 70,
            current_round: 3,
            total_rounds: 10,
            rounds: vec![
                AuctionRound {
                    number: 1,
                    duration: 60,
                    extend_top: None,
                    extend_window: None
                },
                AuctionRound {
                    number: 2,
                    duration: 120,
                    extend_top: Some(3),
                    extend_window: Some(30)
                }
            ],
        }
    );
    assert_eq!(
        auction.my_bid,
        AuctionBid {
            amount: Some(700),
            date: Some(160),
            min_amount: Some(750),
            recipient: Some(PeerId::User(ADA)),
            returned: false,
            acquired_count: 1,
        }
    );
    let unchanged = client.gift_auction(AuctionRef::Gift(3), 7).await.unwrap();
    assert_eq!(unchanged.state, AuctionState::NotModified);
    let finished = client.gift_auction(AuctionRef::Slug("crown".into()), 0).await.unwrap();
    assert_eq!(
        finished.state,
        AuctionState::Finished {
            start_date: 100,
            end_date: 900,
            average_price: 1500,
            listed_count: Some(4),
            fragment_listed_count: Some(2),
            fragment_listed_url: Some("https://fragment.com/gifts/crown".into()),
        }
    );
    let asked = requests::<functions::payments::GetStarGiftAuctionState>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|request| (request.auction.clone(), request.version))
            .collect::<Vec<_>>(),
        [
            (types::InputStarGiftAuction { gift_id: 3 }.into(), 0),
            (types::InputStarGiftAuction { gift_id: 3 }.into(), 7),
            (types::InputStarGiftAuctionSlug { slug: "crown".into() }.into(), 0)
        ]
    );

    let active = client.active_gift_auctions().await.unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!((active[0].gift.id, active[0].timeout), (3, None));
    assert!(matches!(active[0].state, AuctionState::Running { version: 7, .. }));
    assert_eq!(active[0].my_bid.amount, Some(700));

    let won = client.acquired_auction_gifts(3).await.unwrap();
    assert_eq!(
        requests::<functions::payments::GetStarGiftAuctionAcquiredGifts>(&dc)[0].gift_id,
        3
    );
    let won = &won[0];
    assert_eq!(
        (
            won.recipient,
            won.date,
            won.bid,
            won.round,
            won.position,
            won.gift_number
        ),
        (PeerId::User(ADA), 300, 1300, 2, 4, Some(12))
    );
    assert!(won.name_hidden);
    assert_eq!(won.html(), "<b>for</b> you");

    client
        .bid_on_gift(
            3,
            800,
            Some(PeerId::User(ADA)),
            GiftOptions::new().text("hi").hide_name(),
        )
        .await
        .unwrap();
    client.bid_on_gift(3, 900, None, GiftOptions::new()).await.unwrap();
    client.raise_gift_bid(3, 1000).await.unwrap();
    let bids: Vec<_> = requests::<functions::payments::SendStarsForm>(&dc)
        .into_iter()
        .map(|form| match form.invoice {
            enums::InputInvoice::StarGiftAuctionBid(bid) => bid,
            other => panic!("not a bid: {other:?}"),
        })
        .collect();
    assert_eq!(
        bids.iter()
            .map(|bid| (
                bid.gift_id,
                bid.bid_amount,
                bid.update_bid,
                bid.hide_name,
                bid.peer.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (3, 800, false, true, Some(input_ada())),
            (3, 900, false, false, None),
            (3, 1000, true, false, None)
        ]
    );
    assert_eq!(
        bids[0].message,
        Some(
            types::TextWithEntities {
                text: "hi".into(),
                entities: Vec::new()
            }
            .into()
        )
    );
    assert_eq!((bids[1].message.clone(), bids[2].message.clone()), (None, None));
}

#[tokio::test]
async fn gifts_are_offered_for_and_crafted() {
    let dc = fake().await;
    let client = client(&dc).await;

    client
        .offer_to_buy_gift(PeerId::User(ADA), "cake-42", StarsAmount::stars(100), 3600, Some(10))
        .await
        .unwrap();
    client
        .offer_to_buy_gift(PeerId::User(ADA), "cake-42", StarsAmount::stars(100), 3600, None)
        .await
        .unwrap();
    let offers = requests::<functions::payments::SendStarGiftOffer>(&dc);
    let offer = &offers[0];
    assert_eq!(
        (&offer.peer, offer.slug.as_str(), offer.duration, offer.allow_paid_stars),
        (&input_ada(), "cake-42", 3600, Some(10))
    );
    assert_eq!(offer.price, types::StarsAmount { amount: 100, nanos: 0 }.into());
    assert_ne!(offer.random_id, offers[1].random_id);
    assert_eq!(offers[1].allow_paid_stars, None);

    client.accept_gift_offer(20).await.unwrap();
    client.decline_gift_offer(21).await.unwrap();
    let resolved = requests::<functions::payments::ResolveStarGiftOffer>(&dc);
    assert_eq!(
        resolved
            .iter()
            .map(|request| (request.offer_msg_id, request.decline))
            .collect::<Vec<_>>(),
        [(20, false), (21, true)]
    );

    let mut craftable = client.craftable_gifts(1);
    let mut found = Vec::new();
    while let Some(gift) = craftable.next().await.unwrap() {
        found.push(gift);
    }
    assert_eq!(
        found.iter().map(|gift| gift.reference.clone()).collect::<Vec<_>>(),
        [Some(GiftRef::Message(11)), Some(GiftRef::Message(12))]
    );
    let unique = found[0].gift.unique.as_ref().unwrap();
    assert_eq!(
        (unique.crafted, unique.craft_chance_permille, unique.offer_min_stars),
        (true, Some(250), Some(80))
    );
    let pages = requests::<functions::payments::GetCraftStarGifts>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.gift_id, page.offset.as_str(), page.limit))
            .collect::<Vec<_>>(),
        [(1, "", 100), (1, "p2", 100)]
    );

    client
        .craft_gifts(&[GiftRef::Message(11), GiftRef::Slug("cake-2".into())])
        .await
        .unwrap();
    assert_eq!(
        requests::<functions::payments::CraftStarGift>(&dc)[0].stargift,
        [
            types::InputSavedStarGiftUser { msg_id: 11 }.into(),
            types::InputSavedStarGiftSlug { slug: "cake-2".into() }.into()
        ]
    );
}

#[tokio::test]
async fn a_gift_does_things_itself() {
    let dc = fake().await;
    let client = client(&dc).await;
    let ada = PeerId::User(ADA);

    let crown = Gift::from_raw(&auctioned(3));
    crown.auction_state(&client).await.unwrap();
    let asked = &requests::<functions::payments::GetStarGiftAuctionState>(&dc)[0];
    assert_eq!(
        (&asked.auction, asked.version),
        (&types::InputStarGiftAuctionSlug { slug: "crown".into() }.into(), 0)
    );
    crown.send(&client, ada, GiftOptions::new()).await.unwrap();
    let enums::InputInvoice::StarGift(sent) = &requests::<functions::payments::GetPaymentForm>(&dc)[0].invoice else {
        panic!("a gift's invoice")
    };
    assert_eq!((sent.gift_id, &sent.peer), (3, &input_ada()));
    let asked = dc.calls().len();
    assert!(crown.buy(&client, ada, false).await.is_err());
    assert!(crown.wear(&client, None).await.is_err());
    assert!(crown
        .send_purchase_offer(&client, StarsAmount::stars(1), 60, None)
        .await
        .is_err());
    assert_eq!(dc.calls().len(), asked, "nothing is asked for a gift that isn't unique");

    let mut cake = Gift::from_raw(&unique("cake-1"));
    cake.unique.as_mut().unwrap().owner = Some(ada);
    cake.buy(&client, ada, true).await.unwrap();
    let enums::InputInvoice::StarGiftResale(bought) = &requests::<functions::payments::GetPaymentForm>(&dc)[1].invoice
    else {
        panic!("a resale invoice")
    };
    assert_eq!(
        (bought.slug.as_str(), bought.ton, &bought.to_id),
        ("cake-1", true, &input_ada())
    );
    cake.wear(&client, Some(99)).await.unwrap();
    assert_eq!(
        requests::<functions::account::UpdateEmojiStatus>(&dc)[0].emoji_status,
        types::InputEmojiStatusCollectible {
            collectible_id: 501,
            until: Some(99)
        }
        .into()
    );
    cake.send_purchase_offer(&client, StarsAmount::stars(90), 600, None)
        .await
        .unwrap();
    let offer = &requests::<functions::payments::SendStarGiftOffer>(&dc)[0];
    assert_eq!(
        (&offer.peer, offer.slug.as_str(), offer.duration),
        (&input_ada(), "cake-1", 600)
    );
    assert!(cake.auction_state(&client).await.is_err());
    cake.unique.as_mut().unwrap().owner = None;
    assert!(cake
        .send_purchase_offer(&client, StarsAmount::stars(90), 600, None)
        .await
        .is_err());
}
