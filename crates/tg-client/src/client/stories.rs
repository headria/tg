//! Stories: photos and videos that a user or channel posts for a day or
//! two, seen by the people its privacy settings let in.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::messages::{random_id, updates_of};
use super::{Client, FileLocation};
use crate::peers::PeerId;
use crate::{text, Error, PrivacyRule};

/// How many stories one request lists at most.
const BATCH: usize = 100;

/// A story.
#[derive(Debug, Clone, PartialEq)]
pub struct Story {
    /// Who posted it: a user, or a channel.
    pub chat: PeerId,
    pub id: i32,
    /// When it was posted, and when it goes, in seconds since 1970.
    pub date: i32,
    pub expire_date: i32,
    /// Who posted it for the channel, when the channel shows that.
    pub from: Option<PeerId>,
    pub caption: String,
    pub entities: Vec<enums::MessageEntity>,
    /// `None` when Telegram only said that the story is there: see
    /// [`skipped`](Self::skipped).
    pub media: Option<enums::MessageMedia>,
    /// Only its id and dates came; [`Client::stories_by_id`] gives the rest.
    pub skipped: bool,
    /// Kept on the profile after it expires.
    pub pinned: bool,
    /// Who may see it, as its author set it.
    pub public: bool,
    pub contacts: bool,
    pub close_friends: bool,
    pub selected_contacts: bool,
    /// Can't be forwarded or saved.
    pub noforwards: bool,
    pub edited: bool,
    /// Posted by this account.
    pub out: bool,
    pub views: Option<i32>,
    pub forwards: Option<i32>,
    pub reactions: Option<i32>,
    /// Its privacy rules, which only its author sees.
    pub privacy: Vec<PrivacyRule>,
}

impl Story {
    /// `None` for a story that was deleted.
    pub fn from_raw(chat: PeerId, story: &enums::StoryItem) -> Option<Self> {
        match story {
            enums::StoryItem::Deleted(_) => None,
            enums::StoryItem::Skipped(story) => Some(Self {
                chat,
                id: story.id,
                date: story.date,
                expire_date: story.expire_date,
                from: None,
                caption: String::new(),
                entities: Vec::new(),
                media: None,
                skipped: true,
                pinned: false,
                public: false,
                contacts: false,
                close_friends: story.close_friends,
                selected_contacts: false,
                noforwards: false,
                edited: false,
                out: false,
                views: None,
                forwards: None,
                reactions: None,
                privacy: Vec::new(),
            }),
            enums::StoryItem::StoryItem(story) => {
                let views = story.views.as_ref().map(|enums::StoryViews::StoryViews(views)| views);
                Some(Self {
                    chat,
                    id: story.id,
                    date: story.date,
                    expire_date: story.expire_date,
                    from: story.from_id.as_ref().map(PeerId::from_peer),
                    caption: story.caption.clone().unwrap_or_default(),
                    entities: story.entities.clone().unwrap_or_default(),
                    media: Some((*story.media).clone()),
                    skipped: false,
                    pinned: story.pinned,
                    public: story.public,
                    contacts: story.contacts,
                    close_friends: story.close_friends,
                    selected_contacts: story.selected_contacts,
                    noforwards: story.noforwards,
                    edited: story.edited,
                    out: story.out,
                    views: views.map(|views| views.views_count),
                    forwards: views.and_then(|views| views.forwards_count),
                    reactions: views.and_then(|views| views.reactions_count),
                    privacy: story.privacy.iter().flatten().map(PrivacyRule::from_raw).collect(),
                })
            }
        }
    }

    /// The caption with its formatting, as HTML.
    pub fn html(&self) -> String {
        text::to_html(&self.caption, &self.entities)
    }

    /// The caption with its formatting, as Markdown.
    pub fn markdown(&self) -> String {
        text::to_markdown(&self.caption, &self.entities)
    }

    /// The photo or video, to download.
    pub fn file(&self) -> Option<FileLocation> {
        FileLocation::media(self.media.as_ref()?)
    }

