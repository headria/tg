//! Messages: sending, editing, forwarding, deleting and reading them.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use tg_tl::{enums, functions, types};

use super::{Client, FileLocation};
use crate::peers::PeerId;
use crate::updates::{message_from_short, ShortFields};
use crate::{text, Error};

/// How many messages one request lists, deletes or fetches at most.
const BATCH: usize = 100;

/// A message, as it was received or sent.
///
/// The accessors read the message as Telegram gave it, in [`raw`](Self::raw).
/// A service message (someone joined, the title changed and so on) has no
/// text, and its [`action`](Self::action) says what happened.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub raw: enums::Message,
}

impl From<enums::Message> for Message {
    fn from(raw: enums::Message) -> Self {
        Self { raw }
    }
}

impl Message {
    pub fn id(&self) -> i32 {
        match &self.raw {
            enums::Message::Empty(m) => m.id,
            enums::Message::Message(m) => m.id,
            enums::Message::Service(m) => m.id,
        }
    }

    /// The chat that the message is in: the other user for a private chat.
    /// An empty message (one that was deleted) may not say.
    pub fn chat(&self) -> Option<PeerId> {
        match &self.raw {
            enums::Message::Empty(m) => m.peer_id.as_ref().map(PeerId::from_peer),
            enums::Message::Message(m) => Some(PeerId::from_peer(&m.peer_id)),
            enums::Message::Service(m) => Some(PeerId::from_peer(&m.peer_id)),
        }
    }

    /// Who sent it: a user, or the channel for a channel's posts and for
    /// those sent as the group. `None` for a message that this account
    /// sent in a private chat, when the server leaves the sender out.
    pub fn sender(&self) -> Option<PeerId> {
        let (from, peer, out) = match &self.raw {
            enums::Message::Empty(_) => return None,
            enums::Message::Message(m) => (&m.from_id, &m.peer_id, m.out),
            enums::Message::Service(m) => (&m.from_id, &m.peer_id, m.out),
        };
        match from {
            Some(from) => Some(PeerId::from_peer(from)),
            // In a private chat, the other side; in a channel, the channel.
            None if !out => Some(PeerId::from_peer(peer)),
            None => None,
        }
    }

    /// When it was sent, in seconds since 1970.
    pub fn date(&self) -> i32 {
        match &self.raw {
            enums::Message::Empty(_) => 0,
            enums::Message::Message(m) => m.date,
            enums::Message::Service(m) => m.date,
        }
    }

    /// When it was last edited.
    pub fn edit_date(&self) -> Option<i32> {
        match &self.raw {
            enums::Message::Message(m) => m.edit_date,
            _ => None,
        }
    }

    /// Whether this account sent it.
    pub fn outgoing(&self) -> bool {
        match &self.raw {
            enums::Message::Empty(_) => false,
            enums::Message::Message(m) => m.out,
            enums::Message::Service(m) => m.out,
        }
    }

    /// The text, or a media message's caption, without its formatting.
    pub fn text(&self) -> &str {
        match &self.raw {
            enums::Message::Message(m) => &m.message,
            _ => "",
        }
    }

    /// The text's formatting.
    pub fn entities(&self) -> &[enums::MessageEntity] {
        match &self.raw {
            enums::Message::Message(m) => m.entities.as_deref().unwrap_or_default(),
            _ => &[],
        }
    }

    /// The message's rich content, in Telegram's blocks, if it is a rich
    /// message.
    pub fn rich(&self) -> Option<&enums::RichMessage> {
        match &self.raw {
            enums::Message::Message(m) => m.rich_message.as_ref(),
            _ => None,
        }
    }

    /// The text with its formatting, as HTML. See [`text`](crate::text).
    pub fn html(&self) -> String {
        text::to_html(self.text(), self.entities())
    }

    /// The text with its formatting, as Markdown. See [`text`](crate::text).
    pub fn markdown(&self) -> String {
        text::to_markdown(self.text(), self.entities())
    }

    /// The message that this one replies to, if it is in the same chat.
    pub fn reply_to_message_id(&self) -> Option<i32> {
        let reply_to = match &self.raw {
            enums::Message::Message(m) => m.reply_to.as_ref(),
            enums::Message::Service(m) => m.reply_to.as_ref(),
            enums::Message::Empty(_) => None,
        };
        match reply_to? {
            enums::MessageReplyHeader::MessageReplyHeader(header) if header.reply_to_peer_id.is_none() => {
                header.reply_to_msg_id
            }
            _ => None,
        }
    }

    /// A post suggested to a channel in its direct messages, and how it stands.
    pub fn suggested_post(&self) -> Option<super::SuggestedPost> {
        match &self.raw {
            enums::Message::Message(m) => m.suggested_post.as_ref().map(super::SuggestedPost::from_raw),
            _ => None,
        }
    }

    /// The Stars its sender paid to send it, where the chat charges.
    pub fn paid_stars(&self) -> Option<i64> {
        match &self.raw {
            enums::Message::Message(m) => m.paid_message_stars,
            _ => None,
        }
    }

    /// In Saved Messages, the chat that the message was saved from.
    pub fn saved_from(&self) -> Option<PeerId> {
        match &self.raw {
            enums::Message::Message(m) => m.saved_peer_id.as_ref().map(PeerId::from_peer),
            _ => None,
        }
    }

    pub fn media(&self) -> Option<&enums::MessageMedia> {
        match &self.raw {
            enums::Message::Message(m) => m.media.as_ref(),
            _ => None,
        }
    }

    /// The photo or file that the message carries, to download.
    pub fn file(&self) -> Option<FileLocation> {
        FileLocation::message(&self.raw)
    }

    /// The Bot API's `file_id` of the photo (in its largest size) or file
    /// that the message carries.
    pub fn file_id(&self) -> Option<crate::file_id::FileId> {
        crate::file_id::FileId::media(self.media()?)
    }

    /// The album that the message is part of: messages sent together share it.
    pub fn grouped_id(&self) -> Option<i64> {
        match &self.raw {
            enums::Message::Message(m) => m.grouped_id,
            _ => None,
        }
    }

    /// What a service message says happened.
    pub fn action(&self) -> Option<&enums::MessageAction> {
        match &self.raw {
            enums::Message::Service(m) => Some(&m.action),
            _ => None,
        }
    }
}

