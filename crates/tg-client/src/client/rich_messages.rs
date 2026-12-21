//! Rich messages (reading one in full, translating and composing them
//! with AI), importing chat history from other apps, and smaller things:
//! delivery and read reports, the theme a chat is shared with, call
//! history and the models that calls use.

use tg_tl::{enums, functions, types};

use super::ai_tools::ToneRef;
use super::messages::{messages_of, now};
use super::payments::GiftRef;
use super::{Client, Message, Reaction};
use crate::peers::PeerId;
use crate::Error;

/// What Telegram makes of the start of an exported chat, before the import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportKind {
    /// A chat with one person.
    pub private: bool,
    /// A group.
    pub group: bool,
    /// The chat's title, for a group.
    pub title: Option<String>,
}

/// The theme that a chat is shared with.
#[derive(Debug, Clone, PartialEq)]
pub enum ShareTheme {
    /// Telegram's own.
    Default,
    /// A backdrop, by id, with emoji on it, as reactions.
    Backdrop {
        id: Option<i32>,
        emojis: Option<Vec<Reaction>>,
    },
    /// An upgraded gift that this account owns.
    Gift(GiftRef),
}

/// How long a message was in view, for a channel's read metrics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadMetric {
    pub message_id: i32,
    /// Ties together the reports of one view.
    pub view_id: i64,
    pub time_in_view_ms: i32,
    /// While the app was in front.
    pub active_time_in_view_ms: i32,
    /// The message's height over the screen's, in thousandths.
    pub height_to_viewport: i32,
    /// How much of the message was seen, in thousandths.
    pub seen_range: i32,
    /// Where the message was recommended, if it was.
    pub recommendation_id: Option<i64>,
    pub recommendation_rank: Option<i32>,
    pub recommendation_role: Option<String>,
    /// Where it was seen, as the app names it.
    pub surface: Option<String>,
    pub event_time: Option<i32>,
}

impl ReadMetric {
    fn to_raw(&self) -> enums::InputMessageReadMetric {
        types::InputMessageReadMetric {
            msg_id: self.message_id,
            view_id: self.view_id,
            time_in_view_ms: self.time_in_view_ms,
            active_time_in_view_ms: self.active_time_in_view_ms,
            height_to_viewport_ratio_permille: self.height_to_viewport,
            seen_range_ratio_permille: self.seen_range,
            recommendation_id: self.recommendation_id,
            recommendation_rank: self.recommendation_rank,
            recommendation_role: self.recommendation_role.clone(),
            surface: self.surface.clone(),
            event_time: self.event_time,
        }
        .into()
    }
}

/// What a composition with AI does to a rich message: as [`Rewrite`],
/// with the tone given in full.
///
/// [`Rewrite`]: super::Rewrite
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichCompose {
    pub proofread: bool,
    pub emojify: bool,
    pub translate_to: Option<String>,
    pub tone: Option<ToneRef>,
}

/// A model that calls use, and its version.
#[derive(Debug, Clone, PartialEq)]
pub struct VoipModel {
    pub document: enums::Document,
    pub version: i32,
}

impl Client {
    /// A rich message in full: one sent in parts comes as one.
    pub async fn rich_message(&self, chat: PeerId, message_id: i32) -> Result<Option<Message>, Error> {
        let request = functions::messages::GetRichMessage {
            peer: self.input_peer(chat).await?,
            id: message_id,
        };
        Ok(messages_of(self.invoke(&request).await?).into_iter().next())
    }

    /// Translates rich messages in a chat, by id, into a language such as
    /// "de", in a tone if one is given.
    pub async fn translate_rich_messages(
        &self,
        chat: PeerId,
        message_ids: &[i32],
        to_lang: &str,
        tone: Option<&str>,
    ) -> Result<Vec<enums::RichMessage>, Error> {
        let request = functions::messages::TranslateRichMessage {
            peer: Some(self.input_peer(chat).await?),
            id: Some(message_ids.to_vec()),
            text: None,
            to_lang: to_lang.to_owned(),
            tone: tone.map(str::to_owned),
        };
        self.translate_rich(&request).await
    }

    /// Translates rich messages that aren't sent, such as drafts.
    pub async fn translate_rich_texts(
        &self,
        texts: Vec<enums::InputRichMessage>,
        to_lang: &str,
        tone: Option<&str>,
    ) -> Result<Vec<enums::RichMessage>, Error> {
        let request = functions::messages::TranslateRichMessage {
            peer: None,
            id: None,
            text: Some(texts),
            to_lang: to_lang.to_owned(),
            tone: tone.map(str::to_owned),
        };
        self.translate_rich(&request).await
    }

    async fn translate_rich(
        &self,
        request: &functions::messages::TranslateRichMessage,
    ) -> Result<Vec<enums::RichMessage>, Error> {
        let enums::messages::TranslatedRichMessage::TranslatedRichMessage(answer) = self.invoke(request).await?;
        Ok(answer.result)
    }

    /// Rewrites a rich message with Telegram's AI: proofreads it, adds
    /// emoji, translates it or gives it a tone.
    pub async fn compose_rich_message(
        &self,
        text: enums::InputRichMessage,
        compose: RichCompose,
    ) -> Result<enums::RichMessage, Error> {
        let request = functions::messages::ComposeRichMessageWithAI {
            proofread: compose.proofread,
            emojify: compose.emojify,
            text: Some(text),
            translate_to_lang: compose.translate_to,
            tone: compose.tone.as_ref().map(ToneRef::to_raw),
        };
        let enums::messages::ComposedRichMessageWithAI::ComposedRichMessageWithAI(answer) =
            self.invoke(&request).await?;
        Ok(answer.result)
    }

