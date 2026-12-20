//! The TON wallet, against a fake data centre.

mod common;

use common::*;
use tg_client::{
    CachedPeer, Client, Counterparty, OnrampOrder, PeerId, PeerKind, PreparedTransfer, Wallet, WalletAddress,
    WalletState,
};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 5;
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

fn nft(address: &str) -> enums::wallet::NftItem {
    types::wallet::NftItem {
        collection_address: Some("EQcoll".into()),
        address: address.into(),
        owner_address: "EQme".into(),
        index: "7".into(),
        name: Some("Cat".into()),
        description: None,
        image: None,
        image_small: None,
        content_url: None,
        lottie: None,
        attributes: None,
        extra: None,
        gift: None,
    }
    .into()
}

fn transaction(id: &str, peer: enums::WalletTransactionPeer) -> enums::WalletTransaction {
    types::WalletTransaction {
        incoming: id == "t1",
        gasless: false,
        failed: false,
        key_change: false,
        comment_encrypted: false,
        suspected_spam: id == "t3",
        id: id.into(),
        amount: 1_500_000_000,
        fee: 1_000,
        date: 10,
        peer,
        comment: (id == "t1").then(|| "lunch".into()),
        tx_hash: Some(format!("hash-{id}")),
        nft: (id == "t2").then(|| nft("EQcat")),
    }
    .into()
}

fn page(transactions: Vec<enums::WalletTransaction>, next: Option<&str>) -> Vec<Action> {
    result(enums::wallet::Transactions::from(types::wallet::Transactions {
        balance: 42_000_000_000,
        transactions,
        next_offset: next.map(str::to_owned),
        chats: Vec::new(),
        users: Vec::new(),
    }))
}

fn offer_tx() -> enums::payments::StarGiftOnchainOfferTx {
    types::payments::StarGiftOnchainOfferTx {
        offer_id: 1,
        offer_address: "EQoffer".into(),
        expires_at: 100,
        message: types::payments::StarGiftOnchainOfferTxMessage {
            destination: "EQdest".into(),
            value: 5,
            mode: 3,
            body: vec![1],
            init_state: None,
        }
        .into(),
        gasless_message: None,
        rent_budget: None,
        execution_allowance: None,
        forward_amount: None,
        fine: None,
    }
    .into()
}

fn sale() -> enums::payments::StarGiftOnchainSalePayload {
    types::payments::StarGiftOnchainSalePayload {
        gasless_available: true,
        nft_address: "EQcake".into(),
        amount: 9,
        payload: vec![4, 2],
    }
    .into()
}