/// A message to send: its text, its formatting, perhaps a photo or file,
/// and how to send it.
///
/// ```
/// use tg_client::InputMessage;
///
/// let message = InputMessage::html("<b>Hello</b>, world").reply_to(42).silent();
/// assert_eq!(message.text, "Hello, world");
/// ```
///
/// A plain `&str` or `String` is a message without formatting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InputMessage {
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    pub media: Option<enums::InputMedia>,
    /// The message to reply to, in the same chat.
    pub reply_to: Option<i32>,
    /// The forum topic to send in, by the id of the message that started it.
    pub topic: Option<i32>,
    /// Buttons, for bots.
    pub reply_markup: Option<enums::ReplyMarkup>,
    /// Sent without a sound.
    pub silent: bool,
    pub background: bool,
    /// Sent without a preview of the first link.
    pub no_webpage: bool,
    /// Can't be forwarded or saved.
    pub noforwards: bool,
    /// The media is shown below the text.
    pub invert_media: bool,
    /// Clears the chat's draft.
    pub clear_draft: bool,
    /// Sent at this time, in seconds since 1970, rather than now.
    pub schedule_date: Option<i32>,
    /// Sent as a channel that this account owns, or as the group, rather than as itself.
    pub send_as: Option<enums::InputPeer>,
    /// A message effect, by id.
    pub effect: Option<i64>,
    /// Saved to this quick reply shortcut of a business account, by name,
    /// rather than sent. See [`Client::add_quick_reply_message`].
    pub quick_reply: Option<String>,
    /// In a channel's direct messages, the chat with a user to send in, as
    /// the channel's admin. See [`Client::direct_chats`].
    pub direct_chat: Option<enums::InputPeer>,
    /// The most Stars that sending may spend, where the chat charges for
    /// messages: its price times the number of messages.
    pub paid_stars: Option<i64>,
    /// Suggested to a channel as a post, in its direct messages, rather than
    /// sent as a message.
    pub suggested_post: Option<super::SuggestedPost>,
    /// Set for a message made from a `&str` or `String`, whose text is
    /// formatted with [`Config::parse_mode`](crate::Config::parse_mode)
    /// when sent. [`InputMessage::text`] is never formatted.
    pub default_formatting: bool,
    /// A rich message, with Telegram's blocks (headings, lists, tables,
    /// photos and more), in place of the text. See [`InputMessage::rich_html`].
    pub rich: Option<enums::InputRichMessage>,
    /// The story replied to, by its poster and id, in the poster's chat.
    /// [`Story::reply`](super::Story::reply) sets it.
    pub story: Option<(enums::InputPeer, i32)>,
}

impl From<&str> for InputMessage {
    fn from(text: &str) -> Self {
        Self {
            default_formatting: true,
            ..Self::text(text)
        }
    }
}

impl From<String> for InputMessage {
    fn from(text: String) -> Self {
        Self {
            default_formatting: true,
            ..Self::text(text)
        }
    }
}

impl InputMessage {
    /// Text without formatting.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    /// Text formatted with HTML. See [`text`](crate::text).
    pub fn html(html: &str) -> Self {
        let (text, entities) = text::parse_html(html);
        Self {
            text,
            entities,
            ..Self::default()
        }
    }

    /// Text formatted with Markdown. See [`text`](crate::text).
    pub fn markdown(markdown: &str) -> Self {
        let (text, entities) = text::parse_markdown(markdown);
        Self {
            text,
            entities,
            ..Self::default()
        }
    }

    /// A message with the same text, formatting and media as another,
    /// without saying where it came from, as the Bot API's `copyMessage`.
    /// Media that can't be sent again, such as a poll, is left out.
    pub fn copy_of(message: &Message) -> Self {
        Self {
            text: message.text().to_owned(),
            entities: message.entities().to_vec(),
            media: message.media().and_then(input_media),
            ..Self::default()
        }
    }

    pub fn entities(mut self, entities: Vec<enums::MessageEntity>) -> Self {
        self.entities = entities;
        self
    }

    /// Replies to a story of the chat that the message is sent to, by its
    /// poster and id.
    pub fn reply_to_story(mut self, poster: enums::InputPeer, story_id: i32) -> Self {
        self.story = Some((poster, story_id));
        self
    }

    pub fn reply_to(mut self, message_id: i32) -> Self {
        self.reply_to = Some(message_id);
        self
    }

    pub fn topic(mut self, top_message_id: i32) -> Self {
        self.topic = Some(top_message_id);
        self
    }

    pub fn reply_markup(mut self, markup: impl Into<enums::ReplyMarkup>) -> Self {
        self.reply_markup = Some(markup.into());
        self
    }

    pub fn silent(mut self) -> Self {
        self.silent = true;
        self
    }

    pub fn background(mut self) -> Self {
        self.background = true;
        self
    }

    pub fn no_webpage(mut self) -> Self {
        self.no_webpage = true;
        self
    }

    pub fn noforwards(mut self) -> Self {
        self.noforwards = true;
        self
    }

    pub fn invert_media(mut self) -> Self {
        self.invert_media = true;
        self
    }

    pub fn clear_draft(mut self) -> Self {
        self.clear_draft = true;
        self
    }

    pub fn schedule(mut self, date: i32) -> Self {
        self.schedule_date = Some(date);
        self
    }

    pub fn send_as(mut self, peer: enums::InputPeer) -> Self {
        self.send_as = Some(peer);
        self
    }

    pub fn effect(mut self, effect: i64) -> Self {
        self.effect = Some(effect);
        self
    }

    /// Sends it as a rich message, which Telegram lays out from this HTML.
    pub fn rich_html(self, html: impl Into<String>) -> Self {
        self.rich(
            types::InputRichMessageHTML {
                rtl: false,
                noautolink: false,
                html: html.into(),
                files: None,
            }
            .into(),
        )
    }

    /// Sends it as a rich message, which Telegram lays out from this
    /// Markdown.
    pub fn rich_markdown(self, markdown: impl Into<String>) -> Self {
        self.rich(
            types::InputRichMessageMarkdown {
                rtl: false,
                noautolink: false,
                markdown: markdown.into(),
                files: None,
            }
            .into(),
        )
    }

    /// Sends it as this rich message: blocks, or HTML or Markdown with the
    /// photos and files that it names.
    pub fn rich(mut self, rich: enums::InputRichMessage) -> Self {
        self.rich = Some(rich);
        self
    }

    /// Sends it in a channel's direct messages, in the chat with this user,
    /// as the channel's admin.
    pub fn direct_chat(mut self, user: enums::InputPeer) -> Self {
        self.direct_chat = Some(user);
        self
    }

    /// Pays up to this many Stars to send it, where the chat charges.
    pub fn paid_stars(mut self, stars: i64) -> Self {
        self.paid_stars = Some(stars);
        self
    }

    /// Suggests it to the channel as a post, in the channel's direct messages.
    pub fn suggest_post(mut self, post: super::SuggestedPost) -> Self {
        self.suggested_post = Some(post);
        self
    }

    /// Saves the message to a quick reply shortcut, by name, rather than
    /// sending it. A new name makes a new shortcut.
    pub fn quick_reply(mut self, shortcut: impl Into<String>) -> Self {
        self.quick_reply = Some(shortcut.into());
        self
    }

    fn quick_reply_shortcut(&self) -> Option<enums::InputQuickReplyShortcut> {
        self.quick_reply
            .clone()
            .map(|shortcut| types::InputQuickReplyShortcut { shortcut }.into())
    }

    /// Any media, as the API names it.
    pub fn media(mut self, media: impl Into<enums::InputMedia>) -> Self {
        self.media = Some(media.into());
        self
    }

