//! Payment forms, receipts, gift codes and bot profiles, against a fake
//! data centre.

mod common;

use common::*;
use tg_client::{
    CachedPeer, Client, InvoiceRef, OrderInfo, PaymentCredentials, PaymentResult, PeerId, PeerKind, ShippingAddress,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const SHOP_BOT: i64 = 7;
const ADA: i64 = 6;
const NEWS: i64 = 300;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn price(label: &str, amount: i64) -> enums::LabeledPrice {
    types::LabeledPrice {
        label: label.into(),
        amount,
    }
    .into()
}

fn invoice(currency: &str) -> enums::Invoice {
    types::Invoice {
        test: true,
        name_requested: true,
        phone_requested: false,
        email_requested: true,
        shipping_address_requested: true,
        flexible: true,
        phone_to_provider: false,
        email_to_provider: false,
        recurring: false,
        currency: currency.into(),
        prices: vec![price("Pizza", 1200), price("Delivery", 300)],
        max_tip_amount: Some(500),
        suggested_tip_amounts: Some(vec![100, 200]),
        terms_url: Some("https://shop.example/terms".into()),
        subscription_period: None,
    }
    .into()
}

fn address() -> types::PostAddress {
    types::PostAddress {
        street_line1: "Main Street 1".into(),
        street_line2: String::new(),
        city: "Berlin".into(),
        state: String::new(),
        country_iso2: "DE".into(),
        post_code: "10115".into(),
    }
}

fn saved_info() -> enums::PaymentRequestedInfo {
    types::PaymentRequestedInfo {
        name: Some("Ada".into()),
        phone: None,
        email: Some("ada@example.com".into()),
        shipping_address: Some(address().into()),
    }
    .into()
}

fn shipping() -> enums::ShippingOption {
    types::ShippingOption {
        id: "fast".into(),
        title: "Fast".into(),
        prices: vec![price("Courier", 400)],
    }
    .into()
}

async fn fake() -> FakeDc {
    let password = std::sync::Arc::new(std::sync::Mutex::new(common::password::PasswordServer::new("pw")));
    FakeDc::start(2, move |call| {
        if call.is::<functions::payments::GetPaymentForm>() {
            let request = functions::payments::GetPaymentForm::from_bytes(&call.query).unwrap();
            if let enums::InputInvoice::Slug(slug) = &request.invoice {
                if slug.slug == "stars" {
                    return result(enums::payments::PaymentForm::from(types::payments::PaymentFormStars {
                        form_id: 2,
                        bot_id: SHOP_BOT,
                        title: "Coins".into(),
                        description: "In game".into(),
                        photo: None,
                        invoice: invoice("XTR"),
                        users: Vec::new(),
                    }));
                }
            }
            result(enums::payments::PaymentForm::from(types::payments::PaymentForm {
                can_save_credentials: true,
                password_missing: true,
                form_id: 1,
                bot_id: SHOP_BOT,
                title: "Pizza".into(),
                description: "Large".into(),
                photo: None,
                invoice: invoice("EUR"),
                provider_id: 9,
                url: "https://pay.example/form".into(),
                native_provider: Some("stripe".into()),
                native_params: Some(
                    types::DataJSON {
                        data: r#"{"publishable_key":"pk"}"#.into(),
                    }
                    .into(),
                ),
                additional_methods: Some(vec![types::PaymentFormMethod {
                    url: "https://pay.example/other".into(),
                    title: "Other".into(),
                }
                .into()]),
                saved_info: Some(saved_info()),
                saved_credentials: Some(vec![types::PaymentSavedCredentialsCard {
                    id: "card1".into(),
                    title: "•••• 4242".into(),
                }
                .into()]),
                users: vec![fake_user(SHOP_BOT, SHOP_BOT * 7, "Shop", "shop_bot")],
            }))
        } else if call.is::<functions::payments::ValidateRequestedInfo>() {
            result(enums::payments::ValidatedRequestedInfo::from(
                types::payments::ValidatedRequestedInfo {
                    id: Some("info1".into()),
                    shipping_options: Some(vec![shipping()]),
                },
            ))
        } else if call.is::<functions::payments::SendPaymentForm>() {
            let request = functions::payments::SendPaymentForm::from_bytes(&call.query).unwrap();
            match request.credentials {
                enums::InputPaymentCredentials::Saved(_) => result(enums::payments::PaymentResult::from(
                    types::payments::PaymentVerificationNeeded {
                        url: "https://pay.example/3ds".into(),
                    },
                )),
                _ => result(enums::payments::PaymentResult::from(types::payments::PaymentResult {
                    updates: types::Updates {
                        updates: Vec::new(),
                        users: Vec::new(),
                        chats: Vec::new(),
                        date: 1,
                        seq: 0,
                    }
                    .into(),
                })),
            }
        } else if call.is::<functions::payments::GetPaymentReceipt>() {
            let request = functions::payments::GetPaymentReceipt::from_bytes(&call.query).unwrap();
            if request.msg_id == 2 {
                return result(enums::payments::PaymentReceipt::from(
                    types::payments::PaymentReceiptStars {
                        date: 6,
                        bot_id: SHOP_BOT,
                        title: "Coins".into(),
                        description: "In game".into(),
                        photo: None,
                        invoice: invoice("XTR"),
                        currency: "XTR".into(),
                        total_amount: 50,
                        transaction_id: "tx9".into(),
                        users: Vec::new(),
                    },
                ));
            }
            result(enums::payments::PaymentReceipt::from(types::payments::PaymentReceipt {
                date: 5,
                bot_id: SHOP_BOT,
                provider_id: 9,
                title: "Pizza".into(),
                description: "Large".into(),
                photo: None,
                invoice: invoice("EUR"),
                info: Some(saved_info()),
                shipping: Some(shipping()),
                tip_amount: Some(100),
                currency: "EUR".into(),
                total_amount: 2000,
                credentials_title: "•••• 4242".into(),
                users: Vec::new(),
            }))
        } else if call.is::<functions::account::GetPassword>() {
            vec![Action::Result(password.lock().unwrap().password().to_bytes())]
        } else if call.is::<functions::account::GetTmpPassword>() {
            let request = functions::account::GetTmpPassword::from_bytes(&call.query).unwrap();
            match password.lock().unwrap().verify(&request.password) {
                Ok(()) => result(enums::account::TmpPassword::from(types::account::TmpPassword {
                    tmp_password: vec![request.period as u8, 9],
                    valid_until: 100,
                })),
                Err(name) => vec![Action::Error(400, name)],
            }
        } else if call.is::<functions::payments::GetSavedInfo>() {
            result(enums::payments::SavedInfo::from(types::payments::SavedInfo {
                has_saved_credentials: true,
                saved_info: Some(saved_info()),
            }))
        } else if call.is::<functions::payments::ClearSavedInfo>() {
            result(true)
        } else if call.is::<functions::payments::CheckGiftCode>() {
            result(enums::payments::CheckedGiftCode::from(
                types::payments::CheckedGiftCode {
                    via_giveaway: true,
                    from_id: Some(types::PeerChannel { channel_id: NEWS }.into()),
                    giveaway_msg_id: Some(44),
                    to_id: Some(ADA),
                    date: 10,
                    days: 90,
                    used_date: None,
                    chats: Vec::new(),
                    users: Vec::new(),
                },
            ))
        } else if call.is::<functions::payments::ApplyGiftCode>() {
            result(enums::Updates::from(types::Updates {
                updates: Vec::new(),
                users: Vec::new(),
                chats: Vec::new(),
                date: 1,
                seq: 0,
            }))
        } else if call.is::<functions::bots::GetBotInfo>() {
            let request = functions::bots::GetBotInfo::from_bytes(&call.query).unwrap();
            result(enums::bots::BotInfo::from(types::bots::BotInfo {
                name: format!("Shop {}", request.lang_code),
                about: "Sells pizza".into(),
                description: "Order here".into(),
            }))
        } else if call.is::<functions::bots::SetBotInfo>() {
            result(true)
        } else if call.is::<functions::bots::GetAdminedBots>() {
            result(vec![fake_user(SHOP_BOT, SHOP_BOT * 7, "Shop", "shop_bot")])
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
    session.user_id = Some(1000);
    session.peers = vec![
        known(PeerId::User(SHOP_BOT), PeerKind::User),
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

fn the_address() -> ShippingAddress {
    ShippingAddress {
        street_line1: "Main Street 1".into(),
        street_line2: String::new(),
        city: "Berlin".into(),
        state: String::new(),
        country_code: "DE".into(),
        post_code: "10115".into(),
    }
}

#[tokio::test]
async fn an_invoice_is_paid_through_its_provider() {
    let dc = fake().await;
    let client = client(&dc).await;
    let shop = PeerId::User(SHOP_BOT);

    let form = client.payment_form(InvoiceRef::Message(shop, 30)).await.unwrap();
    assert_eq!(
        (form.form_id, form.bot, form.title.as_str(), form.description.as_str()),
        (1, shop, "Pizza", "Large")
    );
    assert_eq!(form.currency, "EUR");
    assert_eq!(form.prices, [("Pizza".to_owned(), 1200), ("Delivery".to_owned(), 300)]);
    assert_eq!(form.total(), 1500);
    assert!(!form.stars && form.test && form.flexible);
    assert_eq!(
        (
            form.need_name,
            form.need_phone,
            form.need_email,
            form.need_shipping_address
        ),
        (true, false, true, true)
    );
    assert_eq!((form.max_tip, &form.suggested_tips[..]), (Some(500), &[100, 200][..]));
    assert_eq!(form.terms_url.as_deref(), Some("https://shop.example/terms"));
    assert_eq!((form.provider_id, form.url.as_str()), (9, "https://pay.example/form"));
    assert_eq!(
        (form.native_provider.as_deref(), form.native_params.as_deref()),
        (Some("stripe"), Some(r#"{"publishable_key":"pk"}"#))
    );
    assert_eq!(
        form.other_methods,
        [("https://pay.example/other".to_owned(), "Other".to_owned())]
    );
    assert_eq!(form.saved_credentials, [("card1".to_owned(), "•••• 4242".to_owned())]);
    assert!(form.can_save_credentials && form.password_missing);
    let saved = form.saved_info.clone().unwrap();
    assert_eq!(
        (saved.name.as_deref(), saved.email.as_deref(), saved.phone.as_deref()),
        (Some("Ada"), Some("ada@example.com"), None)
    );
    assert_eq!(saved.shipping_address, Some(the_address()));
    let asked = &requests::<functions::payments::GetPaymentForm>(&dc)[0];
    assert_eq!(
        asked.invoice,
        types::InputInvoiceMessage {
            peer: types::InputPeerUser {
                user_id: SHOP_BOT,
                access_hash: SHOP_BOT * 7
            }
            .into(),
            msg_id: 30
        }
        .into()
    );

    let info = OrderInfo {
        name: Some("Ada".into()),
        phone: Some("+49".into()),
        email: None,
        shipping_address: Some(the_address()),
    };
    let validated = client.validate_order_info(&form, &info, true).await.unwrap();
    assert_eq!(validated.id.as_deref(), Some("info1"));
    assert_eq!(validated.shipping_options.len(), 1);
    assert_eq!(
        (
            validated.shipping_options[0].id.as_str(),
            validated.shipping_options[0].title.as_str(),
            &validated.shipping_options[0].prices
        ),
        ("fast", "Fast", &vec![("Courier".to_owned(), 400)])
    );
    let asked = &requests::<functions::payments::ValidateRequestedInfo>(&dc)[0];
    assert!(asked.save);
    assert_eq!(
        asked.invoice,
        requests::<functions::payments::GetPaymentForm>(&dc)[0].invoice
    );
    assert_eq!(
        asked.info,
        types::PaymentRequestedInfo {
            name: Some("Ada".into()),
            phone: Some("+49".into()),
            email: None,
            shipping_address: Some(address().into()),
        }
        .into()
    );

    let paid = client
        .send_payment_form(
            &form,
            validated.id.as_deref(),
            Some("fast"),
            &PaymentCredentials::New {
                json: r#"{"token":"tok"}"#.into(),
                save: true,
            },
            Some(100),
        )
        .await
        .unwrap();
    assert_eq!(paid, PaymentResult::Paid);
    let verify = client
        .send_payment_form(
            &form,
            None,
            None,
            &PaymentCredentials::Saved {
                id: "card1".into(),
                tmp_password: vec![1, 2],
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        verify,
        PaymentResult::VerificationNeeded("https://pay.example/3ds".into())
    );
    for credentials in [
        PaymentCredentials::ApplePay("{}".into()),
        PaymentCredentials::GooglePay("[]".into()),
    ] {
        client
            .send_payment_form(&form, None, None, &credentials, None)
            .await
            .unwrap();
    }
    let sent = requests::<functions::payments::SendPaymentForm>(&dc);
    assert_eq!(
        (
            sent[0].form_id,
            sent[0].requested_info_id.as_deref(),
            sent[0].shipping_option_id.as_deref(),
            sent[0].tip_amount
        ),
        (1, Some("info1"), Some("fast"), Some(100))
    );
    let json = |data: &str| -> enums::DataJSON { types::DataJSON { data: data.into() }.into() };
    assert_eq!(
        sent.iter()
            .map(|request| request.credentials.clone())
            .collect::<Vec<_>>(),
        [
            types::InputPaymentCredentials {
                save: true,
                data: json(r#"{"token":"tok"}"#)
            }
            .into(),
            types::InputPaymentCredentialsSaved {
                id: "card1".into(),
                tmp_password: vec![1, 2]
            }
            .into(),
            types::InputPaymentCredentialsApplePay {
                payment_data: json("{}")
            }
            .into(),
            types::InputPaymentCredentialsGooglePay {
                payment_token: json("[]")
            }
            .into(),
        ]
    );
    assert_eq!((sent[1].requested_info_id.as_deref(), sent[1].tip_amount), (None, None));

    let stars = client.payment_form(InvoiceRef::Slug("stars".into())).await.unwrap();
    assert!(stars.stars);
    assert_eq!(
        (
            stars.form_id,
            stars.currency.as_str(),
            stars.provider_id,
            stars.url.as_str()
        ),
        (2, "XTR", 0, "")
    );
    assert!(stars.saved_info.is_none() && !stars.can_save_credentials);

    let receipt = client.payment_receipt(shop, 1).await.unwrap();
    assert_eq!(
        (
            receipt.date,
            receipt.bot,
            receipt.currency.as_str(),
            receipt.total_amount,
            receipt.tip
        ),
        (5, shop, "EUR", 2000, Some(100))
    );
    assert_eq!(
        (receipt.title.as_str(), receipt.paid_with.as_str()),
        ("Pizza", "•••• 4242")
    );
    assert_eq!(receipt.info.and_then(|info| info.name), Some("Ada".into()));
    assert_eq!(receipt.shipping.map(|option| option.id), Some("fast".into()));
    let receipt = client.payment_receipt(shop, 2).await.unwrap();
    assert_eq!(
        (
            receipt.total_amount,
            receipt.paid_with.as_str(),
            receipt.tip,
            receipt.info,
            receipt.shipping
        ),
        (50, "tx9", None, None, None)
    );
    assert_eq!(requests::<functions::payments::GetPaymentReceipt>(&dc)[1].msg_id, 2);

    assert_eq!(client.tmp_password("pw", 60).await.unwrap(), [60, 9]);
    assert!(client.tmp_password("wrong", 60).await.is_err());
    let (info, card) = client.saved_order_info().await.unwrap();
    assert_eq!(
        (info.and_then(|info| info.email), card),
        (Some("ada@example.com".into()), true)
    );
    client.clear_saved_order_info(true, false).await.unwrap();
    let cleared = &requests::<functions::payments::ClearSavedInfo>(&dc)[0];
    assert_eq!((cleared.credentials, cleared.info), (true, false));
}

#[tokio::test]
async fn gift_codes_and_bot_profiles() {
    let dc = fake().await;
    let client = client(&dc).await;

    let code = client.check_gift_code("https://t.me/giftcode/abc").await.unwrap();
    assert_eq!(
        (code.from, code.giveaway_message_id, code.via_giveaway, code.to),
        (Some(PeerId::Channel(NEWS)), Some(44), true, Some(PeerId::User(ADA)))
    );
    assert_eq!((code.date, code.days, code.used_date), (10, 90, None));
    client.apply_gift_code("t.me/giftcode/xyz").await.unwrap();
    assert_eq!(requests::<functions::payments::CheckGiftCode>(&dc)[0].slug, "abc");
    assert_eq!(requests::<functions::payments::ApplyGiftCode>(&dc)[0].slug, "xyz");

    let info = client.bot_info(None, "de").await.unwrap();
    assert_eq!(
        (info.name.as_str(), info.about.as_str(), info.description.as_str()),
        ("Shop de", "Sells pizza", "Order here")
    );
    client.bot_info(Some(PeerId::User(SHOP_BOT)), "").await.unwrap();
    let asked = requests::<functions::bots::GetBotInfo>(&dc);
    let shop: enums::InputUser = types::InputUser {
        user_id: SHOP_BOT,
        access_hash: SHOP_BOT * 7,
    }
    .into();
    assert_eq!((&asked[0].bot, asked[0].lang_code.as_str()), (&None, "de"));
    assert_eq!((&asked[1].bot, asked[1].lang_code.as_str()), (&Some(shop.clone()), ""));

    client
        .set_owned_bot_info(PeerId::User(SHOP_BOT), "en", Some("Shop"), None, Some("Hi"))
        .await
        .unwrap();
    client.set_bot_info("", None, Some("About"), None).await.unwrap();
    let set = requests::<functions::bots::SetBotInfo>(&dc);
    assert_eq!(
        (
            &set[0].bot,
            set[0].lang_code.as_str(),
            set[0].name.as_deref(),
            set[0].about.as_deref(),
            set[0].description.as_deref()
        ),
        (&Some(shop), "en", Some("Shop"), None, Some("Hi"))
    );
    assert_eq!((&set[1].bot, set[1].about.as_deref()), (&None, Some("About")));

    let bots = client.owned_bots().await.unwrap();
    assert_eq!(bots.len(), 1);
    let enums::User::User(bot) = &bots[0] else {
        panic!("not a full user")
    };
    assert_eq!(bot.id, SHOP_BOT);
}
