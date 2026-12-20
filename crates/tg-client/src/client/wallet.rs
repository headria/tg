//! The TON wallet built into Telegram: its balance and transactions, the
//! NFTs it holds, staking, buying TON with money (on-ramp), TON Connect
//! sessions and gifts sold on chain.
//!
//! Telegram's apps hold the wallet's keys. Requests that move TON or gifts
//! answer with a transaction for the wallet to sign, and
//! [`Client::send_wallet_transfer`] takes a signed one: this library does
//! no signing of its own, and leaves out the requests that back up,
//! export or replace the keys.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::{Client, Gift};
use crate::peers::PeerId;
use crate::Error;

/// The account's wallet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalletState {
    /// There is none yet, or one is being made.
    Missing {
        creating: bool,
    },
    Ready(Wallet),
}

/// A wallet that exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wallet {
    pub address: String,
    pub public_key: Vec<u8>,
    /// In nanotons.
    pub balance: i64,
    /// Its secret phrase is backed up with Telegram, can be shown, and
    /// can be backed up.
    pub backup_enabled: bool,
    pub can_export_phrase: bool,
    pub can_enable_backup: bool,
}

impl WalletState {
    pub fn from_raw(state: &enums::WalletState) -> Self {
        match state {
            enums::WalletState::Empty(state) => Self::Missing {
                creating: state.creating,
            },
            enums::WalletState::WalletState(state) => Self::Ready(Wallet {
                address: state.address.clone(),
                public_key: state.public_key.clone(),
                balance: state.balance,
                backup_enabled: state.backup_enabled,
                can_export_phrase: state.can_export_phrase,
                can_enable_backup: state.can_enable_backup,
            }),
        }
    }
}

/// Who or what a transaction was with.
#[derive(Debug, Clone, PartialEq)]
pub enum Counterparty {
    User {
        user: PeerId,
        address: String,
        domain: Option<String>,
    },
    Channel {
        chat: PeerId,
        address: String,
        domain: Option<String>,
    },
    Address {
        address: String,
        domain: Option<String>,
    },
    /// TON bought with money through a provider.
    Onramp {
        address: String,
        domain: Option<String>,
        provider: String,
    },
    /// A Telegram gift, which may be on this account's own profile.
    TelegramGift {
        own_profile: bool,
    },
    /// Buying, selling or an offer for a gift on chain.
    OnchainGift(enums::WalletOnchainGiftAction),
    Staking(enums::WalletStakingAction),
    Unsupported,
}

impl Counterparty {
    pub fn from_raw(peer: &enums::WalletTransactionPeer) -> Self {
        match peer {
            enums::WalletTransactionPeer::User(peer) => Self::User {
                user: PeerId::User(peer.user_id),
                address: peer.address.clone(),
                domain: peer.domain.clone(),
            },
            enums::WalletTransactionPeer::Channel(peer) => Self::Channel {
                chat: PeerId::Channel(peer.channel_id),
                address: peer.address.clone(),
                domain: peer.domain.clone(),
            },
            enums::WalletTransactionPeer::Address(peer) => Self::Address {
                address: peer.address.clone(),
                domain: peer.domain.clone(),
            },
            enums::WalletTransactionPeer::Onramp(peer) => Self::Onramp {
                address: peer.address.clone(),
                domain: peer.domain.clone(),
                provider: peer.provider_name.clone(),
            },
            enums::WalletTransactionPeer::TelegramGift(peer) => Self::TelegramGift {
                own_profile: peer.own_profile,
            },
            enums::WalletTransactionPeer::OnchainGift(peer) => Self::OnchainGift(peer.action.clone()),
            enums::WalletTransactionPeer::Staking(peer) => Self::Staking(peer.action.clone()),
            enums::WalletTransactionPeer::Unsupported => Self::Unsupported,
        }
    }
}