    /// An uploaded photo, from [`Client::upload_file`] or the like.
    pub fn photo(self, file: enums::InputFile) -> Self {
        self.media(types::InputMediaUploadedPhoto {
            spoiler: false,
            live_photo: false,
            file,
            stickers: None,
            ttl_seconds: None,
            video: None,
        })
    }

    /// An uploaded file, sent as a file under this name, with the type of
    /// content that its extension says.
    pub fn document(self, file: enums::InputFile, file_name: &str) -> Self {
        self.media(types::InputMediaUploadedDocument {
            nosound_video: false,
            force_file: true,
            spoiler: false,
            file,
            thumb: None,
            mime_type: mime_type(file_name).to_owned(),
            attributes: vec![types::DocumentAttributeFilename {
                file_name: file_name.to_owned(),
            }
            .into()],
            stickers: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        })
    }

    /// A photo or file that Telegram already has, by its Bot API `file_id`.
    ///
    /// ```
    /// use tg_client::InputMessage;
    ///
    /// let message = InputMessage::text("again")
    ///     .file_id("BQACAgIAAxkDAAJih2shNggKMoLA-zYXpPC3a3V0OhMeAALHqAAC8w8ISapbcYxe68wVPQQ")?;
    /// # Ok::<(), tg_client::file_id::FileIdError>(())
    /// ```
    pub fn file_id(self, file_id: &str) -> Result<Self, crate::file_id::FileIdError> {
        let media = crate::file_id::FileId::parse(file_id)?.to_input_media().ok_or(
            crate::file_id::FileIdError::Unsupported("a file that can't be sent by id"),
        )?;
        Ok(self.media(media))
    }

    /// A photo on the web, which Telegram fetches and stores.
    pub fn photo_url(self, url: impl Into<String>) -> Self {
        self.media(types::InputMediaPhotoExternal {
            spoiler: false,
            url: url.into(),
            ttl_seconds: None,
        })
    }

    /// A file on the web, which Telegram fetches and stores.
    pub fn document_url(self, url: impl Into<String>) -> Self {
        self.media(types::InputMediaDocumentExternal {
            spoiler: false,
            url: url.into(),
            ttl_seconds: None,
            video_cover: None,
            video_timestamp: None,
        })
    }

    /// A die that lands on a random side: 🎲, 🎯, 🏀, ⚽, 🎳 or 🎰.
    pub fn dice(self, emoticon: impl Into<String>) -> Self {
        self.media(types::InputMediaDice {
            emoticon: emoticon.into(),
        })
    }

    /// A point on the map, in degrees.
    pub fn location(self, latitude: f64, longitude: f64) -> Self {
        self.media(types::InputMediaGeoPoint {
            geo_point: geo_point(latitude, longitude),
        })
    }

    /// A place on the map with a name and an address.
    pub fn venue(self, latitude: f64, longitude: f64, title: impl Into<String>, address: impl Into<String>) -> Self {
        self.media(types::InputMediaVenue {
            geo_point: geo_point(latitude, longitude),
            title: title.into(),
            address: address.into(),
            provider: String::new(),
            venue_id: String::new(),
            venue_type: String::new(),
        })
    }

    /// A phone contact.
    pub fn contact(
        self,
        phone: impl Into<String>,
        first_name: impl Into<String>,
        last_name: impl Into<String>,
    ) -> Self {
        self.media(types::InputMediaContact {
            phone_number: phone.into(),
            first_name: first_name.into(),
            last_name: last_name.into(),
            vcard: String::new(),
        })
    }

    /// A poll or quiz. See [`NewPoll`](crate::NewPoll).
    pub fn poll(self, poll: super::NewPoll) -> Self {
        self.media(poll.into_media())
    }

    pub(super) fn input_reply_to(&self) -> Option<enums::InputReplyTo> {
        if let Some((peer, story_id)) = &self.story {
            return Some(
                types::InputReplyToStory {
                    peer: peer.clone(),
                    story_id: *story_id,
                }
                .into(),
            );
        }
        if self.reply_to.is_none() && self.topic.is_none() {
            let monoforum_peer_id = self.direct_chat.clone()?;
            return Some(types::InputReplyToMonoForum { monoforum_peer_id }.into());
        }
        Some(
            types::InputReplyToMessage {
                // A message in a topic replies to the topic's first message.
                reply_to_msg_id: self.reply_to.or(self.topic).expect("one of them"),
                top_msg_id: self.topic,
                reply_to_peer_id: None,
                quote_text: None,
                quote_entities: None,
                quote_offset: None,
                monoforum_peer_id: self.direct_chat.clone(),
                todo_item_id: None,
                poll_option: None,
                quote_rich: None,
            }
            .into(),
        )
    }
}

pub(super) fn geo_point(latitude: f64, longitude: f64) -> enums::InputGeoPoint {
    types::InputGeoPoint {
        lat: latitude,
        long: longitude,
        accuracy_radius: None,
    }
    .into()
}

/// Media that a message carries, to send again.
pub(super) fn input_media(media: &enums::MessageMedia) -> Option<enums::InputMedia> {
    Some(match media {
        enums::MessageMedia::Photo(media) => {
            let enums::Photo::Photo(photo) = media.photo.as_ref()? else {
                return None;
            };
            types::InputMediaPhoto {
                spoiler: media.spoiler,
                live_photo: false,
                id: types::InputPhoto {
                    id: photo.id,
                    access_hash: photo.access_hash,
                    file_reference: photo.file_reference.clone(),
                }
                .into(),
                ttl_seconds: media.ttl_seconds,
                video: None,
            }
            .into()
        }
        enums::MessageMedia::Document(media) => {
            let enums::Document::Document(document) = media.document.as_ref()? else {
                return None;
            };
            types::InputMediaDocument {
                spoiler: media.spoiler,
                id: types::InputDocument {
                    id: document.id,
                    access_hash: document.access_hash,
                    file_reference: document.file_reference.clone(),
                }
                .into(),
                video_cover: None,
                video_timestamp: media.video_timestamp,
                ttl_seconds: media.ttl_seconds,
                query: None,
            }
            .into()
        }
        _ => return None,
    })
}

/// The type of content that a file's extension says, for the common ones.
pub(super) fn mime_type(file_name: &str) -> &'static str {
    let extension = file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "json" => "application/json",
        "txt" | "log" => "text/plain",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        _ => "application/octet-stream",
    }
}

pub(super) fn random_id() -> i64 {
    i64::from_le_bytes(tg_crypto::random_array())
}

