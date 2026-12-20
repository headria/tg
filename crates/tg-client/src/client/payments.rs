//! Payments: invoices that bots send and answer for, Telegram Stars, and
//! the gifts that are bought with them.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::{text, Error};

/// The currency code of Telegram Stars.
pub const STARS: &str = "XTR";

/// How many transactions or gifts one request lists at most.
const BATCH: usize = 100;

/// An invoice for a bot to send, or to make a link for.
///
/// ```
/// use tg_client::NewInvoice;
///
/// // 50 Stars, which need no payment provider.
/// let invoice = NewInvoice::stars("Coffee", "A cup of coffee", b"order-1", 50);
/// // $4.99, through a provider that @BotFather connected.
/// let invoice = NewInvoice::new("Coffee", "A cup of coffee", b"order-2", "USD")
///     .price("Coffee", 499)
///     .provider("PROVIDER_TOKEN")
///     .need_email();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInvoice {
    pub title: String,
    pub description: String,
    /// The bot's own data, which comes back in the queries and the payment.
    pub payload: Vec<u8>,
    /// A three-letter ISO 4217 code, or [`STARS`].
    pub currency: String,
    /// The parts of the price, in the currency's smallest units (cents).
    pub prices: Vec<(String, i64)>,
    /// The payment provider's token; none for Stars.
    pub provider: Option<String>,
    /// Data for the provider, as JSON.
    pub provider_data: String,
    pub photo_url: Option<String>,
    /// Makes the invoice's button pay, rather than open the bot, in a forward.
    pub start_param: Option<String>,
    pub max_tip: Option<i64>,
    pub suggested_tips: Vec<i64>,
    /// Paid again every this many seconds (30 days only), in Stars.
    pub subscription_period: Option<i32>,
    pub need_name: bool,
    pub need_phone: bool,
    pub need_email: bool,
    pub need_shipping_address: bool,
    /// The price depends on where it is shipped: see [`ShippingQuery`](crate::dispatcher::ShippingQuery).
    pub flexible: bool,
    pub send_phone_to_provider: bool,
    pub send_email_to_provider: bool,
    /// Paid with a provider's test cards.
    pub test: bool,
}

impl NewInvoice {
    pub fn new(
        title: impl Into<String>,
        description: impl Into<String>,
        payload: &[u8],
        currency: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            description: description.into(),
            payload: payload.to_vec(),
            currency: currency.into(),
            prices: Vec::new(),
            provider: None,
            provider_data: "{}".to_owned(),
            photo_url: None,
            start_param: None,
            max_tip: None,
            suggested_tips: Vec::new(),
            subscription_period: None,
            need_name: false,
            need_phone: false,
            need_email: false,
            need_shipping_address: false,
            flexible: false,
            send_phone_to_provider: false,
            send_email_to_provider: false,
            test: false,
        }
    }

    /// An invoice for this many Stars.
    pub fn stars(title: impl Into<String>, description: impl Into<String>, payload: &[u8], stars: i64) -> Self {
        let title = title.into();
        Self::new(title.clone(), description, payload, STARS).price(title, stars)
    }

    /// Adds a part of the price.
    pub fn price(mut self, label: impl Into<String>, amount: i64) -> Self {
        self.prices.push((label.into(), amount));
        self
    }

    pub fn provider(mut self, token: impl Into<String>) -> Self {
        self.provider = Some(token.into());
        self
    }

    pub fn provider_data(mut self, json: impl Into<String>) -> Self {
        self.provider_data = json.into();
        self
    }

    pub fn photo_url(mut self, url: impl Into<String>) -> Self {
        self.photo_url = Some(url.into());
        self
    }

    pub fn start_param(mut self, start_param: impl Into<String>) -> Self {
        self.start_param = Some(start_param.into());
        self
    }

    /// Lets the payer add a tip, up to this, with these suggested.
    pub fn tips(mut self, max: i64, suggested: &[i64]) -> Self {
        self.max_tip = Some(max);
        self.suggested_tips = suggested.to_vec();
        self
    }

    /// Paid every 30 days, in Stars.
    pub fn monthly(mut self) -> Self {
        self.subscription_period = Some(30 * 24 * 3600);
        self
    }

    pub fn need_name(mut self) -> Self {
        self.need_name = true;
        self
    }

    pub fn need_phone(mut self) -> Self {
        self.need_phone = true;
        self
    }

    pub fn need_email(mut self) -> Self {
        self.need_email = true;
        self
    }

    pub fn need_shipping_address(mut self) -> Self {
        self.need_shipping_address = true;
        self
    }

    pub fn flexible(mut self) -> Self {
        self.flexible = true;
        self
    }

    pub fn test(mut self) -> Self {
        self.test = true;
        self
    }
}

