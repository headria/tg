//! More for Stars and gifts: affiliate programs a chat joined, moving
//! upgraded gifts to and from the TON blockchain, showing gifts on a
//! profile, bank cards, currency rates, giveaways, gift and top-up
//! options, revenue and its withdrawal, transactions by id, resale gifts
//! across kinds, App Store and Google Play purchases, and Fragment
//! collectibles.

use tg_tl::{enums, functions, types};

use super::messages::updates_of;
use super::payments::{Gift, GiftRef, StarsAmount, StarsTransaction};
use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// An affiliate program that a chat joined, with its link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedProgram {
    pub bot_id: i64,
    /// The link that earns the commission.
    pub url: String,
    pub date: i32,
    pub commission_permille: i32,
    pub duration_months: Option<i32>,
    /// Users who came through the link.
    pub participants: i64,
    /// Stars earned.
    pub revenue: i64,
    pub revoked: bool,
}

/// A page of affiliate programs that a chat joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedPrograms {
    pub total: i32,
    pub programs: Vec<ConnectedProgram>,
}

fn connected(answer: enums::payments::ConnectedStarRefBots) -> ConnectedPrograms {
    let enums::payments::ConnectedStarRefBots::ConnectedStarRefBots(answer) = answer;
    ConnectedPrograms {
        total: answer.count,
        programs: answer
            .connected_bots
            .into_iter()
            .map(
                |enums::ConnectedBotStarRef::ConnectedBotStarRef(bot)| ConnectedProgram {
                    bot_id: bot.bot_id,
                    url: bot.url,
                    date: bot.date,
                    commission_permille: bot.commission_permille,
                    duration_months: bot.duration_months,
                    participants: bot.participants,
                    revenue: bot.revenue,
                    revoked: bot.revoked,
                },
            )
            .collect(),
    }
}

/// How to order the affiliate programs offered to a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramOrder {
    /// As Telegram ranks them.
    Default,
    Revenue,
    Date,
}

/// A page of affiliate programs offered to a chat.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestedPrograms {
    pub total: i32,
    pub programs: Vec<super::AffiliateProgram>,
    pub next_offset: Option<String>,
}

/// What to send to move an upgraded gift onto the blockchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GiftDeposit {
    pub nft_address: String,
    pub payload: Vec<u8>,
    /// In nanotons.
    pub amount: i64,
}

/// The bank and the apps that a card number belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankCard {
    pub title: String,
    /// Each app's name and the link that opens the card in it.
    pub open_urls: Vec<(String, String)>,
}

/// Where this account stands in a giveaway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GiveawayInfo {
    /// Still running.
    Running {
        participating: bool,
        /// The winners are being picked.
        preparing_results: bool,
        start_date: i32,
        /// Joined the channel too late to take part, at this time.
        joined_too_early: Option<i32>,
        /// Can't take part as an admin of this chat.
        admin_of: Option<i64>,
        /// Can't take part from this country.
        disallowed_country: Option<String>,
    },
    /// Over.
    Finished {
        winner: bool,
        refunded: bool,
        start_date: i32,
        finish_date: i32,
        winners_count: i32,
        activated_count: Option<i32>,
        /// For a winner of Premium: the gift code.
        gift_code: Option<String>,
        /// For a winner of Stars: how many.
        stars: Option<i64>,
    },
}

/// What a user needs to be written to by this account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactRequirement {
    None,
    Premium,
    /// Stars for each message.
    PaidMessages(i64),
}

/// A Fragment collectible: a username or a phone number bought there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collectible {
    Username(String),
    Phone(String),
}

/// When and for how much a collectible was bought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectibleInfo {
    pub purchase_date: i32,
    pub currency: String,
    pub amount: i64,
    pub crypto_currency: String,
    pub crypto_amount: i64,
    /// Its page on Fragment.
    pub url: String,
}

/// A page of gifts for resale across several kinds of gift.
#[derive(Debug, Clone, PartialEq)]
pub struct ResaleGifts {
    pub total: i32,
    pub gifts: Vec<Gift>,
    pub next_offset: Option<String>,
}

