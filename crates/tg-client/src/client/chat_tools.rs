//! Drafts, reports, marking voice notes and mentions as read, the
//! dialogs of Saved Messages, and chats marked unread.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::messages::{now, updates_of};
use super::{Client, InputMessage, Message};
use crate::peers::PeerId;
use crate::Error;

const BATCH: usize = 100;

/// A message being written, kept by Telegram for the account's apps.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub chat: PeerId,
    /// The forum topic it is in.
    pub topic: Option<i32>,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    /// The message it replies to.
    pub reply_to: Option<i32>,
    pub date: i32,
}

impl Draft {
    /// `None` for a cleared draft.
    pub fn from_update(update: &types::UpdateDraftMessage) -> Option<Self> {
        let enums::DraftMessage::DraftMessage(draft) = &update.draft else {
            return None;
        };
        let reply_to = match &draft.reply_to {
            Some(enums::InputReplyTo::Message(reply)) => Some(reply.reply_to_msg_id),
            _ => None,
        };
        Some(Self {
            chat: PeerId::from_peer(&update.peer),
            topic: update.top_msg_id,
            text: draft.message.clone(),
            entities: draft.entities.clone().unwrap_or_default(),
            reply_to,
            date: draft.date,
        })
    }
}

/// What a report needs next, or that it is done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportResult {
    /// Choose why: report again with one of these options.
    ChooseOption {
        title: String,
        /// Each option's text, and what to report again with.
        options: Vec<(String, Vec<u8>)>,
    },
    /// Say more: report again with this option and a comment.
    AddComment {
        optional: bool,
        option: Vec<u8>,
    },
    Reported,
}

impl ReportResult {
    pub fn from_raw(result: enums::ReportResult) -> Self {
        match result {
            enums::ReportResult::ChooseOption(choose) => Self::ChooseOption {
                title: choose.title,
                options: choose
                    .options
                    .into_iter()
                    .map(|enums::MessageReportOption::MessageReportOption(option)| (option.text, option.option))
                    .collect(),
            },
            enums::ReportResult::AddComment(add) => Self::AddComment {
                optional: add.optional,
                option: add.option,
            },
            enums::ReportResult::Reported => Self::Reported,
        }
    }
}

/// A chat in Saved Messages: the messages saved from it.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedDialog {
    pub chat: PeerId,
    pub pinned: bool,
    /// The last message saved from it, when the answer held it.
    pub top_message: Option<Message>,
    /// In a channel's direct messages: the messages not yet read, whether
    /// it was marked unread, the newest messages read each way, and whether
    /// the user may write without paying.
    pub unread_count: i32,
    pub unread_mark: bool,
    pub read_inbox_max_id: i32,
    pub read_outbox_max_id: i32,
    pub free_messages: bool,
}