/// A transaction of the wallet.
#[derive(Debug, Clone, PartialEq)]
pub struct WalletTransaction {
    pub id: String,
    /// In nanotons.
    pub amount: i64,
    pub fee: i64,
    pub date: i32,
    pub counterparty: Counterparty,
    pub incoming: bool,
    /// Its fee was paid in another token, not in TON.
    pub gasless: bool,
    pub failed: bool,
    /// It changed the wallet's key.
    pub key_change: bool,
    pub suspected_spam: bool,
    pub comment: Option<String>,
    /// The comment is encrypted, and only the wallet can read it.
    pub comment_encrypted: bool,
    pub tx_hash: Option<String>,
    /// The NFT it moved.
    pub nft: Option<Nft>,
}

impl WalletTransaction {
    pub fn from_raw(transaction: &enums::WalletTransaction) -> Self {
        let enums::WalletTransaction::WalletTransaction(transaction) = transaction;
        Self {
            id: transaction.id.clone(),
            amount: transaction.amount,
            fee: transaction.fee,
            date: transaction.date,
            counterparty: Counterparty::from_raw(&transaction.peer),
            incoming: transaction.incoming,
            gasless: transaction.gasless,
            failed: transaction.failed,
            key_change: transaction.key_change,
            suspected_spam: transaction.suspected_spam,
            comment: transaction.comment.clone(),
            comment_encrypted: transaction.comment_encrypted,
            tx_hash: transaction.tx_hash.clone(),
            nft: transaction.nft.as_ref().map(Nft::from_raw),
        }
    }
}

/// An NFT the wallet holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Nft {
    pub address: String,
    pub owner_address: String,
    pub collection_address: Option<String>,
    pub index: String,
    pub name: Option<String>,
    pub description: Option<String>,
    /// For a Telegram gift on chain.
    pub gift: Option<Gift>,
    /// The item as Telegram sent it, with its pictures and attributes.
    pub raw: Box<types::wallet::NftItem>,
}

impl Nft {
    pub fn from_raw(item: &enums::wallet::NftItem) -> Self {
        let enums::wallet::NftItem::NftItem(item) = item;
        Self {
            address: item.address.clone(),
            owner_address: item.owner_address.clone(),
            collection_address: item.collection_address.clone(),
            index: item.index.clone(),
            name: item.name.clone(),
            description: item.description.clone(),
            gift: item.gift.as_ref().map(Gift::from_raw),
            raw: Box::new(item.clone()),
        }
    }
}

/// A user's wallet address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletAddress {
    pub user: Option<PeerId>,
    pub address: String,
    pub public_key: Vec<u8>,
}

/// A transfer that the wallet should sign and send itself: to where, how
/// many nanotons, and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedTransfer {
    pub destination: String,
    pub value: i64,
    pub body: Vec<u8>,
}

/// What to pass to a provider when buying TON with money.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnrampOrder {
    pub payment_method: Option<String>,
    /// The money's currency, and how much of it or of the crypto currency.
    pub base_currency: Option<String>,
    pub base_amount: Option<String>,
    pub crypto_amount: Option<String>,
    pub memo: Option<String>,
    pub theme: Option<String>,
    pub success_return_url: Option<String>,
    pub fail_return_url: Option<String>,
}

fn transactions(answer: enums::wallet::Transactions) -> (i64, Vec<WalletTransaction>, Option<String>) {
    let enums::wallet::Transactions::Transactions(answer) = answer;
    (
        answer.balance,
        answer.transactions.iter().map(WalletTransaction::from_raw).collect(),
        answer.next_offset,
    )
}

impl Client {
    /// This account's wallet, if it has one.
    pub async fn wallet_state(&self) -> Result<WalletState, Error> {
        Ok(WalletState::from_raw(
            &self.invoke(&functions::wallet::GetState {}).await?,
        ))
    }

    /// The wallet's transactions, newest first.
    pub fn wallet_transactions(&self) -> WalletTransactionIter {
        WalletTransactionIter {
            client: self.clone(),
            inbound: false,
            outbound: false,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
            balance: None,
        }
    }