/// How resale gifts are filtered and ordered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResaleQuery {
    pub sort_by_price: bool,
    pub sort_by_number: bool,
    pub descending: bool,
    pub stars_only: bool,
    pub ton_only: bool,
    pub attributes: Option<Vec<enums::StarGiftAttributeId>>,
    pub query: Option<String>,
}

impl Client {
    /// Joins a bot's affiliate program for a chat, giving its link.
    pub async fn join_affiliate_program(&self, chat: PeerId, bot: PeerId) -> Result<ConnectedPrograms, Error> {
        let request = functions::payments::ConnectStarRefBot {
            peer: self.input_peer(chat).await?,
            bot: self.input_user(bot).await?,
        };
        Ok(connected(self.invoke(&request).await?))
    }

    /// Leaves an affiliate program, by its link.
    pub async fn leave_affiliate_program(&self, chat: PeerId, link: &str) -> Result<ConnectedPrograms, Error> {
        let request = functions::payments::EditConnectedStarRefBot {
            revoked: true,
            peer: self.input_peer(chat).await?,
            link: link.to_owned(),
        };
        Ok(connected(self.invoke(&request).await?))
    }

    /// A chat's membership in one bot's affiliate program.
    pub async fn affiliate_program_of(&self, chat: PeerId, bot: PeerId) -> Result<ConnectedPrograms, Error> {
        let request = functions::payments::GetConnectedStarRefBot {
            peer: self.input_peer(chat).await?,
            bot: self.input_user(bot).await?,
        };
        Ok(connected(self.invoke(&request).await?))
    }

    /// The affiliate programs a chat joined, after the one at `after`
    /// (the date and link of the last one seen).
    pub async fn joined_affiliate_programs(
        &self,
        chat: PeerId,
        after: Option<(i32, &str)>,
        limit: i32,
    ) -> Result<ConnectedPrograms, Error> {
        let request = functions::payments::GetConnectedStarRefBots {
            peer: self.input_peer(chat).await?,
            offset_date: after.map(|(date, _)| date),
            offset_link: after.map(|(_, link)| link.to_owned()),
            limit,
        };
        Ok(connected(self.invoke(&request).await?))
    }

    /// The affiliate programs a chat may join.
    pub async fn suggested_affiliate_programs(
        &self,
        chat: PeerId,
        order: ProgramOrder,
        offset: &str,
        limit: i32,
    ) -> Result<SuggestedPrograms, Error> {
        let request = functions::payments::GetSuggestedStarRefBots {
            order_by_revenue: order == ProgramOrder::Revenue,
            order_by_date: order == ProgramOrder::Date,
            peer: self.input_peer(chat).await?,
            offset: offset.to_owned(),
            limit,
        };
        let enums::payments::SuggestedStarRefBots::SuggestedStarRefBots(answer) = self.invoke(&request).await?;
        Ok(SuggestedPrograms {
            total: answer.count,
            programs: answer
                .suggested_bots
                .into_iter()
                .map(super::AffiliateProgram::from_raw)
                .collect(),
            next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
        })
    }

    /// What to send to put an upgraded gift, by its name in links, back
    /// into a chat from the blockchain.
    pub async fn deposit_gift(&self, chat: PeerId, slug: &str, hide_sender: bool) -> Result<GiftDeposit, Error> {
        let request = functions::payments::DepositStarGift {
            hide_sender,
            peer: self.input_peer(chat).await?,
            slug: slug.to_owned(),
        };
        let enums::payments::StarGiftDepositPayload::StarGiftDepositPayload(answer) = self.invoke(&request).await?;
        Ok(GiftDeposit {
            nft_address: answer.nft_address,
            payload: answer.payload,
            amount: answer.amount,
        })
    }

