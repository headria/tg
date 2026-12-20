//! Paying an invoice through a payment provider, as a user does: the form,
//! the order details it asks for, the payment, and the receipt after.
//! Stars invoices are paid with [`Client::pay_with_stars`].
//!
//! The card details themselves go to the provider, not to Telegram: what
//! is sent here is the token or JSON that the provider's own page or SDK
//! gave back (see [`PaymentForm::url`]).

use tg_tl::{enums, functions, types};

use super::payments::{InvoiceRef, OrderInfo, ShippingAddress, ShippingOption};
use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// What an invoice is for and costs, and what it asks of the payer.
#[derive(Debug, Clone, PartialEq)]
pub struct PaymentForm {
    pub form_id: i64,
    pub bot: PeerId,
    pub title: String,
    pub description: String,
    /// The three-letter ISO 4217 code, or `XTR` for Stars.
    pub currency: String,
    /// What it is made of, in the currency's smallest unit.
    pub prices: Vec<(String, i64)>,
    /// Paid in Stars, with [`Client::pay_with_stars`].
    pub stars: bool,
    /// A test invoice, for a provider's test mode.
    pub test: bool,
    pub need_name: bool,
    pub need_phone: bool,
    pub need_email: bool,
    pub need_shipping_address: bool,
    /// The price depends on where it is shipped.
    pub flexible: bool,
    /// The most a tip may be, and tips to offer.
    pub max_tip: Option<i64>,
    pub suggested_tips: Vec<i64>,
    pub terms_url: Option<String>,
    /// Paid again each this many seconds.
    pub subscription_period: Option<i32>,
    pub provider_id: i64,
    /// The provider's page that takes the card and gives back a token.
    pub url: String,
    /// A provider that apps handle themselves, and its parameters as JSON.
    pub native_provider: Option<String>,
    pub native_params: Option<String>,
    /// Other ways to pay, by a page and a title.
    pub other_methods: Vec<(String, String)>,
    /// What the account saved last time.
    pub saved_info: Option<OrderInfo>,
    /// Cards saved with Telegram, by an id and a title.
    pub saved_credentials: Vec<(String, String)>,
    pub can_save_credentials: bool,
    /// Saved cards need a two-step verification password, which the
    /// account has none of.
    pub password_missing: bool,
    invoice: enums::InputInvoice,
}

fn invoice_fields(invoice: &enums::Invoice) -> &types::Invoice {
    let enums::Invoice::Invoice(invoice) = invoice;
    invoice
}

impl PaymentForm {
    fn new(invoice: enums::InputInvoice, form: enums::payments::PaymentForm) -> Self {
        let (form_id, bot_id, title, description, raw) = match &form {
            enums::payments::PaymentForm::PaymentForm(form) => (
                form.form_id,
                form.bot_id,
                form.title.clone(),
                form.description.clone(),
                &form.invoice,
            ),
            enums::payments::PaymentForm::Stars(form) => (
                form.form_id,
                form.bot_id,
                form.title.clone(),
                form.description.clone(),
                &form.invoice,
            ),
            enums::payments::PaymentForm::StarGift(form) => {
                (form.form_id, 0, String::new(), String::new(), &form.invoice)
            }
        };
        let fields = invoice_fields(raw);
        let mut this = Self {
            form_id,
            bot: PeerId::User(bot_id),
            title,
            description,
            currency: fields.currency.clone(),
            prices: fields
                .prices
                .iter()
                .map(|price| {
                    let enums::LabeledPrice::LabeledPrice(price) = price;
                    (price.label.clone(), price.amount)
                })
                .collect(),
            stars: !matches!(form, enums::payments::PaymentForm::PaymentForm(_)),
            test: fields.test,
            need_name: fields.name_requested,
            need_phone: fields.phone_requested,
            need_email: fields.email_requested,
            need_shipping_address: fields.shipping_address_requested,
            flexible: fields.flexible,
            max_tip: fields.max_tip_amount,
            suggested_tips: fields.suggested_tip_amounts.clone().unwrap_or_default(),
            terms_url: fields.terms_url.clone(),
            subscription_period: fields.subscription_period,
            provider_id: 0,
            url: String::new(),
            native_provider: None,
            native_params: None,
            other_methods: Vec::new(),
            saved_info: None,
            saved_credentials: Vec::new(),
            can_save_credentials: false,
            password_missing: false,
            invoice,
        };
        if let enums::payments::PaymentForm::PaymentForm(form) = form {
            this.provider_id = form.provider_id;
            this.url = form.url;
            this.native_provider = form.native_provider;
            this.native_params = form.native_params.map(|enums::DataJSON::DataJSON(json)| json.data);
            this.other_methods = form
                .additional_methods
                .into_iter()
                .flatten()
                .map(|enums::PaymentFormMethod::PaymentFormMethod(method)| (method.url, method.title))
                .collect();
            this.saved_info = form.saved_info.as_ref().map(OrderInfo::from_raw);
            this.saved_credentials = form
                .saved_credentials
                .into_iter()
                .flatten()
                .map(|enums::PaymentSavedCredentials::Card(card)| (card.id, card.title))
                .collect();
            this.can_save_credentials = form.can_save_credentials;
            this.password_missing = form.password_missing;
        }
        this
    }