impl Client {
    /// Keeps a draft in a chat: the message's text, its entities and what
    /// it replies to. An empty message clears it.
    pub async fn save_draft(&self, chat: PeerId, message: impl Into<InputMessage>) -> Result<(), Error> {
        let message = self.with_defaults(message.into());
        let request = functions::messages::SaveDraft {
            no_webpage: message.no_webpage,
            invert_media: message.invert_media,
            reply_to: message.input_reply_to(),
            peer: self.input_peer(chat).await?,
            entities: self.input_entities(&message.entities).await?,
            message: message.text,
            media: None,
            effect: message.effect,
            suggested_post: None,
            rich_message: message.rich,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Clears the draft in a chat.
    pub async fn clear_draft(&self, chat: PeerId) -> Result<(), Error> {
        self.save_draft(chat, InputMessage::default()).await
    }

    /// The drafts in all chats.
    pub async fn all_drafts(&self) -> Result<Vec<Draft>, Error> {
        let updates = self.invoke(&functions::messages::GetAllDrafts {}).await?;
        Ok(updates_of(&updates)
            .iter()
            .filter_map(|update| match update {
                enums::Update::DraftMessage(update) => Draft::from_update(update),
                _ => None,
            })
            .collect())
    }

    /// Clears the drafts in all chats.
    pub async fn clear_all_drafts(&self) -> Result<(), Error> {
        self.invoke(&functions::messages::ClearAllDrafts {}).await?;
        Ok(())
    }

    /// Reports a chat that is not a contact for spam.
    pub async fn report_spam(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::messages::ReportSpam {
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Reports messages, or with none, the chat. Start with an empty
    /// `option`, then follow what each answer asks for.
    pub async fn report(&self, chat: PeerId, ids: &[i32], option: &[u8], comment: &str) -> Result<ReportResult, Error> {
        let request = functions::messages::Report {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
            option: option.to_vec(),
            message: comment.to_owned(),
        };
        Ok(ReportResult::from_raw(self.invoke(&request).await?))
    }

    /// Marks messages' contents as seen: voice notes and round videos as
    /// listened to, and mentions as read.
    pub async fn read_message_contents(&self, chat: PeerId, ids: &[i32]) -> Result<(), Error> {
        if let PeerId::Channel(_) = chat {
            let request = functions::channels::ReadMessageContents {
                channel: self.input_channel(chat)?,
                id: ids.to_vec(),
            };
            self.invoke(&request).await?;
            return Ok(());
        }
        let request = functions::messages::ReadMessageContents { id: ids.to_vec() };
        let enums::messages::AffectedMessages::AffectedMessages(affected) = self.invoke(&request).await?;
        // It took up numbers in the update sequence.
        let update = types::UpdateReadMessagesContents {
            messages: ids.to_vec(),
            pts: affected.pts,
            pts_count: affected.pts_count,
            date: None,
        };
        self.feed_update(update.into(), now());
        Ok(())
    }

    /// The chats that are marked as unread.
    pub async fn unread_marks(&self) -> Result<Vec<PeerId>, Error> {
        let marks = self
            .invoke(&functions::messages::GetDialogUnreadMarks { parent_peer: None })
            .await?;
        Ok(marks
            .iter()
            .filter_map(|mark| match mark {
                enums::DialogPeer::DialogPeer(mark) => Some(PeerId::from_peer(&mark.peer)),
                _ => None,
            })
            .collect())
    }

    /// The chats that messages in Saved Messages came from, pinned ones first.
    pub fn saved_dialogs(&self) -> SavedDialogIter {
        SavedDialogIter {
            client: self.clone(),
            parent: None,
            offset_date: 0,
            offset_id: 0,
            offset_peer: enums::InputPeer::Empty,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Pins a chat in Saved Messages, or with `false`, unpins it.
    pub async fn pin_saved_dialog(&self, chat: PeerId, pinned: bool) -> Result<(), Error> {
        let request = functions::messages::ToggleSavedDialogPin {
            pinned,
            peer: types::InputDialogPeer {
                peer: self.input_peer(chat).await?,
            }
            .into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }
}

pub(super) fn saved_dialogs(answer: enums::messages::SavedDialogs) -> (Vec<SavedDialog>, bool) {
    let (dialogs, messages, whole) = match answer {
        enums::messages::SavedDialogs::SavedDialogs(answer) => (answer.dialogs, answer.messages, true),
        enums::messages::SavedDialogs::Slice(answer) => (answer.dialogs, answer.messages, false),
        enums::messages::SavedDialogs::NotModified(_) => (Vec::new(), Vec::new(), true),
    };
    let messages: Vec<Message> = messages.into_iter().map(Message::from).collect();
    let dialogs = dialogs
        .iter()
        .map(|dialog| {
            let top_message = |top: i32| messages.iter().find(|message| message.id() == top).cloned();
            match dialog {
                enums::SavedDialog::SavedDialog(dialog) => SavedDialog {
                    chat: PeerId::from_peer(&dialog.peer),
                    pinned: dialog.pinned,
                    top_message: top_message(dialog.top_message),
                    unread_count: 0,
                    unread_mark: false,
                    read_inbox_max_id: 0,
                    read_outbox_max_id: 0,
                    free_messages: false,
                },
                enums::SavedDialog::MonoForumDialog(dialog) => SavedDialog {
                    chat: PeerId::from_peer(&dialog.peer),
                    pinned: false,
                    top_message: top_message(dialog.top_message),
                    unread_count: dialog.unread_count,
                    unread_mark: dialog.unread_mark,
                    read_inbox_max_id: dialog.read_inbox_max_id,
                    read_outbox_max_id: dialog.read_outbox_max_id,
                    free_messages: dialog.nopaid_messages_exception,
                },
            }
        })
        .collect();
    (dialogs, whole)
}

/// The dialogs of Saved Messages, page by page. See [`Client::saved_dialogs`].
pub struct SavedDialogIter {
    client: Client,
    /// The channel whose direct messages these are.
    pub(super) parent: Option<PeerId>,
    offset_date: i32,
    offset_id: i32,
    offset_peer: enums::InputPeer,
    remaining: Option<usize>,
    buffer: VecDeque<SavedDialog>,
    done: bool,
}

impl SavedDialogIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<SavedDialog>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let dialog = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&dialog, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(dialog)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::messages::GetSavedDialogs {
            exclude_pinned: false,
            parent_peer: match self.parent {
                Some(parent) => Some(self.client.input_peer(parent).await?),
                None => None,
            },
            offset_date: self.offset_date,
            offset_id: self.offset_id,
            offset_peer: self.offset_peer.clone(),
            limit: limit as i32,
            hash: 0,
        };
        let (dialogs, whole) = saved_dialogs(self.client.invoke(&request).await?);
        // The next page starts after the last dialog's top message.
        match dialogs.last() {
            Some(last) if !whole && dialogs.len() >= limit => {
                let top = last.top_message.as_ref();
                self.offset_id = top.map_or(0, Message::id);
                self.offset_date = top.map_or(0, Message::date);
                self.offset_peer = self.client.input_peer(last.chat).await?;
            }
            _ => self.done = true,
        }
        self.buffer.extend(dialogs);
        Ok(())
    }
}