    /// Moves an upgraded gift onto the blockchain, needing the password;
    /// `keep_on_profile` keeps showing it.
    pub async fn withdraw_gift(&self, gift: &GiftRef, password: &str, keep_on_profile: bool) -> Result<(), Error> {
        let request = functions::payments::WithdrawStarGift {
            keep_on_profile,
            stargift: self.input_gift(gift).await?,
            tmp_password: self.tmp_password(password, 60).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The link to Fragment that moves an upgraded gift onto the
    /// blockchain, needing the password.
    pub async fn gift_withdrawal_url(&self, gift: &GiftRef, password: &str) -> Result<String, Error> {
        let request = functions::payments::GetStarGiftWithdrawalUrl {
            stargift: self.input_gift(gift).await?,
            tmp_password: self.tmp_password(password, 60).await?,
        };
        let enums::payments::StarGiftWithdrawalUrl::StarGiftWithdrawalUrl(answer) = self.invoke(&request).await?;
        Ok(answer.url)
    }

    /// Shows an upgraded gift on a profile (this account's, with `None`).
    pub async fn display_gift(&self, chat: Option<PeerId>, slug: &str) -> Result<(), Error> {
        let peer = match chat {
            Some(chat) => Some(self.input_peer(chat).await?),
            None => None,
        };
        let request = functions::payments::DisplayStarGift {
            peer,
            slug: slug.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Notifies this account of gifts that a channel it runs receives, or stops.
    pub async fn set_gift_notifications(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::payments::ToggleChatStarGiftNotifications {
            enabled,
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The bank of a card number, and apps that open the card.
    pub async fn bank_card(&self, number: &str) -> Result<BankCard, Error> {
        let request = functions::payments::GetBankCardData {
            number: number.to_owned(),
        };
        let enums::payments::BankCardData::BankCardData(answer) = self.invoke(&request).await?;
        Ok(BankCard {
            title: answer.title,
            open_urls: answer
                .open_urls
                .into_iter()
                .map(|enums::BankCardOpenUrl::BankCardOpenUrl(url)| (url.name, url.url))
                .collect(),
        })
    }

    /// The rates of currencies, by their codes.
    pub async fn currency_rates(&self) -> Result<Vec<(String, f64)>, Error> {
        let enums::payments::CurrencyRates::CurrencyRates(answer) =
            self.invoke(&functions::payments::GetCurrencyRates {}).await?;
        Ok(answer
            .rates
            .into_iter()
            .map(|enums::CurrencyRate::CurrencyRate(rate)| (rate.currency, rate.rate))
            .collect())
    }

    /// Where this account stands in the giveaway of a message.
    pub async fn giveaway_info(&self, chat: PeerId, message_id: i32) -> Result<GiveawayInfo, Error> {
        let request = functions::payments::GetGiveawayInfo {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        Ok(match self.invoke(&request).await? {
            enums::payments::GiveawayInfo::GiveawayInfo(info) => GiveawayInfo::Running {
                participating: info.participating,
                preparing_results: info.preparing_results,
                start_date: info.start_date,
                joined_too_early: info.joined_too_early_date,
                admin_of: info.admin_disallowed_chat_id,
                disallowed_country: info.disallowed_country,
            },
            enums::payments::GiveawayInfo::Results(info) => GiveawayInfo::Finished {
                winner: info.winner,
                refunded: info.refunded,
                start_date: info.start_date,
                finish_date: info.finish_date,
                winners_count: info.winners_count,
                activated_count: info.activated_count,
                gift_code: info.gift_code_slug,
                stars: info.stars_prize,
            },
        })
    }

    /// Starts a giveaway that was paid for before.
    pub async fn launch_prepaid_giveaway(
        &self,
        chat: PeerId,
        giveaway_id: i64,
        purpose: enums::InputStorePaymentPurpose,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::payments::LaunchPrepaidGiveaway {
            peer: self.input_peer(chat).await?,
            giveaway_id,
            purpose,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// The ways to buy Premium gift codes, for a channel's giveaway or
    /// for gifting.
    pub async fn premium_gift_code_options(
        &self,
        boost_chat: Option<PeerId>,
    ) -> Result<Vec<types::PremiumGiftCodeOption>, Error> {
        let boost_peer = match boost_chat {
            Some(chat) => Some(self.input_peer(chat).await?),
            None => None,
        };
        let request = functions::payments::GetPremiumGiftCodeOptions { boost_peer };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::PremiumGiftCodeOption::PremiumGiftCodeOption(option)| option)
            .collect())
    }

    /// The packs of Stars that may be bought to give, to a user or anyone.
    pub async fn stars_gift_options(&self, user: Option<PeerId>) -> Result<Vec<types::StarsGiftOption>, Error> {
        let user_id = match user {
            Some(user) => Some(self.input_user(user).await?),
            None => None,
        };
        let request = functions::payments::GetStarsGiftOptions { user_id };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::StarsGiftOption::StarsGiftOption(option)| option)
            .collect())
    }

    /// The packs of Stars that may be given away.
    pub async fn stars_giveaway_options(&self) -> Result<Vec<types::StarsGiveawayOption>, Error> {
        Ok(self
            .invoke(&functions::payments::GetStarsGiveawayOptions {})
            .await?
            .into_iter()
            .map(|enums::StarsGiveawayOption::StarsGiveawayOption(option)| option)
            .collect())
    }

    /// The packs of Stars that may be bought.
    pub async fn stars_topup_options(&self) -> Result<Vec<types::StarsTopupOption>, Error> {
        Ok(self
            .invoke(&functions::payments::GetStarsTopupOptions {})
            .await?
            .into_iter()
            .map(|enums::StarsTopupOption::StarsTopupOption(option)| option)
            .collect())
    }

    /// The Stars or TON that a bot or channel earned, with its graphs.
    pub async fn stars_revenue_stats(
        &self,
        chat: PeerId,
        ton: bool,
        dark: bool,
    ) -> Result<types::payments::StarsRevenueStats, Error> {
        let request = functions::payments::GetStarsRevenueStats {
            dark,
            ton,
            peer: self.input_peer(chat).await?,
        };
        let enums::payments::StarsRevenueStats::StarsRevenueStats(stats) = self.invoke(&request).await?;
        Ok(stats)
    }

    /// The link to Fragment that withdraws a bot's or channel's earned
    /// Stars (all, or `amount`), needing the password.
    pub async fn stars_withdrawal_url(
        &self,
        chat: PeerId,
        amount: Option<i64>,
        ton: bool,
        password: &str,
    ) -> Result<String, Error> {
        let settings = self.password_settings().await?;
        let request = functions::payments::GetStarsRevenueWithdrawalUrl {
            ton,
            peer: self.input_peer(chat).await?,
            amount,
            password: self.proof_of(&settings, password).await?,
        };
        let enums::payments::StarsRevenueWithdrawalUrl::StarsRevenueWithdrawalUrl(answer) =
            self.invoke(&request).await?;
        Ok(answer.url)
    }

    /// The link to the ad platform account that spends a channel's Stars.
    pub async fn stars_ads_account_url(&self, chat: PeerId) -> Result<String, Error> {
        let request = functions::payments::GetStarsRevenueAdsAccountUrl {
            peer: self.input_peer(chat).await?,
        };
        let enums::payments::StarsRevenueAdsAccountUrl::StarsRevenueAdsAccountUrl(answer) =
            self.invoke(&request).await?;
        Ok(answer.url)
    }

    /// Transactions of a chat's Stars by id; each id with whether it is
    /// the refund of that transaction.
    pub async fn stars_transactions_by_id(
        &self,
        chat: PeerId,
        ids: &[(&str, bool)],
        ton: bool,
    ) -> Result<(StarsAmount, Vec<StarsTransaction>), Error> {
        let request = functions::payments::GetStarsTransactionsByID {
            ton,
            peer: self.input_peer(chat).await?,
            id: ids
                .iter()
                .map(|(id, refund)| {
                    types::InputStarsTransaction {
                        refund: *refund,
                        id: (*id).to_owned(),
                    }
                    .into()
                })
                .collect(),
        };
        let enums::payments::StarsStatus::StarsStatus(status) = self.invoke(&request).await?;
        Ok((
            StarsAmount::from_raw(&status.balance),
            status
                .history
                .unwrap_or_default()
                .iter()
                .map(StarsTransaction::from_raw)
                .collect(),
        ))
    }

    /// Gifts for resale of any of these kinds, a page at a time.
    pub async fn resale_gifts_of(
        &self,
        gift_ids: &[i64],
        filter: ResaleQuery,
        offset: &str,
        limit: i32,
    ) -> Result<ResaleGifts, Error> {
        let request = functions::payments::GetResaleStarGiftsMerged {
            sort_by_price: filter.sort_by_price,
            sort_by_num: filter.sort_by_number,
            sort_desc: filter.descending,
            stars_only: filter.stars_only,
            ton_only: filter.ton_only,
            attributes_hash: None,
            gift_ids: gift_ids.to_vec(),
            attributes: filter.attributes,
            query: filter.query,
            offset: offset.to_owned(),
            limit,
        };
        let enums::payments::ResaleStarGifts::ResaleStarGifts(page) = self.invoke(&request).await?;
        Ok(ResaleGifts {
            total: page.count,
            gifts: page.gifts.iter().map(Gift::from_raw).collect(),
            next_offset: page.next_offset.filter(|offset| !offset.is_empty()),
        })
    }

    /// Whether this account may buy something in the app stores.
    pub async fn can_purchase_in_store(&self, purpose: enums::InputStorePaymentPurpose) -> Result<bool, Error> {
        self.invoke(&functions::payments::CanPurchaseStore { purpose }).await
    }

    /// Hands the server an App Store receipt for what it paid for.
    pub async fn assign_app_store_purchase(
        &self,
        receipt: Vec<u8>,
        purpose: enums::InputStorePaymentPurpose,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::payments::AssignAppStoreTransaction { receipt, purpose };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// Hands the server a Google Play receipt, as JSON, for what it paid for.
    pub async fn assign_play_store_purchase(
        &self,
        receipt: &str,
        purpose: enums::InputStorePaymentPurpose,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::payments::AssignPlayMarketTransaction {
            receipt: types::DataJSON {
                data: receipt.to_owned(),
            }
            .into(),
            purpose,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// When and for how much a username or phone number was bought on Fragment.
    pub async fn collectible_info(&self, collectible: &Collectible) -> Result<CollectibleInfo, Error> {
        let collectible: enums::InputCollectible = match collectible {
            Collectible::Username(username) => types::InputCollectibleUsername {
                username: username.trim_start_matches('@').to_owned(),
            }
            .into(),
            Collectible::Phone(phone) => types::InputCollectiblePhone {
                phone: phone.trim_start_matches('+').to_owned(),
            }
            .into(),
        };
        let request = functions::fragment::GetCollectibleInfo { collectible };
        let enums::fragment::CollectibleInfo::CollectibleInfo(info) = self.invoke(&request).await?;
        Ok(CollectibleInfo {
            purchase_date: info.purchase_date,
            currency: info.currency,
            amount: info.amount,
            crypto_currency: info.crypto_currency,
            crypto_amount: info.crypto_amount,
            url: info.url,
        })
    }

    /// What each user needs to be written to by this account.
    pub async fn contact_requirements(&self, users: &[PeerId]) -> Result<Vec<ContactRequirement>, Error> {
        let request = functions::users::GetRequirementsToContact {
            id: self.input_users(users).await?,
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|requirement| match requirement {
                enums::RequirementToContact::Empty => ContactRequirement::None,
                enums::RequirementToContact::Premium => ContactRequirement::Premium,
                enums::RequirementToContact::PaidMessages(paid) => ContactRequirement::PaidMessages(paid.stars_amount),
            })
            .collect())
    }

    /// From a bot: tells a user what is wrong with the Passport data that
    /// they sent it.
    pub async fn set_passport_errors(&self, user: PeerId, errors: Vec<enums::SecureValueError>) -> Result<(), Error> {
        let request = functions::users::SetSecureValueErrors {
            id: self.input_user(user).await?,
            errors,
        };
        self.invoke(&request).await.map(drop)
    }
}
