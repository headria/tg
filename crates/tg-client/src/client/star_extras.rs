//! Star subscriptions, and more on gifts: deleting them, what upgrading
//! one may give and cost, and what a unique gift is worth.

use std::collections::VecDeque;

use tg_tl::{enums, functions};

use super::{Client, GiftRef};
use crate::peers::PeerId;
use crate::Error;

/// A subscription paid in Stars: to a channel, through an invite link, or
/// to a bot.
#[derive(Debug, Clone, PartialEq)]
pub struct StarsSubscription {
    pub id: String,
    /// The channel or bot it is to.
    pub chat: PeerId,
    /// Until when it is paid.
    pub until_date: i32,
    /// What each period costs, and how long one is, in seconds.
    pub stars: i64,
    pub period: i32,
    pub canceled: bool,
    /// The bot cancelled it.
    pub bot_canceled: bool,
    /// Ended for want of Stars, and may be paid again.
    pub can_refulfill: bool,
    pub missing_balance: bool,
    /// The invite link's hash, for a channel.
    pub invite_hash: Option<String>,
    /// For a bot's subscription: its title, photo and invoice.
    pub title: Option<String>,
    pub photo: Option<enums::WebDocument>,
    pub invoice_slug: Option<String>,
}

impl StarsSubscription {
    pub fn from_raw(subscription: &enums::StarsSubscription) -> Self {
        let enums::StarsSubscription::StarsSubscription(s) = subscription;
        let enums::StarsSubscriptionPricing::StarsSubscriptionPricing(pricing) = &s.pricing;
        Self {
            id: s.id.clone(),
            chat: PeerId::from_peer(&s.peer),
            until_date: s.until_date,
            stars: pricing.amount,
            period: pricing.period,
            canceled: s.canceled,
            bot_canceled: s.bot_canceled,
            can_refulfill: s.can_refulfill,
            missing_balance: s.missing_balance,
            invite_hash: s.chat_invite_hash.clone(),
            title: s.title.clone(),
            photo: s.photo.clone(),
            invoice_slug: s.invoice_slug.clone(),
        }
    }
}

/// Star subscriptions, page by page. See [`Client::stars_subscriptions`].
pub struct SubscriptionIter {
    client: Client,
    chat: PeerId,
    missing_balance: bool,
    offset: String,
    buffer: VecDeque<StarsSubscription>,
    missing_stars: Option<i64>,
    done: bool,
}

impl SubscriptionIter {
    /// Only the subscriptions that ended for want of Stars.
    pub fn missing_balance(mut self) -> Self {
        self.missing_balance = true;
        self
    }

    /// The Stars that paying again for the subscriptions that ended would
    /// take, once a page has been read.
    pub fn missing_stars(&self) -> Option<i64> {
        self.missing_stars
    }

    pub async fn next(&mut self) -> Result<Option<StarsSubscription>, Error> {
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        Ok(self.buffer.pop_front())
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let request = functions::payments::GetStarsSubscriptions {
            missing_balance: self.missing_balance,
            peer: self.client.input_peer(self.chat).await?,
            offset: self.offset.clone(),
        };
        let enums::payments::StarsStatus::StarsStatus(status) = self.client.invoke(&request).await?;
        let subscriptions = status.subscriptions.unwrap_or_default();
        match status.subscriptions_next_offset {
            Some(offset) if !subscriptions.is_empty() && !offset.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        if status.subscriptions_missing_balance.is_some() {
            self.missing_stars = status.subscriptions_missing_balance;
        }
        self.buffer
            .extend(subscriptions.iter().map(StarsSubscription::from_raw));
        Ok(())
    }
}

/// What upgrading a gift may give, and what it costs as time goes on.
#[derive(Debug, Clone, PartialEq)]
pub struct UpgradePreview {
    /// Some of the models, patterns and backdrops it may get.
    pub sample_attributes: Vec<enums::StarGiftAttribute>,
    /// From each date on, what upgrading costs in Stars.
    pub prices: Vec<(i32, i64)>,
    /// The prices after those.
    pub next_prices: Vec<(i32, i64)>,
}

/// What a unique gift is worth, and what it was sold for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GiftValue {
    /// The currency of the amounts below, in its smallest units, but for
    /// `initial_sale_stars`.
    pub currency: String,
    pub value: i64,
    /// The value is the average of recent sales.
    pub value_is_average: bool,
    pub initial_sale_date: i32,
    pub initial_sale_stars: i64,
    pub initial_sale_price: i64,
    /// When it was last sold, and for what.
    pub last_sale: Option<(i32, i64)>,
    pub last_sale_on_fragment: bool,
    /// The least and the average that gifts of its kind sell for.
    pub floor_price: Option<i64>,
    pub average_price: Option<i64>,
    /// How many of its kind are for sale on Telegram, and on Fragment.
    pub listed_count: Option<i32>,
    pub fragment_listed: Option<(i32, String)>,
}