impl From<NewInvoice> for enums::InputMedia {
    fn from(invoice: NewInvoice) -> Self {
        let suggested_tip_amounts = invoice.max_tip.map(|_| invoice.suggested_tips.clone());
        types::InputMediaInvoice {
            title: invoice.title,
            description: invoice.description,
            photo: invoice.photo_url.map(|url| {
                types::InputWebDocument {
                    mime_type: "image/jpeg".to_owned(),
                    url,
                    size: 0,
                    attributes: Vec::new(),
                }
                .into()
            }),
            invoice: types::Invoice {
                test: invoice.test,
                name_requested: invoice.need_name,
                phone_requested: invoice.need_phone,
                email_requested: invoice.need_email,
                shipping_address_requested: invoice.need_shipping_address,
                flexible: invoice.flexible,
                phone_to_provider: invoice.send_phone_to_provider,
                email_to_provider: invoice.send_email_to_provider,
                recurring: false,
                currency: invoice.currency,
                prices: invoice
                    .prices
                    .into_iter()
                    .map(|(label, amount)| types::LabeledPrice { label, amount }.into())
                    .collect(),
                max_tip_amount: invoice.max_tip,
                suggested_tip_amounts,
                terms_url: None,
                subscription_period: invoice.subscription_period,
            }
            .into(),
            payload: invoice.payload,
            provider: invoice.provider,
            provider_data: types::DataJSON {
                data: invoice.provider_data,
            }
            .into(),
            start_param: invoice.start_param,
            extended_media: None,
        }
        .into()
    }
}

/// A way to ship an order, for [`ShippingQuery::answer`](crate::dispatcher::ShippingQuery::answer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShippingOption {
    pub id: String,
    pub title: String,
    pub prices: Vec<(String, i64)>,
}

impl ShippingOption {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            prices: Vec::new(),
        }
    }

    pub fn price(mut self, label: impl Into<String>, amount: i64) -> Self {
        self.prices.push((label.into(), amount));
        self
    }
}

impl From<ShippingOption> for enums::ShippingOption {
    fn from(option: ShippingOption) -> Self {
        types::ShippingOption {
            id: option.id,
            title: option.title,
            prices: option
                .prices
                .into_iter()
                .map(|(label, amount)| types::LabeledPrice { label, amount }.into())
                .collect(),
        }
        .into()
    }
}

/// Where an order is shipped to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShippingAddress {
    pub street_line1: String,
    pub street_line2: String,
    pub city: String,
    pub state: String,
    /// The two-letter ISO 3166-1 code.
    pub country_code: String,
    pub post_code: String,
}

impl ShippingAddress {
    pub fn from_raw(address: &enums::PostAddress) -> Self {
        let enums::PostAddress::PostAddress(address) = address;
        Self {
            street_line1: address.street_line1.clone(),
            street_line2: address.street_line2.clone(),
            city: address.city.clone(),
            state: address.state.clone(),
            country_code: address.country_iso2.clone(),
            post_code: address.post_code.clone(),
        }
    }
}

/// What the payer gave of what the invoice asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderInfo {
    pub name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub shipping_address: Option<ShippingAddress>,
}

impl OrderInfo {
    pub fn from_raw(info: &enums::PaymentRequestedInfo) -> Self {
        let enums::PaymentRequestedInfo::PaymentRequestedInfo(info) = info;
        Self {
            name: info.name.clone(),
            phone: info.phone.clone(),
            email: info.email.clone(),
            shipping_address: info.shipping_address.as_ref().map(ShippingAddress::from_raw),
        }
    }
}

/// An amount of Stars, which may hold a fraction of one, or of TON.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StarsAmount {
    /// Whole Stars, or nanotons.
    pub amount: i64,
    /// Billionths of a Star.
    pub nanos: i32,
    /// An amount of TON rather than Stars.
    pub ton: bool,
}

