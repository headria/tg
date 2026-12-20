//! More on messages: where search results fall, who read and reacted to
//! a message, poll voters, link previews, fact checks, voice
//! transcription, a chat's theme and wallpaper, and pinned orders.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::messages::messages_of;
use super::{Client, Message, Reaction};
use crate::peers::PeerId;
use crate::Error;

/// How many reactions or votes one request lists at most.
const BATCH: usize = 100;

/// How many search results fall on each day, and the newest of them.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchCalendar {
    pub count: i32,
    /// The counts are estimates.
    pub inexact: bool,
    /// The oldest result's date and id: the calendar goes no further back.
    pub min_date: i32,
    pub min_message_id: i32,
    /// Where the offset message is among the results.
    pub offset_id_offset: Option<i32>,
    pub periods: Vec<CalendarPeriod>,
    pub messages: Vec<Message>,
}

/// The results of one day of a [`SearchCalendar`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarPeriod {
    pub date: i32,
    pub min_message_id: i32,
    pub max_message_id: i32,
    pub count: i32,
}

/// A search result's id, date and place among the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchPosition {
    pub message_id: i32,
    pub date: i32,
    pub offset: i32,
}

/// Someone's reaction to a message.
#[derive(Debug, Clone, PartialEq)]
pub struct PeerReaction {
    pub peer: PeerId,
    pub reaction: Option<Reaction>,
    pub date: i32,
    pub big: bool,
    pub unread: bool,
    /// This account's own.
    pub my: bool,
}

/// Someone's vote in a poll: the options they chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollVote {
    pub peer: PeerId,
    /// Empty for an answer that they wrote themselves.
    pub options: Vec<Vec<u8>>,
    pub date: i32,
}

/// A fact check on a channel post.
#[derive(Debug, Clone, PartialEq)]
pub struct FactCheck {
    /// It is to be fetched again: the hash changed.
    pub need_check: bool,
    /// The country of those who wrote it, and what they wrote.
    pub country: Option<String>,
    pub text: Option<(String, Vec<enums::MessageEntity>)>,
    pub hash: i64,
}

/// The text of a voice or video message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcription {
    pub id: i64,
    pub text: String,
    /// Still being made: the rest comes as an update.
    pub pending: bool,
    /// For accounts without Premium: how many free ones are left, and
    /// when more come.
    pub trial: Option<(i32, i32)>,
}

impl Transcription {
    fn from_raw(answer: enums::messages::TranscribedAudio) -> Self {
        let enums::messages::TranscribedAudio::TranscribedAudio(t) = answer;
        Self {
            id: t.transcription_id,
            text: t.text,
            pending: t.pending,
            trial: t.trial_remains_num.zip(t.trial_remains_until_date),
        }
    }
}

/// A chat's theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatTheme {
    /// The app's own.
    None,
    /// One of Telegram's, by its emoji.
    Emoji(String),
    /// A unique gift's, by its name in links.
    Gift(String),
}

/// The reactions to a message, page by page. See [`Client::reactors`].
pub struct PeerReactionIter {
    client: Client,
    chat: PeerId,
    message_id: i32,
    reaction: Option<Reaction>,
    offset: Option<String>,
    buffer: VecDeque<PeerReaction>,
    count: Option<i32>,
    done: bool,
}

impl PeerReactionIter {
    /// Only this reaction.
    pub fn reaction(mut self, reaction: Reaction) -> Self {
        self.reaction = Some(reaction);
        self
    }

    /// How many there are, once a page has been read.
    pub fn count(&self) -> Option<i32> {
        self.count
    }

