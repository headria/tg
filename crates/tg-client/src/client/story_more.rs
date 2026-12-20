//! More for stories: albums, the chats a story may be posted to, the
//! newest story of each chat, who reacted to or reposted a story,
//! reports, searching by hashtag or place, live streams and hiding every
//! story. Also poll statistics, file hashes, web files and suggesting a
//! contact's photo.

use tg_tl::{enums, functions, types};

use super::chat_tools::ReportResult;
use super::messages::{random_id, updates_of};
use super::stats::StatsGraph;
use super::stories::{Story, StoryPrivacy};
use super::{Client, Reaction};
use crate::peers::{CachedPeer, PeerId};
use crate::{Error, Message};

/// An album that groups a chat's stories on its profile.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryAlbum {
    pub id: i32,
    pub title: String,
    pub icon_photo: Option<enums::Photo>,
    pub icon_video: Option<enums::Document>,
}

impl StoryAlbum {
    fn from_raw(enums::StoryAlbum::StoryAlbum(raw): enums::StoryAlbum) -> Self {
        Self {
            id: raw.album_id,
            title: raw.title,
            icon_photo: raw.icon_photo,
            icon_video: raw.icon_video,
        }
    }
}

/// Changes to an album; `None` keeps a part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AlbumEdit {
    pub title: Option<String>,
    pub remove: Option<Vec<i32>>,
    pub add: Option<Vec<i32>>,
    /// All its stories, in this order.
    pub order: Option<Vec<i32>>,
}

/// The newest story of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestStory {
    /// `None` when the chat has none.
    pub max_id: Option<i32>,
    /// It is a live stream going on now.
    pub live: bool,
}

/// Something someone did with a story.
#[derive(Debug, Clone, PartialEq)]
pub enum StoryInteraction {
    Reaction {
        peer: PeerId,
        date: i32,
        reaction: Option<Reaction>,
    },
    /// Forwarded to a channel, in this message.
    Forward(Box<Message>),
    /// Reposted as a story of the chat's own.
    Repost(Box<Story>),
}

/// A page of what people did with a story.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryInteractions {
    pub total: i32,
    pub interactions: Vec<StoryInteraction>,
    pub next_offset: Option<String>,
}

/// What stories to search for.
#[derive(Debug, Clone, PartialEq)]
pub enum StorySearch {
    /// With a hashtag, or with a cashtag, in one chat's stories or in all.
    Hashtag { tag: String, chat: Option<PeerId> },
    /// At a place, or with a venue.
    Area(enums::MediaArea),
}

/// A page of stories that a search found.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundStories {
    pub total: i32,
    pub stories: Vec<Story>,
    pub next_offset: Option<String>,
}

/// A live stream posted as a story.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveStory {
    pub caption: String,
    pub entities: Vec<enums::MessageEntity>,
    pub privacy: StoryPrivacy,
    pub pinned: bool,
    pub noforwards: bool,
    /// Streams from an outside app through RTMP rather than from this one.
    pub rtmp: bool,
    pub messages_enabled: Option<bool>,
    /// Stars that viewers pay for each message.
    pub paid_messages_stars: Option<i64>,
}

/// A photo or video to give a contact, as only this account sees it, or to
/// suggest that they take.
#[derive(Debug, Clone, PartialEq)]
pub enum ContactPhoto {
    Photo(Vec<u8>),
    /// A video, starting at this second.
    Video(Vec<u8>, Option<f64>),
    /// Taken away, for a photo set by this account.
    None,
}

