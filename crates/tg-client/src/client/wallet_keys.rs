//! The TON wallet's key backup, replacing the wallet, and the TON Connect
//! bridge. These requests carry what the caller's own key code made: this
//! library makes no keys, signs nothing and decrypts no secret phrase.

use tg_tl::{enums, functions, types};

use super::{Client, WalletState};
use crate::Error;

/// A signature over a [`ProofChallenge`], made with the wallet's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipProof {
    pub timestamp: i32,
    pub signature: Vec<u8>,
}

impl OwnershipProof {
    fn to_raw(&self) -> enums::WalletOwnershipProof {
        types::WalletOwnershipProof {
            timestamp: self.timestamp,
            signature: self.signature.clone(),
        }
        .into()
    }
}

/// What to sign to prove that a key is the wallet's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProofChallenge {
    pub payload: String,
    pub expires: i32,
    pub domain: String,
}

/// The wallet that [`Client::replace_wallet`] puts in place of this
/// account's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalletReplacement {
    /// A new one, that Telegram makes.
    New,
    /// One whose keys the caller holds, with proof of it.
    Imported {
        public_key: Vec<u8>,
        anchor_public_key: Option<Vec<u8>>,
        proof: OwnershipProof,
    },
}

/// A request from a dapp, waiting for the wallet's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TonConnectRequest {
    pub session_id: i64,
    pub message_id: i32,
    /// Encrypted for the wallet's TON Connect key.
    pub body: Vec<u8>,
    pub expires: i32,
    pub topic: Option<String>,
    pub trace_id: Option<String>,
}

impl TonConnectRequest {
    fn from_raw(request: enums::TonConnectRequest) -> Self {
        let enums::TonConnectRequest::TonConnectRequest(r) = request;
        Self {
            session_id: r.session_id,
            message_id: r.msg_id,
            body: r.body,
            expires: r.expires,
            topic: r.topic,
            trace_id: r.trace_id,
        }
    }
}

impl Client {
    /// Proves the two-step verification password, if one is given.
    async fn optional_proof(&self, password: Option<&str>) -> Result<Option<enums::InputCheckPasswordSRP>, Error> {
        match password {
            Some(password) => {
                let settings = self.password_settings().await?;
                Ok(Some(self.proof_of(&settings, password).await?))
            }
            None => Ok(None),
        }
    }

    /// What to sign to prove that a key is the wallet's.
    pub async fn wallet_proof_challenge(&self) -> Result<ProofChallenge, Error> {
        let enums::wallet::ProofChallenge::ProofChallenge(challenge) =
            self.invoke(&functions::wallet::GetProofChallenge {}).await?;
        Ok(ProofChallenge {
            payload: challenge.payload,
            expires: challenge.expires,
            domain: challenge.domain,
        })
    }

    /// Puts another wallet in place of this account's. The two-step
    /// verification password is proven, not sent.
    pub async fn replace_wallet(
        &self,
        wallet: WalletReplacement,
        password: Option<&str>,
    ) -> Result<WalletState, Error> {
        let wallet = match wallet {
            WalletReplacement::New => enums::InputWalletReplacement::InputWalletNew,
            WalletReplacement::Imported {
                public_key,
                anchor_public_key,
                proof,
            } => types::InputWalletImported {
                public_key,
                anchor_public_key,
                proof: proof.to_raw(),
            }
            .into(),
        };
        let request = functions::wallet::ReplaceWallet {
            wallet,
            password: self.optional_proof(password).await?,
        };
        Ok(WalletState::from_raw(&self.invoke(&request).await?))
    }

    /// The data centres that keep parts of the wallet's backed up secret
    /// phrase, with the key to encrypt each part for.
    pub async fn wallet_backup_holders(&self) -> Result<Vec<(i32, Vec<u8>)>, Error> {
        let holders = self.invoke(&functions::wallet::GetBackupHolderDcs {}).await?;
        Ok(holders
            .into_iter()
            .map(|enums::wallet::HolderDc::HolderDc(holder)| (holder.dc, holder.public_key))
            .collect())
    }

    /// Backs the secret phrase up, in parts encrypted for the holders that
    /// [`wallet_backup_holders`](Self::wallet_backup_holders) gives; a new
    /// key, with proof, when the backup comes with one.
    pub async fn enable_wallet_backup(
        &self,
        parts: Vec<Vec<u8>>,
        new_key: Option<(Vec<u8>, OwnershipProof)>,
    ) -> Result<WalletState, Error> {
        let (new_public_key, proof) = new_key.map_or((None, None), |(key, proof)| (Some(key), Some(proof.to_raw())));
        let request = functions::wallet::EnableBackup {
            parts,
            new_public_key,
            proof,
        };
        Ok(WalletState::from_raw(&self.invoke(&request).await?))
    }

    /// Deletes the backup of the secret phrase.
    pub async fn disable_wallet_backup(
        &self,
        password: Option<&str>,
        new_key: Option<(Vec<u8>, OwnershipProof)>,
    ) -> Result<WalletState, Error> {
        let (new_public_key, proof) = new_key.map_or((None, None), |(key, proof)| (Some(key), Some(proof.to_raw())));
        let request = functions::wallet::DisableBackup {
            password: self.optional_proof(password).await?,
            new_public_key,
            proof,
        };
        Ok(WalletState::from_raw(&self.invoke(&request).await?))
    }