    /// The wallet's transactions, by id.
    pub async fn wallet_transactions_by_id(&self, ids: &[&str]) -> Result<Vec<WalletTransaction>, Error> {
        let request = functions::wallet::GetTransactionsByIDs {
            id: ids.iter().map(|id| (*id).to_owned()).collect(),
        };
        Ok(transactions(self.invoke(&request).await?).1)
    }

    /// The wallet's transactions, by the hashes of their messages.
    pub async fn wallet_transactions_by_message_hash(&self, hashes: &[&str]) -> Result<Vec<WalletTransaction>, Error> {
        let request = functions::wallet::GetTransactionsByMsgHash {
            msg_hash: hashes.iter().map(|hash| (*hash).to_owned()).collect(),
        };
        Ok(transactions(self.invoke(&request).await?).1)
    }

    /// Users' wallet addresses, and the users of addresses. `force` asks
    /// past the cache.
    pub async fn wallet_addresses(
        &self,
        users: &[PeerId],
        addresses: &[&str],
        force: bool,
    ) -> Result<Vec<WalletAddress>, Error> {
        let request = functions::wallet::GetUserAddresses {
            force,
            id: self.input_users(users).await?,
            addresses: addresses.iter().map(|address| (*address).to_owned()).collect(),
        };
        let enums::wallet::UserAddresses::UserAddresses(answer) = self.invoke(&request).await?;
        Ok(answer
            .addresses
            .into_iter()
            .map(|enums::WalletUserAddress::WalletUserAddress(address)| WalletAddress {
                user: address.user_id.map(PeerId::User),
                address: address.address,
                public_key: address.public_key,
            })
            .collect())
    }