/// The messages that a request's answer sent, in the order of their random ids.
pub(super) fn sent_messages(updates: &[enums::Update], random_ids: &[i64]) -> Vec<Option<Message>> {
    let mut ids = HashMap::new();
    let mut messages = HashMap::new();
    // Sent for a business account, they come in order, maybe without ids.
    let mut business = Vec::new();
    for update in updates {
        match update {
            enums::Update::BotNewBusinessMessage(update) => {
                messages.insert(Message::from(update.message.clone()).id(), &update.message);
                business.push(&update.message);
            }
            enums::Update::MessageID(update) => {
                ids.insert(update.random_id, update.id);
            }
            enums::Update::NewMessage(update) => {
                messages.insert(Message::from(update.message.clone()).id(), &update.message);
            }
            enums::Update::NewChannelMessage(update) => {
                messages.insert(Message::from(update.message.clone()).id(), &update.message);
            }
            enums::Update::NewScheduledMessage(update) => {
                messages.insert(Message::from(update.message.clone()).id(), &update.message);
            }
            enums::Update::QuickReplyMessage(update) => {
                messages.insert(Message::from(update.message.clone()).id(), &update.message);
            }
            _ => {}
        }
    }
    random_ids
        .iter()
        .enumerate()
        .map(|(n, random_id)| {
            let message = match ids.get(random_id) {
                Some(id) => messages.get(id)?,
                None => business.get(n)?,
            };
            Some(Message::from((*message).clone()))
        })
        .collect()
}

/// The updates in an answer, however it came.
pub(super) fn updates_of(updates: &enums::Updates) -> Vec<enums::Update> {
    match updates {
        enums::Updates::Updates(updates) => updates.updates.clone(),
        enums::Updates::Combined(updates) => updates.updates.clone(),
        enums::Updates::UpdateShort(short) => vec![short.update.clone()],
        _ => Vec::new(),
    }
}

/// The current time, in seconds since 1970, for updates made up here.
pub(super) fn now() -> i32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs() as i32)
        .unwrap_or_default()
}

impl Client {
    /// Sends a message, and returns it as the server stored it.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, chat: tg_client::PeerId) -> Result<(), tg_client::Error> {
    /// use tg_client::InputMessage;
    ///
    /// client.send_message(chat, "plain text").await?;
    /// let sent = client.send_message(chat, InputMessage::markdown("**bold**")).await?;
    /// client.send_message(chat, InputMessage::text("a reply").reply_to(sent.id())).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// With [`media`](InputMessage::media) it is sent with `messages.sendMedia`,
    /// and the text is the caption. The message comes again as an update.
    pub async fn send_message(&self, chat: PeerId, message: impl Into<InputMessage>) -> Result<Message, Error> {
        let message = self.with_defaults(message.into());
        let peer = self.input_peer(chat).await?;
        let entities = self.input_entities(&message.entities).await?;
        let random_id = random_id();
        let updates = match message.media.clone() {
            None => {
                self.invoke(&functions::messages::SendMessage {
                    no_webpage: message.no_webpage,
                    silent: message.silent,
                    background: message.background,
                    clear_draft: message.clear_draft,
                    noforwards: message.noforwards,
                    update_stickersets_order: false,
                    invert_media: message.invert_media,
                    allow_paid_floodskip: false,
                    peer,
                    reply_to: message.input_reply_to(),
                    message: message.text.clone(),
                    random_id,
                    reply_markup: message.reply_markup.clone(),
                    entities,
                    schedule_date: message.schedule_date,
                    schedule_repeat_period: None,
                    send_as: message.send_as.clone(),
                    quick_reply_shortcut: message.quick_reply_shortcut(),
                    effect: message.effect,
                    allow_paid_stars: message.paid_stars,
                    suggested_post: message.suggested_post.map(super::SuggestedPost::to_raw),
                    rich_message: message.rich.clone(),
                })
                .await?
            }
            Some(media) => {
                self.invoke(&functions::messages::SendMedia {
                    silent: message.silent,
                    background: message.background,
                    clear_draft: message.clear_draft,
                    noforwards: message.noforwards,
                    update_stickersets_order: false,
                    invert_media: message.invert_media,
                    allow_paid_floodskip: false,
                    peer,
                    reply_to: message.input_reply_to(),
                    media,
                    message: message.text.clone(),
                    random_id,
                    reply_markup: message.reply_markup.clone(),
                    entities,
                    schedule_date: message.schedule_date,
                    schedule_repeat_period: None,
                    send_as: message.send_as.clone(),
                    quick_reply_shortcut: message.quick_reply_shortcut(),
                    effect: message.effect,
                    allow_paid_stars: message.paid_stars,
                    suggested_post: message.suggested_post.map(super::SuggestedPost::to_raw),
                })
                .await?
            }
        };
        let sent = match updates {
            // The server's short answer leaves out what the request said.
            enums::Updates::UpdateShortSentMessage(sent) => Some(self.short_sent(sent, chat, &message).await),
            updates => sent_messages(&updates_of(&updates), &[random_id]).pop().flatten(),
        };
        sent.ok_or(Error::Unexpected("the sent message is not in the answer"))
    }

    /// The whole message that `updateShortSentMessage` stands for.
    async fn short_sent(&self, sent: types::UpdateShortSentMessage, chat: PeerId, message: &InputMessage) -> Message {
        let me = self.inner.state.lock().await.session.user_id;
        let story = message.story.as_ref().map(|(_, story_id)| {
            types::MessageReplyStoryHeader {
                peer: chat.to_peer(),
                story_id: *story_id,
            }
            .into()
        });
        let reply_to = story.or_else(|| {
            message.input_reply_to().map(|_| {
                types::MessageReplyHeader {
                    reply_to_scheduled: false,
                    forum_topic: message.topic.is_some(),
                    quote: false,
                    reply_to_ephemeral: false,
                    reply_to_msg_id: message.reply_to.or(message.topic),
                    reply_to_peer_id: None,
                    reply_from: None,
                    reply_media: None,
                    reply_to_top_id: message.topic.filter(|_| message.reply_to.is_some()),
                    quote_text: None,
                    quote_entities: None,
                    quote_offset: None,
                    todo_item_id: None,
                    poll_option: None,
                    quote_rich: None,
                }
                .into()
            })
        });
        let mut raw = message_from_short(
            ShortFields {
                out: sent.out,
                mentioned: false,
                media_unread: false,
                silent: message.silent,
                id: sent.id,
                message: message.text.clone(),
                date: sent.date,
                fwd_from: None,
                via_bot_id: None,
                reply_to,
                // The server's, with the links and mentions that it found in the text.
                entities: sent
                    .entities
                    .or_else(|| (!message.entities.is_empty()).then(|| message.entities.clone())),
                ttl_period: sent.ttl_period,
            },
            PeerId::User(me.unwrap_or_default()).to_peer(),
            chat.to_peer(),
        );
        if let enums::Message::Message(raw) = &mut raw {
            raw.media = sent.media;
        }
        Message::from(raw)
    }

    /// A message with the client's defaults: a `&str` or `String`
    /// formatted with [`Config::parse_mode`](crate::Config::parse_mode),
    /// and without a link preview with
    /// [`Config::no_webpage`](crate::Config::no_webpage).
    pub(super) fn with_defaults(&self, mut message: InputMessage) -> InputMessage {
        let config = &self.inner.config;
        if let Some(mode) = config.parse_mode.filter(|_| message.default_formatting) {
            (message.text, message.entities) = mode.parse(&message.text);
            message.default_formatting = false;
        }
        message.no_webpage |= config.no_webpage;
        message
    }