async fn fake() -> FakeDc {
    let password = std::sync::Arc::new(std::sync::Mutex::new(common::password::PasswordServer::new("pw")));
    FakeDc::start(2, move |call| {
        if call.is::<functions::wallet::GetState>() {
            result(enums::WalletState::from(types::WalletState {
                backup_enabled: true,
                can_export_phrase: false,
                can_enable_backup: false,
                address: "EQme".into(),
                public_key: vec![9; 4],
                balance: 42_000_000_000,
            }))
        } else if call.is::<functions::wallet::GetTransactions>() {
            let request = functions::wallet::GetTransactions::from_bytes(&call.query).unwrap();
            if request.outbound {
                // An empty next ends it too.
                return page(
                    vec![transaction("t4", enums::WalletTransactionPeer::Unsupported)],
                    Some(""),
                );
            }
            if request.inbound {
                // A page without a next is the last, though it is full.
                return page(vec![transaction("t1", enums::WalletTransactionPeer::Unsupported)], None);
            }
            match request.offset.as_str() {
                "" => page(
                    vec![
                        transaction(
                            "t1",
                            types::WalletTransactionPeerUser {
                                user_id: ADA,
                                address: "EQada".into(),
                                domain: Some("ada.ton".into()),
                            }
                            .into(),
                        ),
                        transaction(
                            "t2",
                            types::WalletTransactionPeerChannel {
                                channel_id: NEWS,
                                address: "EQnews".into(),
                                domain: None,
                            }
                            .into(),
                        ),
                    ],
                    Some("p2"),
                ),
                "p2" => page(
                    vec![transaction(
                        "t3",
                        types::WalletTransactionPeerOnramp {
                            address: "EQramp".into(),
                            domain: None,
                            provider_name: "Ramp".into(),
                        }
                        .into(),
                    )],
                    Some("p3"),
                ),
                // An empty page ends it, even one that names a next.
                _ => page(Vec::new(), Some("p4")),
            }
        } else if call.is::<functions::wallet::GetTransactionsByIDs>()
            || call.is::<functions::wallet::GetTransactionsByMsgHash>()
        {
            page(
                vec![transaction(
                    "t9",
                    types::WalletTransactionPeerTelegramGift { own_profile: true }.into(),
                )],
                None,
            )
        } else if call.is::<functions::wallet::GetUserAddresses>() {
            result(enums::wallet::UserAddresses::from(types::wallet::UserAddresses {
                addresses: vec![
                    types::WalletUserAddress {
                        user_id: Some(ADA),
                        address: "EQada".into(),
                        public_key: vec![1],
                    }
                    .into(),
                    types::WalletUserAddress {
                        user_id: None,
                        address: "EQother".into(),
                        public_key: vec![2],
                    }
                    .into(),
                ],
                users: Vec::new(),
            }))
        } else if call.is::<functions::wallet::GetNfts>() {
            let request = functions::wallet::GetNfts::from_bytes(&call.query).unwrap();
            let (items, next) = match request.offset.as_str() {
                "" => (vec![nft("EQcat")], Some("n2".to_owned())),
                "n2" => (vec![nft("EQdog")], Some("n3".to_owned())),
                // An empty page ends it, even one that names a next.
                _ => (Vec::new(), Some("n4".to_owned())),
            };
            result(enums::wallet::NftItems::from(types::wallet::NftItems {
                items,
                next_offset: next,
            }))
        } else if call.is::<functions::wallet::GetExistingWaltBalance>() {
            result(enums::wallet::ExistingBalance::from(types::wallet::ExistingBalance {
                has_balance: true,
                url: "https://wallet.example/old".into(),
            }))
        } else if call.is::<functions::wallet::GetStakingInfo>() {
            result(enums::wallet::StakingInfo::from(types::WalletStakingInfo {
                halted: false,
                deposits_closed: false,
                apr: 3.5,
                staked: 10,
                available: 20,
                pending_ton: 0,
                round_closes_at: 99,
            }))
        } else if call.is::<functions::wallet::Stake>() || call.is::<functions::wallet::Unstake>() {
            result(enums::wallet::StakingPrepared::from(types::WalletStakingPrepared {
                destination: "EQpool".into(),
                value: 77,
                body: vec![5],
            }))
        } else if call.is::<functions::toncenter::PerformApiRequest>() {
            result(enums::toncenter::ApiResponse::from(types::toncenter::ApiResponse {
                response: types::DataJSON {
                    data: r#"{"ok":true}"#.into(),
                }
                .into(),
            }))
        } else if call.is::<functions::toncenter::GetStreamingUrl>() {
            result(enums::toncenter::StreamingUrl::from(types::toncenter::StreamingUrl {
                url: "wss://stream".into(),
                expires: 500,
            }))
        } else if call.is::<functions::payments::GetOnrampProviders>() {
            result(vec![enums::OnrampProviderInfo::from(types::OnrampProviderInfo {
                supports_base_currencies: true,
                supports_limits: true,
                supports_quote: false,
                id: "ramp".into(),
                name: "Ramp".into(),
                crypto_currencies: vec!["TON".into()],
            })])
        } else if call.is::<functions::payments::GetOnrampBaseCurrencies>() {
            result(vec!["USD".to_owned(), "EUR".to_owned()])
        } else if call.is::<functions::payments::GetOnrampAvailability>() {
            result(enums::OnrampAvailability::from(types::OnrampAvailability {
                allowed: true,
                buy_allowed: true,
                country_code: "DE".into(),
                state: None,
                methods: Vec::new(),
            }))
        } else if call.is::<functions::payments::GetOnrampLimits>() {
            result(enums::OnrampLimits::from(types::OnrampLimits {
                base_currency: "USD".into(),
                base_min_amount: "10".into(),
                base_max_amount: "1000".into(),
                crypto_min_amount: "2".into(),
                crypto_max_amount: "200".into(),
                payment_method: "card".into(),
            }))
        } else if call.is::<functions::payments::GetOnrampQuote>() {
            result(enums::OnrampQuote::from(types::OnrampQuote {
                base_currency: "USD".into(),
                base_amount: "50".into(),
                crypto_currency: "TON".into(),
                crypto_amount: "10".into(),
                crypto_price: "5".into(),
                fee_amount: "1".into(),
                extra_fee_amount: "0".into(),
                network_fee_amount: "0.1".into(),
                total_amount: "51.1".into(),
                payment_method: "card".into(),
                expires_date: 300,
            }))
        } else if call.is::<functions::payments::CreateOnrampSession>() {
            result(enums::OnrampSession::from(types::OnrampSession {
                provider: "ramp".into(),
                session_id: "s1".into(),
                url: "https://ramp.example/pay".into(),
                expires_date: 400,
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
        } else if call.is::<functions::wallet::TonConnectGetSessions>() {
            result(enums::wallet::TonConnectSessions::from(
                types::wallet::TonConnectSessions {
                    sessions: vec![types::TonConnectSession {
                        pending: false,
                        closing: false,
                        closed: false,
                        id: 31,
                        dapp_client_id: "dapp".into(),
                        client_id: None,
                        nonce: vec![0],
                        manifest: None,
                        manifest_error: None,
                        date: 5,
                    }
                    .into()],
                },
            ))
        } else if call.is::<functions::payments::BuyStarGiftOnchain>()
            || call.is::<functions::payments::UpdateStarGiftOnchainPrice>()
            || call.is::<functions::payments::CancelStarGiftOnchainSale>()
        {
            result(sale())
        } else if call.is::<functions::payments::SendStarGiftOnchainOffer>()
            || call.is::<functions::payments::AcceptStarGiftOnchainOffer>()
            || call.is::<functions::payments::CancelStarGiftOnchainOffer>()
        {
            result(offer_tx())
        } else if call.is::<functions::wallet::SendTransfer>()
            || call.is::<functions::wallet::GetGaslessInfo>()
            || call.is::<functions::payments::DeclineStarGiftOnchainOffer>()
        {
            result(no_updates())
        } else if call.is::<functions::payments::WithdrawStarsRevenueToWallet>()
            || call.is::<functions::wallet::TonConnectCloseSession>()
        {
            result(true)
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

fn input_ada() -> enums::InputUser {
    types::InputUser {
        user_id: ADA,
        access_hash: ADA * 7,
    }
    .into()
}

#[tokio::test]
async fn the_wallet_is_read() {
    let dc = fake().await;
    let client = client(&dc).await;

    assert_eq!(
        client.wallet_state().await.unwrap(),
        WalletState::Ready(Wallet {
            address: "EQme".into(),
            public_key: vec![9; 4],
            balance: 42_000_000_000,
            backup_enabled: true,
            can_export_phrase: false,
            can_enable_backup: false,
        })
    );

    let mut transactions = client.wallet_transactions();
    assert_eq!(transactions.balance(), None);
    let mut all = Vec::new();
    while let Some(transaction) = transactions.next().await.unwrap() {
        all.push(transaction);
    }
    assert!(transactions.next().await.unwrap().is_none());
    assert_eq!(transactions.balance(), Some(42_000_000_000));
    assert_eq!(
        all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["t1", "t2", "t3"]
    );
    let lunch = &all[0];
    assert_eq!(
        lunch.counterparty,
        Counterparty::User {
            user: PeerId::User(ADA),
            address: "EQada".into(),
            domain: Some("ada.ton".into())
        }
    );
    assert_eq!((lunch.amount, lunch.fee, lunch.date), (1_500_000_000, 1_000, 10));
    assert_eq!(
        (lunch.comment.as_deref(), lunch.tx_hash.as_deref()),
        (Some("lunch"), Some("hash-t1"))
    );
    assert!(lunch.incoming && !lunch.suspected_spam && lunch.nft.is_none());
    assert_eq!(
        all[1].counterparty,
        Counterparty::Channel {
            chat: PeerId::Channel(NEWS),
            address: "EQnews".into(),
            domain: None
        }
    );
    let cat = all[1].nft.as_ref().unwrap();
    assert_eq!(
        (
            cat.address.as_str(),
            cat.owner_address.as_str(),
            cat.index.as_str(),
            cat.name.as_deref()
        ),
        ("EQcat", "EQme", "7", Some("Cat"))
    );
    assert_eq!(cat.collection_address.as_deref(), Some("EQcoll"));
    assert_eq!(
        all[2].counterparty,
        Counterparty::Onramp {
            address: "EQramp".into(),
            domain: None,
            provider: "Ramp".into()
        }
    );
    assert!(all[2].suspected_spam && !all[2].incoming);
    let pages = requests::<functions::wallet::GetTransactions>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset.as_str(), page.limit, page.inbound, page.outbound))
            .collect::<Vec<_>>(),
        [
            ("", 100, false, false),
            ("p2", 100, false, false),
            ("p3", 100, false, false)
        ]
    );

    let mut inbound = client.wallet_transactions().inbound().limit(150);
    assert_eq!(
        inbound.next().await.unwrap().map(|t| t.counterparty),
        Some(Counterparty::Unsupported)
    );
    assert!(inbound.next().await.unwrap().is_none());
    let mut outbound = client.wallet_transactions().outbound().limit(2);
    assert!(outbound.next().await.unwrap().is_some());
    assert!(outbound.next().await.unwrap().is_none());
    let pages = requests::<functions::wallet::GetTransactions>(&dc);
    assert_eq!(pages.len(), 5);
    assert_eq!(
        (pages[3].inbound, pages[3].outbound, pages[3].limit),
        (true, false, 100)
    );
    assert_eq!((pages[4].inbound, pages[4].outbound, pages[4].limit), (false, true, 2));

    let found = client.wallet_transactions_by_id(&["t9"]).await.unwrap();
    assert_eq!(found[0].counterparty, Counterparty::TelegramGift { own_profile: true });
    assert_eq!(requests::<functions::wallet::GetTransactionsByIDs>(&dc)[0].id, ["t9"]);
    client.wallet_transactions_by_message_hash(&["h1"]).await.unwrap();
    assert_eq!(
        requests::<functions::wallet::GetTransactionsByMsgHash>(&dc)[0].msg_hash,
        ["h1"]
    );

    let addresses = client
        .wallet_addresses(&[PeerId::User(ADA)], &["EQother"], true)
        .await
        .unwrap();
    assert_eq!(
        addresses,
        [
            WalletAddress {
                user: Some(PeerId::User(ADA)),
                address: "EQada".into(),
                public_key: vec![1]
            },
            WalletAddress {
                user: None,
                address: "EQother".into(),
                public_key: vec![2]
            }
        ]
    );
    let asked = &requests::<functions::wallet::GetUserAddresses>(&dc)[0];
    assert_eq!(
        (asked.force, &asked.id, &asked.addresses),
        (true, &vec![input_ada()], &vec!["EQother".to_owned()])
    );

    let mut nfts = client.wallet_nfts();
    let mut addresses = Vec::new();
    while let Some(nft) = nfts.next().await.unwrap() {
        addresses.push(nft.address);
    }
    assert!(nfts.next().await.unwrap().is_none());
    assert_eq!(addresses, ["EQcat", "EQdog"]);
    let pages = requests::<functions::wallet::GetNfts>(&dc);
    assert_eq!(
        pages
            .iter()
            .map(|page| (page.offset.as_str(), page.limit))
            .collect::<Vec<_>>(),
        [("", 100), ("n2", 100), ("n3", 100)]
    );

    assert_eq!(
        client.existing_wallet_balance().await.unwrap(),
        (true, "https://wallet.example/old".to_owned())
    );
    let staking = client.staking_info().await.unwrap();
    assert_eq!(
        (staking.apr, staking.staked, staking.available, staking.round_closes_at),
        (3.5, 10, 20, 99)
    );

    assert_eq!(
        client
            .toncenter_request("getWalletInformation", Some("address=EQme"), None, false)
            .await
            .unwrap(),
        r#"{"ok":true}"#
    );
    client
        .toncenter_request("sendBoc", None, Some("{}"), true)
        .await
        .unwrap();
    let calls = requests::<functions::toncenter::PerformApiRequest>(&dc);
    assert_eq!(
        calls
            .iter()
            .map(|call| (
                call.post,
                call.endpoint.as_str(),
                call.query.as_deref(),
                call.payload.as_deref()
            ))
            .collect::<Vec<_>>(),
        [
            (false, "getWalletInformation", Some("address=EQme"), None),
            (true, "sendBoc", None, Some("{}"))
        ]
    );
    assert_eq!(
        client.toncenter_streaming_url().await.unwrap(),
        ("wss://stream".to_owned(), 500)
    );

    let sessions = client.ton_connect_sessions().await.unwrap();
    assert_eq!((sessions[0].id, sessions[0].dapp_client_id.as_str()), (31, "dapp"));
    client.close_ton_connect_session(31).await.unwrap();
    let closed = &requests::<functions::wallet::TonConnectCloseSession>(&dc)[0];
    assert_eq!((closed.session_id, &closed.body), (31, &None));
}

#[tokio::test]
async fn ton_is_moved_bought_and_staked() {
    let dc = fake().await;
    let client = client(&dc).await;

    client
        .send_wallet_transfer(PeerId::User(ADA), vec![1, 2], Some(vec![3]))
        .await
        .unwrap();
    client
        .send_wallet_transfer(PeerId::User(ADA), vec![4], None)
        .await
        .unwrap();
    let transfers = requests::<functions::wallet::SendTransfer>(&dc);
    assert_eq!(
        (
            &transfers[0].data_normal,
            &transfers[0].data_gasless,
            &transfers[0].user_id
        ),
        (&vec![1, 2], &Some(vec![3]), &input_ada())
    );
    assert_eq!(transfers[1].data_gasless, None);
    assert_ne!(transfers[0].random_id, transfers[1].random_id);
    client.refresh_gasless_info().await.unwrap();
    assert_eq!(requests::<functions::wallet::GetGaslessInfo>(&dc).len(), 1);

    let stake = client.prepare_stake(50, false).await.unwrap();
    assert_eq!(
        stake,
        PreparedTransfer {
            destination: "EQpool".into(),
            value: 77,
            body: vec![5]
        }
    );
    client.prepare_stake(0, true).await.unwrap();
    assert!(requests::<functions::wallet::Stake>(&dc)[1].stake_all);
    client.prepare_unstake(0, true).await.unwrap();
    let staked = &requests::<functions::wallet::Stake>(&dc)[0];
    assert_eq!((staked.amount, staked.stake_all), (50, false));
    let unstaked = &requests::<functions::wallet::Unstake>(&dc)[0];
    assert_eq!((unstaked.amount, unstaked.withdraw_all), (0, true));

    let providers = client.onramp_providers(Some("TON")).await.unwrap();
    assert_eq!((providers[0].id.as_str(), providers[0].name.as_str()), ("ramp", "Ramp"));
    assert_eq!(
        requests::<functions::payments::GetOnrampProviders>(&dc)[0]
            .crypto_currency
            .as_deref(),
        Some("TON")
    );
    assert_eq!(
        client.onramp_base_currencies("ramp", "TON").await.unwrap(),
        ["USD", "EUR"]
    );
    let availability = client.onramp_availability("ramp", "TON", Some("USD")).await.unwrap();
    assert!(availability.allowed && availability.buy_allowed);
    assert_eq!(
        requests::<functions::payments::GetOnrampAvailability>(&dc)[0]
            .base_currency
            .as_deref(),
        Some("USD")
    );
    let limits = client.onramp_limits("ramp", "TON", "USD", Some("card")).await.unwrap();
    assert_eq!(
        (limits.base_min_amount.as_str(), limits.base_max_amount.as_str()),
        ("10", "1000")
    );
    assert_eq!(
        requests::<functions::payments::GetOnrampLimits>(&dc)[0]
            .payment_method
            .as_deref(),
        Some("card")
    );

    let order = OnrampOrder {
        payment_method: Some("card".into()),
        base_currency: Some("USD".into()),
        base_amount: Some("50".into()),
        memo: Some("hi".into()),
        success_return_url: Some("https://ok".into()),
        ..OnrampOrder::default()
    };
    let quote = client.onramp_quote("ramp", "TON", "USD", &order).await.unwrap();
    assert_eq!((quote.total_amount.as_str(), quote.expires_date), ("51.1", 300));
    let asked = &requests::<functions::payments::GetOnrampQuote>(&dc)[0];
    assert_eq!(
        (
            asked.base_amount.as_deref(),
            asked.crypto_amount.as_deref(),
            asked.payment_method.as_deref()
        ),
        (Some("50"), None, Some("card"))
    );
    let session = client
        .create_onramp_session("ramp", "TON", "EQme", order)
        .await
        .unwrap();
    assert_eq!(session.url, "https://ramp.example/pay");
    let created = &requests::<functions::payments::CreateOnrampSession>(&dc)[0];
    assert_eq!(
        (
            created.provider.as_str(),
            created.crypto_currency.as_str(),
            created.address.as_str()
        ),
        ("ramp", "TON", "EQme")
    );
    assert_eq!(
        (
            created.base_currency.as_deref(),
            created.base_amount.as_deref(),
            created.memo.as_deref(),
            created.success_return_url.as_deref(),
            created.fail_return_url.as_deref()
        ),
        (Some("USD"), Some("50"), Some("hi"), Some("https://ok"), None)
    );

    client
        .withdraw_revenue_to_wallet(PeerId::Channel(NEWS), Some(1000), true, "pw")
        .await
        .unwrap();
    let withdrawn = &requests::<functions::payments::WithdrawStarsRevenueToWallet>(&dc)[0];
    assert_eq!(
        (withdrawn.ton, withdrawn.amount, &withdrawn.tmp_password),
        (true, Some(1000), &vec![60, 9])
    );
    assert_eq!(
        withdrawn.peer,
        types::InputPeerChannel {
            channel_id: NEWS,
            access_hash: NEWS * 7
        }
        .into()
    );
    assert!(client
        .withdraw_revenue_to_wallet(PeerId::Channel(NEWS), None, false, "wrong")
        .await
        .is_err());
}

#[tokio::test]
async fn gifts_are_traded_on_chain() {
    let dc = fake().await;
    let client = client(&dc).await;

    let payload = client
        .buy_gift_onchain("cake-1", 9, Some(PeerId::User(ADA)), Some("for you"), true)
        .await
        .unwrap();
    assert_eq!(payload, sale());
    client.buy_gift_onchain("cake-1", 9, None, None, false).await.unwrap();
    let bought = requests::<functions::payments::BuyStarGiftOnchain>(&dc);
    assert_eq!(
        (bought[0].slug.as_str(), bought[0].expected_amount, bought[0].show_name),
        ("cake-1", 9, true)
    );
    assert_eq!(
        bought[0].peer,
        Some(
            types::InputPeerUser {
                user_id: ADA,
                access_hash: ADA * 7
            }
            .into()
        )
    );
    assert_eq!(
        bought[0].message,
        Some(
            types::TextWithEntities {
                text: "for you".into(),
                entities: Vec::new()
            }
            .into()
        )
    );
    assert_eq!(
        (&bought[1].peer, &bought[1].message, bought[1].show_name),
        (&None, &None, false)
    );

    client.set_onchain_gift_price("cake-1", 12).await.unwrap();
    let priced = &requests::<functions::payments::UpdateStarGiftOnchainPrice>(&dc)[0];
    assert_eq!((priced.slug.as_str(), priced.amount), ("cake-1", 12));
    client.cancel_onchain_gift_sale("cake-1").await.unwrap();
    assert_eq!(
        requests::<functions::payments::CancelStarGiftOnchainSale>(&dc)[0].slug,
        "cake-1"
    );

    assert_eq!(
        client.offer_for_onchain_gift("cake-2", 30, 3600).await.unwrap(),
        offer_tx()
    );
    let offered = &requests::<functions::payments::SendStarGiftOnchainOffer>(&dc)[0];
    assert_eq!(
        (offered.slug.as_str(), offered.amount, offered.duration),
        ("cake-2", 30, 3600)
    );
    client.accept_onchain_gift_offer(40).await.unwrap();
    client.cancel_onchain_gift_offer(41).await.unwrap();
    client.decline_onchain_gift_offer(42).await.unwrap();
    assert_eq!(
        requests::<functions::payments::AcceptStarGiftOnchainOffer>(&dc)[0].offer_msg_id,
        40
    );
    assert_eq!(
        requests::<functions::payments::CancelStarGiftOnchainOffer>(&dc)[0].offer_msg_id,
        41
    );
    assert_eq!(
        requests::<functions::payments::DeclineStarGiftOnchainOffer>(&dc)[0].offer_msg_id,
        42
    );
}