    /// Starts getting the backed up secret phrase back: a token, and the
    /// data centres to fetch its parts from with
    /// [`fetch_secret_phrase_part`](Self::fetch_secret_phrase_part).
    pub async fn export_secret_phrase(&self, password: Option<&str>) -> Result<(String, Vec<i32>), Error> {
        let request = functions::wallet::ExportSecretPhrase {
            password: self.optional_proof(password).await?,
        };
        let enums::wallet::SecretPhraseParts::SecretPhraseParts(parts) = self.invoke(&request).await?;
        Ok((parts.token, parts.dcs))
    }

    /// One part of the secret phrase, from the data centre that holds it,
    /// encrypted for `public_key`.
    pub async fn fetch_secret_phrase_part(
        &self,
        dc_id: i32,
        token: &str,
        public_key: Vec<u8>,
    ) -> Result<Vec<u8>, Error> {
        let request = functions::wallet::FetchEncryptedSecretPhrasePart {
            token: token.to_owned(),
            public_key,
        };
        let enums::wallet::EncryptedSecretPhrasePart::EncryptedSecretPhrasePart(part) =
            self.invoke_in_dc(dc_id, &request).await?;
        Ok(part.data)
    }

    /// Chooses the stickers on the wallet's card, and the NFT behind them.
    pub async fn set_wallet_card_stickers(
        &self,
        stickers: Vec<enums::InputWalletCardSticker>,
        background_nft: Option<&str>,
    ) -> Result<types::wallet::Card, Error> {
        let request = functions::wallet::SetCardStickers {
            stickers,
            bg_nft_address: background_nft.map(str::to_owned),
        };
        let enums::wallet::Card::Card(card) = self.invoke(&request).await?;
        Ok(card)
    }

    /// Opens a TON Connect session with a dapp, by its client id and the
    /// link to its manifest.
    pub async fn create_ton_connect_session(
        &self,
        dapp_client_id: &str,
        manifest_url: &str,
    ) -> Result<types::TonConnectSession, Error> {
        let request = functions::wallet::TonConnectCreateSession {
            dapp_client_id: dapp_client_id.to_owned(),
            manifest_url: manifest_url.to_owned(),
        };
        let enums::TonConnectSession::TonConnectSession(session) = self.invoke(&request).await?;
        Ok(session)
    }

    /// Gives a session the wallet's TON Connect client id. Returns the
    /// challenge to answer, and the event id it is for.
    pub async fn register_ton_connect_key(&self, session_id: i64, client_id: &str) -> Result<(Vec<u8>, i64), Error> {
        let request = functions::wallet::TonConnectRegisterKey {
            session_id,
            client_id: client_id.to_owned(),
        };
        let enums::wallet::TonConnectChallenge::TonConnectChallenge(challenge) = self.invoke(&request).await?;
        Ok((challenge.challenge, challenge.event_id))
    }

    /// Answers a dapp's request to connect, or with `error`, refuses it.
    /// `body` is encrypted for the dapp.
    pub async fn submit_ton_connect_result(
        &self,
        session_id: i64,
        challenge_answer: Vec<u8>,
        body: Vec<u8>,
        error: bool,
        trace_id: Option<&str>,
    ) -> Result<(), Error> {
        let request = functions::wallet::TonConnectSubmitConnectResult {
            error,
            session_id,
            challenge_answer,
            body,
            trace_id: trace_id.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The session and its requests that wait for the wallet, by the
    /// dapp's client id or the session's id.
    pub async fn pending_ton_connect_requests(
        &self,
        dapp_client_id: Option<&str>,
        session_id: Option<i64>,
    ) -> Result<(types::TonConnectSession, Vec<TonConnectRequest>), Error> {
        let request = functions::wallet::TonConnectGetPending {
            dapp_client_id: dapp_client_id.map(str::to_owned),
            session_id,
        };
        let enums::wallet::TonConnectPending::TonConnectPending(pending) = self.invoke(&request).await?;
        let enums::TonConnectSession::TonConnectSession(session) = pending.session;
        Ok((
            session,
            pending.requests.into_iter().map(TonConnectRequest::from_raw).collect(),
        ))
    }

    /// Takes a request on to answer it, or with `declined`, refuses it.
    pub async fn claim_ton_connect_request(
        &self,
        session_id: i64,
        message_id: i32,
        app_request_id: &str,
        challenge_answer: Option<Vec<u8>>,
        declined: bool,
    ) -> Result<(), Error> {
        let request = functions::wallet::TonConnectClaimRequest {
            declined,
            session_id,
            msg_id: message_id,
            app_request_id: app_request_id.to_owned(),
            challenge_answer,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Answers a request; `body` is encrypted for the dapp.
    pub async fn submit_ton_connect_response(
        &self,
        session_id: i64,
        message_id: i32,
        body: Vec<u8>,
        trace_id: Option<&str>,
    ) -> Result<(), Error> {
        let request = functions::wallet::TonConnectSubmitResponse {
            session_id,
            msg_id: message_id,
            body,
            trace_id: trace_id.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The id that the session's next event gets.
    pub async fn ton_connect_next_event_id(&self, session_id: i64) -> Result<i64, Error> {
        let request = functions::wallet::TonConnectNextEventId { session_id };
        let enums::TonConnectNextEventId::TonConnectNextEventId(next) = self.invoke(&request).await?;
        Ok(next.event_id)
    }

    /// Closes a TON Connect session with a last message for the dapp,
    /// encrypted for it.
    pub async fn close_ton_connect_session_with(&self, session_id: i64, body: Vec<u8>) -> Result<(), Error> {
        let request = functions::wallet::TonConnectCloseSession {
            session_id,
            body: Some(body),
        };
        self.invoke(&request).await.map(drop)
    }
}