impl StarsAmount {
    /// Whole Stars.
    pub fn stars(amount: i64) -> Self {
        Self {
            amount,
            nanos: 0,
            ton: false,
        }
    }

    pub fn to_raw(self) -> enums::StarsAmount {
        if self.ton {
            types::StarsTonAmount { amount: self.amount }.into()
        } else {
            types::StarsAmount {
                amount: self.amount,
                nanos: self.nanos,
            }
            .into()
        }
    }

    pub fn from_raw(amount: &enums::StarsAmount) -> Self {
        match amount {
            enums::StarsAmount::StarsAmount(amount) => Self {
                amount: amount.amount,
                nanos: amount.nanos,
                ton: false,
            },
            enums::StarsAmount::StarsTonAmount(amount) => Self {
                amount: amount.amount,
                nanos: 0,
                ton: true,
            },
        }
    }
}

/// Who the other side of a Stars transaction was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionPeer {
    /// A user, bot or channel.
    Chat(PeerId),
    AppStore,
    PlayMarket,
    PremiumBot,
    Fragment,
    Ads,
    /// Paid by Telegram for a bot's API use (such as paid broadcasts).
    Api,
    Unsupported,
}

impl TransactionPeer {
    pub fn from_raw(peer: &enums::StarsTransactionPeer) -> Self {
        match peer {
            enums::StarsTransactionPeer::StarsTransactionPeer(peer) => Self::Chat(PeerId::from_peer(&peer.peer)),
            enums::StarsTransactionPeer::AppStore => Self::AppStore,
            enums::StarsTransactionPeer::PlayMarket => Self::PlayMarket,
            enums::StarsTransactionPeer::PremiumBot => Self::PremiumBot,
            enums::StarsTransactionPeer::Fragment => Self::Fragment,
            enums::StarsTransactionPeer::Ads => Self::Ads,
            enums::StarsTransactionPeer::API => Self::Api,
            enums::StarsTransactionPeer::Unsupported => Self::Unsupported,
        }
    }
}

/// A payment in or out of an account's, bot's or channel's Stars.
#[derive(Debug, Clone, PartialEq)]
pub struct StarsTransaction {
    pub id: String,
    /// Negative when Stars went out.
    pub amount: StarsAmount,
    pub date: i32,
    pub peer: TransactionPeer,
    pub title: Option<String>,
    pub description: Option<String>,
    /// The invoice's payload, for a bot's own invoices.
    pub payload: Option<Vec<u8>>,
    /// The message that the payment was for, as for paid media.
    pub message_id: Option<i32>,
    /// A refund of an earlier payment.
    pub refund: bool,
    pub pending: bool,
    pub failed: bool,
    /// Stars sent as a gift.
    pub gift: bool,
    /// Stars spent on a paid reaction.
    pub reaction: bool,
    /// The gift that the Stars bought.
    pub star_gift: Option<Gift>,
    pub raw: types::StarsTransaction,
}

impl StarsTransaction {
    pub fn from_raw(transaction: &enums::StarsTransaction) -> Self {
        let enums::StarsTransaction::StarsTransaction(raw) = transaction;
        Self {
            id: raw.id.clone(),
            amount: StarsAmount::from_raw(&raw.amount),
            date: raw.date,
            peer: TransactionPeer::from_raw(&raw.peer),
            title: raw.title.clone(),
            description: raw.description.clone(),
            payload: raw.bot_payload.clone(),
            message_id: raw.msg_id,
            refund: raw.refund,
            pending: raw.pending,
            failed: raw.failed,
            gift: raw.gift,
            reaction: raw.reaction,
            star_gift: raw.stargift.as_ref().map(Gift::from_raw),
            raw: raw.clone(),
        }
    }
}

/// What makes a gift unique once it is upgraded: a collectible with a
/// number, that can be passed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniqueGift {
    /// The gift it was upgraded from.
    pub gift_id: i64,
    /// Its name in links: t.me/nft/{slug}.
    pub slug: String,
    /// Its number among the gifts of its kind.
    pub number: i32,
    pub owner: Option<PeerId>,
    pub owner_name: Option<String>,
    pub issued: i32,
    pub total: i32,
    /// Made by crafting other gifts together.
    pub crafted: bool,
    /// In thousandths, the chance that crafting with it makes a new gift.
    pub craft_chance_permille: Option<i32>,
    /// The least that an offer to buy it may be, in Stars.
    pub offer_min_stars: Option<i32>,
}

