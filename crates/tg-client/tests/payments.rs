//! Invoices, Stars and gifts, against a fake data centre.

mod common;

use common::*;
use tg_client::dispatcher::{Event, PreCheckoutQuery, ShippingQuery};
use tg_client::{
    CachedPeer, Client, GiftCollectionEdit, GiftOptions, GiftRef, InvoiceRef, NewInvoice, OrderInfo, PeerId, PeerKind,
    ResaleOrder, ShippingAddress, ShippingOption, StarsAmount, TransactionPeer,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
const CLUB: i64 = 77;
/// How many transactions the fake has.
const TRANSACTIONS: usize = 103;

fn hash(id: i64) -> i64 {
    id * 7
}

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn no_updates() -> enums::Updates {
    types::Updates {
        updates: Vec::new(),
        users: Vec::new(),
        chats: Vec::new(),
        date: 1_700_000_000,
        seq: 0,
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

fn gift(id: i64) -> enums::StarGift {
    types::StarGift {
        limited: true,
        sold_out: false,
        birthday: true,
        require_premium: false,
        limited_per_user: false,
        peer_color_available: false,
        auction: false,
        new: false,
        id,
        sticker: types::DocumentEmpty { id: 9 }.into(),
        stars: 50,
        availability_remains: Some(10),
        availability_total: Some(1000),
        availability_resale: None,
        convert_stars: 40,
        first_sale_date: None,
        last_sale_date: None,
        upgrade_stars: Some(25),
        resell_min_stars: None,
        title: Some("Cake".into()),
        released_by: None,
        per_user_total: None,
        per_user_remains: None,
        locked_until_date: None,
        auction_slug: None,
        gifts_per_round: None,
        auction_start_date: None,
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
        crafted: false,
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
        owner_id: Some(types::PeerUser { user_id: ADA }.into()),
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
        offer_min_stars: None,
        craft_chance_permille: None,
    }
    .into()
}

fn collection(id: i32, title: &str, count: i32) -> enums::StarGiftCollection {
    types::StarGiftCollection {
        collection_id: id,
        title: title.into(),
        icon: None,
        gifts_count: count,
        hash: 0,
    }
    .into()
}

fn saved(gift: enums::StarGift, msg_id: Option<i32>, saved_id: Option<i64>) -> enums::SavedStarGift {
    types::SavedStarGift {
        name_hidden: true,
        unsaved: true,
        refunded: false,
        can_upgrade: true,
        pinned_to_top: false,
        upgrade_separate: false,
        from_id: Some(types::PeerUser { user_id: ADA }.into()),
        date: 1_700_000_000,
        gift,
        message: Some(
            types::TextWithEntities {
                text: "happy birthday".into(),
                entities: Vec::new(),
            }
            .into(),
        ),
        msg_id,
        saved_id,
        convert_stars: Some(40),
        upgrade_stars: None,
        can_export_at: None,
        transfer_stars: Some(25),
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

fn transaction(n: usize) -> enums::StarsTransaction {
    let peer: enums::StarsTransactionPeer = if n == 0 {
        types::StarsTransactionPeer {
            peer: types::PeerUser { user_id: ADA }.into(),
        }
        .into()
    } else {
        enums::StarsTransactionPeer::Fragment
    };
    types::StarsTransaction {
        refund: n == 0,
        pending: false,
        failed: false,
        gift: false,
        reaction: false,
        stargift_upgrade: false,
        business_transfer: false,
        stargift_resale: false,
        posts_search: false,
        stargift_prepaid_upgrade: false,
        stargift_drop_original_details: false,
        phonegroup_message: false,
        stargift_auction_bid: false,
        offer: false,
        id: format!("t{n}"),
        amount: types::StarsAmount {
            amount: -(n as i64),
            nanos: 0,
        }
        .into(),
        date: 1_700_000_000 - n as i32,
        peer,
        title: Some("Coffee".into()),
        description: None,
        photo: None,
        transaction_date: None,
        transaction_url: None,
        bot_payload: Some(b"order-1".to_vec()),
        msg_id: None,
        extended_media: None,
        subscription_period: None,
        giveaway_post_id: None,
        stargift: (n == 0).then(|| gift(1)),
        floodskip_number: None,
        starref_commission_permille: None,
        starref_peer: None,
        starref_amount: None,
        paid_messages: None,
        premium_gift_months: None,
        ads_proceeds_from_date: None,
        ads_proceeds_to_date: None,
    }
    .into()
}

fn stars_status(history: Option<Vec<enums::StarsTransaction>>, next_offset: Option<&str>) -> Vec<Action> {
    result(enums::payments::StarsStatus::from(types::payments::StarsStatus {
        balance: types::StarsAmount { amount: 120, nanos: 5 }.into(),
        subscriptions: None,
        subscriptions_next_offset: None,
        subscriptions_missing_balance: None,
        history,
        next_offset: next_offset.map(Into::into),
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

async fn fake() -> FakeDc {
    FakeDc::start(2, |call| {
        if call.is::<functions::payments::ExportInvoice>() {
            result(enums::payments::ExportedInvoice::from(
                types::payments::ExportedInvoice {
                    url: "https://t.me/$abc".into(),
                },
            ))
        } else if call.is::<functions::messages::SetBotPrecheckoutResults>()
            || call.is::<functions::messages::SetBotShippingResults>()
            || call.is::<functions::payments::SaveStarGift>()
            || call.is::<functions::payments::ConvertStarGift>()
            || call.is::<functions::payments::ToggleStarGiftsPinnedToTop>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::payments::RefundStarsCharge>()
            || call.is::<functions::payments::UpgradeStarGift>()
            || call.is::<functions::payments::TransferStarGift>()
        {
            result(no_updates())
        } else if call.is::<functions::payments::GetStarsStatus>() {
            stars_status(None, None)
        } else if call.is::<functions::payments::GetStarsTransactions>() {
            let request = functions::payments::GetStarsTransactions::from_bytes(&call.query).unwrap();
            if matches!(request.peer, enums::InputPeer::Channel(_)) {
                // An empty page that still names a next one.
                return stars_status(Some(Vec::new()), Some("again"));
            }
            let start: usize = request.offset.strip_prefix('p').map_or(0, |n| n.parse().unwrap());
            let end = (start + request.limit as usize).min(TRANSACTIONS);
            let next = (end < TRANSACTIONS).then(|| format!("p{end}"));
            stars_status(Some((start..end).map(transaction).collect()), next.as_deref())
        } else if call.is::<functions::payments::GetPaymentForm>() {
            let request = functions::payments::GetPaymentForm::from_bytes(&call.query).unwrap();
            match request.invoice {
                enums::InputInvoice::Slug(slug) if slug.slug == "card" => {
                    vec![Action::Error(400, "TEST_ONLY_A_CARD_FORM")]
                }
                enums::InputInvoice::Message(_) | enums::InputInvoice::Slug(_) => {
                    result(enums::payments::PaymentForm::from(types::payments::PaymentFormStars {
                        form_id: 78,
                        bot_id: 9,
                        title: "Coffee".into(),
                        description: String::new(),
                        photo: None,
                        invoice: invoice(),
                        users: Vec::new(),
                    }))
                }
                _ => result(enums::payments::PaymentForm::from(
                    types::payments::PaymentFormStarGift {
                        form_id: 77,
                        invoice: invoice(),
                    },
                )),
            }
        } else if call.is::<functions::payments::SendStarsForm>() {
            result(enums::payments::PaymentResult::from(types::payments::PaymentResult {
                updates: no_updates(),
            }))
        } else if call.is::<functions::payments::GetStarGifts>() {
            result(enums::payments::StarGifts::from(types::payments::StarGifts {
                hash: 1,
                gifts: vec![gift(1), unique("cake-42")],
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::payments::CheckCanSendGift>() {
            let request = functions::payments::CheckCanSendGift::from_bytes(&call.query).unwrap();
            if request.gift_id == 1 {
                result(enums::payments::CheckCanSendGiftResult::Ok)
            } else {
                result(enums::payments::CheckCanSendGiftResult::from(
                    types::payments::CheckCanSendGiftResultFail {
                        reason: types::TextWithEntities {
                            text: "sold out".into(),
                            entities: Vec::new(),
                        }
                        .into(),
                    },
                ))
            }
        } else if call.is::<functions::payments::GetSavedStarGifts>() {
            let request = functions::payments::GetSavedStarGifts::from_bytes(&call.query).unwrap();
            let (gifts, next) = if request.offset.is_empty() {
                (
                    vec![saved(gift(1), Some(11), Some(3)), saved(unique("cake-42"), None, None)],
                    Some("2".to_owned()),
                )
            } else {
                (vec![saved(gift(1), None, Some(4))], None)
            };
            result(enums::payments::SavedStarGifts::from(types::payments::SavedStarGifts {
                count: 3,
                chat_notifications_enabled: None,
                gifts,
                next_offset: next,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::payments::GetSavedStarGift>() {
            result(enums::payments::SavedStarGifts::from(types::payments::SavedStarGifts {
                count: 1,
                chat_notifications_enabled: None,
                gifts: vec![saved(gift(1), Some(11), None)],
                next_offset: None,
                chats: Vec::new(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::payments::GetStarGiftCollections>() {
            result(enums::payments::StarGiftCollections::from(
                types::payments::StarGiftCollections {
                    collections: vec![collection(1, "Best", 2), collection(2, "Rest", 0)],
                },
            ))
        } else if call.is::<functions::payments::CreateStarGiftCollection>() {
            let request = functions::payments::CreateStarGiftCollection::from_bytes(&call.query).unwrap();
            result(collection(3, &request.title, request.stargift.len() as i32))
        } else if call.is::<functions::payments::UpdateStarGiftCollection>() {
            let request = functions::payments::UpdateStarGiftCollection::from_bytes(&call.query).unwrap();
            result(collection(
                request.collection_id,
                request.title.as_deref().unwrap_or("Best"),
                1,
            ))
        } else if call.is::<functions::payments::ReorderStarGiftCollections>()
            || call.is::<functions::payments::DeleteStarGiftCollection>()
        {
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::payments::UpdateStarGiftPrice>() {
            result(no_updates())
        } else if call.is::<functions::payments::GetResaleStarGifts>() {
            let request = functions::payments::GetResaleStarGifts::from_bytes(&call.query).unwrap();
            let (gifts, next) = match request.offset.as_str() {
                "" => (vec![unique("cake-1"), unique("cake-2")], Some("2".to_owned())),
                "2" => (vec![unique("cake-3")], Some("3".to_owned())),
                // An empty page that still names a next one.
                _ => (Vec::new(), Some("4".to_owned())),
            };
            result(enums::payments::ResaleStarGifts::from(
                types::payments::ResaleStarGifts {
                    count: 3,
                    gifts,
                    next_offset: next,
                    attributes: None,
                    attributes_hash: None,
                    chats: Vec::new(),
                    counters: None,
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::payments::GetUniqueStarGift>() {
            result(enums::payments::UniqueStarGift::from(types::payments::UniqueStarGift {
                gift: unique("cake-42"),
                chats: Vec::new(),
                users: Vec::new(),
            }))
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
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![
        known(PeerId::Channel(CLUB), PeerKind::Broadcast),
        known(PeerId::User(ADA), PeerKind::User),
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

fn ada() -> enums::InputPeer {
    types::InputPeerUser {
        user_id: ADA,
        access_hash: hash(ADA),
    }
    .into()
}

#[test]
fn invoices_become_media() {
    let invoice = NewInvoice::new("Coffee", "A cup", b"order-2", "USD")
        .price("Coffee", 499)
        .price("Tax", 50)
        .provider("TOKEN")
        .provider_data(r#"{"a":1}"#)
        .photo_url("https://example.com/coffee.jpg")
        .start_param("coffee")
        .tips(1000, &[100, 200])
        .need_name()
        .need_phone()
        .need_email()
        .need_shipping_address()
        .flexible()
        .test();
    let enums::InputMedia::Invoice(media) = enums::InputMedia::from(invoice) else {
        panic!("not an invoice");
    };
    assert_eq!((media.title.as_str(), media.description.as_str()), ("Coffee", "A cup"));
    assert_eq!(media.payload, b"order-2");
    assert_eq!(media.provider.as_deref(), Some("TOKEN"));
    let enums::DataJSON::DataJSON(data) = &media.provider_data;
    assert_eq!(data.data, r#"{"a":1}"#);
    let Some(enums::InputWebDocument::InputWebDocument(photo)) = &media.photo else {
        panic!("no photo");
    };
    assert_eq!(photo.url, "https://example.com/coffee.jpg");
    assert_eq!(media.start_param.as_deref(), Some("coffee"));
    let enums::Invoice::Invoice(invoice) = &media.invoice;
    assert_eq!(invoice.currency, "USD");
    assert_eq!(
        invoice.prices,
        [
            types::LabeledPrice {
                label: "Coffee".into(),
                amount: 499
            }
            .into(),
            types::LabeledPrice {
                label: "Tax".into(),
                amount: 50
            }
            .into(),
        ]
    );
    assert_eq!(
        (invoice.max_tip_amount, invoice.suggested_tip_amounts.as_deref()),
        (Some(1000), Some(&[100, 200][..]))
    );
    assert!(invoice.name_requested && invoice.phone_requested && invoice.email_requested);
    assert!(invoice.shipping_address_requested && invoice.flexible && invoice.test);
    assert!(!invoice.phone_to_provider && !invoice.email_to_provider && !invoice.recurring);

    let enums::InputMedia::Invoice(media) = NewInvoice::stars("Coffee", "A cup", b"1", 50).monthly().into() else {
        panic!("not an invoice");
    };
    let enums::Invoice::Invoice(invoice) = &media.invoice;
    assert_eq!(invoice.currency, "XTR");
    assert_eq!(
        invoice.prices,
        [types::LabeledPrice {
            label: "Coffee".into(),
            amount: 50
        }
        .into()]
    );
    assert_eq!((invoice.max_tip_amount, &invoice.suggested_tip_amounts), (None, &None));
    assert_eq!(invoice.subscription_period, Some(30 * 24 * 3600));
    assert!(!invoice.test && !invoice.flexible && !invoice.name_requested);
    assert_eq!((media.provider, media.photo), (None, None));
    let enums::DataJSON::DataJSON(data) = &media.provider_data;
    assert_eq!(data.data, "{}");

    assert_eq!(
        InvoiceRef::link("https://t.me/$abc"),
        Some(InvoiceRef::Slug("abc".into()))
    );
    assert_eq!(
        InvoiceRef::link("t.me/invoice/xyz"),
        Some(InvoiceRef::Slug("xyz".into()))
    );
    assert_eq!(InvoiceRef::link("https://t.me/$"), None);
    assert_eq!(InvoiceRef::link("https://t.me/durov"), None);
}

#[tokio::test]
async fn bots_answer_for_payments() {
    let dc = fake().await;
    let client = client(&dc).await;

    let link = client
        .create_invoice_link(NewInvoice::stars("Coffee", "A cup", b"1", 50))
        .await
        .unwrap();
    assert_eq!(link, "https://t.me/$abc");
    assert!(matches!(
        requests::<functions::payments::ExportInvoice>(&dc)[0].invoice_media,
        enums::InputMedia::Invoice(_)
    ));

    client.answer_pre_checkout_query(5, None).await.unwrap();
    client
        .answer_pre_checkout_query(6, Some("out of coffee"))
        .await
        .unwrap();
    let answers = requests::<functions::messages::SetBotPrecheckoutResults>(&dc);
    assert_eq!(
        answers
            .iter()
            .map(|answer| (answer.query_id, answer.success, answer.error.clone()))
            .collect::<Vec<_>>(),
        [(5, true, None), (6, false, Some("out of coffee".into()))]
    );

    let options = vec![ShippingOption::new("post", "By post").price("Post", 300)];
    client.answer_shipping_query(7, Ok(options)).await.unwrap();
    client
        .answer_shipping_query(8, Err("we don't ship there".into()))
        .await
        .unwrap();
    let answers = requests::<functions::messages::SetBotShippingResults>(&dc);
    assert_eq!(answers[0].query_id, 7);
    assert_eq!(answers[0].error, None);
    assert_eq!(
        answers[0].shipping_options,
        Some(vec![types::ShippingOption {
            id: "post".into(),
            title: "By post".into(),
            prices: vec![types::LabeledPrice {
                label: "Post".into(),
                amount: 300
            }
            .into()],
        }
        .into()])
    );
    assert_eq!(
        (
            answers[1].query_id,
            answers[1].error.as_deref(),
            &answers[1].shipping_options
        ),
        (8, Some("we don't ship there"), &None)
    );

    client.refund_stars(PeerId::User(ADA), "charge-1").await.unwrap();
    let refund = &requests::<functions::payments::RefundStarsCharge>(&dc)[0];
    assert_eq!(refund.charge_id, "charge-1");
    assert!(matches!(refund.user_id, enums::InputUser::InputUser(_)));
}

#[tokio::test]
async fn stars_are_counted_and_spent() {
    let dc = fake().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);

    assert_eq!(
        client.stars_balance(me).await.unwrap(),
        StarsAmount {
            amount: 120,
            nanos: 5,
            ton: false
        }
    );
    assert_eq!(
        requests::<functions::payments::GetStarsStatus>(&dc)[0].peer,
        enums::InputPeer::InputPeerSelf
    );

    let mut all = client.stars_transactions(me);
    let mut ids = Vec::new();
    while let Some(transaction) = all.next().await.unwrap() {
        if ids.is_empty() {
            assert_eq!(transaction.peer, TransactionPeer::Chat(PeerId::User(ADA)));
            assert!(transaction.refund);
            assert_eq!(transaction.payload.as_deref(), Some(&b"order-1"[..]));
            assert_eq!(transaction.star_gift.as_ref().map(|gift| gift.id), Some(1));
        }
        ids.push(transaction.id);
    }
    assert_eq!(ids.len(), TRANSACTIONS);
    assert_eq!(ids[100], "t100");
    let mut some = client.stars_transactions(me).inbound().outbound().ascending().limit(2);
    let first = some.next().await.unwrap().unwrap();
    assert_eq!(
        (first.amount.amount, first.peer),
        (0, TransactionPeer::Chat(PeerId::User(ADA)))
    );
    assert_eq!(some.next().await.unwrap().unwrap().peer, TransactionPeer::Fragment);
    assert!(some.next().await.unwrap().is_none());
    let asked = requests::<functions::payments::GetStarsTransactions>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|request| (
                request.offset.as_str(),
                request.limit,
                request.inbound,
                request.outbound,
                request.ascending
            ))
            .collect::<Vec<_>>(),
        [
            ("", 100, false, false, false),
            ("p100", 100, false, false, false),
            ("", 2, true, true, true)
        ]
    );

    let mut none = client.stars_transactions(PeerId::Channel(CLUB));
    assert!(none.next().await.unwrap().is_none());
    assert!(none.next().await.unwrap().is_none());
    assert_eq!(
        requests::<functions::payments::GetStarsTransactions>(&dc).len(),
        4,
        "an empty page ends the list"
    );

    client
        .pay_with_stars(InvoiceRef::Message(PeerId::User(ADA), 12))
        .await
        .unwrap();
    client.pay_with_stars(InvoiceRef::Slug("abc".into())).await.unwrap();
    assert!(client.pay_with_stars(InvoiceRef::Slug("card".into())).await.is_err());
    let forms = requests::<functions::payments::SendStarsForm>(&dc);
    assert_eq!(forms.len(), 2);
    assert_eq!(forms[0].form_id, 78);
    let enums::InputInvoice::Message(message) = &forms[0].invoice else {
        panic!("not the message's invoice: {:?}", forms[0].invoice);
    };
    assert_eq!((&message.peer, message.msg_id), (&ada(), 12));
    assert!(matches!(&forms[1].invoice, enums::InputInvoice::Slug(slug) if slug.slug == "abc"));
}

#[tokio::test]
async fn gifts_are_sent_and_kept() {
    let dc = fake().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);
    let club = PeerId::Channel(CLUB);

    let gifts = client.available_gifts().await.unwrap();
    assert_eq!(gifts.len(), 2);
    let cake = &gifts[0];
    assert_eq!(
        (cake.id, cake.stars, cake.convert_stars, cake.upgrade_stars),
        (1, 50, 40, Some(25))
    );
    assert_eq!((cake.remaining, cake.total), (Some(10), Some(1000)));
    assert!(cake.limited && cake.birthday && !cake.sold_out && cake.unique.is_none());
    assert_eq!(cake.title.as_deref(), Some("Cake"));
    let unique = gifts[1].unique.as_ref().unwrap();
    assert_eq!(
        (unique.gift_id, unique.number, unique.owner, unique.issued),
        (1, 42, Some(PeerId::User(ADA)), 300)
    );
    assert_eq!(unique.link(), "https://t.me/nft/cake-42");

    assert_eq!(client.check_gift(1).await.unwrap(), None);
    assert_eq!(client.check_gift(2).await.unwrap().as_deref(), Some("sold out"));

    client
        .send_gift(
            PeerId::User(ADA),
            1,
            GiftOptions::new().markdown("**happy** birthday").hide_name(),
        )
        .await
        .unwrap();
    client
        .send_gift(
            club,
            1,
            GiftOptions::new().markdown("**gone**").text("plain").pay_for_upgrade(),
        )
        .await
        .unwrap();
    let forms = requests::<functions::payments::GetPaymentForm>(&dc);
    let enums::InputInvoice::StarGift(sent) = &forms[0].invoice else {
        panic!("not a gift");
    };
    assert_eq!((&sent.peer, sent.gift_id), (&ada(), 1));
    assert!(sent.hide_name && !sent.include_upgrade);
    let Some(enums::TextWithEntities::TextWithEntities(text)) = &sent.message else {
        panic!("no text");
    };
    assert_eq!((text.text.as_str(), text.entities.len()), ("happy birthday", 1));
    let enums::InputInvoice::StarGift(sent) = &forms[1].invoice else {
        panic!("not a gift");
    };
    assert!(sent.include_upgrade && !sent.hide_name);
    let Some(enums::TextWithEntities::TextWithEntities(text)) = &sent.message else {
        panic!("no text");
    };
    assert_eq!((text.text.as_str(), text.entities.len()), ("plain", 0));
    let paid = requests::<functions::payments::SendStarsForm>(&dc);
    assert_eq!(paid.len(), 2);
    assert_eq!((paid[0].form_id, &paid[0].invoice), (77, &forms[0].invoice));

    let mut mine = client.saved_gifts(me);
    let mut received = Vec::new();
    while let Some(gift) = mine.next().await.unwrap() {
        received.push(gift);
    }
    assert_eq!(
        received.iter().map(|gift| gift.reference.clone()).collect::<Vec<_>>(),
        [
            Some(GiftRef::Message(11)),
            Some(GiftRef::Slug("cake-42".into())),
            Some(GiftRef::Chat(me, 4))
        ]
    );
    let first = &received[0];
    assert_eq!(
        (first.from, first.text.as_str()),
        (Some(PeerId::User(ADA)), "happy birthday")
    );
    assert!(first.name_hidden && first.hidden && first.can_upgrade && !first.pinned && !first.refunded);
    assert_eq!((first.convert_stars, first.transfer_stars), (Some(40), Some(25)));
    let mut theirs = client
        .saved_gifts(club)
        .exclude_hidden()
        .exclude_shown()
        .exclude_unlimited()
        .exclude_unique()
        .sort_by_value()
        .limit(1);
    let gift = theirs.next().await.unwrap().unwrap();
    assert_eq!(
        gift.reference,
        Some(GiftRef::Chat(club, 3)),
        "a channel's gift goes by its saved id"
    );
    assert!(theirs.next().await.unwrap().is_none());
    let asked = requests::<functions::payments::GetSavedStarGifts>(&dc);
    assert_eq!(
        asked
            .iter()
            .map(|request| (request.offset.as_str(), request.limit))
            .collect::<Vec<_>>(),
        [("", 100), ("2", 100), ("", 1)]
    );
    assert!(!asked[0].exclude_unsaved && !asked[0].sort_by_value);
    let filtered = &asked[2];
    assert!(filtered.exclude_unsaved && filtered.exclude_saved && filtered.exclude_unlimited);
    assert!(filtered.exclude_unique && filtered.sort_by_value);

    let by_ref = client.saved_gifts_by_ref(me, &[GiftRef::Message(11)]).await.unwrap();
    assert_eq!(by_ref[0].reference, Some(GiftRef::Message(11)));
    assert_eq!(client.unique_gift("cake-42").await.unwrap().id, 501);
}

#[tokio::test]
async fn received_gifts_are_managed() {
    let dc = fake().await;
    let client = client(&dc).await;
    let club = PeerId::Channel(CLUB);
    let in_club = GiftRef::Chat(club, 3);
    let slug = GiftRef::Slug("cake-42".into());

    client.show_gift(&GiftRef::Message(11), false).await.unwrap();
    client.show_gift(&in_club, true).await.unwrap();
    client.convert_gift(&GiftRef::Message(11)).await.unwrap();
    client.upgrade_gift(&GiftRef::Message(11), true, false).await.unwrap();
    client.upgrade_gift(&in_club, false, true).await.unwrap();
    client.transfer_gift(&slug, PeerId::User(ADA), false).await.unwrap();
    client.transfer_gift(&slug, club, true).await.unwrap();
    client.pin_gifts(club, &[in_club.clone(), slug.clone()]).await.unwrap();

    let user_gift: enums::InputSavedStarGift = types::InputSavedStarGiftUser { msg_id: 11 }.into();
    let club_gift: enums::InputSavedStarGift = types::InputSavedStarGiftChat {
        peer: types::InputPeerChannel {
            channel_id: CLUB,
            access_hash: hash(CLUB),
        }
        .into(),
        saved_id: 3,
    }
    .into();
    let slug_gift: enums::InputSavedStarGift = types::InputSavedStarGiftSlug { slug: "cake-42".into() }.into();

    let saved = requests::<functions::payments::SaveStarGift>(&dc);
    assert_eq!((saved[0].unsave, &saved[0].stargift), (true, &user_gift));
    assert_eq!((saved[1].unsave, &saved[1].stargift), (false, &club_gift));
    assert_eq!(
        requests::<functions::payments::ConvertStarGift>(&dc)[0].stargift,
        user_gift
    );
    let upgraded = requests::<functions::payments::UpgradeStarGift>(&dc);
    assert_eq!(upgraded.len(), 1, "the paid upgrade goes through a form");
    assert!(upgraded[0].keep_original_details);
    let forms = requests::<functions::payments::SendStarsForm>(&dc);
    let enums::InputInvoice::StarGiftUpgrade(upgrade) = &forms[0].invoice else {
        panic!("not an upgrade: {:?}", forms[0].invoice);
    };
    assert_eq!((&upgrade.stargift, upgrade.keep_original_details), (&club_gift, false));
    let transferred = requests::<functions::payments::TransferStarGift>(&dc);
    assert_eq!((&transferred[0].stargift, &transferred[0].to_id), (&slug_gift, &ada()));
    assert_eq!(transferred.len(), 1);
    let enums::InputInvoice::StarGiftTransfer(transfer) = &forms[1].invoice else {
        panic!("not a transfer: {:?}", forms[1].invoice);
    };
    assert_eq!(transfer.stargift, slug_gift);
    assert!(matches!(transfer.to_id, enums::InputPeer::Channel(_)));
    let pinned = &requests::<functions::payments::ToggleStarGiftsPinnedToTop>(&dc)[0];
    assert_eq!(pinned.stargift, [club_gift, slug_gift]);
}

#[tokio::test]
async fn gifts_are_collected_and_resold() {
    let dc = fake().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);
    let gifts = [GiftRef::Message(11), GiftRef::Slug("cake-42".into())];

    let collections = client.gift_collections(me).await.unwrap();
    assert_eq!(
        collections
            .iter()
            .map(|c| (c.id, c.title.as_str(), c.gift_count))
            .collect::<Vec<_>>(),
        [(1, "Best", 2), (2, "Rest", 0)]
    );
    let made = client.create_gift_collection(me, "New", &gifts).await.unwrap();
    assert_eq!((made.id, made.title.as_str(), made.gift_count), (3, "New", 2));
    let create = &requests::<functions::payments::CreateStarGiftCollection>(&dc)[0];
    assert_eq!(
        create.stargift,
        [
            types::InputSavedStarGiftUser { msg_id: 11 }.into(),
            types::InputSavedStarGiftSlug { slug: "cake-42".into() }.into(),
        ]
    );

    let edit = GiftCollectionEdit {
        title: Some("Top".into()),
        add: Some(vec![gifts[0].clone()]),
        remove: Some(vec![gifts[1].clone()]),
        order: None,
    };
    assert_eq!(client.edit_gift_collection(me, 1, edit).await.unwrap().title, "Top");
    client
        .edit_gift_collection(me, 2, GiftCollectionEdit::default())
        .await
        .unwrap();
    let edits = requests::<functions::payments::UpdateStarGiftCollection>(&dc);
    assert_eq!((edits[0].collection_id, edits[0].title.as_deref()), (1, Some("Top")));
    assert_eq!(
        edits[0].add_stargift,
        Some(vec![types::InputSavedStarGiftUser { msg_id: 11 }.into()])
    );
    assert_eq!(
        edits[0].delete_stargift,
        Some(vec![types::InputSavedStarGiftSlug { slug: "cake-42".into() }.into()])
    );
    assert_eq!(edits[0].order, None);
    assert_eq!(
        (&edits[1].title, &edits[1].add_stargift, &edits[1].delete_stargift),
        (&None, &None, &None)
    );
    client.reorder_gift_collections(me, &[2, 1]).await.unwrap();
    assert_eq!(
        requests::<functions::payments::ReorderStarGiftCollections>(&dc)[0].order,
        [2, 1]
    );
    client.delete_gift_collection(me, 2).await.unwrap();
    assert_eq!(
        requests::<functions::payments::DeleteStarGiftCollection>(&dc)[0].collection_id,
        2
    );

    let mut in_collection = client.saved_gifts(me).collection(1);
    in_collection.next().await.unwrap();
    assert_eq!(
        requests::<functions::payments::GetSavedStarGifts>(&dc)[0].collection_id,
        Some(1)
    );

    let mut on_sale = client.resale_gifts(1, ResaleOrder::Price);
    let mut slugs = Vec::new();
    while let Some(gift) = on_sale.next().await.unwrap() {
        slugs.push(gift.unique.unwrap().slug);
    }
    assert_eq!(slugs, ["cake-1", "cake-2", "cake-3"]);
    // An empty page ends it, even one that names a next.
    assert!(on_sale.next().await.unwrap().is_none());
    let mut by_number = client.resale_gifts(1, ResaleOrder::Number).limit(1);
    assert!(by_number.next().await.unwrap().is_some());
    assert!(by_number.next().await.unwrap().is_none());
    let pages = requests::<functions::payments::GetResaleStarGifts>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (
                page.offset.as_str(),
                page.limit,
                page.sort_by_price,
                page.sort_by_num,
                page.gift_id
            ))
            .collect::<Vec<_>>(),
        [
            ("", 100, true, false, 1),
            ("2", 100, true, false, 1),
            ("3", 100, true, false, 1),
            ("", 1, false, true, 1)
        ]
    );
    assert!(!client
        .resale_gifts(1, ResaleOrder::Date)
        .next()
        .await
        .unwrap()
        .is_none());
    let last = requests::<functions::payments::GetResaleStarGifts>(&dc).pop().unwrap();
    assert_eq!((last.sort_by_price, last.sort_by_num), (false, false));

    client
        .set_gift_price(&gifts[1], Some(StarsAmount::stars(500)))
        .await
        .unwrap();
    client.set_gift_price(&gifts[1], None).await.unwrap();
    let prices = requests::<functions::payments::UpdateStarGiftPrice>(&dc);
    assert_eq!(
        prices[0].stargift,
        types::InputSavedStarGiftSlug { slug: "cake-42".into() }.into()
    );
    assert_eq!(
        (&prices[0].resell_amount, &prices[1].resell_amount),
        (
            &types::StarsAmount { amount: 500, nanos: 0 }.into(),
            &types::StarsAmount { amount: 0, nanos: 0 }.into()
        )
    );
    assert_eq!(
        StarsAmount {
            amount: 7,
            nanos: 0,
            ton: true
        }
        .to_raw(),
        types::StarsTonAmount { amount: 7 }.into()
    );
    assert_eq!(
        StarsAmount {
            amount: 7,
            nanos: 5,
            ton: false
        }
        .to_raw(),
        types::StarsAmount { amount: 7, nanos: 5 }.into()
    );

    client.buy_resale_gift("cake-2", PeerId::User(ADA), true).await.unwrap();
    let forms = requests::<functions::payments::GetPaymentForm>(&dc);
    let enums::InputInvoice::StarGiftResale(invoice) = &forms.last().unwrap().invoice else {
        panic!("not a resale invoice")
    };
    assert_eq!(
        (invoice.slug.as_str(), &invoice.to_id, invoice.ton),
        ("cake-2", &ada(), true)
    );
    assert_eq!(
        requests::<functions::payments::SendStarsForm>(&dc)
            .last()
            .unwrap()
            .form_id,
        77
    );
}

#[test]
fn payment_queries_become_events() {
    let address: enums::PostAddress = types::PostAddress {
        street_line1: "1 Main St".into(),
        street_line2: String::new(),
        city: "Springfield".into(),
        state: "IL".into(),
        country_iso2: "US".into(),
        post_code: "62701".into(),
    }
    .into();
    let update: enums::Update = types::UpdateBotPrecheckoutQuery {
        query_id: 5,
        user_id: ADA,
        payload: b"order-1".to_vec(),
        info: Some(
            types::PaymentRequestedInfo {
                name: Some("Ada".into()),
                phone: None,
                email: Some("ada@example.com".into()),
                shipping_address: Some(address.clone()),
            }
            .into(),
        ),
        shipping_option_id: Some("post".into()),
        currency: "USD".into(),
        total_amount: 849,
    }
    .into();
    let Event::PreCheckoutQuery(query) = Event::from_update(&update) else {
        panic!("not a pre-checkout query");
    };
    let shipping = ShippingAddress {
        street_line1: "1 Main St".into(),
        street_line2: String::new(),
        city: "Springfield".into(),
        state: "IL".into(),
        country_code: "US".into(),
        post_code: "62701".into(),
    };
    assert_eq!(
        query,
        PreCheckoutQuery {
            id: 5,
            user: PeerId::User(ADA),
            payload: b"order-1".to_vec(),
            currency: "USD".into(),
            total_amount: 849,
            shipping_option_id: Some("post".into()),
            info: Some(OrderInfo {
                name: Some("Ada".into()),
                phone: None,
                email: Some("ada@example.com".into()),
                shipping_address: Some(shipping.clone()),
            }),
        }
    );

    let update: enums::Update = types::UpdateBotShippingQuery {
        query_id: 6,
        user_id: ADA,
        payload: b"order-2".to_vec(),
        shipping_address: address,
    }
    .into();
    let Event::ShippingQuery(query) = Event::from_update(&update) else {
        panic!("not a shipping query");
    };
    assert_eq!(
        query,
        ShippingQuery {
            id: 6,
            user: PeerId::User(ADA),
            payload: b"order-2".to_vec(),
            address: shipping,
        }
    );
}

#[tokio::test]
async fn a_received_gift_manages_itself() {
    let dc = fake().await;
    let client = client(&dc).await;
    let me = PeerId::User(ME);
    let mut mine = client.saved_gifts(me);
    let gift = mine.next().await.unwrap().unwrap();
    assert_eq!(gift.reference, Some(GiftRef::Message(11)));
    let user_gift: enums::InputSavedStarGift = types::InputSavedStarGiftUser { msg_id: 11 }.into();

    gift.hide(&client).await.unwrap();
    gift.show(&client).await.unwrap();
    let saved = requests::<functions::payments::SaveStarGift>(&dc);
    assert_eq!(
        saved.iter().map(|s| (s.unsave, s.stargift.clone())).collect::<Vec<_>>(),
        [(true, user_gift.clone()), (false, user_gift.clone())]
    );
    gift.convert(&client).await.unwrap();
    assert_eq!(
        requests::<functions::payments::ConvertStarGift>(&dc)[0].stargift,
        user_gift
    );
    gift.upgrade(&client, true, false).await.unwrap();
    let upgraded = &requests::<functions::payments::UpgradeStarGift>(&dc)[0];
    assert_eq!((&upgraded.stargift, upgraded.keep_original_details), (&user_gift, true));
    gift.transfer(&client, PeerId::User(ADA), false).await.unwrap();
    let transferred = &requests::<functions::payments::TransferStarGift>(&dc)[0];
    assert_eq!((&transferred.stargift, &transferred.to_id), (&user_gift, &ada()));
    gift.set_price(&client, Some(StarsAmount::stars(9))).await.unwrap();
    assert_eq!(
        requests::<functions::payments::UpdateStarGiftPrice>(&dc)[0].stargift,
        user_gift
    );

    let mut lost = gift.clone();
    lost.reference = None;
    let asked = dc.calls().len();
    assert!(lost.show(&client).await.is_err());
    assert!(lost.hide(&client).await.is_err());
    assert!(lost.convert(&client).await.is_err());
    assert!(lost.upgrade(&client, false, false).await.is_err());
    assert!(lost.transfer(&client, me, false).await.is_err());
    assert!(lost.set_price(&client, None).await.is_err());
    assert_eq!(dc.calls().len(), asked);
}
