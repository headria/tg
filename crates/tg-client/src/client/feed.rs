//! The newsfeed: posts from the channels this account follows, page by
//! page, and the recommended posts of "For You".

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::ai_tools::Formatted;
use super::sponsored::SponsoredMessages;
use super::{Client, Message};
use crate::peers::PeerId;
use crate::Error;

/// Where a post stands in the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeedPosition {
    pub date: i32,
    pub chat: PeerId,
    pub message_id: i32,
}

impl FeedPosition {
    pub fn of(message: &Message) -> Option<Self> {
        Some(Self {
            date: message.date(),
            chat: message.chat()?,
            message_id: message.id(),
        })
    }

    pub fn from_raw(position: &enums::FeedPosition) -> Self {
        let enums::FeedPosition::FeedPosition(position) = position;
        Self {
            date: position.date,
            chat: PeerId::from_peer(&position.peer),
            message_id: position.id,
        }
    }

    pub fn to_raw(self) -> enums::FeedPosition {
        types::FeedPosition {
            date: self.date,
            peer: self.chat.to_peer(),
            id: self.message_id,
        }
        .into()
    }
}

/// How the feed is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedSettings {
    /// Leaves out archived channels.
    pub exclude_archive: bool,
    /// Opens on the channels this account follows rather than on "For You".
    pub open_added: bool,
    pub expanded_view: bool,
    /// The chat folders whose channels it shows.
    pub folders: Vec<i32>,
    /// "For You" posts are translated to this language, but not from these.
    pub translate_to: Option<String>,
    pub do_not_translate: Vec<String>,
}

impl FeedSettings {
    pub fn from_raw(settings: &enums::FeedSettings) -> Self {
        let enums::FeedSettings::FeedSettings(settings) = settings;
        Self {
            exclude_archive: settings.exclude_archive,
            open_added: settings.open_added,
            expanded_view: settings.expanded_view,
            folders: settings.filter_ids.clone(),
            translate_to: settings.for_you_translate_to_lang.clone(),
            do_not_translate: settings.for_you_do_not_translate_langs.clone().unwrap_or_default(),
        }
    }
}

/// One thing in "For You".
#[derive(Debug, Clone, PartialEq)]
pub enum FeedItem {
    Post(Box<Message>),
    /// An album, or posts that go together.
    Group(Vec<Message>),
    /// A place to pick topics of interest: see [`Client::set_interest_categories`].
    InterestCategories,
}

/// Recommended posts.
#[derive(Debug, Clone, PartialEq)]
pub struct ForYou {
    pub items: Vec<FeedItem>,
    /// For reporting what was done with them.
    pub recommendation_id: Option<i64>,
}

/// A topic that "For You" can favour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterestCategory {
    pub id: i32,
    pub title: String,
    pub emoji: Option<String>,
    pub emoji_document_id: Option<i64>,
    pub selected: bool,
}

/// A channel kept out of the feed, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HiddenChannel {
    pub chat: PeerId,
    pub hidden_at: i32,
}

impl Client {
    /// The newsfeed's posts, newest first, from the channels of a chat
    /// folder, by its id, or with 0, of all.
    pub fn newsfeed(&self, folder_id: i32) -> FeedIter {
        FeedIter {
            client: self.clone(),
            folder_id,
            offset: None,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
            settings: None,
            read_max: None,
        }
    }