    /// What it costs in all, without a tip or shipping.
    pub fn total(&self) -> i64 {
        self.prices.iter().map(|(_, amount)| amount).sum()
    }
}

/// How an order is paid. See [`Client::send_payment_form`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaymentCredentials {
    /// What the provider's page or SDK gave back, as JSON. `save` keeps
    /// the card with Telegram, if the form allows it.
    New {
        json: String,
        save: bool,
    },
    /// A card saved with Telegram, by its id, with the temporary password
    /// that [`Client::tmp_password`] gives.
    Saved {
        id: String,
        tmp_password: Vec<u8>,
    },
    /// A token from Apple Pay or Google Pay, as JSON.
    ApplePay(String),
    GooglePay(String),
}

impl PaymentCredentials {
    fn to_raw(&self) -> enums::InputPaymentCredentials {
        let json = |data: &str| -> enums::DataJSON { types::DataJSON { data: data.to_owned() }.into() };
        match self {
            Self::New { json: data, save } => types::InputPaymentCredentials {
                save: *save,
                data: json(data),
            }
            .into(),
            Self::Saved { id, tmp_password } => types::InputPaymentCredentialsSaved {
                id: id.clone(),
                tmp_password: tmp_password.clone(),
            }
            .into(),
            Self::ApplePay(data) => types::InputPaymentCredentialsApplePay {
                payment_data: json(data),
            }
            .into(),
            Self::GooglePay(data) => types::InputPaymentCredentialsGooglePay {
                payment_token: json(data),
            }
            .into(),
        }
    }
}

/// What the bot made of the order details. See [`Client::validate_order_info`].
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedOrderInfo {
    /// Names the details when paying.
    pub id: Option<String>,
    /// Where it can be shipped, for a flexible price.
    pub shipping_options: Vec<ShippingOption>,
}

/// How paying went.
#[derive(Debug, Clone, PartialEq)]
pub enum PaymentResult {
    Paid,
    /// The provider wants the payer to confirm on this page, as for 3-D Secure.
    VerificationNeeded(String),
}

/// What was paid. See [`Client::payment_receipt`].
#[derive(Debug, Clone, PartialEq)]
pub struct PaymentReceipt {
    pub date: i32,
    pub bot: PeerId,
    pub title: String,
    pub description: String,
    pub currency: String,
    pub total_amount: i64,
    pub tip: Option<i64>,
    /// The card's title, for a provider; the transaction's id, for Stars.
    pub paid_with: String,
    pub info: Option<OrderInfo>,
    pub shipping: Option<ShippingOption>,
}

/// What a Premium gift code gives. See [`Client::check_gift_code`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GiftCode {
    /// The chat that gave it, and the giveaway's message.
    pub from: Option<PeerId>,
    pub giveaway_message_id: Option<i32>,
    pub via_giveaway: bool,
    /// Who it was given to, if anyone in particular.
    pub to: Option<PeerId>,
    pub date: i32,
    /// Days of Premium.
    pub days: i32,
    /// When it was used, if it was.
    pub used_date: Option<i32>,
}

