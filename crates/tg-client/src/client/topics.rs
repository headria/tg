//! Forum topics: the threads of a supergroup that has them turned on.

use std::collections::{HashSet, VecDeque};

use tg_tl::{enums, functions, types};

use super::messages::{random_id, updates_of};
use super::{Client, Message};
use crate::peers::PeerId;
use crate::Error;

/// How many topics one request lists.
const PAGE: usize = 100;

/// A forum topic. Its id is the id of the message that started it, which
/// messages in it reply to; the General topic is 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Topic {
    pub id: i32,
    pub title: String,
    /// The colour of its icon, as RGB.
    pub icon_color: i32,
    /// The custom emoji of its icon, by document id.
    pub icon_emoji_id: Option<i64>,
    pub closed: bool,
    pub pinned: bool,
    /// Hidden from the list: only the General topic can be.
    pub hidden: bool,
    /// Who started it.
    pub creator: PeerId,
    /// When it was started.
    pub date: i32,
    /// The last message in it.
    pub top_message: i32,
    pub unread_count: i32,
    pub raw: types::ForumTopic,
}

impl Topic {
    /// `None` for a topic that was deleted.
    pub fn from_raw(topic: &enums::ForumTopic) -> Option<Self> {
        let enums::ForumTopic::ForumTopic(raw) = topic else {
            return None;
        };
        Some(Self {
            id: raw.id,
            title: raw.title.clone(),
            icon_color: raw.icon_color,
            icon_emoji_id: raw.icon_emoji_id,
            closed: raw.closed,
            pinned: raw.pinned,
            hidden: raw.hidden,
            creator: PeerId::from_peer(&raw.from_id),
            date: raw.date,
            top_message: raw.top_message,
            unread_count: raw.unread_count,
            raw: raw.clone(),
        })
    }
}

/// What to change about a topic, for [`Client::edit_topic`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TopicEdit {
    pub title: Option<String>,
    /// A custom emoji for its icon, by document id; 0 for none.
    pub icon_emoji_id: Option<i64>,
    pub closed: Option<bool>,
    /// Only for the General topic.
    pub hidden: Option<bool>,
}

impl TopicEdit {
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn icon_emoji(mut self, document_id: i64) -> Self {
        self.icon_emoji_id = Some(document_id);
        self
    }

    pub fn closed(mut self, closed: bool) -> Self {
        self.closed = Some(closed);
        self
    }

    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = Some(hidden);
        self
    }
}

/// A forum's topics, newest activity first, fetched a page at a time.
/// From [`Client::topics`].
pub struct TopicIter {
    client: Client,
    chat: PeerId,
    query: Option<String>,
    limit: Option<usize>,
    buffer: VecDeque<Topic>,
    seen: HashSet<i32>,
    offset_date: i32,
    offset_id: i32,
    offset_topic: i32,
    yielded: usize,
    total: Option<usize>,
    done: bool,
}

impl TopicIter {
    /// At most this many.
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Only topics whose title has this text.
    pub fn search(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    /// How many topics the forum has, once the first page is in.
    pub fn total(&self) -> Option<usize> {
        self.total
    }

    pub async fn next(&mut self) -> Result<Option<Topic>, Error> {
        if self.limit.is_some_and(|limit| self.yielded >= limit) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fill().await?;
        }
        let topic = self.buffer.pop_front();
        if topic.is_some() {
            self.yielded += 1;
        }
        Ok(topic)
    }

    async fn fill(&mut self) -> Result<(), Error> {
        let request = functions::messages::GetForumTopics {
            peer: self.client.input_peer(self.chat).await?,
            q: self.query.clone(),
            icon_emoji_id: None,
            closed: None,
            offset_date: self.offset_date,
            offset_id: self.offset_id,
            offset_topic: self.offset_topic,
            limit: PAGE as i32,
        };
        let enums::messages::ForumTopics::ForumTopics(page) = self.client.invoke(&request).await?;
        self.total = Some(page.count.max(0) as usize);
        let fetched = page.topics.len();
        let mut new = 0;
        for topic in page.topics.iter().filter_map(Topic::from_raw) {
            if self.seen.insert(topic.id) {
                new += 1;
                self.buffer.push_back(topic);
            }
        }
        // The next page starts after the last topic of this one, by its last message.
        match page.topics.iter().rev().find_map(Topic::from_raw) {
            Some(last) => {
                self.offset_topic = last.id;
                self.offset_id = last.top_message;
                self.offset_date = page
                    .messages
                    .iter()
                    .map(|message| Message::from(message.clone()))
                    .find(|message| message.id() == last.top_message)
                    .map_or(last.date, |message| message.date());
            }
            None => self.done = true,
        }
        self.done |= fetched < PAGE || new == 0 || self.seen.len() >= page.count.max(0) as usize;
        Ok(())
    }
}