impl Client {
    /// A chat's story albums.
    pub async fn story_albums(&self, chat: PeerId) -> Result<Vec<StoryAlbum>, Error> {
        let request = functions::stories::GetAlbums {
            peer: self.input_peer(chat).await?,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::stories::Albums::Albums(answer) => answer.albums.into_iter().map(StoryAlbum::from_raw).collect(),
            // Only with a hash, which this doesn't send.
            enums::stories::Albums::NotModified => Vec::new(),
        })
    }

    pub async fn create_story_album(&self, chat: PeerId, title: &str, stories: &[i32]) -> Result<StoryAlbum, Error> {
        let request = functions::stories::CreateAlbum {
            peer: self.input_peer(chat).await?,
            title: title.to_owned(),
            stories: stories.to_vec(),
        };
        Ok(StoryAlbum::from_raw(self.invoke(&request).await?))
    }

    pub async fn edit_story_album(&self, chat: PeerId, album_id: i32, edit: AlbumEdit) -> Result<StoryAlbum, Error> {
        let request = functions::stories::UpdateAlbum {
            peer: self.input_peer(chat).await?,
            album_id,
            title: edit.title,
            delete_stories: edit.remove,
            add_stories: edit.add,
            order: edit.order,
        };
        Ok(StoryAlbum::from_raw(self.invoke(&request).await?))
    }

    pub async fn delete_story_album(&self, chat: PeerId, album_id: i32) -> Result<(), Error> {
        let request = functions::stories::DeleteAlbum {
            peer: self.input_peer(chat).await?,
            album_id,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Puts a chat's albums in this order.
    pub async fn reorder_story_albums(&self, chat: PeerId, order: &[i32]) -> Result<(), Error> {
        let request = functions::stories::ReorderAlbums {
            peer: self.input_peer(chat).await?,
            order: order.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The stories in an album, from `offset`.
    pub async fn album_stories(
        &self,
        chat: PeerId,
        album_id: i32,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<Story>, Error> {
        let request = functions::stories::GetAlbumStories {
            peer: self.input_peer(chat).await?,
            album_id,
            offset,
            limit,
        };
        let enums::stories::Stories::Stories(answer) = self.invoke(&request).await?;
        Ok(answer
            .stories
            .iter()
            .filter_map(|story| Story::from_raw(chat, story))
            .collect())
    }

    /// The channels that this account may post stories to.
    pub async fn chats_to_post_stories(&self) -> Result<Vec<CachedPeer>, Error> {
        let answer = self.invoke(&functions::stories::GetChatsToSend {}).await?;
        Ok(self.chats_of(answer))
    }

    /// The newest story of each chat, in the same order.
    pub async fn latest_stories(&self, chats: &[PeerId]) -> Result<Vec<LatestStory>, Error> {
        let mut id = Vec::with_capacity(chats.len());
        for chat in chats {
            id.push(self.input_peer(*chat).await?);
        }
        let request = functions::stories::GetPeerMaxIDs { id };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::RecentStory::RecentStory(story)| LatestStory {
                max_id: story.max_id,
                live: story.live,
            })
            .collect())
    }

    /// Asks for how far this account read each chat's stories; the answer
    /// comes as updates.
    pub async fn read_story_positions(&self) -> Result<Vec<enums::Update>, Error> {
        Ok(updates_of(
            &self.invoke(&functions::stories::GetAllReadPeerStories {}).await?,
        ))
    }

    /// Who reacted to one of this account's stories, forwarded or reposted
    /// it, a page at a time; with `reaction`, only those reactions.
    pub async fn story_interactions(
        &self,
        chat: PeerId,
        story_id: i32,
        reaction: Option<Reaction>,
        forwards_first: bool,
        offset: Option<&str>,
        limit: i32,
    ) -> Result<StoryInteractions, Error> {
        let request = functions::stories::GetStoryReactionsList {
            forwards_first,
            peer: self.input_peer(chat).await?,
            id: story_id,
            reaction: reaction.map(|reaction| reaction.to_raw()),
            offset: offset.map(str::to_owned),
            limit,
        };
        let enums::stories::StoryReactionsList::StoryReactionsList(answer) = self.invoke(&request).await?;
        Ok(StoryInteractions {
            total: answer.count,
            interactions: answer
                .reactions
                .iter()
                .filter_map(|reaction| match reaction {
                    enums::StoryReaction::StoryReaction(reaction) => Some(StoryInteraction::Reaction {
                        peer: PeerId::from_peer(&reaction.peer_id),
                        date: reaction.date,
                        reaction: Reaction::from_raw(&reaction.reaction),
                    }),
                    enums::StoryReaction::PublicForward(forward) => Some(StoryInteraction::Forward(Box::new(
                        Message::from(forward.message.clone()),
                    ))),
                    enums::StoryReaction::PublicRepost(repost) => {
                        Story::from_raw(PeerId::from_peer(&repost.peer_id), &repost.story)
                            .map(|story| StoryInteraction::Repost(Box::new(story)))
                    }
                })
                .collect(),
            next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
        })
    }

    /// Reports stories, as [`report`](Self::report) does messages.
    pub async fn report_stories(
        &self,
        chat: PeerId,
        ids: &[i32],
        option: &[u8],
        comment: &str,
    ) -> Result<ReportResult, Error> {
        let request = functions::stories::Report {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
            option: option.to_vec(),
            message: comment.to_owned(),
        };
        Ok(ReportResult::from_raw(self.invoke(&request).await?))
    }

    /// Public stories with a hashtag or at a place, a page at a time.
    pub async fn search_stories(&self, search: &StorySearch, offset: &str, limit: i32) -> Result<FoundStories, Error> {
        let (hashtag, area, peer) = match search {
            StorySearch::Hashtag { tag, chat } => {
                let peer = match chat {
                    Some(chat) => Some(self.input_peer(*chat).await?),
                    None => None,
                };
                (Some(tag.trim_start_matches('#').to_owned()), None, peer)
            }
            StorySearch::Area(area) => (None, Some(area.clone()), None),
        };
        let request = functions::stories::SearchPosts {
            hashtag,
            area,
            peer,
            offset: offset.to_owned(),
            limit,
        };
        let enums::stories::FoundStories::FoundStories(answer) = self.invoke(&request).await?;
        Ok(FoundStories {
            total: answer.count,
            stories: answer
                .stories
                .iter()
                .filter_map(|enums::FoundStory::FoundStory(found)| {
                    Story::from_raw(PeerId::from_peer(&found.peer), &found.story)
                })
                .collect(),
            next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
        })
    }

    /// Starts a live stream as a story of this account or a channel.
    pub async fn start_live_story(&self, chat: PeerId, live: LiveStory) -> Result<Vec<enums::Update>, Error> {
        let entities = self.input_entities(&live.entities).await?;
        let request = functions::stories::StartLive {
            pinned: live.pinned,
            noforwards: live.noforwards,
            rtmp_stream: live.rtmp,
            peer: self.input_peer(chat).await?,
            caption: (!live.caption.is_empty()).then_some(live.caption),
            entities,
            privacy_rules: self.privacy_rules(&live.privacy).await?,
            random_id: random_id(),
            messages_enabled: live.messages_enabled,
            send_paid_messages_stars: live.paid_messages_stars,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// Hides every chat's stories from the top of the chat list, or shows them.
    pub async fn hide_all_stories(&self, hidden: bool) -> Result<(), Error> {
        self.invoke(&functions::stories::ToggleAllStoriesHidden { hidden })
            .await
            .map(drop)
    }

    /// How the votes of a channel's poll went over time.
    pub async fn poll_stats(&self, chat: PeerId, message_id: i32, dark: bool) -> Result<StatsGraph, Error> {
        let request = functions::stats::GetPollStats {
            dark,
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        let (enums::stats::PollStats::PollStats(stats), _) = self.invoke_stats(&request).await?;
        Ok(StatsGraph::from_raw(&stats.votes_graph))
    }

    /// The SHA-256 hashes of a file's parts from `offset`, to check a
    /// download by: each part's offset, length and hash.
    pub async fn file_hashes(
        &self,
        location: enums::InputFileLocation,
        offset: i64,
    ) -> Result<Vec<(i64, i32, Vec<u8>)>, Error> {
        let request = functions::upload::GetFileHashes { location, offset };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::FileHash::FileHash(hash)| (hash.offset, hash.limit, hash.hash))
            .collect())
    }

    /// Part of a file that Telegram fetched from the web, such as a map
    /// tile or an album cover, from the data centre for web files (as the
    /// configuration names it) or this one.
    pub async fn web_file_part(
        &self,
        location: enums::InputWebFileLocation,
        offset: i32,
        limit: i32,
        dc_id: Option<i32>,
    ) -> Result<types::upload::WebFile, Error> {
        let request = functions::upload::GetWebFile {
            location,
            offset,
            limit,
        };
        let enums::upload::WebFile::WebFile(file) = match dc_id {
            Some(dc_id) => self.invoke_in_dc(dc_id, &request).await?,
            None => self.invoke(&request).await?,
        };
        Ok(file)
    }

    /// Sets the photo that this account sees for a contact, or with
    /// `suggest`, asks them to take it as their own. `None` once the photo
    /// was taken away.
    pub async fn set_contact_photo(
        &self,
        user: PeerId,
        photo: ContactPhoto,
        suggest: bool,
        save: bool,
    ) -> Result<Option<types::Photo>, Error> {
        let (file, video, video_start_ts) = match photo {
            ContactPhoto::Photo(data) => (Some(self.upload_bytes("photo.jpg", data).await?), None, None),
            ContactPhoto::Video(data, start) => (None, Some(self.upload_bytes("video.mp4", data).await?), start),
            ContactPhoto::None => (None, None, None),
        };
        let request = functions::photos::UploadContactProfilePhoto {
            suggest,
            save,
            user_id: self.input_user(user).await?,
            file,
            video,
            video_start_ts,
            video_emoji_markup: None,
        };
        let enums::photos::Photo::Photo(answer) = self.invoke(&request).await?;
        Ok(match answer.photo {
            enums::Photo::Photo(photo) => Some(photo),
            enums::Photo::Empty(_) => None,
        })
    }
}