    /// Mentions of users by name, which the server takes only with the
    /// user's access hash, from the peer cache.
    pub(super) async fn input_entities(
        &self,
        entities: &[enums::MessageEntity],
    ) -> Result<Option<Vec<enums::MessageEntity>>, Error> {
        if entities.is_empty() {
            return Ok(None);
        }
        let me = self.inner.state.lock().await.session.user_id;
        let peers = self.peers();
        entities
            .iter()
            .map(|entity| match entity {
                enums::MessageEntity::MentionName(mention) => {
                    let user_id = if Some(mention.user_id) == me {
                        enums::InputUser::InputUserSelf
                    } else {
                        peers
                            .input_user(PeerId::User(mention.user_id))
                            .ok_or(Error::PeerNotCached(PeerId::User(mention.user_id)))?
                    };
                    Ok(types::InputMessageEntityMentionName {
                        offset: mention.offset,
                        length: mention.length,
                        user_id,
                    }
                    .into())
                }
                entity => Ok(entity.clone()),
            })
            .collect::<Result<Vec<_>, Error>>()
            .map(Some)
    }

    /// Uploads a photo from a file and sends it, with `caption` as its text.
    pub async fn send_photo(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let file = self.upload_file(path).await?;
        self.send_message(chat, caption.into().photo(file)).await
    }