impl UniqueGift {
    /// Its link.
    pub fn link(&self) -> String {
        format!("https://t.me/nft/{}", self.slug)
    }
}

/// A gift that can be sent for Stars, or one that was upgraded.
#[derive(Debug, Clone, PartialEq)]
pub struct Gift {
    pub id: i64,
    pub title: Option<String>,
    /// Its sticker. An upgraded gift shows its model instead.
    pub sticker: Option<enums::Document>,
    /// What it costs.
    pub stars: i64,
    /// What its receiver gets if they turn it into Stars.
    pub convert_stars: i64,
    /// What making it unique costs, if it may be.
    pub upgrade_stars: Option<i64>,
    /// Only so many are sold: see `remaining` and `total`.
    pub limited: bool,
    pub sold_out: bool,
    pub remaining: Option<i32>,
    pub total: Option<i32>,
    pub birthday: bool,
    pub require_premium: bool,
    /// A gift sold at auction, by its name in links: see
    /// [`Client::gift_auction`].
    pub auction_slug: Option<String>,
    /// For an upgraded gift.
    pub unique: Option<UniqueGift>,
}

impl Gift {
    pub fn from_raw(gift: &enums::StarGift) -> Self {
        match gift {
            enums::StarGift::StarGift(gift) => Self {
                id: gift.id,
                title: gift.title.clone(),
                sticker: Some(gift.sticker.clone()),
                stars: gift.stars,
                convert_stars: gift.convert_stars,
                upgrade_stars: gift.upgrade_stars,
                limited: gift.limited,
                sold_out: gift.sold_out,
                remaining: gift.availability_remains,
                total: gift.availability_total,
                birthday: gift.birthday,
                require_premium: gift.require_premium,
                auction_slug: gift.auction_slug.clone(),
                unique: None,
            },
            enums::StarGift::Unique(gift) => Self {
                id: gift.id,
                title: Some(gift.title.clone()),
                sticker: None,
                stars: 0,
                convert_stars: 0,
                upgrade_stars: None,
                limited: true,
                sold_out: false,
                remaining: None,
                total: Some(gift.availability_total),
                birthday: false,
                require_premium: gift.require_premium,
                auction_slug: None,
                unique: Some(UniqueGift {
                    gift_id: gift.gift_id,
                    slug: gift.slug.clone(),
                    number: gift.num,
                    owner: gift.owner_id.as_ref().map(PeerId::from_peer),
                    owner_name: gift.owner_name.clone(),
                    issued: gift.availability_issued,
                    total: gift.availability_total,
                    crafted: gift.crafted,
                    craft_chance_permille: gift.craft_chance_permille,
                    offer_min_stars: gift.offer_min_stars,
                }),
            },
        }
    }
}

/// Which received gift a request is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GiftRef {
    /// A gift to this account, by the message that brought it.
    Message(i32),
    /// A gift to a channel, by its id there.
    Chat(PeerId, i64),
    /// An upgraded gift, by its name in links.
    Slug(String),
}

/// A gift that a user or channel received.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedGift {
    pub gift: Gift,
    /// Which gift it is, for [`Client::show_gift`] and the like.
    pub reference: Option<GiftRef>,
    /// Who sent it, unless they hid their name from all but the receiver.
    pub from: Option<PeerId>,
    pub date: i32,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    /// The sender's name is hidden from others.
    pub name_hidden: bool,
    /// Not shown on the profile.
    pub hidden: bool,
    pub pinned: bool,
    pub refunded: bool,
    pub can_upgrade: bool,
    /// Stars it may be turned into, which is only for a while.
    pub convert_stars: Option<i64>,
    /// Stars the sender already paid for an upgrade.
    pub upgrade_stars: Option<i64>,
    /// What passing it on costs.
    pub transfer_stars: Option<i64>,
    pub can_transfer_at: Option<i32>,
}