    pub async fn next(&mut self) -> Result<Option<PeerReaction>, Error> {
        if self.buffer.is_empty() && !self.done {
            let request = functions::messages::GetMessageReactionsList {
                peer: self.client.input_peer(self.chat).await?,
                id: self.message_id,
                reaction: self.reaction.as_ref().map(Reaction::to_raw),
                offset: self.offset.clone(),
                limit: BATCH as i32,
            };
            let enums::messages::MessageReactionsList::MessageReactionsList(page) =
                self.client.invoke(&request).await?;
            self.count = Some(page.count);
            match page.next_offset {
                Some(offset) if !page.reactions.is_empty() && !offset.is_empty() => self.offset = Some(offset),
                _ => self.done = true,
            }
            self.buffer.extend(page.reactions.iter().map(|reaction| {
                let enums::MessagePeerReaction::MessagePeerReaction(r) = reaction;
                PeerReaction {
                    peer: PeerId::from_peer(&r.peer_id),
                    reaction: Reaction::from_raw(&r.reaction),
                    date: r.date,
                    big: r.big,
                    unread: r.unread,
                    my: r.my,
                }
            }));
        }
        Ok(self.buffer.pop_front())
    }
}

/// The votes in a poll, page by page. See [`Client::poll_votes`].
pub struct PollVoteIter {
    client: Client,
    chat: PeerId,
    message_id: i32,
    option: Option<Vec<u8>>,
    offset: Option<String>,
    buffer: VecDeque<PollVote>,
    count: Option<i32>,
    done: bool,
}

impl PollVoteIter {
    /// Only the votes for this option.
    pub fn option(mut self, option: &[u8]) -> Self {
        self.option = Some(option.to_vec());
        self
    }

    /// How many there are, once a page has been read.
    pub fn count(&self) -> Option<i32> {
        self.count
    }

    pub async fn next(&mut self) -> Result<Option<PollVote>, Error> {
        if self.buffer.is_empty() && !self.done {
            let request = functions::messages::GetPollVotes {
                peer: self.client.input_peer(self.chat).await?,
                id: self.message_id,
                option: self.option.clone(),
                offset: self.offset.clone(),
                limit: BATCH as i32,
            };
            let enums::messages::VotesList::VotesList(page) = self.client.invoke(&request).await?;
            self.count = Some(page.count);
            match page.next_offset {
                Some(offset) if !page.votes.is_empty() && !offset.is_empty() => self.offset = Some(offset),
                _ => self.done = true,
            }
            self.buffer.extend(page.votes.iter().map(|vote| match vote {
                enums::MessagePeerVote::MessagePeerVote(v) => PollVote {
                    peer: PeerId::from_peer(&v.peer),
                    options: vec![v.option.clone()],
                    date: v.date,
                },
                enums::MessagePeerVote::InputOption(v) => PollVote {
                    peer: PeerId::from_peer(&v.peer),
                    options: Vec::new(),
                    date: v.date,
                },
                enums::MessagePeerVote::Multiple(v) => PollVote {
                    peer: PeerId::from_peer(&v.peer),
                    options: v.options.clone(),
                    date: v.date,
                },
            }));
        }
        Ok(self.buffer.pop_front())
    }
}

fn dialog_peers(peers: Vec<enums::InputPeer>) -> Vec<enums::InputDialogPeer> {
    peers
        .into_iter()
        .map(|peer| types::InputDialogPeer { peer }.into())
        .collect()
}

