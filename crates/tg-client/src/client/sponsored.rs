//! Sponsored messages: the ads that channels, bots and the newsfeed show.

use tg_tl::{enums, functions};

use super::Client;
use crate::peers::PeerId;
use crate::{text, Error};

/// An ad.
#[derive(Debug, Clone, PartialEq)]
pub struct SponsoredMessage {
    /// What [`Client::view_sponsored_message`] and the like take.
    pub random_id: Vec<u8>,
    pub url: String,
    pub title: String,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    pub button_text: String,
    pub photo: Option<enums::Photo>,
    pub media: Option<enums::MessageMedia>,
    /// Who placed it, and more about it, to show when asked.
    pub sponsor_info: Option<String>,
    pub additional_info: Option<String>,
    /// Telegram recommends it rather than sells it.
    pub recommended: bool,
    pub can_report: bool,
    /// How long it must be shown, and may be, in seconds.
    pub min_display_duration: Option<i32>,
    pub max_display_duration: Option<i32>,
}

impl SponsoredMessage {
    pub fn from_raw(message: &enums::SponsoredMessage) -> Self {
        let enums::SponsoredMessage::SponsoredMessage(message) = message;
        Self {
            random_id: message.random_id.clone(),
            url: message.url.clone(),
            title: message.title.clone(),
            text: message.message.clone(),
            entities: message.entities.clone().unwrap_or_default(),
            button_text: message.button_text.clone(),
            photo: message.photo.clone(),
            media: message.media.clone(),
            sponsor_info: message.sponsor_info.clone(),
            additional_info: message.additional_info.clone(),
            recommended: message.recommended,
            can_report: message.can_report,
            min_display_duration: message.min_display_duration,
            max_display_duration: message.max_display_duration,
        }
    }

    /// Its text as HTML.
    pub fn html(&self) -> String {
        text::to_html(&self.text, &self.entities)
    }
}

/// Ads, and where among the posts they go.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SponsoredMessages {
    pub messages: Vec<SponsoredMessage>,
    /// How many posts go between two ads, and after how many the first.
    pub posts_between: Option<i32>,
    pub first_after_posts: Option<i32>,
    /// In a video, seconds before the first ad and between two.
    pub start_delay: Option<i32>,
    pub between_delay: Option<i32>,
}

impl SponsoredMessages {
    pub fn from_raw(answer: enums::messages::SponsoredMessages) -> Self {
        match answer {
            enums::messages::SponsoredMessages::SponsoredMessages(answer) => Self {
                messages: answer.messages.iter().map(SponsoredMessage::from_raw).collect(),
                posts_between: answer.posts_between,
                first_after_posts: answer.first_after_posts,
                start_delay: answer.start_delay,
                between_delay: answer.between_delay,
            },
            enums::messages::SponsoredMessages::Empty => Self::default(),
        }
    }
}

/// How reporting an ad went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdReportResult {
    /// Pick one of these reasons, each a text and the option to report again with.
    ChooseOption {
        title: String,
        options: Vec<(String, Vec<u8>)>,
    },
    /// Ads are hidden for this account, as Premium may have them.
    AdsHidden,
    Reported,
}

impl Client {
    /// The ads to show in a channel or a bot's chat, or with a message, under a video in it.
    pub async fn sponsored_messages(&self, chat: PeerId, message_id: Option<i32>) -> Result<SponsoredMessages, Error> {
        let request = functions::messages::GetSponsoredMessages {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        Ok(SponsoredMessages::from_raw(self.invoke(&request).await?))
    }

    /// Tells Telegram an ad was seen.
    pub async fn view_sponsored_message(&self, random_id: &[u8]) -> Result<(), Error> {
        let request = functions::messages::ViewSponsoredMessage {
            random_id: random_id.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Tells Telegram an ad was opened: by its media, and in full screen.
    pub async fn click_sponsored_message(&self, random_id: &[u8], media: bool, fullscreen: bool) -> Result<(), Error> {
        let request = functions::messages::ClickSponsoredMessage {
            media,
            fullscreen,
            random_id: random_id.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Reports an ad. Start with an empty `option`, then follow what each
    /// answer asks for.
    pub async fn report_sponsored_message(&self, random_id: &[u8], option: &[u8]) -> Result<AdReportResult, Error> {
        let request = functions::messages::ReportSponsoredMessage {
            random_id: random_id.to_vec(),
            option: option.to_vec(),
        };
        Ok(match self.invoke(&request).await? {
            enums::channels::SponsoredMessageReportResult::ChooseOption(choose) => AdReportResult::ChooseOption {
                title: choose.title,
                options: choose
                    .options
                    .into_iter()
                    .map(
                        |enums::SponsoredMessageReportOption::SponsoredMessageReportOption(option)| {
                            (option.text, option.option)
                        },
                    )
                    .collect(),
            },
            enums::channels::SponsoredMessageReportResult::AdsHidden => AdReportResult::AdsHidden,
            enums::channels::SponsoredMessageReportResult::Reported => AdReportResult::Reported,
        })
    }

    /// Shows ads to this account, or with `false` and Premium, hides them.
    pub async fn set_sponsored_messages_enabled(&self, enabled: bool) -> Result<(), Error> {
        let request = functions::account::ToggleSponsoredMessages { enabled };
        self.invoke(&request).await.map(drop)
    }

    /// Lets a channel with enough boosts turn its ads off, or on again.
    pub async fn restrict_sponsored_messages(&self, channel: PeerId, restricted: bool) -> Result<(), Error> {
        let request = functions::channels::RestrictSponsoredMessages {
            channel: self.input_channel(channel)?,
            restricted,
        };
        self.invoke(&request).await.map(drop)
    }
}