impl SavedGift {
    /// `owner` is who received it.
    pub fn from_raw(gift: &enums::SavedStarGift, owner: PeerId) -> Self {
        let enums::SavedStarGift::SavedStarGift(saved) = gift;
        let gift = Gift::from_raw(&saved.gift);
        let reference = match (saved.msg_id, saved.saved_id, &gift.unique) {
            (Some(message), _, _) if matches!(owner, PeerId::User(_)) => Some(GiftRef::Message(message)),
            (_, Some(saved_id), _) => Some(GiftRef::Chat(owner, saved_id)),
            (_, _, Some(unique)) => Some(GiftRef::Slug(unique.slug.clone())),
            _ => None,
        };
        let (text, entities) = match &saved.message {
            Some(enums::TextWithEntities::TextWithEntities(message)) => {
                (message.text.clone(), message.entities.clone())
            }
            None => (String::new(), Vec::new()),
        };
        Self {
            gift,
            reference,
            from: saved.from_id.as_ref().map(PeerId::from_peer),
            date: saved.date,
            text,
            entities,
            name_hidden: saved.name_hidden,
            hidden: saved.unsaved,
            pinned: saved.pinned_to_top,
            refunded: saved.refunded,
            can_upgrade: saved.can_upgrade,
            convert_stars: saved.convert_stars,
            upgrade_stars: saved.upgrade_stars,
            transfer_stars: saved.transfer_stars,
            can_transfer_at: saved.can_transfer_at,
        }
    }

    /// The text that came with it, as HTML.
    pub fn html(&self) -> String {
        text::to_html(&self.text, &self.entities)
    }
}

/// How a gift is sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GiftOptions {
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    /// Only the receiver sees who sent it.
    pub hide_name: bool,
    /// Pays for its upgrade too, so the receiver may make it unique for free.
    pub pay_for_upgrade: bool,
}

impl GiftOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self.entities.clear();
        self
    }

    pub fn html(mut self, html: &str) -> Self {
        (self.text, self.entities) = text::parse_html(html);
        self
    }

    pub fn markdown(mut self, markdown: &str) -> Self {
        (self.text, self.entities) = text::parse_markdown(markdown);
        self
    }

    pub fn hide_name(mut self) -> Self {
        self.hide_name = true;
        self
    }

    pub fn pay_for_upgrade(mut self) -> Self {
        self.pay_for_upgrade = true;
        self
    }
}

impl Client {
    /// Sends an invoice, as a bot.
    pub async fn send_invoice(&self, chat: PeerId, invoice: NewInvoice) -> Result<crate::Message, Error> {
        self.send_message(chat, crate::InputMessage::default().media(invoice))
            .await
    }

    /// A link that opens the invoice, to share anywhere.
    pub async fn create_invoice_link(&self, invoice: NewInvoice) -> Result<String, Error> {
        let request = functions::payments::ExportInvoice {
            invoice_media: invoice.into(),
        };
        let enums::payments::ExportedInvoice::ExportedInvoice(exported) = self.invoke(&request).await?;
        Ok(exported.url)
    }