    /// The Bot API's `file_id` of the photo or video.
    pub fn file_id(&self) -> Option<crate::file_id::FileId> {
        crate::file_id::FileId::media(self.media.as_ref()?)
    }
}

/// A user's or channel's stories that are up now.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatStories {
    pub chat: PeerId,
    /// The newest of them that this account has seen.
    pub max_read_id: Option<i32>,
    pub stories: Vec<Story>,
}

impl ChatStories {
    pub fn from_raw(stories: &enums::PeerStories) -> Self {
        let enums::PeerStories::PeerStories(stories) = stories;
        let chat = PeerId::from_peer(&stories.peer);
        Self {
            chat,
            max_read_id: stories.max_read_id,
            stories: stories
                .stories
                .iter()
                .filter_map(|story| Story::from_raw(chat, story))
                .collect(),
        }
    }

    /// Some of them are not seen yet.
    pub fn unread(&self) -> bool {
        let read = self.max_read_id.unwrap_or(0);
        self.stories.iter().any(|story| story.id > read)
    }
}

/// The stories up now of everyone this account follows. See
/// [`Client::all_stories`].
#[derive(Debug, Clone, PartialEq)]
pub struct StoryFeed {
    pub chats: Vec<ChatStories>,
    /// How many chats have stories up, in all.
    pub count: i32,
    /// More chats come with [`Client::more_stories`].
    pub has_more: bool,
    /// Where this page ends, to ask for the next one or for what changed.
    pub state: String,
    /// The feed of hidden (archived) chats, rather than the main one.
    pub hidden: bool,
}

/// Who may see a story.
#[derive(Debug, Clone, PartialEq)]
pub enum StoryPrivacy {
    /// Everyone, but these people.
    Everyone { except: Vec<PeerId> },
    /// The account's contacts, but these.
    Contacts { except: Vec<PeerId> },
    /// The account's list of close friends.
    CloseFriends,
    /// Only these people.
    Selected(Vec<PeerId>),
    /// These rules, as for the account's other privacy settings.
    Rules(Vec<PrivacyRule>),
}

impl StoryPrivacy {
    /// Everyone, without exceptions.
    pub fn everyone() -> Self {
        Self::Everyone { except: Vec::new() }
    }

    /// All the account's contacts.
    pub fn contacts() -> Self {
        Self::Contacts { except: Vec::new() }
    }

    /// As privacy rules.
    pub fn rules(&self) -> Vec<PrivacyRule> {
        let (allow, except) = match self {
            Self::Rules(rules) => return rules.clone(),
            Self::CloseFriends => return vec![PrivacyRule::AllowCloseFriends],
            Self::Selected(users) => return vec![PrivacyRule::AllowUsers(users.clone())],
            Self::Everyone { except } => (PrivacyRule::AllowAll, except),
            Self::Contacts { except } => (PrivacyRule::AllowContacts, except),
        };
        let mut rules = Vec::with_capacity(2);
        if !except.is_empty() {
            rules.push(PrivacyRule::DisallowUsers(except.clone()));
        }
        rules.push(allow);
        rules
    }
}

/// A story to post: a photo or video, with a caption.
#[derive(Debug, Clone, PartialEq)]
pub struct NewStory {
    pub media: enums::InputMedia,
    pub caption: String,
    pub entities: Vec<enums::MessageEntity>,
    pub privacy: StoryPrivacy,
    /// How long it stays up, in seconds: 6, 12, 24 or 48 hours. Telegram
    /// takes a day when this is `None`; Premium accounts may pick others.
    pub period: Option<i32>,
    /// Kept on the profile after it expires.
    pub pinned: bool,
    /// Can't be forwarded or saved.
    pub noforwards: bool,
}

impl NewStory {
    /// Any photo or video, uploaded or already on Telegram. It is seen by
    /// everyone unless [`privacy`](Self::privacy) says otherwise.
    pub fn media(media: impl Into<enums::InputMedia>) -> Self {
        Self {
            media: media.into(),
            caption: String::new(),
            entities: Vec::new(),
            privacy: StoryPrivacy::everyone(),
            period: None,
            pinned: false,
            noforwards: false,
        }
    }