impl Client {
    /// A forum's topics.
    pub fn topics(&self, chat: PeerId) -> TopicIter {
        TopicIter {
            client: self.clone(),
            chat,
            query: None,
            limit: None,
            buffer: VecDeque::new(),
            seen: HashSet::new(),
            offset_date: 0,
            offset_id: 0,
            offset_topic: 0,
            yielded: 0,
            total: None,
            done: false,
        }
    }

    /// Topics by id, in that order; `None` for one that doesn't exist.
    pub async fn get_topics(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<Option<Topic>>, Error> {
        let request = functions::messages::GetForumTopicsByID {
            peer: self.input_peer(chat).await?,
            topics: ids.to_vec(),
        };
        let enums::messages::ForumTopics::ForumTopics(page) = self.invoke(&request).await?;
        let topics: Vec<Topic> = page.topics.iter().filter_map(Topic::from_raw).collect();
        Ok(ids
            .iter()
            .map(|id| topics.iter().find(|topic| topic.id == *id).cloned())
            .collect())
    }

    /// Starts a topic in a forum, and returns its id. `icon_color` is one
    /// of the colours Telegram offers, such as `0x6FB9F0`.
    pub async fn create_topic(
        &self,
        chat: PeerId,
        title: &str,
        icon_color: Option<i32>,
        icon_emoji_id: Option<i64>,
    ) -> Result<i32, Error> {
        let request = functions::messages::CreateForumTopic {
            title_missing: false,
            peer: self.input_peer(chat).await?,
            title: title.to_owned(),
            icon_color,
            icon_emoji_id,
            random_id: random_id(),
            send_as: None,
        };
        let updates = self.invoke(&request).await?;
        updates_of(&updates)
            .into_iter()
            .find_map(|update| {
                let message = match update {
                    enums::Update::NewChannelMessage(update) => update.message,
                    enums::Update::NewMessage(update) => update.message,
                    _ => return None,
                };
                let message = Message::from(message);
                matches!(message.action(), Some(enums::MessageAction::TopicCreate(_))).then(|| message.id())
            })
            .ok_or(Error::Unexpected("the new topic is not in the answer"))
    }

    /// Changes a topic's title or icon, or closes, reopens or hides it.
    pub async fn edit_topic(&self, chat: PeerId, topic_id: i32, edit: TopicEdit) -> Result<(), Error> {
        let request = functions::messages::EditForumTopic {
            peer: self.input_peer(chat).await?,
            topic_id,
            title: edit.title,
            icon_emoji_id: edit.icon_emoji_id,
            closed: edit.closed,
            hidden: edit.hidden,
        };
        match self.invoke(&request).await {
            Ok(_) => Ok(()),
            Err(Error::Rpc(error)) if error.is("TOPIC_NOT_MODIFIED") => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Pins a topic to the top of the list, or unpins it.
    pub async fn pin_topic(&self, chat: PeerId, topic_id: i32, pinned: bool) -> Result<(), Error> {
        let request = functions::messages::UpdatePinnedForumTopic {
            peer: self.input_peer(chat).await?,
            topic_id,
            pinned,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes a topic and every message in it.
    pub async fn delete_topic(&self, chat: PeerId, topic_id: i32) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        loop {
            let request = functions::messages::DeleteTopicHistory {
                peer: peer.clone(),
                top_msg_id: topic_id,
            };
            let enums::messages::AffectedHistory::AffectedHistory(affected) = self.invoke(&request).await?;
            // The server deletes a part at a time, until nothing is left.
            if affected.offset <= 0 {
                return Ok(());
            }
        }
    }

    /// Turns topics on or off in a supergroup.
    pub async fn set_forum(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleForum {
            channel: self.input_channel(chat)?,
            enabled,
            tabs: false,
            sidebar: false,
        };
        match self.invoke(&request).await {
            Ok(_) => Ok(()),
            Err(Error::Rpc(error)) if error.is("CHAT_NOT_MODIFIED") => Ok(()),
            Err(error) => Err(error),
        }
    }
}