    /// Marks the feed read up to a post.
    pub async fn read_newsfeed(&self, folder_id: i32, up_to: FeedPosition) -> Result<(), Error> {
        let request = functions::feed::ReadFeed {
            filter_id: folder_id,
            max_position: up_to.to_raw(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Posts recommended to this account, or with `query`, about something.
    /// `refresh` asks for new ones rather than those shown before.
    pub async fn for_you(&self, query: Option<&str>, limit: i32, refresh: bool) -> Result<ForYou, Error> {
        let request = functions::feed::GetForYou {
            refresh,
            query: query.map(str::to_owned),
            limit,
        };
        let enums::feed::ForYouFeed::ForYouFeed(answer) = self.invoke(&request).await?;
        Ok(ForYou {
            items: answer
                .items
                .into_iter()
                .map(|item| match item {
                    enums::FeedItem::Message(item) => FeedItem::Post(Box::new(Message::from(item.message))),
                    enums::FeedItem::MessageGroup(group) => {
                        FeedItem::Group(group.messages.into_iter().map(Message::from).collect())
                    }
                    enums::FeedItem::InterestCategories => FeedItem::InterestCategories,
                })
                .collect(),
            recommendation_id: answer.recommendation_id,
        })
    }

    /// The topics "For You" can favour, those picked marked.
    pub async fn interest_categories(&self) -> Result<Vec<InterestCategory>, Error> {
        let request = functions::feed::GetInterestCategories { hash: 0 };
        let enums::feed::InterestCategories::InterestCategories(answer) = self.invoke(&request).await? else {
            // Only with a hash, which this doesn't send.
            return Ok(Vec::new());
        };
        Ok(answer
            .categories
            .into_iter()
            .map(
                |enums::feed::InterestCategory::InterestCategory(category)| InterestCategory {
                    selected: answer.selected.contains(&category.id),
                    id: category.id,
                    title: category.title,
                    emoji: category.emoji,
                    emoji_document_id: category.emoji_document_id,
                },
            )
            .collect())
    }

    /// Picks the topics "For You" favours.
    pub async fn set_interest_categories(&self, ids: &[i32]) -> Result<(), Error> {
        let request = functions::feed::SetInterestCategories {
            category_ids: ids.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Says that this account likes a post in the feed, or with `false`, doesn't.
    pub async fn rate_feed_post(&self, chat: PeerId, message_id: i32, liked: bool) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        if liked {
            let request = functions::feed::LikePost {
                peer,
                msg_id: message_id,
            };
            self.invoke(&request).await.map(drop)
        } else {
            let request = functions::feed::DislikePost {
                peer,
                msg_id: message_id,
            };
            self.invoke(&request).await.map(drop)
        }
    }

    /// The ads to show in the feed, or in "For You".
    pub async fn feed_sponsored_messages(&self, for_you: bool) -> Result<SponsoredMessages, Error> {
        let request = functions::feed::GetSponsoredMessages { for_you };
        Ok(SponsoredMessages::from_raw(self.invoke(&request).await?))
    }

    /// Reports what was done with posts in the feed, as apps do for
    /// recommendations.
    pub async fn report_feed_events(&self, events: Vec<enums::InputFeedEvent>) -> Result<(), Error> {
        self.invoke(&functions::messages::ReportFeedEvents { events })
            .await
            .map(drop)
    }

    /// How the feed is shown.
    pub async fn feed_settings(&self) -> Result<FeedSettings, Error> {
        Ok(FeedSettings::from_raw(
            &self.invoke(&functions::feed::GetSettings {}).await?,
        ))
    }

    /// Opens the feed on followed channels, or with `false`, on "For You".
    pub async fn set_feed_opens_on_added(&self, open_added: bool) -> Result<FeedSettings, Error> {
        let request = functions::feed::SetSelectedTab { open_added };
        Ok(FeedSettings::from_raw(&self.invoke(&request).await?))
    }

    /// Shows posts in full rather than cut short.
    pub async fn set_feed_expanded(&self, expanded: bool) -> Result<FeedSettings, Error> {
        let request = functions::feed::SetExpandedView {
            expanded_view: expanded,
        };
        Ok(FeedSettings::from_raw(&self.invoke(&request).await?))
    }

    /// Translates "For You" posts to a language, but not from these; `None`
    /// stops translating.
    pub async fn set_for_you_translation(
        &self,
        to_lang: Option<&str>,
        do_not_translate: &[&str],
    ) -> Result<FeedSettings, Error> {
        let request = functions::feed::SetForYouSettings {
            translate_to_lang: to_lang.map(str::to_owned),
            do_not_translate_langs: Some(do_not_translate.iter().map(|lang| (*lang).to_owned()).collect()),
        };
        Ok(FeedSettings::from_raw(&self.invoke(&request).await?))
    }

    /// Feed posts, by chat and message id, translated to a language.
    pub async fn translate_feed_posts(&self, posts: &[(PeerId, i32)], to_lang: &str) -> Result<Vec<Formatted>, Error> {
        let mut input = Vec::with_capacity(posts.len());
        for &(chat, msg_id) in posts {
            input.push(
                types::InputFeedPost {
                    peer: self.input_peer(chat).await?,
                    msg_id,
                }
                .into(),
            );
        }
        let request = functions::feed::TranslatePosts {
            posts: input,
            to_lang: to_lang.to_owned(),
        };
        let enums::messages::TranslatedText::TranslateResult(answer) = self.invoke(&request).await?;
        Ok(answer
            .result
            .into_iter()
            .map(|enums::TextWithEntities::TextWithEntities(text)| (text.text, text.entities))
            .collect())
    }

    /// The channels kept out of the feed, or with `query`, those whose
    /// names match.
    pub fn hidden_feed_channels(&self, query: Option<&str>) -> HiddenChannelIter {
        HiddenChannelIter {
            client: self.clone(),
            query: query.map(str::to_owned),
            offset: String::new(),
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Keeps a channel out of the feed, or with `false`, lets it back in.
    pub async fn set_feed_channel_hidden(&self, channel: PeerId, hidden: bool) -> Result<(), Error> {
        let request = functions::feed::SetChannelHidden {
            channel: self.input_channel(channel)?,
            hidden,
        };
        self.invoke(&request).await.map(drop)
    }
}

/// How many posts or channels one request lists at most.
const BATCH: usize = 100;

/// The newsfeed's posts, page by page. See [`Client::newsfeed`].
pub struct FeedIter {
    client: Client,
    folder_id: i32,
    offset: Option<FeedPosition>,
    remaining: Option<usize>,
    buffer: VecDeque<Message>,
    done: bool,
    settings: Option<FeedSettings>,
    read_max: Option<FeedPosition>,
}

impl FeedIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    /// Starts with the posts older than this one.
    pub fn offset(mut self, position: FeedPosition) -> Self {
        self.offset = Some(position);
        self
    }

    /// How the feed is shown, once a page was read.
    pub fn settings(&self) -> Option<&FeedSettings> {
        self.settings.as_ref()
    }

    /// The newest post read, once a page was read and if the answer said.
    pub fn read_max_position(&self) -> Option<FeedPosition> {
        self.read_max
    }

    pub async fn next(&mut self) -> Result<Option<Message>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let post = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&post, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(post)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::feed::GetFeed {
            offset_to_max_read: false,
            filter_id: self.folder_id,
            settings: None,
            offset_position: self.offset.map(FeedPosition::to_raw),
            add_offset: 0,
            limit: limit as i32,
            max_position: None,
            min_position: None,
            hash: 0,
        };
        let page = match self.client.invoke(&request).await? {
            enums::feed::FeedMessages::FeedMessages(page) => page,
            enums::feed::FeedMessages::NotModified(page) => {
                self.settings = Some(FeedSettings::from_raw(&page.settings));
                self.done = true;
                return Ok(());
            }
        };
        self.settings = Some(FeedSettings::from_raw(&page.settings));
        if let Some(read) = &page.read_max_position {
            self.read_max = Some(FeedPosition::from_raw(read));
        }
        let posts: Vec<Message> = page
            .messages
            .into_iter()
            .filter(|message| !matches!(message, enums::Message::Empty(_)))
            .map(Message::from)
            .collect();
        let next = posts.last().and_then(FeedPosition::of);
        // A page that doesn't move on would come again forever.
        self.done = page_done(posts.len(), limit, next, self.offset);
        self.offset = next.or(self.offset);
        self.buffer.extend(posts);
        Ok(())
    }
}

fn page_done(count: usize, limit: usize, next: Option<FeedPosition>, offset: Option<FeedPosition>) -> bool {
    count < limit || next.is_none() || next == offset
}

/// The channels kept out of the feed, page by page. See
/// [`Client::hidden_feed_channels`].
pub struct HiddenChannelIter {
    client: Client,
    query: Option<String>,
    offset: String,
    buffer: VecDeque<HiddenChannel>,
    done: bool,
}

impl HiddenChannelIter {
    pub async fn next(&mut self) -> Result<Option<HiddenChannel>, Error> {
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        Ok(self.buffer.pop_front())
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let request = functions::feed::GetHiddenChannels {
            query: self.query.clone(),
            offset: self.offset.clone(),
            limit: BATCH as i32,
        };
        let enums::feed::HiddenChannels::HiddenChannels(page) = self.client.invoke(&request).await?;
        if page.next_offset.is_empty() || page.items.is_empty() {
            self.done = true;
        } else {
            self.offset = page.next_offset;
        }
        self.buffer.extend(page.items.iter().map(|item| {
            let enums::feed::HiddenChannel::HiddenChannel(item) = item;
            HiddenChannel {
                chat: PeerId::from_peer(&item.peer),
                hidden_at: item.hidden_at,
            }
        }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_that_does_not_move_on_ends_the_feed() {
        let at = |id| {
            Some(FeedPosition {
                date: 5,
                chat: PeerId::Channel(1),
                message_id: id,
            })
        };
        assert!(!page_done(100, 100, at(4), at(9)));
        assert!(page_done(100, 100, at(4), at(4)));
        assert!(page_done(99, 100, at(4), at(9)));
        assert!(page_done(100, 100, None, at(9)));
        assert!(!page_done(100, 100, at(4), None));
    }
}