fn order_info_raw(info: &OrderInfo) -> enums::PaymentRequestedInfo {
    types::PaymentRequestedInfo {
        name: info.name.clone(),
        phone: info.phone.clone(),
        email: info.email.clone(),
        shipping_address: info.shipping_address.as_ref().map(address_raw),
    }
    .into()
}

fn address_raw(address: &ShippingAddress) -> enums::PostAddress {
    types::PostAddress {
        street_line1: address.street_line1.clone(),
        street_line2: address.street_line2.clone(),
        city: address.city.clone(),
        state: address.state.clone(),
        country_iso2: address.country_code.clone(),
        post_code: address.post_code.clone(),
    }
    .into()
}

fn shipping_option(option: &enums::ShippingOption) -> ShippingOption {
    let enums::ShippingOption::ShippingOption(option) = option;
    ShippingOption {
        id: option.id.clone(),
        title: option.title.clone(),
        prices: option
            .prices
            .iter()
            .map(|price| {
                let enums::LabeledPrice::LabeledPrice(price) = price;
                (price.label.clone(), price.amount)
            })
            .collect(),
    }
}

/// `abc` from `https://t.me/giftcode/abc`, `t.me/giftcode/abc` or `abc`.
fn gift_code_slug(code: &str) -> &str {
    code.trim_end_matches('/').rsplit('/').next().unwrap_or(code)
}

impl Client {
    pub(super) async fn input_invoice(&self, invoice: InvoiceRef) -> Result<enums::InputInvoice, Error> {
        Ok(match invoice {
            InvoiceRef::Message(chat, msg_id) => types::InputInvoiceMessage {
                peer: self.input_peer(chat).await?,
                msg_id,
            }
            .into(),
            InvoiceRef::Slug(slug) => types::InputInvoiceSlug { slug }.into(),
        })
    }

    /// An invoice's payment form: what it costs and what it asks for.
    pub async fn payment_form(&self, invoice: InvoiceRef) -> Result<PaymentForm, Error> {
        let invoice = self.input_invoice(invoice).await?;
        let request = functions::payments::GetPaymentForm {
            invoice: invoice.clone(),
            theme_params: None,
        };
        Ok(PaymentForm::new(invoice, self.invoke(&request).await?))
    }

    /// Sends the order details a form asks for to the bot, which may say
    /// where it can ship. `save` keeps them for the next form.
    pub async fn validate_order_info(
        &self,
        form: &PaymentForm,
        info: &OrderInfo,
        save: bool,
    ) -> Result<ValidatedOrderInfo, Error> {
        let request = functions::payments::ValidateRequestedInfo {
            save,
            invoice: form.invoice.clone(),
            info: order_info_raw(info),
        };
        let enums::payments::ValidatedRequestedInfo::ValidatedRequestedInfo(validated) = self.invoke(&request).await?;
        Ok(ValidatedOrderInfo {
            id: validated.id,
            shipping_options: validated
                .shipping_options
                .iter()
                .flatten()
                .map(shipping_option)
                .collect(),
        })
    }

    /// Pays a form through its provider. `info_id` and `shipping_option`
    /// come from [`validate_order_info`](Self::validate_order_info), when
    /// the form asks for details.
    pub async fn send_payment_form(
        &self,
        form: &PaymentForm,
        info_id: Option<&str>,
        shipping_option: Option<&str>,
        credentials: &PaymentCredentials,
        tip: Option<i64>,
    ) -> Result<PaymentResult, Error> {
        let request = functions::payments::SendPaymentForm {
            form_id: form.form_id,
            invoice: form.invoice.clone(),
            requested_info_id: info_id.map(str::to_owned),
            shipping_option_id: shipping_option.map(str::to_owned),
            credentials: credentials.to_raw(),
            tip_amount: tip,
        };
        Ok(match self.invoke(&request).await? {
            enums::payments::PaymentResult::PaymentResult(result) => {
                // The receipt's message, and anything else that came of it.
                self.feed_updates(result.updates);
                PaymentResult::Paid
            }
            enums::payments::PaymentResult::PaymentVerificationNeeded(needed) => {
                PaymentResult::VerificationNeeded(needed.url)
            }
        })
    }