    /// An uploaded photo.
    pub fn photo(file: enums::InputFile) -> Self {
        Self::media(types::InputMediaUploadedPhoto {
            spoiler: false,
            live_photo: false,
            file,
            stickers: None,
            ttl_seconds: None,
            video: None,
        })
    }

    /// An uploaded MP4 video, of this many seconds and pixels.
    pub fn video(file: enums::InputFile, duration: f64, width: i32, height: i32) -> Self {
        Self::media(types::InputMediaUploadedDocument {
            nosound_video: false,
            force_file: false,
            spoiler: false,
            file,
            thumb: None,
            mime_type: "video/mp4".to_owned(),
            attributes: vec![types::DocumentAttributeVideo {
                round_message: false,
                supports_streaming: true,
                nosound: false,
                duration,
                w: width,
                h: height,
                preload_prefix_size: None,
                video_start_ts: None,
                video_codec: None,
            }
            .into()],
            stickers: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        })
    }

    /// A caption without formatting.
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = caption.into();
        self.entities.clear();
        self
    }

    /// A caption formatted with HTML.
    pub fn html(mut self, html: &str) -> Self {
        (self.caption, self.entities) = text::parse_html(html);
        self
    }

    /// A caption formatted with Markdown.
    pub fn markdown(mut self, markdown: &str) -> Self {
        (self.caption, self.entities) = text::parse_markdown(markdown);
        self
    }

    pub fn privacy(mut self, privacy: StoryPrivacy) -> Self {
        self.privacy = privacy;
        self
    }

    /// How long it stays up, in seconds.
    pub fn period(mut self, seconds: i32) -> Self {
        self.period = Some(seconds);
        self
    }

    /// Kept on the profile after it expires.
    pub fn pinned(mut self) -> Self {
        self.pinned = true;
        self
    }

    /// Can't be forwarded or saved.
    pub fn noforwards(mut self) -> Self {
        self.noforwards = true;
        self
    }
}

/// What to change in a story. Left `None`, a part stays as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoryEdit {
    pub media: Option<enums::InputMedia>,
    /// The new caption and its formatting.
    pub caption: Option<(String, Vec<enums::MessageEntity>)>,
    pub privacy: Option<StoryPrivacy>,
}

impl StoryEdit {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn media(mut self, media: impl Into<enums::InputMedia>) -> Self {
        self.media = Some(media.into());
        self
    }

    /// A caption without formatting; empty to remove it.
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some((caption.into(), Vec::new()));
        self
    }

    pub fn html(mut self, html: &str) -> Self {
        self.caption = Some(text::parse_html(html));
        self
    }

    pub fn markdown(mut self, markdown: &str) -> Self {
        self.caption = Some(text::parse_markdown(markdown));
        self
    }

    pub fn privacy(mut self, privacy: StoryPrivacy) -> Self {
        self.privacy = Some(privacy);
        self
    }
}

/// The story that an answer posted or changed.
fn story_in(updates: &[enums::Update], random_id: Option<i64>, id: Option<i32>) -> Option<Story> {
    let id = id.or_else(|| {
        updates.iter().find_map(|update| match update {
            enums::Update::StoryID(update) if Some(update.random_id) == random_id => Some(update.id),
            _ => None,
        })
    })?;
    updates.iter().find_map(|update| match update {
        enums::Update::Story(update) => {
            Story::from_raw(PeerId::from_peer(&update.peer), &update.story).filter(|story| story.id == id)
        }
        _ => None,
    })
}

impl Client {
    pub(super) async fn privacy_rules(&self, privacy: &StoryPrivacy) -> Result<Vec<enums::InputPrivacyRule>, Error> {
        let mut input = Vec::new();
        for rule in privacy.rules() {
            input.push(self.input_privacy_rule(&rule).await?);
        }
        Ok(input)
    }

