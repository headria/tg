//! The TON wallet's key backup, replacing it, and the TON Connect bridge,
//! against fake data centres.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::{Client, OwnershipProof, ProofChallenge, TonConnectRequest, WalletReplacement, WalletState};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const TICKET: &[u8] = b"wallet ticket";

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

fn state() -> enums::WalletState {
    types::WalletState {
        backup_enabled: true,
        can_export_phrase: true,
        can_enable_backup: false,
        address: "EQnew".into(),
        public_key: vec![7; 4],
        balance: 5,
    }
    .into()
}

fn session_raw(id: i64) -> enums::TonConnectSession {
    types::TonConnectSession {
        pending: true,
        closing: false,
        closed: false,
        id,
        dapp_client_id: "dapp1".into(),
        client_id: None,
        nonce: vec![1],
        manifest: None,
        manifest_error: None,
        date: 10,
    }
    .into()
}

/// A request that takes a password: checks it if it came.
fn check(
    password: &Mutex<common::password::PasswordServer>,
    input: &Option<enums::InputCheckPasswordSRP>,
) -> Option<Vec<Action>> {
    let input = input.as_ref()?;
    password
        .lock()
        .unwrap()
        .verify(input)
        .err()
        .map(|name| vec![Action::Error(400, name)])
}

async fn fakes() -> (FakeDc, FakeDc) {
    let password = Arc::new(Mutex::new(common::password::PasswordServer::new("pw")));
    let home = FakeDc::start(2, move |call| {
        if call.is::<functions::account::GetPassword>() {
            vec![Action::Result(password.lock().unwrap().password().to_bytes())]
        } else if call.is::<functions::wallet::GetProofChallenge>() {
            result(enums::wallet::ProofChallenge::from(types::wallet::ProofChallenge {
                payload: "sign me".into(),
                expires: 99,
                domain: "wallet.t.me".into(),
            }))
        } else if call.is::<functions::wallet::ReplaceWallet>() {
            let request = functions::wallet::ReplaceWallet::from_bytes(&call.query).unwrap();
            check(&password, &request.password).unwrap_or_else(|| result(state()))
        } else if call.is::<functions::wallet::DisableBackup>() {
            let request = functions::wallet::DisableBackup::from_bytes(&call.query).unwrap();
            check(&password, &request.password).unwrap_or_else(|| result(state()))
        } else if call.is::<functions::wallet::ExportSecretPhrase>() {
            let request = functions::wallet::ExportSecretPhrase::from_bytes(&call.query).unwrap();
            check(&password, &request.password).unwrap_or_else(|| {
                result(enums::wallet::SecretPhraseParts::from(
                    types::wallet::SecretPhraseParts {
                        token: "tok".into(),
                        dcs: vec![4],
                    },
                ))
            })
        } else if call.is::<functions::wallet::EnableBackup>() {
            result(state())
        } else if call.is::<functions::wallet::GetBackupHolderDcs>() {
            result(vec![
                enums::wallet::HolderDc::from(types::wallet::HolderDc {
                    dc: 2,
                    public_key: vec![2],
                }),
                types::wallet::HolderDc {
                    dc: 4,
                    public_key: vec![4],
                }
                .into(),
            ])
        } else if call.is::<functions::wallet::SetCardStickers>() {
            let request = functions::wallet::SetCardStickers::from_bytes(&call.query).unwrap();
            result(enums::wallet::Card::from(types::wallet::Card {
                stickers: None,
                bg_nft_item: None,
                address: request.bg_nft_address.unwrap_or_default(),
                balance: request.stickers.len() as i64,
            }))
        } else if call.is::<functions::wallet::TonConnectCreateSession>() {
            result(session_raw(5))
        } else if call.is::<functions::wallet::TonConnectRegisterKey>() {
            result(enums::wallet::TonConnectChallenge::from(
                types::wallet::TonConnectChallenge {
                    challenge: vec![3, 3],
                    event_id: 12,
                },
            ))
        } else if call.is::<functions::wallet::TonConnectGetPending>() {
            result(enums::wallet::TonConnectPending::from(
                types::wallet::TonConnectPending {
                    session: session_raw(5),
                    requests: vec![types::TonConnectRequest {
                        session_id: 5,
                        msg_id: 8,
                        body: vec![0xab],
                        expires: 50,
                        topic: Some("sendTransaction".into()),
                        trace_id: None,
                    }
                    .into()],
                },
            ))
        } else if call.is::<functions::wallet::TonConnectNextEventId>() {
            result(enums::TonConnectNextEventId::from(types::TonConnectNextEventId {
                event_id: 13,
            }))
        } else if call.is::<functions::wallet::TonConnectSubmitConnectResult>()
            || call.is::<functions::wallet::TonConnectClaimRequest>()
            || call.is::<functions::wallet::TonConnectSubmitResponse>()
            || call.is::<functions::wallet::TonConnectCloseSession>()
        {
            result(true)
        } else if call.is::<functions::auth::ExportAuthorization>() {
            result(enums::auth::ExportedAuthorization::from(
                types::auth::ExportedAuthorization {
                    id: 9,
                    bytes: TICKET.to_vec(),
                },
            ))
        } else {
            panic!(
                "an unexpected request on DC 2: {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            );
        }
    })
    .await;
    let mut authorized = false;
    let far = FakeDc::start(4, move |call| {
        if call.is::<functions::auth::ImportAuthorization>() {
            authorized = true;
            let mut out = Vec::new();
            0x2ea2c0d4u32.serialize(&mut out);
            0u32.serialize(&mut out);
            0xd3bc4b7au32.serialize(&mut out);
            ME.serialize(&mut out);
            return vec![Action::Result(out)];
        }
        if !authorized {
            return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
        }
        if call.is::<functions::wallet::FetchEncryptedSecretPhrasePart>() {
            let request = functions::wallet::FetchEncryptedSecretPhrasePart::from_bytes(&call.query).unwrap();
            let mut data = request.token.into_bytes();
            data.extend(request.public_key);
            result(enums::wallet::EncryptedSecretPhrasePart::from(
                types::wallet::EncryptedSecretPhrasePart { data },
            ))
        } else {
            panic!("an unexpected request on DC 4");
        }
    })
    .await;
    (home, far)
}

async fn client(home: &FakeDc, far: &FakeDc) -> Client {
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(ME);
    Client::connect(config(&[(2, home), (4, far)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn proof() -> OwnershipProof {
    OwnershipProof {
        timestamp: 77,
        signature: vec![5; 3],
    }
}

fn raw_proof() -> enums::WalletOwnershipProof {
    types::WalletOwnershipProof {
        timestamp: 77,
        signature: vec![5; 3],
    }
    .into()
}

#[tokio::test]
async fn the_wallet_is_replaced_with_proof() {
    let (home, far) = fakes().await;
    let client = client(&home, &far).await;

    assert_eq!(
        client.wallet_proof_challenge().await.unwrap(),
        ProofChallenge {
            payload: "sign me".into(),
            expires: 99,
            domain: "wallet.t.me".into(),
        }
    );

    let replaced = client
        .replace_wallet(
            WalletReplacement::Imported {
                public_key: vec![1; 4],
                anchor_public_key: Some(vec![2; 4]),
                proof: proof(),
            },
            Some("pw"),
        )
        .await
        .unwrap();
    let WalletState::Ready(wallet) = replaced else {
        panic!("no wallet");
    };
    assert_eq!(wallet.address, "EQnew");
    let asked = &requests::<functions::wallet::ReplaceWallet>(&home)[0];
    assert_eq!(
        asked.wallet,
        types::InputWalletImported {
            public_key: vec![1; 4],
            anchor_public_key: Some(vec![2; 4]),
            proof: raw_proof(),
        }
        .into()
    );
    assert!(asked.password.is_some());

    client.replace_wallet(WalletReplacement::New, None).await.unwrap();
    let asked = &requests::<functions::wallet::ReplaceWallet>(&home)[1];
    assert_eq!(
        (&asked.wallet, &asked.password),
        (&enums::InputWalletReplacement::InputWalletNew, &None)
    );
    assert!(client
        .replace_wallet(WalletReplacement::New, Some("wrong"))
        .await
        .is_err());
}

#[tokio::test]
async fn the_secret_phrase_is_backed_up_and_fetched() {
    let (home, far) = fakes().await;
    let client = client(&home, &far).await;

    assert_eq!(
        client.wallet_backup_holders().await.unwrap(),
        [(2, vec![2]), (4, vec![4])]
    );

    client
        .enable_wallet_backup(vec![vec![1], vec![2]], Some((vec![8; 2], proof())))
        .await
        .unwrap();
    client.enable_wallet_backup(vec![vec![3]], None).await.unwrap();
    let enabled = requests::<functions::wallet::EnableBackup>(&home);
    assert_eq!(
        enabled
            .iter()
            .map(|e| (e.parts.clone(), e.new_public_key.clone(), e.proof.clone()))
            .collect::<Vec<_>>(),
        [
            (vec![vec![1], vec![2]], Some(vec![8; 2]), Some(raw_proof())),
            (vec![vec![3]], None, None),
        ]
    );

    client
        .disable_wallet_backup(Some("pw"), Some((vec![9], proof())))
        .await
        .unwrap();
    client.disable_wallet_backup(None, None).await.unwrap();
    let disabled = requests::<functions::wallet::DisableBackup>(&home);
    assert!(disabled[0].password.is_some());
    assert_eq!(
        (disabled[0].new_public_key.clone(), disabled[0].proof.clone()),
        (Some(vec![9]), Some(raw_proof()))
    );
    assert_eq!(
        (&disabled[1].password, &disabled[1].new_public_key, &disabled[1].proof),
        (&None, &None, &None)
    );
    assert!(client.disable_wallet_backup(Some("wrong"), None).await.is_err());

    let (token, dcs) = client.export_secret_phrase(Some("pw")).await.unwrap();
    assert_eq!((token.as_str(), dcs.as_slice()), ("tok", &[4][..]));
    assert!(client.export_secret_phrase(Some("wrong")).await.is_err());
    client.export_secret_phrase(None).await.unwrap();
    assert!(requests::<functions::wallet::ExportSecretPhrase>(&home)[2]
        .password
        .is_none());

    // The part comes from the data centre that holds it.
    let part = client.fetch_secret_phrase_part(4, &token, vec![0xee]).await.unwrap();
    assert_eq!(part, b"tok\xee");
    assert!(requests::<functions::wallet::FetchEncryptedSecretPhrasePart>(&home).is_empty());
}

#[tokio::test]
async fn the_card_and_ton_connect() {
    let (home, far) = fakes().await;
    let client = client(&home, &far).await;

    let sticker: enums::InputWalletCardSticker = types::InputWalletCardSticker {
        coordinates: types::MediaAreaCoordinates {
            x: 1.0,
            y: 2.0,
            w: 3.0,
            h: 4.0,
            rotation: 0.0,
            radius: None,
        }
        .into(),
        nft_address: "EQcat".into(),
    }
    .into();
    let card = client
        .set_wallet_card_stickers(vec![sticker.clone()], Some("EQbg"))
        .await
        .unwrap();
    assert_eq!((card.address.as_str(), card.balance), ("EQbg", 1));
    let card = client.set_wallet_card_stickers(Vec::new(), None).await.unwrap();
    assert_eq!((card.address.as_str(), card.balance), ("", 0));
    assert_eq!(
        requests::<functions::wallet::SetCardStickers>(&home)[0].stickers,
        [sticker]
    );

    let session = client
        .create_ton_connect_session("dapp1", "https://dapp.example/manifest.json")
        .await
        .unwrap();
    assert_eq!(session.id, 5);
    let asked = &requests::<functions::wallet::TonConnectCreateSession>(&home)[0];
    assert_eq!(
        (asked.dapp_client_id.as_str(), asked.manifest_url.as_str()),
        ("dapp1", "https://dapp.example/manifest.json")
    );

    assert_eq!(
        client.register_ton_connect_key(5, "wallet1").await.unwrap(),
        (vec![3, 3], 12)
    );
    let asked = &requests::<functions::wallet::TonConnectRegisterKey>(&home)[0];
    assert_eq!((asked.session_id, asked.client_id.as_str()), (5, "wallet1"));

    client
        .submit_ton_connect_result(5, vec![1], vec![2], false, Some("trace"))
        .await
        .unwrap();
    client
        .submit_ton_connect_result(5, vec![1], vec![3], true, None)
        .await
        .unwrap();
    let results = requests::<functions::wallet::TonConnectSubmitConnectResult>(&home);
    assert_eq!(
        results
            .iter()
            .map(|r| (
                r.error,
                r.session_id,
                r.challenge_answer.clone(),
                r.body.clone(),
                r.trace_id.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (false, 5, vec![1], vec![2], Some("trace".into())),
            (true, 5, vec![1], vec![3], None),
        ]
    );

    let (pending_session, pending) = client.pending_ton_connect_requests(None, Some(5)).await.unwrap();
    assert_eq!(pending_session.id, 5);
    assert_eq!(
        pending,
        [TonConnectRequest {
            session_id: 5,
            message_id: 8,
            body: vec![0xab],
            expires: 50,
            topic: Some("sendTransaction".into()),
            trace_id: None,
        }]
    );
    client.pending_ton_connect_requests(Some("dapp1"), None).await.unwrap();
    let asked = requests::<functions::wallet::TonConnectGetPending>(&home);
    assert_eq!(
        asked
            .iter()
            .map(|a| (a.dapp_client_id.clone(), a.session_id))
            .collect::<Vec<_>>(),
        [(None, Some(5)), (Some("dapp1".into()), None)]
    );

    client
        .claim_ton_connect_request(5, 8, "req1", Some(vec![6]), false)
        .await
        .unwrap();
    client
        .claim_ton_connect_request(5, 9, "req2", None, true)
        .await
        .unwrap();
    let claims = requests::<functions::wallet::TonConnectClaimRequest>(&home);
    assert_eq!(
        claims
            .iter()
            .map(|c| (
                c.declined,
                c.session_id,
                c.msg_id,
                c.app_request_id.clone(),
                c.challenge_answer.clone()
            ))
            .collect::<Vec<_>>(),
        [
            (false, 5, 8, "req1".into(), Some(vec![6])),
            (true, 5, 9, "req2".into(), None),
        ]
    );

    client
        .submit_ton_connect_response(5, 8, vec![7], Some("t2"))
        .await
        .unwrap();
    let response = &requests::<functions::wallet::TonConnectSubmitResponse>(&home)[0];
    assert_eq!(
        (
            response.session_id,
            response.msg_id,
            response.body.clone(),
            response.trace_id.clone()
        ),
        (5, 8, vec![7], Some("t2".into()))
    );

    assert_eq!(client.ton_connect_next_event_id(5).await.unwrap(), 13);
    assert_eq!(
        requests::<functions::wallet::TonConnectNextEventId>(&home)[0].session_id,
        5
    );

    client.close_ton_connect_session_with(5, vec![0xff]).await.unwrap();
    let closed = &requests::<functions::wallet::TonConnectCloseSession>(&home)[0];
    assert_eq!((closed.session_id, closed.body.clone()), (5, Some(vec![0xff])));
}