impl Client {
    /// Scheduled messages of a chat, by id.
    pub async fn scheduled_messages_by_id(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetScheduledMessages {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// How a chat's messages of a kind, such as
    /// `InputMessagesFilterPhotos`, fall day by day, going back from an
    /// offset message or date (0 for the newest).
    pub async fn search_calendar(
        &self,
        chat: PeerId,
        filter: enums::MessagesFilter,
        offset_id: i32,
        offset_date: i32,
    ) -> Result<SearchCalendar, Error> {
        let request = functions::messages::GetSearchResultsCalendar {
            peer: self.input_peer(chat).await?,
            saved_peer_id: None,
            filter,
            offset_id,
            offset_date,
        };
        let enums::messages::SearchResultsCalendar::SearchResultsCalendar(answer) = self.invoke(&request).await?;
        Ok(SearchCalendar {
            count: answer.count,
            inexact: answer.inexact,
            min_date: answer.min_date,
            min_message_id: answer.min_msg_id,
            offset_id_offset: answer.offset_id_offset,
            periods: answer
                .periods
                .iter()
                .map(
                    |enums::SearchResultsCalendarPeriod::SearchResultsCalendarPeriod(p)| CalendarPeriod {
                        date: p.date,
                        min_message_id: p.min_msg_id,
                        max_message_id: p.max_msg_id,
                        count: p.count,
                    },
                )
                .collect(),
            messages: answer.messages.into_iter().map(Message::from).collect(),
        })
    }

    /// Where a chat's messages of a kind are among all of them, going back
    /// from an offset message: the count, and up to `limit` positions.
    pub async fn search_positions(
        &self,
        chat: PeerId,
        filter: enums::MessagesFilter,
        offset_id: i32,
        limit: i32,
    ) -> Result<(i32, Vec<SearchPosition>), Error> {
        let request = functions::messages::GetSearchResultsPositions {
            peer: self.input_peer(chat).await?,
            saved_peer_id: None,
            filter,
            offset_id,
            limit,
        };
        let enums::messages::SearchResultsPositions::SearchResultsPositions(answer) = self.invoke(&request).await?;
        Ok((
            answer.count,
            answer
                .positions
                .iter()
                .map(|enums::SearchResultsPosition::SearchResultPosition(p)| SearchPosition {
                    message_id: p.msg_id,
                    date: p.date,
                    offset: p.offset,
                })
                .collect(),
        ))
    }

    /// Who in a small group has read a message of this account's, and when.
    pub async fn read_by(&self, chat: PeerId, message_id: i32) -> Result<Vec<(PeerId, i32)>, Error> {
        let request = functions::messages::GetMessageReadParticipants {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        Ok(self
            .invoke(&request)
            .await?
            .iter()
            .map(|enums::ReadParticipantDate::ReadParticipantDate(read)| (PeerId::User(read.user_id), read.date))
            .collect())
    }

    /// When the other user read a message of this account's.
    pub async fn outbox_read_date(&self, chat: PeerId, message_id: i32) -> Result<i32, Error> {
        let request = functions::messages::GetOutboxReadDate {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        let enums::OutboxReadDate::OutboxReadDate(read) = self.invoke(&request).await?;
        Ok(read.date)
    }

    /// Who reacted to a message, and with what.
    pub fn reactors(&self, chat: PeerId, message_id: i32) -> PeerReactionIter {
        PeerReactionIter {
            client: self.clone(),
            chat,
            message_id,
            reaction: None,
            offset: None,
            buffer: VecDeque::new(),
            count: None,
            done: false,
        }
    }

    /// Who voted in a poll that shows its voters, and for what.
    pub fn poll_votes(&self, chat: PeerId, message_id: i32) -> PollVoteIter {
        PollVoteIter {
            client: self.clone(),
            chat,
            message_id,
            option: None,
            offset: None,
            buffer: VecDeque::new(),
            count: None,
            done: false,
        }
    }

    /// The messages of this account's with reactions it hasn't seen, in a
    /// chat or one of its forum topics, up to `limit`.
    pub async fn unread_reactions(&self, chat: PeerId, topic: Option<i32>, limit: i32) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetUnreadReactions {
            peer: self.input_peer(chat).await?,
            top_msg_id: topic,
            saved_peer_id: None,
            offset_id: 0,
            add_offset: 0,
            limit,
            max_id: 0,
            min_id: 0,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// This account's polls with votes it hasn't seen, up to `limit`.
    pub async fn unread_poll_votes(&self, chat: PeerId, topic: Option<i32>, limit: i32) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetUnreadPollVotes {
            peer: self.input_peer(chat).await?,
            top_msg_id: topic,
            offset_id: 0,
            add_offset: 0,
            limit,
            max_id: 0,
            min_id: 0,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// Marks the new votes in a chat's polls as seen.
    pub async fn read_poll_votes(&self, chat: PeerId, topic: Option<i32>) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        self.until_done(chat, || functions::messages::ReadPollVotes {
            peer: peer.clone(),
            top_msg_id: topic,
        })
        .await
    }

    /// The live locations recently shared in a chat, up to `limit`.
    pub async fn recent_locations(&self, chat: PeerId, limit: i32) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetRecentLocations {
            peer: self.input_peer(chat).await?,
            limit,
            hash: 0,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// A web page's preview, by its link, as an Instant View holds it.
    pub async fn web_page(&self, url: &str) -> Result<enums::WebPage, Error> {
        let request = functions::messages::GetWebPage {
            url: url.to_owned(),
            hash: 0,
        };
        let enums::messages::WebPage::WebPage(answer) = self.invoke(&request).await?;
        Ok(answer.webpage)
    }

    /// The preview that a message with this text would get.
    pub async fn link_preview(
        &self,
        text: &str,
        entities: Vec<enums::MessageEntity>,
    ) -> Result<enums::MessageMedia, Error> {
        let request = functions::messages::GetWebPagePreview {
            message: text.to_owned(),
            entities: (!entities.is_empty()).then_some(entities),
        };
        let enums::messages::WebPagePreview::WebPagePreview(answer) = self.invoke(&request).await?;
        Ok(answer.media)
    }

    /// The fact checks on channel posts.
    pub async fn fact_checks(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<FactCheck>, Error> {
        let request = functions::messages::GetFactCheck {
            peer: self.input_peer(chat).await?,
            msg_id: ids.to_vec(),
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::FactCheck::FactCheck(check)| FactCheck {
                need_check: check.need_check,
                country: check.country,
                text: check
                    .text
                    .map(|enums::TextWithEntities::TextWithEntities(text)| (text.text, text.entities)),
                hash: check.hash,
            })
            .collect())
    }

    /// Writes a fact check on a channel post, as one allowed to.
    pub async fn set_fact_check(
        &self,
        chat: PeerId,
        message_id: i32,
        text: &str,
        entities: Vec<enums::MessageEntity>,
    ) -> Result<(), Error> {
        let request = functions::messages::EditFactCheck {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            text: types::TextWithEntities {
                text: text.to_owned(),
                entities,
            }
            .into(),
        };
        self.invoke(&request).await.map(drop)
    }

    pub async fn delete_fact_check(&self, chat: PeerId, message_id: i32) -> Result<(), Error> {
        let request = functions::messages::DeleteFactCheck {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Asks again for paid media that was bought, or whose preview ran
    /// out; it comes back as updates.
    pub async fn refresh_extended_media(&self, chat: PeerId, ids: &[i32]) -> Result<(), Error> {
        let request = functions::messages::GetExtendedMedia {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The text of a voice or video message.
    pub async fn transcribe(&self, chat: PeerId, message_id: i32) -> Result<Transcription, Error> {
        let request = functions::messages::TranscribeAudio {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        Ok(Transcription::from_raw(self.invoke(&request).await?))
    }

    /// The text of an uploaded audio file.
    pub async fn transcribe_file(&self, file: enums::InputFile) -> Result<Transcription, Error> {
        Ok(Transcription::from_raw(
            self.invoke(&functions::messages::TranscribeAudioFile { file }).await?,
        ))
    }

    /// Says whether a transcription was good.
    pub async fn rate_transcription(
        &self,
        chat: PeerId,
        message_id: i32,
        transcription_id: i64,
        good: bool,
    ) -> Result<(), Error> {
        let request = functions::messages::RateTranscribedAudio {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            transcription_id,
            good,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The languages that voice messages can be transcribed from, in a chat
    /// or anywhere.
    pub async fn transcription_languages(&self, chat: Option<PeerId>) -> Result<Vec<String>, Error> {
        let peer = match chat {
            Some(chat) => Some(self.input_peer(chat).await?),
            None => None,
        };
        self.invoke(&functions::messages::GetTranscriptionLangs { peer }).await
    }

    /// The models that transcribe on the device, for this app version.
    pub async fn transcription_models(&self, version: i32) -> Result<Vec<enums::TranscriptionModel>, Error> {
        self.invoke(&functions::messages::GetTranscriptionModels { version })
            .await
    }

    /// The ranges of message ids that a takeout export goes through one by one.
    pub async fn split_ranges(&self) -> Result<Vec<(i32, i32)>, Error> {
        Ok(self
            .invoke(&functions::messages::GetSplitRanges {})
            .await?
            .into_iter()
            .map(|enums::MessageRange::MessageRange(range)| (range.min_id, range.max_id))
            .collect())
    }

    /// Whether only a message's caption may be edited.
    pub async fn only_caption_editable(&self, chat: PeerId, message_id: i32) -> Result<bool, Error> {
        let request = functions::messages::GetMessageEditData {
            peer: self.input_peer(chat).await?,
            id: message_id,
        };
        let enums::messages::MessageEditData::MessageEditData(data) = self.invoke(&request).await?;
        Ok(data.caption)
    }

    /// Searches the media this account sent, of a kind, by text.
    pub async fn search_sent_media(
        &self,
        query: &str,
        filter: enums::MessagesFilter,
        limit: i32,
    ) -> Result<Vec<Message>, Error> {
        let request = functions::messages::SearchSentMedia {
            q: query.to_owned(),
            filter,
            limit,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// Sets a private chat's theme.
    pub async fn set_chat_theme(&self, chat: PeerId, theme: ChatTheme) -> Result<(), Error> {
        let theme = match theme {
            ChatTheme::None => enums::InputChatTheme::Empty,
            ChatTheme::Emoji(emoticon) => types::InputChatTheme { emoticon }.into(),
            ChatTheme::Gift(slug) => types::InputChatThemeUniqueGift { slug }.into(),
        };
        let request = functions::messages::SetChatTheme {
            peer: self.input_peer(chat).await?,
            theme,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sets a private chat's wallpaper, for both sides with `for_both`.
    pub async fn set_chat_wallpaper(
        &self,
        chat: PeerId,
        wallpaper: enums::InputWallPaper,
        settings: Option<enums::WallPaperSettings>,
        for_both: bool,
    ) -> Result<(), Error> {
        let request = functions::messages::SetChatWallPaper {
            for_both,
            revert: false,
            peer: self.input_peer(chat).await?,
            wallpaper: Some(wallpaper),
            settings,
            id: None,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Takes on the wallpaper the other side set, by the service message
    /// that says so.
    pub async fn accept_chat_wallpaper(&self, chat: PeerId, message_id: i32) -> Result<(), Error> {
        let request = functions::messages::SetChatWallPaper {
            for_both: false,
            revert: false,
            peer: self.input_peer(chat).await?,
            wallpaper: None,
            settings: None,
            id: Some(message_id),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Goes back to the chat's wallpaper from before the other side set theirs.
    pub async fn revert_chat_wallpaper(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::messages::SetChatWallPaper {
            for_both: false,
            revert: true,
            peer: self.input_peer(chat).await?,
            wallpaper: None,
            settings: None,
            id: None,
        };
        self.invoke(&request).await.map(drop)
    }

    /// After how many seconds the messages of new chats delete themselves; 0 for never.
    pub async fn default_auto_delete(&self) -> Result<i32, Error> {
        let enums::DefaultHistoryTTL::DefaultHistoryTTL(ttl) =
            self.invoke(&functions::messages::GetDefaultHistoryTTL {}).await?;
        Ok(ttl.period)
    }

    pub async fn set_default_auto_delete(&self, seconds: i32) -> Result<(), Error> {
        self.invoke(&functions::messages::SetDefaultHistoryTTL { period: seconds })
            .await
            .map(drop)
    }

    /// The reaction that a double tap sends.
    pub async fn set_default_reaction(&self, reaction: Reaction) -> Result<(), Error> {
        self.invoke(&functions::messages::SetDefaultReaction {
            reaction: reaction.to_raw(),
        })
        .await
        .map(drop)
    }

    /// Stops offering to translate a chat, or with `false`, offers it again.
    pub async fn set_translation_disabled(&self, chat: PeerId, disabled: bool) -> Result<(), Error> {
        let request = functions::messages::TogglePeerTranslations {
            disabled,
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Orders the pinned chats of the main list (folder 0) or the archive
    /// (1); with `force`, unpins those left out.
    pub async fn reorder_pinned_dialogs(&self, folder_id: i32, order: &[PeerId], force: bool) -> Result<(), Error> {
        let request = functions::messages::ReorderPinnedDialogs {
            force,
            folder_id,
            order: dialog_peers(self.input_peers(order).await?),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Orders the pinned dialogs of Saved Messages.
    pub async fn reorder_pinned_saved_dialogs(&self, order: &[PeerId], force: bool) -> Result<(), Error> {
        let request = functions::messages::ReorderPinnedSavedDialogs {
            force,
            order: dialog_peers(self.input_peers(order).await?),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Orders a forum's pinned topics.
    pub async fn reorder_pinned_topics(&self, chat: PeerId, order: &[i32], force: bool) -> Result<(), Error> {
        let request = functions::messages::ReorderPinnedForumTopics {
            force,
            peer: self.input_peer(chat).await?,
            order: order.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The pinned dialogs of Saved Messages.
    pub async fn pinned_saved_dialogs(&self) -> Result<Vec<super::SavedDialog>, Error> {
        let answer = self.invoke(&functions::messages::GetPinnedSavedDialogs {}).await?;
        Ok(super::chat_tools::saved_dialogs(answer).0)
    }

    /// Turns a basic group into a supergroup. Returns the supergroup.
    pub async fn migrate_group(&self, chat: PeerId) -> Result<PeerId, Error> {
        let PeerId::Chat(chat_id) = chat else {
            return Err(Error::Unexpected("only a basic group can be migrated"));
        };
        let updates = self.invoke(&functions::messages::MigrateChat { chat_id }).await?;
        let chats = match &updates {
            enums::Updates::Updates(u) => &u.chats,
            enums::Updates::Combined(u) => &u.chats,
            _ => return Err(Error::Unexpected("the answer holds no chats")),
        };
        chats
            .iter()
            .find_map(|chat| match chat {
                enums::Chat::Channel(channel) => Some(PeerId::Channel(channel.id)),
                _ => None,
            })
            .ok_or(Error::Unexpected("the answer holds no supergroup"))
    }

    /// Hides the bar at the top of a chat.
    pub async fn hide_chat_bar(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::messages::HidePeerSettingsBar {
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Says that a chat the bar offered to report is not spam.
    pub async fn report_not_spam(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::messages::ReportNotSpam {
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Confirms that messages up to an id arrived, as apps do for push
    /// notifications. Returns the messages and their flags.
    pub async fn confirm_received(&self, max_id: i32) -> Result<Vec<(i32, i32)>, Error> {
        Ok(self
            .invoke(&functions::messages::ReceivedMessages { max_id })
            .await?
            .into_iter()
            .map(|enums::ReceivedNotifyMessage::ReceivedNotifyMessage(m)| (m.id, m.flags))
            .collect())
    }

    /// Who becomes a group's owner if this account, its owner, leaves.
    pub async fn future_owner_after_leaving(&self, chat: PeerId) -> Result<enums::User, Error> {
        let request = functions::messages::GetFutureChatCreatorAfterLeave {
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await
    }
}