    /// The ways that an order may be shipped to the address given, or why
    /// it can't be.
    pub async fn answer_shipping_query(
        &self,
        query_id: i64,
        result: Result<Vec<ShippingOption>, String>,
    ) -> Result<(), Error> {
        let (shipping_options, error) = match result {
            Ok(options) => (Some(options.into_iter().map(Into::into).collect()), None),
            Err(error) => (None, Some(error)),
        };
        let request = functions::messages::SetBotShippingResults {
            query_id,
            error,
            shipping_options,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Gives a user back the Stars of a payment to the bot, by the charge
    /// id of the payment's service message.
    pub async fn refund_stars(&self, user: PeerId, charge_id: &str) -> Result<(), Error> {
        let request = functions::payments::RefundStarsCharge {
            user_id: self.input_user(user).await?,
            charge_id: charge_id.to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The Stars that this account, a bot it owns, or a channel it runs holds.
    pub async fn stars_balance(&self, chat: PeerId) -> Result<StarsAmount, Error> {
        let request = functions::payments::GetStarsStatus {
            ton: false,
            peer: self.input_peer(chat).await?,
        };
        let enums::payments::StarsStatus::StarsStatus(status) = self.invoke(&request).await?;
        Ok(StarsAmount::from_raw(&status.balance))
    }

    /// The Stars that came in and went out, newest first.
    pub fn stars_transactions(&self, chat: PeerId) -> TransactionIter {
        TransactionIter {
            client: self.clone(),
            chat,
            inbound: false,
            outbound: false,
            ascending: false,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Pays an invoice in Stars: one in a message, or by the slug of its
    /// t.me/$… link. Returns what the payment changed.
    pub async fn pay_with_stars(&self, invoice: InvoiceRef) -> Result<enums::Updates, Error> {
        let invoice = self.input_invoice(invoice).await?;
        self.pay_stars_invoice(invoice).await
    }

    /// Asks for an invoice's form, and pays it in Stars.
    pub(super) async fn pay_stars_invoice(&self, invoice: enums::InputInvoice) -> Result<enums::Updates, Error> {
        let request = functions::payments::GetPaymentForm {
            invoice: invoice.clone(),
            theme_params: None,
        };
        let form_id = match self.invoke(&request).await? {
            enums::payments::PaymentForm::Stars(form) => form.form_id,
            enums::payments::PaymentForm::StarGift(form) => form.form_id,
            enums::payments::PaymentForm::PaymentForm(_) => {
                return Err(Error::Unexpected("the invoice is not paid in Stars"));
            }
        };
        let request = functions::payments::SendStarsForm { form_id, invoice };
        match self.invoke(&request).await? {
            enums::payments::PaymentResult::PaymentResult(result) => Ok(result.updates),
            enums::payments::PaymentResult::PaymentVerificationNeeded(_) => {
                Err(Error::Unexpected("the payment needs a verification in a browser"))
            }
        }
    }

    /// The gifts that may be bought now, and some that sold out.
    pub async fn available_gifts(&self) -> Result<Vec<Gift>, Error> {
        match self.invoke(&functions::payments::GetStarGifts { hash: 0 }).await? {
            enums::payments::StarGifts::StarGifts(gifts) => Ok(gifts.gifts.iter().map(Gift::from_raw).collect()),
            enums::payments::StarGifts::NotModified => Ok(Vec::new()),
        }
    }

    /// Why a gift can't be sent now, or `None` if it can.
    pub async fn check_gift(&self, gift_id: i64) -> Result<Option<String>, Error> {
        match self.invoke(&functions::payments::CheckCanSendGift { gift_id }).await? {
            enums::payments::CheckCanSendGiftResult::Ok => Ok(None),
            enums::payments::CheckCanSendGiftResult::Fail(fail) => {
                let enums::TextWithEntities::TextWithEntities(reason) = fail.reason;
                Ok(Some(reason.text))
            }
        }
    }

    /// Buys a gift for a user or channel with this account's Stars.
    pub async fn send_gift(&self, chat: PeerId, gift_id: i64, options: GiftOptions) -> Result<enums::Updates, Error> {
        let message = if options.text.is_empty() {
            None
        } else {
            Some(
                types::TextWithEntities {
                    text: options.text,
                    entities: self.input_entities(&options.entities).await?.unwrap_or_default(),
                }
                .into(),
            )
        };
        let invoice = types::InputInvoiceStarGift {
            hide_name: options.hide_name,
            include_upgrade: options.pay_for_upgrade,
            peer: self.input_peer(chat).await?,
            gift_id,
            message,
        };
        self.pay_stars_invoice(invoice.into()).await
    }

    pub(super) async fn input_gift(&self, gift: &GiftRef) -> Result<enums::InputSavedStarGift, Error> {
        Ok(match gift {
            GiftRef::Message(msg_id) => types::InputSavedStarGiftUser { msg_id: *msg_id }.into(),
            GiftRef::Chat(chat, saved_id) => types::InputSavedStarGiftChat {
                peer: self.input_peer(*chat).await?,
                saved_id: *saved_id,
            }
            .into(),
            GiftRef::Slug(slug) => types::InputSavedStarGiftSlug { slug: slug.clone() }.into(),
        })
    }

    /// The gifts that a user or channel received, newest first.
    pub fn saved_gifts(&self, chat: PeerId) -> SavedGiftIter {
        SavedGiftIter {
            client: self.clone(),
            chat,
            craft: None,
            filter: GiftFilter::default(),
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Received gifts, by reference.
    pub async fn saved_gifts_by_ref(&self, owner: PeerId, gifts: &[GiftRef]) -> Result<Vec<SavedGift>, Error> {
        let mut stargift = Vec::with_capacity(gifts.len());
        for gift in gifts {
            stargift.push(self.input_gift(gift).await?);
        }
        let request = functions::payments::GetSavedStarGift { stargift };
        let enums::payments::SavedStarGifts::SavedStarGifts(answer) = self.invoke(&request).await?;
        Ok(answer
            .gifts
            .iter()
            .map(|gift| SavedGift::from_raw(gift, owner))
            .collect())
    }

    /// Shows a received gift on the profile, or hides it.
    pub async fn show_gift(&self, gift: &GiftRef, shown: bool) -> Result<(), Error> {
        let request = functions::payments::SaveStarGift {
            unsave: !shown,
            stargift: self.input_gift(gift).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Turns a received gift into Stars, which can't be undone.
    pub async fn convert_gift(&self, gift: &GiftRef) -> Result<(), Error> {
        let request = functions::payments::ConvertStarGift {
            stargift: self.input_gift(gift).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Makes a received gift unique. Its sender may have paid for that
    /// already; if not, `pay` pays its `upgrade_stars` from this account.
    pub async fn upgrade_gift(
        &self,
        gift: &GiftRef,
        keep_original_details: bool,
        pay: bool,
    ) -> Result<enums::Updates, Error> {
        let stargift = self.input_gift(gift).await?;
        if pay {
            let invoice = types::InputInvoiceStarGiftUpgrade {
                keep_original_details,
                stargift,
            };
            return self.pay_stars_invoice(invoice.into()).await;
        }
        let request = functions::payments::UpgradeStarGift {
            keep_original_details,
            stargift,
        };
        self.invoke(&request).await
    }

    /// Gives a unique gift to someone else. `pay` pays the
    /// `transfer_stars` that it costs, when it isn't free.
    pub async fn transfer_gift(&self, gift: &GiftRef, to: PeerId, pay: bool) -> Result<enums::Updates, Error> {
        let stargift = self.input_gift(gift).await?;
        let to_id = self.input_peer(to).await?;
        if pay {
            let invoice = types::InputInvoiceStarGiftTransfer { stargift, to_id };
            return self.pay_stars_invoice(invoice.into()).await;
        }
        let request = functions::payments::TransferStarGift { stargift, to_id };
        self.invoke(&request).await
    }

    /// Shows these gifts first on a profile, in this order.
    pub async fn pin_gifts(&self, chat: PeerId, gifts: &[GiftRef]) -> Result<(), Error> {
        let mut stargift = Vec::with_capacity(gifts.len());
        for gift in gifts {
            stargift.push(self.input_gift(gift).await?);
        }
        let request = functions::payments::ToggleStarGiftsPinnedToTop {
            peer: self.input_peer(chat).await?,
            stargift,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// An upgraded gift, by its name in links.
    pub async fn unique_gift(&self, slug: &str) -> Result<Gift, Error> {
        let request = functions::payments::GetUniqueStarGift { slug: slug.to_owned() };
        let enums::payments::UniqueStarGift::UniqueStarGift(answer) = self.invoke(&request).await?;
        Ok(Gift::from_raw(&answer.gift))
    }
}

/// An invoice to pay with [`Client::pay_with_stars`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvoiceRef {
    /// The invoice in this message.
    Message(PeerId, i32),
    /// The slug of a t.me/$… or t.me/invoice/… link.
    Slug(String),
}

impl InvoiceRef {
    /// From a link that a bot made with `create_invoice_link`.
    pub fn link(link: &str) -> Option<Self> {
        let link = link.trim_start_matches("https://").trim_start_matches("http://");
        let slug = link
            .strip_prefix("t.me/$")
            .or_else(|| link.strip_prefix("t.me/invoice/"))
            .or_else(|| link.strip_prefix("telegram.me/$"))
            .or_else(|| link.strip_prefix("telegram.me/invoice/"))?;
        (!slug.is_empty()).then(|| Self::Slug(slug.to_owned()))
    }
}

/// Stars transactions, page by page. See [`Client::stars_transactions`].
pub struct TransactionIter {
    client: Client,
    chat: PeerId,
    inbound: bool,
    outbound: bool,
    ascending: bool,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<StarsTransaction>,
    done: bool,
}

impl TransactionIter {
    /// Only Stars that came in.
    pub fn inbound(mut self) -> Self {
        self.inbound = true;
        self
    }

    /// Only Stars that went out.
    pub fn outbound(mut self) -> Self {
        self.outbound = true;
        self
    }

    /// Oldest first.
    pub fn ascending(mut self) -> Self {
        self.ascending = true;
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<StarsTransaction>, Error> {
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
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::payments::GetStarsTransactions {
            inbound: self.inbound,
            outbound: self.outbound,
            ascending: self.ascending,
            ton: false,
            subscription_id: None,
            peer: self.client.input_peer(self.chat).await?,
            offset: self.offset.clone(),
            limit: limit as i32,
        };
        let enums::payments::StarsStatus::StarsStatus(status) = self.client.invoke(&request).await?;
        let history = status.history.unwrap_or_default();
        match status.next_offset {
            Some(offset) if !history.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        self.buffer.extend(history.iter().map(StarsTransaction::from_raw));
        Ok(())
    }
}

/// Which received gifts [`SavedGiftIter`] lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct GiftFilter {
    exclude_hidden: bool,
    exclude_shown: bool,
    exclude_unlimited: bool,
    exclude_unique: bool,
    sort_by_value: bool,
    collection: Option<i32>,
}

/// Received gifts, page by page. See [`Client::saved_gifts`].
pub struct SavedGiftIter {
    client: Client,
    chat: PeerId,
    /// The gifts that may be crafted with this one, rather than a chat's.
    pub(super) craft: Option<i64>,
    filter: GiftFilter,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<SavedGift>,
    done: bool,
}

impl SavedGiftIter {
    /// Only the gifts in a collection: see [`Client::gift_collections`].
    pub fn collection(mut self, collection_id: i32) -> Self {
        self.filter.collection = Some(collection_id);
        self
    }

    /// Leaves out gifts hidden from the profile.
    pub fn exclude_hidden(mut self) -> Self {
        self.filter.exclude_hidden = true;
        self
    }

    /// Leaves out gifts shown on the profile.
    pub fn exclude_shown(mut self) -> Self {
        self.filter.exclude_shown = true;
        self
    }

    /// Leaves out gifts of which any number may be sold.
    pub fn exclude_unlimited(mut self) -> Self {
        self.filter.exclude_unlimited = true;
        self
    }

    /// Leaves out upgraded gifts.
    pub fn exclude_unique(mut self) -> Self {
        self.filter.exclude_unique = true;
        self
    }

    /// The most valuable first.
    pub fn sort_by_value(mut self) -> Self {
        self.filter.sort_by_value = true;
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<SavedGift>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let gift = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&gift, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(gift)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let page = match self.craft {
            Some(gift_id) => {
                let request = functions::payments::GetCraftStarGifts {
                    gift_id,
                    offset: self.offset.clone(),
                    limit: limit as i32,
                };
                self.client.invoke(&request).await?
            }
            None => self.fetch_saved(limit).await?,
        };
        let enums::payments::SavedStarGifts::SavedStarGifts(page) = page;
        match page.next_offset {
            Some(offset) if !page.gifts.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        let chat = self.chat;
        self.buffer
            .extend(page.gifts.iter().map(|gift| SavedGift::from_raw(gift, chat)));
        Ok(())
    }

    async fn fetch_saved(&self, limit: usize) -> Result<enums::payments::SavedStarGifts, Error> {
        let request = functions::payments::GetSavedStarGifts {
            exclude_unsaved: self.filter.exclude_hidden,
            exclude_saved: self.filter.exclude_shown,
            exclude_unlimited: self.filter.exclude_unlimited,
            exclude_unique: self.filter.exclude_unique,
            sort_by_value: self.filter.sort_by_value,
            exclude_upgradable: false,
            exclude_unupgradable: false,
            peer_color_available: false,
            exclude_hosted: false,
            peer: self.client.input_peer(self.chat).await?,
            collection_id: self.filter.collection,
            offset: self.offset.clone(),
            limit: limit as i32,
        };
        self.client.invoke(&request).await
    }
}