    /// Posts a story, as this account or as a channel it may post in.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, me: tg_client::PeerId, file: tg_tl::enums::InputFile) -> Result<(), tg_client::Error> {
    /// use tg_client::{NewStory, StoryPrivacy};
    ///
    /// let story = NewStory::photo(file).caption("hello").privacy(StoryPrivacy::contacts());
    /// client.send_story(me, story).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn send_story(&self, chat: PeerId, story: NewStory) -> Result<Story, Error> {
        let random_id = random_id();
        let request = functions::stories::SendStory {
            pinned: story.pinned,
            noforwards: story.noforwards,
            fwd_modified: false,
            peer: self.input_peer(chat).await?,
            media: story.media,
            media_areas: None,
            caption: (!story.caption.is_empty()).then_some(story.caption),
            entities: self.input_entities(&story.entities).await?,
            privacy_rules: self.privacy_rules(&story.privacy).await?,
            random_id,
            period: story.period,
            fwd_from_id: None,
            fwd_from_story: None,
            albums: None,
            music: None,
        };
        let updates = self.invoke(&request).await?;
        story_in(&updates_of(&updates), Some(random_id), None).ok_or(Error::Unexpected("the answer holds no story"))
    }

    /// Changes a story's media, caption or privacy.
    pub async fn edit_story(&self, chat: PeerId, id: i32, edit: StoryEdit) -> Result<Story, Error> {
        let privacy_rules = match &edit.privacy {
            Some(privacy) => Some(self.privacy_rules(privacy).await?),
            None => None,
        };
        let (caption, entities) = match edit.caption {
            Some((caption, entities)) => (
                Some(caption),
                Some(self.input_entities(&entities).await?.unwrap_or_default()),
            ),
            None => (None, None),
        };
        let request = functions::stories::EditStory {
            peer: self.input_peer(chat).await?,
            id,
            media: edit.media,
            media_areas: None,
            caption,
            entities,
            privacy_rules,
            music: None,
        };
        let updates = self.invoke(&request).await?;
        story_in(&updates_of(&updates), None, Some(id)).ok_or(Error::Unexpected("the answer holds no story"))
    }

    /// Deletes stories, and returns the ids of those that were.
    pub async fn delete_stories(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<i32>, Error> {
        let request = functions::stories::DeleteStories {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        self.invoke(&request).await
    }

    /// A user's or channel's stories that are up now.
    pub async fn stories(&self, chat: PeerId) -> Result<ChatStories, Error> {
        let request = functions::stories::GetPeerStories {
            peer: self.input_peer(chat).await?,
        };
        let enums::stories::PeerStories::PeerStories(answer) = self.invoke(&request).await?;
        Ok(ChatStories::from_raw(&answer.stories))
    }

    /// Stories by id, up or not. Those that are gone are left out.
    pub async fn stories_by_id(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<Story>, Error> {
        let request = functions::stories::GetStoriesByID {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        let enums::stories::Stories::Stories(answer) = self.invoke(&request).await?;
        Ok(answer
            .stories
            .iter()
            .filter_map(|story| Story::from_raw(chat, story))
            .collect())
    }

    /// The stories kept on a profile, newest first.
    pub fn pinned_stories(&self, chat: PeerId) -> StoryIter {
        StoryIter::new(self, chat, false)
    }

    /// All the stories that this account, or a channel it may post in, has
    /// posted, newest first.
    pub fn archived_stories(&self, chat: PeerId) -> StoryIter {
        StoryIter::new(self, chat, true)
    }

    /// Keeps stories on the profile after they expire, or stops. Returns
    /// the ids of those that changed.
    pub async fn pin_stories(&self, chat: PeerId, ids: &[i32], pinned: bool) -> Result<Vec<i32>, Error> {
        let request = functions::stories::TogglePinned {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
            pinned,
        };
        self.invoke(&request).await
    }

    /// Shows these pinned stories first on the profile, in this order; no
    /// ids to show none first.
    pub async fn pin_stories_to_top(&self, chat: PeerId, ids: &[i32]) -> Result<(), Error> {
        let request = functions::stories::TogglePinnedToTop {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Marks a chat's stories as seen, up to this one. Returns the ids of
    /// those that were not seen before.
    pub async fn read_stories(&self, chat: PeerId, max_id: i32) -> Result<Vec<i32>, Error> {
        let request = functions::stories::ReadStories {
            peer: self.input_peer(chat).await?,
            max_id,
        };
        self.invoke(&request).await
    }

    /// Counts a view of pinned or archived stories, which
    /// [`read_stories`](Self::read_stories) does not.
    pub async fn view_stories(&self, chat: PeerId, ids: &[i32]) -> Result<(), Error> {
        let request = functions::stories::IncrementStoryViews {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// A t.me link to a public story.
    pub async fn story_link(&self, chat: PeerId, id: i32) -> Result<String, Error> {
        let request = functions::stories::ExportStoryLink {
            peer: self.input_peer(chat).await?,
            id,
        };
        let enums::ExportedStoryLink::ExportedStoryLink(link) = self.invoke(&request).await?;
        Ok(link.link)
    }

    /// The first page of stories up now, from everyone this account
    /// follows; `hidden` for the chats whose stories it hid.
    pub async fn all_stories(&self, hidden: bool) -> Result<StoryFeed, Error> {
        self.story_feed(hidden, None, false).await
    }

    /// The page after this one.
    pub async fn more_stories(&self, feed: &StoryFeed) -> Result<StoryFeed, Error> {
        self.story_feed(feed.hidden, Some(feed.state.clone()), true).await
    }

    /// What changed since this page: `None` when nothing did.
    pub async fn new_stories(&self, feed: &StoryFeed) -> Result<Option<StoryFeed>, Error> {
        let feed = self.story_feed(feed.hidden, Some(feed.state.clone()), false).await?;
        Ok((!feed.state.is_empty()).then_some(feed))
    }

    async fn story_feed(&self, hidden: bool, state: Option<String>, next: bool) -> Result<StoryFeed, Error> {
        let request = functions::stories::GetAllStories { next, hidden, state };
        match self.invoke(&request).await? {
            enums::stories::AllStories::AllStories(answer) => Ok(StoryFeed {
                chats: answer.peer_stories.iter().map(ChatStories::from_raw).collect(),
                count: answer.count,
                has_more: answer.has_more,
                state: answer.state,
                hidden,
            }),
            enums::stories::AllStories::NotModified(_) => Ok(StoryFeed {
                chats: Vec::new(),
                count: 0,
                has_more: false,
                state: String::new(),
                hidden,
            }),
        }
    }
}

/// Pinned or archived stories, page by page. See
/// [`Client::pinned_stories`] and [`Client::archived_stories`].
pub struct StoryIter {
    client: Client,
    chat: PeerId,
    archive: bool,
    /// The last story read: the next page starts after it.
    offset_id: i32,
    remaining: Option<usize>,
    buffer: VecDeque<Story>,
    done: bool,
}

impl StoryIter {
    fn new(client: &Client, chat: PeerId, archive: bool) -> Self {
        Self {
            client: client.clone(),
            chat,
            archive,
            offset_id: 0,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Reads no more than this many stories.
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<Story>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        // A page can hold only entries that are skipped, such as deleted stories.
        while self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let story = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&story, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(story)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let peer = self.client.input_peer(self.chat).await?;
        let enums::stories::Stories::Stories(page) = if self.archive {
            let request = functions::stories::GetStoriesArchive {
                peer,
                offset_id: self.offset_id,
                limit: limit as i32,
            };
            self.client.invoke(&request).await?
        } else {
            let request = functions::stories::GetPinnedStories {
                peer,
                offset_id: self.offset_id,
                limit: limit as i32,
            };
            self.client.invoke(&request).await?
        };
        self.done = page.stories.len() < limit;
        match page.stories.last() {
            Some(last) => self.offset_id = story_id(last),
            None => self.done = true,
        }
        let chat = self.chat;
        self.buffer
            .extend(page.stories.iter().filter_map(|story| Story::from_raw(chat, story)));
        Ok(())
    }
}

fn story_id(story: &enums::StoryItem) -> i32 {
    match story {
        enums::StoryItem::Deleted(story) => story.id,
        enums::StoryItem::Skipped(story) => story.id,
        enums::StoryItem::StoryItem(story) => story.id,
    }
}

/// Someone who saw a story, or passed it on.
#[derive(Debug, Clone, PartialEq)]
pub enum StoryViewer {
    /// A user who viewed it, and maybe reacted.
    View {
        user: PeerId,
        date: i32,
        reaction: Option<crate::Reaction>,
        /// This account blocked them.
        blocked: bool,
        /// This account hides its stories from them.
        hidden_from: bool,
    },
    /// A message that forwarded it to a public chat.
    Forward(Box<crate::Message>),
    /// A story that reposted it.
    Repost(Box<Story>),
}

impl StoryViewer {
    /// `None` for a deleted repost.
    pub fn from_raw(view: &enums::StoryView) -> Option<Self> {
        Some(match view {
            enums::StoryView::StoryView(view) => Self::View {
                user: PeerId::User(view.user_id),
                date: view.date,
                reaction: view.reaction.as_ref().and_then(crate::Reaction::from_raw),
                blocked: view.blocked,
                hidden_from: view.blocked_my_stories_from,
            },
            enums::StoryView::PublicForward(view) => {
                Self::Forward(Box::new(crate::Message::from(view.message.clone())))
            }
            enums::StoryView::PublicRepost(view) => Self::Repost(Box::new(Story::from_raw(
                PeerId::from_peer(&view.peer_id),
                &view.story,
            )?)),
        })
    }
}

impl Client {
    /// Who saw one of this account's stories, or one of a channel it
    /// runs, page by page: the latest first, or with
    /// [`reactions_first`](StoryViewerIter::reactions_first), those who reacted.
    pub fn story_viewers(&self, chat: PeerId, story_id: i32) -> StoryViewerIter {
        StoryViewerIter {
            client: self.clone(),
            chat,
            story_id,
            contacts: false,
            reactions_first: false,
            query: None,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Views stories without being listed as a viewer: those seen in the
    /// last five minutes if `past`, and the next 25 minutes' if `future`.
    /// Needs Premium.
    pub async fn activate_stealth_mode(&self, past: bool, future: bool) -> Result<(), Error> {
        self.invoke(&functions::stories::ActivateStealthMode { past, future })
            .await?;
        Ok(())
    }
}

/// A story's viewers, page by page. See [`Client::story_viewers`].
pub struct StoryViewerIter {
    client: Client,
    chat: PeerId,
    story_id: i32,
    contacts: bool,
    reactions_first: bool,
    query: Option<String>,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<StoryViewer>,
    done: bool,
}

impl StoryViewerIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    /// Only this account's contacts.
    pub fn contacts(mut self) -> Self {
        self.contacts = true;
        self
    }

    /// Those who reacted first.
    pub fn reactions_first(mut self) -> Self {
        self.reactions_first = true;
        self
    }

    /// Only viewers whose names match.
    pub fn query(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    pub async fn next(&mut self) -> Result<Option<StoryViewer>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        // A page can hold only entries that are skipped, such as deleted stories.
        while self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let viewer = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&viewer, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(viewer)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::stories::GetStoryViewsList {
            just_contacts: self.contacts,
            reactions_first: self.reactions_first,
            forwards_first: false,
            peer: self.client.input_peer(self.chat).await?,
            q: self.query.clone(),
            id: self.story_id,
            offset: self.offset.clone(),
            limit: limit as i32,
        };
        let enums::stories::StoryViewsList::StoryViewsList(page) = self.client.invoke(&request).await?;
        match page.next_offset {
            Some(offset) if !page.views.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        self.buffer.extend(page.views.iter().filter_map(StoryViewer::from_raw));
        Ok(())
    }
}