    /// What Telegram makes of an exported chat, from its first lines
    /// (the first 100 of a WhatsApp export, say), before importing it.
    pub async fn check_history_import(&self, head: &str) -> Result<ImportKind, Error> {
        let request = functions::messages::CheckHistoryImport {
            import_head: head.to_owned(),
        };
        let enums::messages::HistoryImportParsed::HistoryImportParsed(answer) = self.invoke(&request).await?;
        Ok(ImportKind {
            private: answer.pm,
            group: answer.group,
            title: answer.title,
        })
    }

    /// The text to confirm before importing history into a chat with a
    /// person: Telegram asks only there.
    pub async fn check_history_import_peer(&self, chat: PeerId) -> Result<String, Error> {
        let request = functions::messages::CheckHistoryImportPeer {
            peer: self.input_peer(chat).await?,
        };
        let enums::messages::CheckedHistoryImportPeer::CheckedHistoryImportPeer(answer) = self.invoke(&request).await?;
        Ok(answer.confirm_text)
    }

    /// Imports an exported chat into a chat: uploads the export, then
    /// each of its `media` files by the name the export gives it, then
    /// starts the import. Gives the import's id.
    pub async fn import_history(
        &self,
        chat: PeerId,
        export_name: &str,
        export: Vec<u8>,
        media: Vec<(String, enums::InputMedia)>,
    ) -> Result<i64, Error> {
        let import_id = self.init_history_import(chat, export_name, export, media.len()).await?;
        for (name, media) in media {
            self.upload_imported_media(chat, import_id, &name, media).await?;
        }
        self.start_history_import(chat, import_id).await?;
        Ok(import_id)
    }

    /// Uploads an exported chat for import, saying how many media files
    /// go with it. Gives the import's id. [`Client::import_history`] does
    /// the whole import.
    pub async fn init_history_import(
        &self,
        chat: PeerId,
        export_name: &str,
        export: Vec<u8>,
        media_count: usize,
    ) -> Result<i64, Error> {
        let file = self.upload_bytes(export_name, export).await?;
        let request = functions::messages::InitHistoryImport {
            peer: self.input_peer(chat).await?,
            file,
            media_count: i32::try_from(media_count).unwrap_or(i32::MAX),
        };
        let enums::messages::HistoryImport::HistoryImport(answer) = self.invoke(&request).await?;
        Ok(answer.id)
    }

    /// Uploads a media file for an import, by the name the export gives it.
    pub async fn upload_imported_media(
        &self,
        chat: PeerId,
        import_id: i64,
        file_name: &str,
        media: enums::InputMedia,
    ) -> Result<enums::MessageMedia, Error> {
        let request = functions::messages::UploadImportedMedia {
            peer: self.input_peer(chat).await?,
            import_id,
            file_name: file_name.to_owned(),
            media,
        };
        self.invoke(&request).await
    }

    /// Starts an import, once its media files are uploaded.
    pub async fn start_history_import(&self, chat: PeerId, import_id: i64) -> Result<(), Error> {
        let request = functions::messages::StartHistoryImport {
            peer: self.input_peer(chat).await?,
            import_id,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Tells Telegram that messages arrived, by push notification or not:
    /// for messages that ask to be reported as delivered.
    pub async fn report_messages_delivery(&self, chat: PeerId, message_ids: &[i32], push: bool) -> Result<(), Error> {
        let request = functions::messages::ReportMessagesDelivery {
            push,
            peer: self.input_peer(chat).await?,
            id: message_ids.to_vec(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Tells Telegram how long messages in a channel were in view.
    pub async fn report_read_metrics(&self, chat: PeerId, metrics: &[ReadMetric]) -> Result<(), Error> {
        let request = functions::messages::ReportReadMetrics {
            peer: self.input_peer(chat).await?,
            metrics: metrics.iter().map(ReadMetric::to_raw).collect(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Sets the theme that a chat is shared with.
    pub async fn set_share_theme(&self, chat: PeerId, theme: ShareTheme) -> Result<(), Error> {
        let theme = match theme {
            ShareTheme::Default => enums::ShareTheme::Default,
            ShareTheme::Backdrop { id, emojis } => types::ShareThemeEmojiBackdrop {
                backdrop_id: id,
                emojis: emojis.map(|emojis| emojis.iter().map(Reaction::to_raw).collect()),
            }
            .into(),
            ShareTheme::Gift(gift) => types::InputShareThemeGift {
                stargift: self.input_gift(&gift).await?,
            }
            .into(),
        };
        let request = functions::messages::SetShareTheme {
            peer: self.input_peer(chat).await?,
            theme,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes the messages about calls, for the other side too with
    /// `revoke`. Gives how many there were.
    pub async fn delete_call_history(&self, revoke: bool) -> Result<usize, Error> {
        let mut deleted = 0;
        loop {
            let request = functions::messages::DeletePhoneCallHistory { revoke };
            let enums::messages::AffectedFoundMessages::AffectedFoundMessages(affected) = self.invoke(&request).await?;
            deleted += affected.messages.len();
            let update = types::UpdateDeleteMessages {
                messages: affected.messages,
                pts: affected.pts,
                pts_count: affected.pts_count,
            };
            self.feed_update(update.into(), now());
            if affected.offset <= 0 {
                return Ok(deleted);
            }
        }
    }

    /// The models that calls use, newer than `version` (0 for all).
    pub async fn voip_models(&self, version: i32) -> Result<Vec<VoipModel>, Error> {
        let request = functions::messages::GetVoipModels { version };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::VoipModel::VoipModel(model)| VoipModel {
                document: model.document,
                version: model.version,
            })
            .collect())
    }
}
