//! Saved GIFs, message effects, screenshot notices, and how many public
//! post searches are left.

use tg_tl::{enums, functions, types};

use super::messages::{random_id, sent_messages, updates_of};
use super::stickers::Sticker;
use super::{Client, InputMessage, Message};
use crate::file_id::FileId;
use crate::peers::PeerId;
use crate::Error;

/// A GIF that the account saved, to send again.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedGif {
    pub id: i64,
    pub mime_type: String,
    pub size: i64,
    /// Seconds, and the size in pixels, when the document says.
    pub duration: Option<f64>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// The document as Telegram sent it.
    pub document: Box<types::Document>,
}

impl SavedGif {
    fn from_raw(document: enums::Document) -> Option<Self> {
        let enums::Document::Document(document) = document else {
            return None;
        };
        let video = document.attributes.iter().find_map(|attribute| match attribute {
            enums::DocumentAttribute::Video(video) => Some(video),
            _ => None,
        });
        Some(Self {
            id: document.id,
            mime_type: document.mime_type.clone(),
            size: document.size,
            duration: video.map(|video| video.duration),
            width: video.map(|video| video.w),
            height: video.map(|video| video.h),
            document: Box::new(document),
        })
    }

    /// The GIF as requests name it.
    pub fn input_document(&self) -> enums::InputDocument {
        types::InputDocument {
            id: self.document.id,
            access_hash: self.document.access_hash,
            file_reference: self.document.file_reference.clone(),
        }
        .into()
    }

    /// A Bot API file id, to send it with [`InputMessage::file_id`](super::InputMessage::file_id).
    pub fn file_id(&self) -> String {
        FileId::document(&self.document).to_string()
    }
}

/// An effect that plays when a private chat's message is first seen.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageEffect {
    /// What [`InputMessage::effect`](super::InputMessage::effect) takes.
    pub id: i64,
    pub emoji: String,
    pub premium_required: bool,
    /// The sticker that shows it, from the same answer.
    pub sticker: Option<Sticker>,
    /// Documents for a still icon and a full-screen animation, by id.
    pub static_icon_id: Option<i64>,
    pub animation_id: Option<i64>,
}

/// How many public post searches the account has left. See
/// [`Client::post_search_limits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostSearchLimits {
    /// Whether the search asked about would cost nothing.
    pub free: bool,
    pub total_daily: i32,
    pub remaining: i32,
    /// When more free searches come, in seconds since 1970.
    pub wait_until: Option<i32>,
    /// What a search costs once the free ones are used.
    pub stars: i64,
}

impl Client {
    /// The GIFs that the account saved, most recent first.
    pub async fn saved_gifs(&self) -> Result<Vec<SavedGif>, Error> {
        match self.invoke(&functions::messages::GetSavedGifs { hash: 0 }).await? {
            enums::messages::SavedGifs::SavedGifs(saved) => {
                Ok(saved.gifs.into_iter().filter_map(SavedGif::from_raw).collect())
            }
            // Only with a hash, which this doesn't send.
            enums::messages::SavedGifs::NotModified => Ok(Vec::new()),
        }
    }

    /// Saves a GIF, as from a message's document, or takes one away.
    pub async fn save_gif(&self, document: enums::InputDocument, save: bool) -> Result<(), Error> {
        let request = functions::messages::SaveGif {
            id: document,
            unsave: !save,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The effects that messages can be sent with.
    pub async fn message_effects(&self) -> Result<Vec<MessageEffect>, Error> {
        let enums::messages::AvailableEffects::AvailableEffects(answer) = self
            .invoke(&functions::messages::GetAvailableEffects { hash: 0 })
            .await?
        else {
            // Only with a hash, which this doesn't send.
            return Ok(Vec::new());
        };
        let stickers: Vec<Sticker> = answer.documents.iter().filter_map(Sticker::from_raw).collect();
        Ok(answer
            .effects
            .into_iter()
            .map(|effect| {
                let enums::AvailableEffect::AvailableEffect(effect) = effect;
                MessageEffect {
                    id: effect.id,
                    sticker: stickers
                        .iter()
                        .find(|sticker| sticker.id == effect.effect_sticker_id)
                        .cloned(),
                    emoji: effect.emoticon,
                    premium_required: effect.premium_required,
                    static_icon_id: effect.static_icon_id,
                    animation_id: effect.effect_animation_id,
                }
            })
            .collect())
    }

    /// Tells a private or secret chat that a screenshot of it was taken,
    /// in answer to a message. Returns the notice, a service message.
    pub async fn send_screenshot_notification(&self, chat: PeerId, reply_to: i32) -> Result<Message, Error> {
        let random_id = random_id();
        let request = functions::messages::SendScreenshotNotification {
            peer: self.input_peer(chat).await?,
            reply_to: InputMessage::default()
                .reply_to(reply_to)
                .input_reply_to()
                .expect("a reply"),
            random_id,
        };
        let updates = self.invoke(&request).await?;
        sent_messages(&updates_of(&updates), &[random_id])
            .pop()
            .flatten()
            .ok_or(Error::Unexpected("the notice is not in the answer"))
    }

    /// How many public post searches are left today, and whether one for
    /// these words would be free.
    pub async fn post_search_limits(&self, query: Option<&str>) -> Result<PostSearchLimits, Error> {
        let request = functions::channels::CheckSearchPostsFlood {
            query: query.map(str::to_owned),
        };
        let enums::SearchPostsFlood::SearchPostsFlood(limits) = self.invoke(&request).await?;
        Ok(PostSearchLimits {
            free: limits.query_is_free,
            total_daily: limits.total_daily,
            remaining: limits.remains,
            wait_until: limits.wait_till,
            stars: limits.stars_amount,
        })
    }
}