fn prices(prices: Vec<enums::StarGiftUpgradePrice>) -> Vec<(i32, i64)> {
    prices
        .into_iter()
        .map(|enums::StarGiftUpgradePrice::StarGiftUpgradePrice(price)| (price.date, price.upgrade_stars))
        .collect()
}

impl Client {
    /// The Star subscriptions of this account, or of a bot or channel it
    /// runs.
    pub fn stars_subscriptions(&self, chat: PeerId) -> SubscriptionIter {
        SubscriptionIter {
            client: self.clone(),
            chat,
            missing_balance: false,
            offset: String::new(),
            buffer: VecDeque::new(),
            missing_stars: None,
            done: false,
        }
    }

    /// Cancels a subscription at the end of the period paid for, or with
    /// `false`, renews it again.
    pub async fn cancel_stars_subscription(
        &self,
        chat: PeerId,
        subscription_id: &str,
        canceled: bool,
    ) -> Result<(), Error> {
        let request = functions::payments::ChangeStarsSubscription {
            peer: self.input_peer(chat).await?,
            subscription_id: subscription_id.to_owned(),
            canceled: Some(canceled),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Pays again for a subscription that ended for want of Stars.
    pub async fn renew_stars_subscription(&self, chat: PeerId, subscription_id: &str) -> Result<(), Error> {
        let request = functions::payments::FulfillStarsSubscription {
            peer: self.input_peer(chat).await?,
            subscription_id: subscription_id.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: cancels a user's subscription to it, by the charge id
    /// of its payment, or with `restore`, takes the cancelling back.
    pub async fn cancel_user_subscription(&self, user: PeerId, charge_id: &str, restore: bool) -> Result<(), Error> {
        let request = functions::payments::BotCancelStarsSubscription {
            restore,
            user_id: self.input_user(user).await?,
            charge_id: charge_id.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Deletes a received gift for good.
    pub async fn delete_gift(&self, gift: &GiftRef) -> Result<(), Error> {
        let request = functions::payments::DeleteStarGift {
            stargift: self.input_gift(gift).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// What upgrading a kind of gift may give, and what it costs.
    pub async fn gift_upgrade_preview(&self, gift_id: i64) -> Result<UpgradePreview, Error> {
        let enums::payments::StarGiftUpgradePreview::StarGiftUpgradePreview(preview) = self
            .invoke(&functions::payments::GetStarGiftUpgradePreview { gift_id })
            .await?;
        Ok(UpgradePreview {
            sample_attributes: preview.sample_attributes,
            prices: prices(preview.prices),
            next_prices: prices(preview.next_prices),
        })
    }

    /// Every model, pattern and backdrop that upgrading a kind of gift may give.
    pub async fn gift_upgrade_variants(&self, gift_id: i64) -> Result<Vec<enums::StarGiftAttribute>, Error> {
        let enums::payments::StarGiftUpgradeAttributes::StarGiftUpgradeAttributes(answer) = self
            .invoke(&functions::payments::GetStarGiftUpgradeAttributes { gift_id })
            .await?;
        Ok(answer.attributes)
    }

    /// What a unique gift is worth, by its name in links.
    pub async fn unique_gift_value(&self, slug: &str) -> Result<GiftValue, Error> {
        let request = functions::payments::GetUniqueStarGiftValueInfo { slug: slug.to_owned() };
        let enums::payments::UniqueStarGiftValueInfo::UniqueStarGiftValueInfo(v) = self.invoke(&request).await?;
        Ok(GiftValue {
            currency: v.currency,
            value: v.value,
            value_is_average: v.value_is_average,
            initial_sale_date: v.initial_sale_date,
            initial_sale_stars: v.initial_sale_stars,
            initial_sale_price: v.initial_sale_price,
            last_sale: v.last_sale_date.zip(v.last_sale_price),
            last_sale_on_fragment: v.last_sale_on_fragment,
            floor_price: v.floor_price,
            average_price: v.average_price,
            listed_count: v.listed_count,
            fragment_listed: v.fragment_listed_count.zip(v.fragment_listed_url),
        })
    }
}