    /// The receipt for a paid invoice, by the message that says it was paid.
    pub async fn payment_receipt(&self, chat: PeerId, message_id: i32) -> Result<PaymentReceipt, Error> {
        let request = functions::payments::GetPaymentReceipt {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        Ok(match self.invoke(&request).await? {
            enums::payments::PaymentReceipt::PaymentReceipt(receipt) => PaymentReceipt {
                date: receipt.date,
                bot: PeerId::User(receipt.bot_id),
                title: receipt.title,
                description: receipt.description,
                currency: receipt.currency,
                total_amount: receipt.total_amount,
                tip: receipt.tip_amount,
                paid_with: receipt.credentials_title,
                info: receipt.info.as_ref().map(OrderInfo::from_raw),
                shipping: receipt.shipping.as_ref().map(shipping_option),
            },
            enums::payments::PaymentReceipt::Stars(receipt) => PaymentReceipt {
                date: receipt.date,
                bot: PeerId::User(receipt.bot_id),
                title: receipt.title,
                description: receipt.description,
                currency: receipt.currency,
                total_amount: receipt.total_amount,
                tip: None,
                paid_with: receipt.transaction_id,
                info: None,
                shipping: None,
            },
        })
    }

    /// A temporary password, good for `seconds`, to pay with a saved card
    /// in [`PaymentCredentials::Saved`]. Takes the two-step verification
    /// password, which is proven, not sent.
    pub async fn tmp_password(&self, password: &str, seconds: i32) -> Result<Vec<u8>, Error> {
        let settings = self.password_settings().await?;
        let request = functions::account::GetTmpPassword {
            password: self.proof_of(&settings, password).await?,
            period: seconds,
        };
        let enums::account::TmpPassword::TmpPassword(tmp) = self.invoke(&request).await?;
        Ok(tmp.tmp_password)
    }

    /// The order details saved for payment forms, and whether a card is
    /// saved too.
    pub async fn saved_order_info(&self) -> Result<(Option<OrderInfo>, bool), Error> {
        let enums::payments::SavedInfo::SavedInfo(saved) = self.invoke(&functions::payments::GetSavedInfo {}).await?;
        Ok((
            saved.saved_info.as_ref().map(OrderInfo::from_raw),
            saved.has_saved_credentials,
        ))
    }

    /// Forgets saved cards, saved order details, or both.
    pub async fn clear_saved_order_info(&self, credentials: bool, info: bool) -> Result<(), Error> {
        self.invoke(&functions::payments::ClearSavedInfo { credentials, info })
            .await
            .map(drop)
    }

    /// What a Premium gift code gives, and whether it was used, by the code
    /// or its `t.me/giftcode/` link.
    pub async fn check_gift_code(&self, code: &str) -> Result<GiftCode, Error> {
        let request = functions::payments::CheckGiftCode {
            slug: gift_code_slug(code).to_owned(),
        };
        let enums::payments::CheckedGiftCode::CheckedGiftCode(checked) = self.invoke(&request).await?;
        Ok(GiftCode {
            from: checked.from_id.as_ref().map(PeerId::from_peer),
            giveaway_message_id: checked.giveaway_msg_id,
            via_giveaway: checked.via_giveaway,
            to: checked.to_id.map(PeerId::User),
            date: checked.date,
            days: checked.days,
            used_date: checked.used_date,
        })
    }

    /// Uses a Premium gift code on this account.
    pub async fn apply_gift_code(&self, code: &str) -> Result<(), Error> {
        let request = functions::payments::ApplyGiftCode {
            slug: gift_code_slug(code).to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gift_codes_are_named_by_their_slug() {
        for code in ["https://t.me/giftcode/abc", "t.me/giftcode/abc/", "abc"] {
            assert_eq!(gift_code_slug(code), "abc");
        }
    }
}