    /// Uploads a file and sends it as a file, under its own name.
    pub async fn send_document(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let path = path.as_ref();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_owned());
        let file = self.upload_file(path).await?;
        self.send_message(chat, caption.into().document(file, &name)).await
    }

    /// Media as albums and paid media take them: uploads are stored with
    /// `messages.uploadMedia` first, and the rest are kept as they are.
    pub(super) async fn stored_media(
        &self,
        peer: &enums::InputPeer,
        media: enums::InputMedia,
    ) -> Result<enums::InputMedia, Error> {
        match media {
            media @ (enums::InputMedia::UploadedPhoto(_) | enums::InputMedia::UploadedDocument(_)) => {
                let request = functions::messages::UploadMedia {
                    business_connection_id: None,
                    peer: peer.clone(),
                    media,
                };
                let stored = self.invoke(&request).await?;
                input_media(&stored).ok_or(Error::Unexpected("uploaded media came back as something else"))
            }
            media => Ok(media),
        }
    }

    /// Sends photos and files together, as one album of two to ten.
    ///
    /// Each message needs media; its text is that item's caption. How the
    /// album is sent (a reply, silent, scheduled) comes from the first.
    /// Uploaded media are first stored with `messages.uploadMedia`, which
    /// albums need.
    pub async fn send_album(&self, chat: PeerId, messages: Vec<InputMessage>) -> Result<Vec<Message>, Error> {
        let first = messages.first().cloned().unwrap_or_default();
        let peer = self.input_peer(chat).await?;
        let mut multi_media = Vec::with_capacity(messages.len());
        let mut random_ids = Vec::with_capacity(messages.len());
        for message in messages {
            let message = self.with_defaults(message);
            let media = message
                .media
                .ok_or(Error::Unexpected("an album's message has no media"))?;
            let media = self.stored_media(&peer, media).await?;
            let random_id = random_id();
            random_ids.push(random_id);
            multi_media.push(
                types::InputSingleMedia {
                    media,
                    random_id,
                    message: message.text,
                    entities: self.input_entities(&message.entities).await?,
                }
                .into(),
            );
        }
        let updates = self
            .invoke(&functions::messages::SendMultiMedia {
                silent: first.silent,
                background: first.background,
                clear_draft: first.clear_draft,
                noforwards: first.noforwards,
                update_stickersets_order: false,
                invert_media: first.invert_media,
                allow_paid_floodskip: false,
                peer,
                reply_to: first.input_reply_to(),
                multi_media,
                schedule_date: first.schedule_date,
                send_as: first.send_as.clone(),
                quick_reply_shortcut: first.quick_reply_shortcut(),
                effect: first.effect,
                allow_paid_stars: first.paid_stars,
            })
            .await?;
        Ok(sent_messages(&updates_of(&updates), &random_ids)
            .into_iter()
            .flatten()
            .collect())
    }

    /// Changes a message's text, formatting and buttons, and its media when
    /// the new message has some. Returns the message as it now is.
    pub async fn edit_message(
        &self,
        chat: PeerId,
        message_id: i32,
        message: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let peer = self.input_peer(chat).await?;
        self.edit_message_in(peer, None, message_id, message.into()).await
    }

    /// Edits a message in a chat, or in a quick reply shortcut, by id.
    pub(super) async fn edit_message_in(
        &self,
        peer: enums::InputPeer,
        shortcut_id: Option<i32>,
        message_id: i32,
        message: InputMessage,
    ) -> Result<Message, Error> {
        let message = self.with_defaults(message);
        let request = functions::messages::EditMessage {
            no_webpage: message.no_webpage,
            invert_media: message.invert_media,
            peer,
            id: message_id,
            message: Some(message.text.clone()),
            media: message.media.clone(),
            reply_markup: message.reply_markup.clone(),
            entities: Some(self.input_entities(&message.entities).await?.unwrap_or_default()),
            schedule_date: message.schedule_date,
            schedule_repeat_period: None,
            quick_reply_shortcut_id: shortcut_id,
            rich_message: message.rich.clone(),
        };
        self.edited(&request).await
    }

    /// Changes only a message's buttons, keeping its text and media; `None`
    /// takes them away. Returns the message as it now is.
    pub async fn edit_message_reply_markup(
        &self,
        chat: PeerId,
        message_id: i32,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<Message, Error> {
        let request = only_edit(self.input_peer(chat).await?, message_id, None, reply_markup);
        self.edited(&request).await
    }

    /// Changes only a message's media, keeping its caption. The buttons
    /// are the ones given, as the server drops those left out. Returns the
    /// message as it now is.
    pub async fn edit_message_media(
        &self,
        chat: PeerId,
        message_id: i32,
        media: impl Into<enums::InputMedia>,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<Message, Error> {
        let peer = self.input_peer(chat).await?;
        let request = only_edit(peer, message_id, Some(media.into()), reply_markup);
        self.edited(&request).await
    }

    /// Sends an edit and finds the message it changed in the answer.
    async fn edited(&self, request: &functions::messages::EditMessage) -> Result<Message, Error> {
        let message_id = request.id;
        let updates = self.invoke(request).await?;
        updates_of(&updates)
            .into_iter()
            .find_map(|update| {
                let message = match update {
                    enums::Update::EditMessage(update) => update.message,
                    enums::Update::EditChannelMessage(update) => update.message,
                    enums::Update::NewScheduledMessage(update) => update.message,
                    enums::Update::QuickReplyMessage(update) => update.message,
                    _ => return None,
                };
                Some(Message::from(message)).filter(|message| message.id() == message_id)
            })
            .ok_or(Error::Unexpected("the edited message is not in the answer"))
    }

    /// Forwards messages from one chat to another. Returns the new messages,
    /// one for each id; `None` for one that wasn't forwarded, as when it
    /// was deleted.
    pub async fn forward_messages(&self, to: PeerId, from: PeerId, ids: &[i32]) -> Result<Vec<Option<Message>>, Error> {
        let mut forwarded = Vec::with_capacity(ids.len());
        for ids in ids.chunks(BATCH) {
            let random_ids: Vec<i64> = ids.iter().map(|_| random_id()).collect();
            let request = functions::messages::ForwardMessages {
                silent: false,
                background: false,
                with_my_score: false,
                drop_author: false,
                drop_media_captions: false,
                noforwards: false,
                allow_paid_floodskip: false,
                from_ephemeral: false,
                from_peer: self.input_peer(from).await?,
                id: ids.to_vec(),
                random_id: random_ids.clone(),
                to_peer: self.input_peer(to).await?,
                top_msg_id: None,
                reply_to: None,
                schedule_date: None,
                schedule_repeat_period: None,
                send_as: None,
                quick_reply_shortcut: None,
                effect: None,
                video_timestamp: None,
                allow_paid_stars: None,
                suggested_post: None,
            };
            let updates = self.invoke(&request).await?;
            forwarded.extend(sent_messages(&updates_of(&updates), &random_ids));
        }
        Ok(forwarded)
    }

    /// Sends a message's text and media again without saying where they
    /// came from, as the Bot API's `copyMessage`.
    pub async fn copy_message(&self, to: PeerId, message: &Message) -> Result<Message, Error> {
        self.send_message(to, InputMessage::copy_of(message)).await
    }

    /// Deletes messages. With `revoke`, for everyone in the chat rather than
    /// only for this account; in a channel or supergroup, always for everyone.
    /// Returns how many were deleted.
    ///
    /// The deletion also comes as an update, as it would from another device.
    pub async fn delete_messages(&self, chat: PeerId, ids: &[i32], revoke: bool) -> Result<usize, Error> {
        let mut deleted = 0;
        for ids in ids.chunks(BATCH) {
            let (affected, update) = match chat {
                PeerId::Channel(channel_id) => {
                    let request = functions::channels::DeleteMessages {
                        channel: self.input_channel(chat)?,
                        id: ids.to_vec(),
                    };
                    let enums::messages::AffectedMessages::AffectedMessages(affected) = self.invoke(&request).await?;
                    let update = types::UpdateDeleteChannelMessages {
                        channel_id,
                        messages: ids.to_vec(),
                        pts: affected.pts,
                        pts_count: affected.pts_count,
                    }
                    .into();
                    (affected, update)
                }
                _ => {
                    let request = functions::messages::DeleteMessages {
                        revoke,
                        id: ids.to_vec(),
                    };
                    let enums::messages::AffectedMessages::AffectedMessages(affected) = self.invoke(&request).await?;
                    let update = types::UpdateDeleteMessages {
                        messages: ids.to_vec(),
                        pts: affected.pts,
                        pts_count: affected.pts_count,
                    }
                    .into();
                    (affected, update)
                }
            };
            // It took up a number in the update sequence, which would
            // otherwise look like a gap.
            self.feed_update(update, now());
            deleted += affected.pts_count.max(0) as usize;
        }
        Ok(deleted)
    }

    /// Fetches messages by id. `None` for an id that has no message, or
    /// one that was deleted.
    pub async fn get_messages(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<Option<Message>>, Error> {
        let mut found = HashMap::with_capacity(ids.len());
        for ids in ids.chunks(BATCH) {
            let id = ids.iter().map(|id| types::InputMessageID { id: *id }.into()).collect();
            let messages = match chat {
                PeerId::Channel(_) => {
                    let request = functions::channels::GetMessages {
                        channel: self.input_channel(chat)?,
                        id,
                    };
                    self.invoke(&request).await?
                }
                _ => self.invoke(&functions::messages::GetMessages { id }).await?,
            };
            let messages = messages_of(messages);
            self.remember_messages(&messages);
            for message in messages {
                found.insert(message.id(), message);
            }
        }
        Ok(ids.iter().map(|id| found.get(id).cloned()).collect())
    }

    /// A chat's messages, newest first, fetched a hundred at a time as
    /// they are read.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, chat: tg_client::PeerId) -> Result<(), tg_client::Error> {
    /// let mut history = client.history(chat).limit(250);
    /// while let Some(message) = history.next().await? {
    ///     println!("{}: {}", message.id(), message.text());
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn history(&self, chat: PeerId) -> MessageIter {
        MessageIter::new(self, Source::History(chat))
    }

    /// The messages in a chat that contain some text, newest first. An
    /// empty query with a [`filter`](MessageIter::filter) lists, say, the
    /// chat's photos.
    pub fn search_messages(&self, chat: PeerId, query: &str) -> MessageIter {
        MessageIter::new(
            self,
            Source::Search {
                chat,
                query: query.to_owned(),
            },
        )
    }

    /// A thread's messages, newest first: the replies to a message, or
    /// the comments on a channel post (by the post's id in the channel).
    pub fn replies(&self, chat: PeerId, message_id: i32) -> MessageIter {
        MessageIter::new(self, Source::Replies { chat, message_id })
    }

    /// The messages saved from a chat in Saved Messages, newest first.
    pub fn saved_history(&self, chat: PeerId) -> MessageIter {
        MessageIter::new(self, Source::Saved { parent: None, chat })
    }

    /// The messages of a chat with a user in a channel's direct messages,
    /// newest first.
    pub fn direct_chat_history(&self, channel: PeerId, user: PeerId) -> MessageIter {
        MessageIter::new(
            self,
            Source::Saved {
                parent: Some(channel),
                chat: user,
            },
        )
    }

    /// The messages in a chat (or one forum topic) that mention this
    /// account and that it hasn't read, newest first.
    pub fn unread_mentions(&self, chat: PeerId, topic: Option<i32>) -> MessageIter {
        MessageIter::new(self, Source::UnreadMentions { chat, topic })
    }

    /// Public channel posts with a hashtag, given with or without its `#`.
    pub fn search_hashtag_posts(&self, hashtag: &str) -> MessageIter {
        self.search_posts_by(Some(hashtag.trim_start_matches('#').to_owned()), None)
    }

    /// Public channel posts with some words. Telegram allows only so many
    /// such searches a day for free: see [`Client::post_search_limits`].
    pub fn search_posts(&self, query: &str) -> MessageIter {
        self.search_posts_by(None, Some(query.to_owned()))
    }

    fn search_posts_by(&self, hashtag: Option<String>, query: Option<String>) -> MessageIter {
        MessageIter::new(
            self,
            Source::Posts {
                hashtag,
                query,
                offset_rate: 0,
                offset_peer: enums::InputPeer::Empty,
            },
        )
    }

    /// The messages in all of this account's chats that contain some text,
    /// newest first.
    pub fn search_global(&self, query: &str) -> MessageIter {
        MessageIter::new(
            self,
            Source::Global {
                query: query.to_owned(),
                offset_rate: 0,
                offset_peer: enums::InputPeer::Empty,
            },
        )
    }

    /// Marks a chat's messages up to `max_id` as read, or all of them with 0.
    pub async fn read_history(&self, chat: PeerId, max_id: i32) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::ReadHistory {
                    channel: self.input_channel(chat)?,
                    max_id,
                };
                self.invoke(&request).await?;
            }
            _ => {
                let request = functions::messages::ReadHistory {
                    peer: self.input_peer(chat).await?,
                    max_id,
                };
                let enums::messages::AffectedMessages::AffectedMessages(affected) = self.invoke(&request).await?;
                let update = types::UpdateReadHistoryInbox {
                    folder_id: None,
                    peer: chat.to_peer(),
                    top_msg_id: None,
                    max_id,
                    still_unread_count: 0,
                    pts: affected.pts,
                    pts_count: affected.pts_count,
                };
                self.feed_update(update.into(), now());
            }
        }
        Ok(())
    }

    /// Pins a message. With `silent`, nobody is told.
    pub async fn pin_message(&self, chat: PeerId, message_id: i32, silent: bool) -> Result<(), Error> {
        self.update_pinned(chat, message_id, silent, false).await
    }

    pub async fn unpin_message(&self, chat: PeerId, message_id: i32) -> Result<(), Error> {
        self.update_pinned(chat, message_id, false, true).await
    }

    async fn update_pinned(&self, chat: PeerId, id: i32, silent: bool, unpin: bool) -> Result<(), Error> {
        let request = functions::messages::UpdatePinnedMessage {
            silent,
            unpin,
            pm_oneside: false,
            peer: self.input_peer(chat).await?,
            id,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Shows the others in a chat that this account is typing, sending a
    /// photo and so on, for a few seconds. `SendMessageCancelAction` stops it.
    pub async fn send_chat_action(&self, chat: PeerId, action: enums::SendMessageAction) -> Result<(), Error> {
        let request = functions::messages::SetTyping {
            peer: self.input_peer(chat).await?,
            top_msg_id: None,
            action,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// A channel as requests name it, from the peer cache.
    pub(super) fn input_channel(&self, chat: PeerId) -> Result<enums::InputChannel, Error> {
        self.peers().input_channel(chat).ok_or(Error::PeerNotCached(chat))
    }
}

/// The messages in a list of them, without the empty ones.
pub(super) fn messages_of(messages: enums::messages::Messages) -> Vec<Message> {
    let messages = match messages {
        enums::messages::Messages::Messages(m) => m.messages,
        enums::messages::Messages::Slice(m) => m.messages,
        enums::messages::Messages::ChannelMessages(m) => m.messages,
        enums::messages::Messages::NotModified(_) => Vec::new(),
    };
    messages
        .into_iter()
        .filter(|message| !matches!(message, enums::Message::Empty(_)))
        .map(Message::from)
        .collect()
}

/// Where a [`MessageIter`] reads from.
enum Source {
    History(PeerId),
    Search {
        chat: PeerId,
        query: String,
    },
    Global {
        query: String,
        /// Where the last page ended, as the server says.
        offset_rate: i32,
        offset_peer: enums::InputPeer,
    },
    /// Public channel posts, by a hashtag or by words.
    Posts {
        hashtag: Option<String>,
        query: Option<String>,
        offset_rate: i32,
        offset_peer: enums::InputPeer,
    },
    /// A thread: a message's replies, or a channel post's comments.
    Replies {
        chat: PeerId,
        message_id: i32,
    },
    /// The messages saved from a chat in Saved Messages, or with a parent,
    /// a chat in a channel's direct messages.
    Saved {
        parent: Option<PeerId>,
        chat: PeerId,
    },
    /// Messages that mention this account and that it hasn't read.
    UnreadMentions {
        chat: PeerId,
        topic: Option<i32>,
    },
}

/// Messages, newest first, fetched a page at a time as they are read:
/// a chat's history ([`Client::history`]), or what a search found
/// ([`Client::search_messages`], [`Client::search_global`]).
pub struct MessageIter {
    client: Client,
    source: Source,
    filter: enums::MessagesFilter,
    from: Option<PeerId>,
    peer: Option<enums::InputPeer>,
    /// Older than this message; 0 for the newest.
    offset_id: i32,
    remaining: Option<usize>,
    buffer: VecDeque<Message>,
    done: bool,
}

impl MessageIter {
    fn new(client: &Client, source: Source) -> Self {
        Self {
            client: client.clone(),
            source,
            filter: enums::MessagesFilter::InputMessagesFilterEmpty,
            from: None,
            peer: None,
            offset_id: 0,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Reads no more than this many messages.
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    /// Starts with the messages older than this one.
    pub fn offset_id(mut self, message_id: i32) -> Self {
        self.offset_id = message_id;
        self
    }

    /// Only messages of a kind, such as `InputMessagesFilterPhotos`. For
    /// searches only: a chat's history has every message.
    pub fn filter(mut self, filter: enums::MessagesFilter) -> Self {
        self.filter = filter;
        self
    }

    /// Only messages that this user sent. For searches in a chat only.
    pub fn from(mut self, sender: PeerId) -> Self {
        self.from = Some(sender);
        self
    }

    /// The next message, older than the last; `None` once there are no more.
    pub async fn next(&mut self) -> Result<Option<Message>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let message = self.buffer.pop_front();
        if message.is_some() {
            if let Some(remaining) = &mut self.remaining {
                *remaining -= 1;
            }
        }
        Ok(message)
    }

    /// The chat's peer, looked up once.
    async fn peer(&mut self, chat: PeerId) -> Result<enums::InputPeer, Error> {
        if let Some(peer) = &self.peer {
            return Ok(peer.clone());
        }
        let peer = self.client.input_peer(chat).await?;
        self.peer = Some(peer.clone());
        Ok(peer)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let answer = match &self.source {
            Source::History(chat) => {
                let chat = *chat;
                let request = functions::messages::GetHistory {
                    peer: self.peer(chat).await?,
                    offset_id: self.offset_id,
                    offset_date: 0,
                    add_offset: 0,
                    limit: limit as i32,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                };
                self.client.invoke(&request).await?
            }
            Source::Search { chat, query } => {
                let (chat, q) = (*chat, query.clone());
                let from_id = match self.from {
                    Some(from) => Some(self.client.input_peer(from).await?),
                    None => None,
                };
                let request = functions::messages::Search {
                    peer: self.peer(chat).await?,
                    q,
                    from_id,
                    saved_peer_id: None,
                    saved_reaction: None,
                    top_msg_id: None,
                    filter: self.filter.clone(),
                    min_date: 0,
                    max_date: 0,
                    offset_id: self.offset_id,
                    add_offset: 0,
                    limit: limit as i32,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                };
                self.client.invoke(&request).await?
            }
            Source::Replies { chat, message_id } => {
                let (chat, msg_id) = (*chat, *message_id);
                let request = functions::messages::GetReplies {
                    peer: self.peer(chat).await?,
                    msg_id,
                    offset_id: self.offset_id,
                    offset_date: 0,
                    add_offset: 0,
                    limit: limit as i32,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                };
                self.client.invoke(&request).await?
            }
            Source::Saved { parent, chat } => {
                let (parent, chat) = (*parent, *chat);
                let parent_peer = match parent {
                    Some(parent) => Some(self.client.input_peer(parent).await?),
                    None => None,
                };
                let request = functions::messages::GetSavedHistory {
                    parent_peer,
                    peer: self.peer(chat).await?,
                    offset_id: self.offset_id,
                    offset_date: 0,
                    add_offset: 0,
                    limit: limit as i32,
                    max_id: 0,
                    min_id: 0,
                    hash: 0,
                };
                self.client.invoke(&request).await?
            }
            Source::UnreadMentions { chat, topic } => {
                let (chat, top_msg_id) = (*chat, *topic);
                let request = functions::messages::GetUnreadMentions {
                    peer: self.peer(chat).await?,
                    top_msg_id,
                    offset_id: self.offset_id,
                    add_offset: 0,
                    limit: limit as i32,
                    max_id: 0,
                    min_id: 0,
                };
                self.client.invoke(&request).await?
            }
            Source::Global {
                query,
                offset_rate,
                offset_peer,
            } => {
                let request = functions::messages::SearchGlobal {
                    broadcasts_only: false,
                    groups_only: false,
                    users_only: false,
                    folder_id: None,
                    community: None,
                    q: query.clone(),
                    filter: self.filter.clone(),
                    min_date: 0,
                    max_date: 0,
                    offset_rate: *offset_rate,
                    offset_peer: offset_peer.clone(),
                    offset_id: self.offset_id,
                    limit: limit as i32,
                };
                self.client.invoke(&request).await?
            }
            Source::Posts {
                hashtag,
                query,
                offset_rate,
                offset_peer,
            } => {
                let request = functions::channels::SearchPosts {
                    hashtag: hashtag.clone(),
                    query: query.clone(),
                    offset_rate: *offset_rate,
                    offset_peer: offset_peer.clone(),
                    offset_id: self.offset_id,
                    limit: limit as i32,
                    allow_paid_stars: None,
                };
                self.client.invoke(&request).await?
            }
        };
        // A plain list is everything there is; a part of it says how much.
        let whole = matches!(answer, enums::messages::Messages::Messages(_));
        let next_rate = match &answer {
            enums::messages::Messages::Slice(slice) => slice.next_rate,
            _ => None,
        };
        let messages = messages_of(answer);
        self.client.remember_messages(&messages);
        // A page that doesn't move on would come again forever.
        let stuck = messages.last().is_some_and(|last| last.id() == self.offset_id);
        self.done = whole || messages.len() < limit || stuck;
        if let Some(last) = messages.last() {
            self.offset_id = last.id();
            if let Source::Global {
                offset_rate,
                offset_peer,
                ..
            }
            | Source::Posts {
                offset_rate,
                offset_peer,
                ..
            } = &mut self.source
            {
                // A search across chats goes on from the last message's chat.
                *offset_rate = next_rate.unwrap_or(last.date());
                *offset_peer = last
                    .chat()
                    .and_then(|chat| self.client.peers().input_peer(chat))
                    .unwrap_or(enums::InputPeer::Empty);
            }
        }
        self.buffer.extend(messages);
        Ok(())
    }
}

/// An edit that leaves the text alone: only media, or only buttons.
fn only_edit(
    peer: enums::InputPeer,
    id: i32,
    media: Option<enums::InputMedia>,
    reply_markup: Option<enums::ReplyMarkup>,
) -> functions::messages::EditMessage {
    functions::messages::EditMessage {
        no_webpage: false,
        invert_media: false,
        peer,
        id,
        message: None,
        media,
        reply_markup,
        entities: None,
        schedule_date: None,
        schedule_repeat_period: None,
        quick_reply_shortcut_id: None,
        rich_message: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types_come_from_extensions() {
        assert_eq!(mime_type("photo.JPG"), "image/jpeg");
        assert_eq!(mime_type("song.mp3"), "audio/mpeg");
        assert_eq!(mime_type("archive.tar.zip"), "application/zip");
        assert_eq!(mime_type("README"), "application/octet-stream");
    }

    #[test]
    fn a_reply_in_a_topic_names_both() {
        let reply = |message: InputMessage| match message.input_reply_to() {
            Some(enums::InputReplyTo::Message(reply)) => Some((reply.reply_to_msg_id, reply.top_msg_id)),
            _ => None,
        };
        assert_eq!(reply(InputMessage::text("x")), None);
        assert_eq!(reply(InputMessage::text("x").reply_to(5)), Some((5, None)));
        assert_eq!(reply(InputMessage::text("x").topic(3)), Some((3, Some(3))));
        assert_eq!(reply(InputMessage::text("x").topic(3).reply_to(5)), Some((5, Some(3))));
    }

    #[test]
    fn sent_messages_are_found_by_random_id() {
        let message = |id: i32| -> enums::Message {
            types::MessageEmpty {
                id,
                peer_id: Some(PeerId::User(5).to_peer()),
            }
            .into()
        };
        let updates = vec![
            types::UpdateMessageID { id: 11, random_id: 2 }.into(),
            types::UpdateMessageID { id: 10, random_id: 1 }.into(),
            types::UpdateNewMessage {
                message: message(10),
                pts: 1,
                pts_count: 1,
            }
            .into(),
            types::UpdateNewMessage {
                message: message(11),
                pts: 2,
                pts_count: 1,
            }
            .into(),
        ];
        let found: Vec<Option<i32>> = sent_messages(&updates, &[1, 2, 3])
            .into_iter()
            .map(|message| message.map(|message| message.id()))
            .collect();
        assert_eq!(found, vec![Some(10), Some(11), None]);
    }

    #[test]
    fn messages_sent_for_a_business_account_are_found_in_order() {
        let business = |id: i32| -> enums::Update {
            types::UpdateBotNewBusinessMessage {
                connection_id: "conn".into(),
                message: types::MessageEmpty { id, peer_id: None }.into(),
                reply_to_message: None,
                qts: 0,
            }
            .into()
        };
        let ids = |updates: &[enums::Update], random_ids: &[i64]| -> Vec<Option<i32>> {
            sent_messages(updates, random_ids)
                .into_iter()
                .map(|message| message.map(|message| message.id()))
                .collect()
        };
        assert_eq!(ids(&[business(7), business(8)], &[1, 2, 3]), [Some(7), Some(8), None]);
        // With ids, they go by them.
        let updates = [
            types::UpdateMessageID { id: 8, random_id: 1 }.into(),
            business(7),
            business(8),
        ];
        assert_eq!(ids(&updates, &[1]), [Some(8)]);
    }
}