    /// The NFTs the wallet holds.
    pub fn wallet_nfts(&self) -> NftIter {
        NftIter {
            client: self.clone(),
            offset: String::new(),
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Sends TON signed by the wallet to a user: the transfer as it is, and
    /// one whose fee is paid in another token.
    pub async fn send_wallet_transfer(
        &self,
        user: PeerId,
        data: Vec<u8>,
        gasless_data: Option<Vec<u8>>,
    ) -> Result<enums::Updates, Error> {
        let request = functions::wallet::SendTransfer {
            data_normal: data,
            data_gasless: gasless_data,
            user_id: self.input_user(user).await?,
            random_id: super::messages::random_id(),
        };
        self.invoke(&request).await
    }

    /// Asks for how many transfers whose fee is paid in another token are
    /// left, which comes as an update.
    pub async fn refresh_gasless_info(&self) -> Result<(), Error> {
        self.invoke(&functions::wallet::GetGaslessInfo {}).await.map(drop)
    }

    /// Whether this account's older wallet holds TON, and where to see it.
    pub async fn existing_wallet_balance(&self) -> Result<(bool, String), Error> {
        let enums::wallet::ExistingBalance::ExistingBalance(answer) =
            self.invoke(&functions::wallet::GetExistingWaltBalance {}).await?;
        Ok((answer.has_balance, answer.url))
    }

    /// How staking stands: rates, what is staked, and what may be taken out.
    pub async fn staking_info(&self) -> Result<types::WalletStakingInfo, Error> {
        let enums::wallet::StakingInfo::WalletStakingInfo(info) =
            self.invoke(&functions::wallet::GetStakingInfo {}).await?;
        Ok(info)
    }

    /// A transfer that stakes nanotons, or with `all`, everything.
    pub async fn prepare_stake(&self, amount: i64, all: bool) -> Result<PreparedTransfer, Error> {
        let request = functions::wallet::Stake { stake_all: all, amount };
        Ok(prepared(self.invoke(&request).await?))
    }

    /// A transfer that takes staked nanotons out, or with `all`, everything.
    pub async fn prepare_unstake(&self, amount: i64, all: bool) -> Result<PreparedTransfer, Error> {
        let request = functions::wallet::Unstake {
            withdraw_all: all,
            amount,
        };
        Ok(prepared(self.invoke(&request).await?))
    }

    /// Asks TON Center, Telegram's TON API, through Telegram: an endpoint
    /// with a query string, or with `post`, a JSON payload. The answer is JSON.
    pub async fn toncenter_request(
        &self,
        endpoint: &str,
        query: Option<&str>,
        payload: Option<&str>,
        post: bool,
    ) -> Result<String, Error> {
        let request = functions::toncenter::PerformApiRequest {
            post,
            endpoint: endpoint.to_owned(),
            query: query.map(str::to_owned),
            payload: payload.map(str::to_owned),
        };
        let enums::toncenter::ApiResponse::ApiResponse(answer) = self.invoke(&request).await?;
        let enums::DataJSON::DataJSON(json) = answer.response;
        Ok(json.data)
    }

    /// A link to TON Center's stream of events, and when it stops working.
    pub async fn toncenter_streaming_url(&self) -> Result<(String, i32), Error> {
        let enums::toncenter::StreamingUrl::StreamingUrl(answer) =
            self.invoke(&functions::toncenter::GetStreamingUrl {}).await?;
        Ok((answer.url, answer.expires))
    }

    /// The providers that sell a crypto currency, or any, for money.
    pub async fn onramp_providers(
        &self,
        crypto_currency: Option<&str>,
    ) -> Result<Vec<types::OnrampProviderInfo>, Error> {
        let request = functions::payments::GetOnrampProviders {
            crypto_currency: crypto_currency.map(str::to_owned),
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::OnrampProviderInfo::OnrampProviderInfo(info)| info)
            .collect())
    }

    /// The currencies a provider takes for a crypto currency.
    pub async fn onramp_base_currencies(&self, provider: &str, crypto_currency: &str) -> Result<Vec<String>, Error> {
        let request = functions::payments::GetOnrampBaseCurrencies {
            provider: provider.to_owned(),
            crypto_currency: crypto_currency.to_owned(),
        };
        self.invoke(&request).await
    }

    /// Whether this account may buy from a provider, and how it may pay.
    pub async fn onramp_availability(
        &self,
        provider: &str,
        crypto_currency: &str,
        base_currency: Option<&str>,
    ) -> Result<types::OnrampAvailability, Error> {
        let request = functions::payments::GetOnrampAvailability {
            provider: provider.to_owned(),
            crypto_currency: crypto_currency.to_owned(),
            base_currency: base_currency.map(str::to_owned),
        };
        let enums::OnrampAvailability::OnrampAvailability(answer) = self.invoke(&request).await?;
        Ok(answer)
    }

    /// The least and most that may be bought from a provider at once.
    pub async fn onramp_limits(
        &self,
        provider: &str,
        crypto_currency: &str,
        base_currency: &str,
        payment_method: Option<&str>,
    ) -> Result<types::OnrampLimits, Error> {
        let request = functions::payments::GetOnrampLimits {
            provider: provider.to_owned(),
            crypto_currency: crypto_currency.to_owned(),
            base_currency: base_currency.to_owned(),
            payment_method: payment_method.map(str::to_owned),
        };
        let enums::OnrampLimits::OnrampLimits(answer) = self.invoke(&request).await?;
        Ok(answer)
    }

    /// What buying from a provider would cost, fees included. The order
    /// gives an amount of money or of the crypto currency.
    pub async fn onramp_quote(
        &self,
        provider: &str,
        crypto_currency: &str,
        base_currency: &str,
        order: &OnrampOrder,
    ) -> Result<types::OnrampQuote, Error> {
        let request = functions::payments::GetOnrampQuote {
            provider: provider.to_owned(),
            crypto_currency: crypto_currency.to_owned(),
            base_currency: base_currency.to_owned(),
            base_amount: order.base_amount.clone(),
            crypto_amount: order.crypto_amount.clone(),
            payment_method: order.payment_method.clone(),
        };
        let enums::OnrampQuote::OnrampQuote(answer) = self.invoke(&request).await?;
        Ok(answer)
    }

    /// Starts buying a crypto currency for an address from a provider: the
    /// answer's page is where the buyer pays.
    pub async fn create_onramp_session(
        &self,
        provider: &str,
        crypto_currency: &str,
        address: &str,
        order: OnrampOrder,
    ) -> Result<types::OnrampSession, Error> {
        let request = functions::payments::CreateOnrampSession {
            provider: provider.to_owned(),
            crypto_currency: crypto_currency.to_owned(),
            address: address.to_owned(),
            payment_method: order.payment_method,
            base_currency: order.base_currency,
            base_amount: order.base_amount,
            memo: order.memo,
            theme: order.theme,
            success_return_url: order.success_return_url,
            fail_return_url: order.fail_return_url,
            crypto_amount: order.crypto_amount,
        };
        let enums::OnrampSession::OnrampSession(answer) = self.invoke(&request).await?;
        Ok(answer)
    }

    /// Sends a chat's Stars revenue, as TON or as Stars turned to TON, to
    /// the wallet: some, or with `None`, all. Needs the two-step
    /// verification password.
    pub async fn withdraw_revenue_to_wallet(
        &self,
        chat: PeerId,
        amount: Option<i64>,
        ton: bool,
        password: &str,
    ) -> Result<(), Error> {
        let tmp_password = self.tmp_password(password, 60).await?;
        let request = functions::payments::WithdrawStarsRevenueToWallet {
            ton,
            peer: self.input_peer(chat).await?,
            amount,
            tmp_password,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The dapps connected to the wallet through TON Connect.
    pub async fn ton_connect_sessions(&self) -> Result<Vec<types::TonConnectSession>, Error> {
        let enums::wallet::TonConnectSessions::TonConnectSessions(answer) =
            self.invoke(&functions::wallet::TonConnectGetSessions {}).await?;
        Ok(answer
            .sessions
            .into_iter()
            .map(|enums::TonConnectSession::TonConnectSession(session)| session)
            .collect())
    }

    /// Disconnects a dapp.
    pub async fn close_ton_connect_session(&self, session_id: i64) -> Result<(), Error> {
        let request = functions::wallet::TonConnectCloseSession { session_id, body: None };
        self.invoke(&request).await.map(drop)
    }

    /// A transaction that buys a gift for sale on chain, for this account or
    /// someone else, at the price expected.
    pub async fn buy_gift_onchain(
        &self,
        slug: &str,
        expected_amount: i64,
        recipient: Option<PeerId>,
        text: Option<&str>,
        show_name: bool,
    ) -> Result<enums::payments::StarGiftOnchainSalePayload, Error> {
        let peer = match recipient {
            Some(recipient) => Some(self.input_peer(recipient).await?),
            None => None,
        };
        let request = functions::payments::BuyStarGiftOnchain {
            show_name,
            slug: slug.to_owned(),
            expected_amount,
            peer,
            message: text.map(|text| {
                types::TextWithEntities {
                    text: text.to_owned(),
                    entities: Vec::new(),
                }
                .into()
            }),
        };
        self.invoke(&request).await
    }

    /// A transaction that changes the price of this account's gift for sale
    /// on chain.
    pub async fn set_onchain_gift_price(
        &self,
        slug: &str,
        amount: i64,
    ) -> Result<enums::payments::StarGiftOnchainSalePayload, Error> {
        let request = functions::payments::UpdateStarGiftOnchainPrice {
            slug: slug.to_owned(),
            amount,
        };
        self.invoke(&request).await
    }

    /// A transaction that takes this account's gift off sale on chain.
    pub async fn cancel_onchain_gift_sale(
        &self,
        slug: &str,
    ) -> Result<enums::payments::StarGiftOnchainSalePayload, Error> {
        let request = functions::payments::CancelStarGiftOnchainSale { slug: slug.to_owned() };
        self.invoke(&request).await
    }

    /// A transaction that offers to buy a gift on chain, for `duration` seconds.
    pub async fn offer_for_onchain_gift(
        &self,
        slug: &str,
        amount: i64,
        duration: i32,
    ) -> Result<enums::payments::StarGiftOnchainOfferTx, Error> {
        let request = functions::payments::SendStarGiftOnchainOffer {
            slug: slug.to_owned(),
            amount,
            duration,
            random_id: super::messages::random_id(),
        };
        self.invoke(&request).await
    }

    /// A transaction that accepts an offer on chain, by the message that
    /// brought it.
    pub async fn accept_onchain_gift_offer(
        &self,
        message_id: i32,
    ) -> Result<enums::payments::StarGiftOnchainOfferTx, Error> {
        let request = functions::payments::AcceptStarGiftOnchainOffer {
            offer_msg_id: message_id,
        };
        self.invoke(&request).await
    }

    /// A transaction that takes back this account's offer on chain.
    pub async fn cancel_onchain_gift_offer(
        &self,
        message_id: i32,
    ) -> Result<enums::payments::StarGiftOnchainOfferTx, Error> {
        let request = functions::payments::CancelStarGiftOnchainOffer {
            offer_msg_id: message_id,
        };
        self.invoke(&request).await
    }

    /// Turns down an offer on chain.
    pub async fn decline_onchain_gift_offer(&self, message_id: i32) -> Result<enums::Updates, Error> {
        let request = functions::payments::DeclineStarGiftOnchainOffer {
            offer_msg_id: message_id,
        };
        self.invoke(&request).await
    }
}

fn prepared(answer: enums::wallet::StakingPrepared) -> PreparedTransfer {
    let enums::wallet::StakingPrepared::WalletStakingPrepared(answer) = answer;
    PreparedTransfer {
        destination: answer.destination,
        value: answer.value,
        body: answer.body,
    }
}

/// How many transactions or NFTs one request lists at most.
const BATCH: usize = 100;

/// The wallet's transactions, page by page. See [`Client::wallet_transactions`].
pub struct WalletTransactionIter {
    client: Client,
    inbound: bool,
    outbound: bool,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<WalletTransaction>,
    done: bool,
    balance: Option<i64>,
}

impl WalletTransactionIter {
    /// Only TON that came in.
    pub fn inbound(mut self) -> Self {
        self.inbound = true;
        self
    }

    /// Only TON that went out.
    pub fn outbound(mut self) -> Self {
        self.outbound = true;
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    /// The wallet's balance in nanotons, once a page was read.
    pub fn balance(&self) -> Option<i64> {
        self.balance
    }

    pub async fn next(&mut self) -> Result<Option<WalletTransaction>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let transaction = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&transaction, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(transaction)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let request = functions::wallet::GetTransactions {
            inbound: self.inbound,
            outbound: self.outbound,
            offset: self.offset.clone(),
            limit: self.remaining.unwrap_or(BATCH).min(BATCH) as i32,
        };
        let (balance, transactions, next) = transactions(self.client.invoke(&request).await?);
        self.balance = Some(balance);
        match next {
            Some(next) if !next.is_empty() && !transactions.is_empty() => self.offset = next,
            _ => self.done = true,
        }
        self.buffer.extend(transactions);
        Ok(())
    }
}

/// The wallet's NFTs, page by page. See [`Client::wallet_nfts`].
pub struct NftIter {
    client: Client,
    offset: String,
    buffer: VecDeque<Nft>,
    done: bool,
}

impl NftIter {
    pub async fn next(&mut self) -> Result<Option<Nft>, Error> {
        if self.buffer.is_empty() && !self.done {
            let request = functions::wallet::GetNfts {
                offset: self.offset.clone(),
                limit: BATCH as i32,
            };
            let enums::wallet::NftItems::NftItems(page) = self.client.invoke(&request).await?;
            match page.next_offset {
                Some(next) if !next.is_empty() && !page.items.is_empty() => self.offset = next,
                _ => self.done = true,
            }
            self.buffer.extend(page.items.iter().map(Nft::from_raw));
        }
        Ok(self.buffer.pop_front())
    }
}
