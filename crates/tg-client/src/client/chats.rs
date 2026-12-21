//! Dialogs, chats and their members: listing, describing, joining,
//! creating and running them.

use std::collections::{HashMap, HashSet, VecDeque};

use tg_tl::{enums, functions, types};

use super::{Client, Message};
use crate::peers::{CachedPeer, PeerCache, PeerId, PeerKind};
use crate::Error;

/// How many dialogs one request lists at most.
const DIALOG_BATCH: usize = 100;
/// How many members of a channel one request lists at most.
const MEMBER_BATCH: usize = 200;
/// The folder that archived chats are in.
const ARCHIVE: i32 = 1;

/// One of the account's chats, as its chat list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    /// The user, group or channel.
    pub chat: CachedPeer,
    /// The newest message in it, if there is one.
    pub last_message: Option<Message>,
    pub raw: types::Dialog,
}

impl Dialog {
    pub fn id(&self) -> PeerId {
        self.chat.id
    }

    pub fn unread_count(&self) -> i32 {
        self.raw.unread_count
    }

    pub fn unread_mentions_count(&self) -> i32 {
        self.raw.unread_mentions_count
    }

    /// Whether it is marked as unread by hand.
    pub fn marked_unread(&self) -> bool {
        self.raw.unread_mark
    }

    pub fn pinned(&self) -> bool {
        self.raw.pinned
    }

    pub fn archived(&self) -> bool {
        self.raw.folder_id == Some(ARCHIVE)
    }
}

/// The account's chats, in the order of the chat list: pinned ones first,
/// then by their newest message. See [`Client::dialogs`].
pub struct DialogIter {
    client: Client,
    folder: Option<i32>,
    offset_date: i32,
    offset_id: i32,
    offset_peer: enums::InputPeer,
    remaining: Option<usize>,
    buffer: VecDeque<Dialog>,
    /// A chat that moved while the list was read can come twice.
    seen: HashSet<PeerId>,
    done: bool,
}

impl DialogIter {
    /// Reads no more than this many chats.
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    /// The archived chats, in place of the others.
    pub fn archived(mut self) -> Self {
        self.folder = Some(ARCHIVE);
        self
    }

    pub async fn next(&mut self) -> Result<Option<Dialog>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        while self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let dialog = self.buffer.pop_front();
        if dialog.is_some() {
            if let Some(remaining) = &mut self.remaining {
                *remaining -= 1;
            }
        }
        Ok(dialog)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(DIALOG_BATCH).min(DIALOG_BATCH);
        let request = functions::messages::GetDialogs {
            exclude_pinned: false,
            folder_id: self.folder,
            offset_date: self.offset_date,
            offset_id: self.offset_id,
            offset_peer: self.offset_peer.clone(),
            limit: limit as i32,
            hash: 0,
        };
        let answer = self.client.invoke(&request).await?;
        let (whole, dialogs, messages) = match &answer {
            enums::messages::Dialogs::Dialogs(page) => (true, &page.dialogs, &page.messages),
            enums::messages::Dialogs::Slice(page) => (false, &page.dialogs, &page.messages),
            enums::messages::Dialogs::NotModified(_) => {
                self.done = true;
                return Ok(());
            }
        };
        // The page's own users and chats, so that each dialog is described
        // even when the client's cache keeps nothing for it, as for a min peer.
        let mut page = PeerCache::new();
        page.extend_from(&answer);
        let messages: HashMap<(PeerId, i32), &enums::Message> = messages
            .iter()
            .filter_map(|raw| {
                let message = Message::from(raw.clone());
                Some(((message.chat()?, message.id()), raw))
            })
            .collect();

        let mut new = 0;
        let mut last = None;
        for dialog in dialogs {
            let enums::Dialog::Dialog(dialog) = dialog else {
                // Folders and communities group other chats.
                continue;
            };
            let id = PeerId::from_peer(&dialog.peer);
            let last_message = messages
                .get(&(id, dialog.top_message))
                .map(|raw| Message::from((*raw).clone()));
            if let Some(message) = &last_message {
                last = Some((id, message.id(), message.date()));
            }
            let Some(chat) = self.client.cached_peer(id).or_else(|| page.get(id).cloned()) else {
                continue;
            };
            if self.seen.insert(id) {
                new += 1;
                self.buffer.push_back(Dialog {
                    chat,
                    last_message,
                    raw: dialog.clone(),
                });
            }
        }
        // The next page starts after the last chat with a message.
        match last {
            Some((id, message_id, date)) if !whole && dialogs.len() >= limit && new > 0 => {
                self.offset_id = message_id;
                self.offset_date = date;
                self.offset_peer = match self.client.input_peer(id).await {
                    Ok(peer) => peer,
                    Err(_) => page
                        .get(id)
                        .and_then(CachedPeer::input_peer)
                        .unwrap_or(enums::InputPeer::Empty),
                };
            }
            _ => self.done = true,
        }
        Ok(())
    }
}

/// What a chat's full description holds, by the kind of chat.
#[derive(Debug, Clone, PartialEq)]
pub enum FullChat {
    User(Box<types::UserFull>),
    Group(Box<types::ChatFull>),
    Channel(Box<types::ChannelFull>),
}

/// A chat, described in full: what the chat list doesn't say.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatInfo {
    pub chat: CachedPeer,
    /// The user's bio, or the group's or channel's description.
    pub about: Option<String>,
    /// How many members a group or channel has. Hidden for some channels.
    pub members_count: Option<i32>,
    pub pinned_message_id: Option<i32>,
    /// A channel's discussion group, or a group's channel.
    pub linked_chat: Option<PeerId>,
    pub full: FullChat,
}

/// What a member is in a group or channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberStatus {
    Creator,
    Admin,
    Member,
    /// A member who may not do some things.
    Restricted,
    /// Removed, and can't come back until unbanned.
    Banned,
    /// Left, or was removed.
    Left,
}

/// A member of a group or channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// A user, or for bans, possibly a channel.
    pub peer: PeerId,
    /// What the peer cache knows about it.
    pub user: Option<CachedPeer>,
    pub status: MemberStatus,
    /// The title that an admin or member shows.
    pub rank: Option<String>,
    /// When they joined, or were promoted, restricted or banned.
    pub date: Option<i32>,
    pub admin_rights: Option<types::ChatAdminRights>,
    pub banned_rights: Option<types::ChatBannedRights>,
}

impl Member {
    pub(crate) fn of_channel(participant: &enums::ChannelParticipant) -> Self {
        use enums::ChannelParticipant as P;
        let member = |user_id: i64, status| Self {
            peer: PeerId::User(user_id),
            user: None,
            status,
            rank: None,
            date: None,
            admin_rights: None,
            banned_rights: None,
        };
        match participant {
            P::ChannelParticipant(p) => Self {
                rank: p.rank.clone(),
                date: Some(p.date),
                ..member(p.user_id, MemberStatus::Member)
            },
            P::ChannelParticipantSelf(p) => Self {
                rank: p.rank.clone(),
                date: Some(p.date),
                ..member(p.user_id, MemberStatus::Member)
            },
            P::Creator(p) => Self {
                rank: p.rank.clone(),
                admin_rights: Some(admin_rights(&p.admin_rights)),
                ..member(p.user_id, MemberStatus::Creator)
            },
            P::Admin(p) => Self {
                rank: p.rank.clone(),
                date: Some(p.date),
                admin_rights: Some(admin_rights(&p.admin_rights)),
                ..member(p.user_id, MemberStatus::Admin)
            },
            P::Banned(p) => {
                let enums::ChatBannedRights::ChatBannedRights(rights) = &p.banned_rights;
                let status = if rights.view_messages {
                    MemberStatus::Banned
                } else if p.left {
                    MemberStatus::Left
                } else {
                    MemberStatus::Restricted
                };
                Self {
                    peer: PeerId::from_peer(&p.peer),
                    rank: p.rank.clone(),
                    date: Some(p.date),
                    banned_rights: Some(rights.clone()),
                    ..member(0, status)
                }
            }
            P::Left(p) => Self {
                peer: PeerId::from_peer(&p.peer),
                ..member(0, MemberStatus::Left)
            },
        }
    }

    pub(crate) fn of_group(participant: &enums::ChatParticipant) -> Self {
        let (user_id, status, date, rank) = match participant {
            enums::ChatParticipant::ChatParticipant(p) => (p.user_id, MemberStatus::Member, Some(p.date), &p.rank),
            enums::ChatParticipant::Creator(p) => (p.user_id, MemberStatus::Creator, None, &p.rank),
            enums::ChatParticipant::Admin(p) => (p.user_id, MemberStatus::Admin, Some(p.date), &p.rank),
        };
        Self {
            peer: PeerId::User(user_id),
            user: None,
            status,
            rank: rank.clone(),
            date,
            admin_rights: None,
            banned_rights: None,
        }
    }
}

fn admin_rights(rights: &enums::ChatAdminRights) -> types::ChatAdminRights {
    let enums::ChatAdminRights::ChatAdminRights(rights) = rights;
    rights.clone()
}

/// Which members to list. See [`MemberIter::filter`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MemberFilter {
    /// Everyone, the most recently active first.
    #[default]
    Recent,
    Admins,
    Bots,
    /// Members whose name or username contains this.
    Search(String),
    /// Restricted members whose name contains this (all with "").
    Restricted(String),
    /// Banned members whose name contains this (all with "").
    Banned(String),
}

/// The members of a group or channel. See [`Client::members`].
pub struct MemberIter {
    client: Client,
    chat: PeerId,
    filter: MemberFilter,
    offset: usize,
    remaining: Option<usize>,
    buffer: VecDeque<Member>,
    done: bool,
}

impl MemberIter {
    /// Reads no more than this many members.
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub fn filter(mut self, filter: MemberFilter) -> Self {
        self.filter = filter;
        self
    }

    pub async fn next(&mut self) -> Result<Option<Member>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let member = self.buffer.pop_front();
        if member.is_some() {
            if let Some(remaining) = &mut self.remaining {
                *remaining -= 1;
            }
        }
        Ok(member)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let members: Vec<Member> = match self.chat {
            PeerId::Channel(_) => {
                let limit = self.remaining.unwrap_or(MEMBER_BATCH).min(MEMBER_BATCH);
                let filter = match &self.filter {
                    MemberFilter::Recent => enums::ChannelParticipantsFilter::ChannelParticipantsRecent,
                    MemberFilter::Admins => enums::ChannelParticipantsFilter::ChannelParticipantsAdmins,
                    MemberFilter::Bots => enums::ChannelParticipantsFilter::ChannelParticipantsBots,
                    MemberFilter::Search(q) => types::ChannelParticipantsSearch { q: q.clone() }.into(),
                    // The schema says "banned" for restricted and "kicked" for banned.
                    MemberFilter::Restricted(q) => types::ChannelParticipantsBanned { q: q.clone() }.into(),
                    MemberFilter::Banned(q) => types::ChannelParticipantsKicked { q: q.clone() }.into(),
                };
                let request = functions::channels::GetParticipants {
                    channel: self.client.input_channel(self.chat)?,
                    filter,
                    offset: self.offset as i32,
                    limit: limit as i32,
                    hash: 0,
                };
                let enums::channels::ChannelParticipants::ChannelParticipants(page) =
                    self.client.invoke(&request).await?
                else {
                    self.done = true;
                    return Ok(());
                };
                self.offset += page.participants.len();
                self.done = page.participants.len() < limit || self.offset >= page.count.max(0) as usize;
                page.participants.iter().map(Member::of_channel).collect()
            }
            PeerId::Chat(_) => {
                // A basic group lists all its members at once.
                self.done = true;
                let info = self.client.get_chat(self.chat).await?;
                let FullChat::Group(full) = info.full else {
                    return Err(Error::Unexpected("a basic group came back as something else"));
                };
                let members = match &full.participants {
                    enums::ChatParticipants::ChatParticipants(list) => list.participants.clone(),
                    enums::ChatParticipants::Forbidden(forbidden) => {
                        forbidden.self_participant.clone().into_iter().collect()
                    }
                };
                let cache = self.client.peers();
                members
                    .iter()
                    .map(Member::of_group)
                    .filter(|member| {
                        let user = cache.get(member.peer);
                        match &self.filter {
                            MemberFilter::Recent => true,
                            MemberFilter::Admins => {
                                matches!(member.status, MemberStatus::Creator | MemberStatus::Admin)
                            }
                            MemberFilter::Bots => user.is_some_and(|user| user.kind == PeerKind::Bot),
                            MemberFilter::Search(q) => {
                                let q = q.to_lowercase();
                                user.is_some_and(|user| {
                                    user.name.to_lowercase().contains(&q)
                                        || user
                                            .username
                                            .as_ref()
                                            .is_some_and(|name| name.to_lowercase().contains(&q))
                                })
                            }
                            // Basic groups have no restrictions or bans of their own.
                            MemberFilter::Restricted(_) | MemberFilter::Banned(_) => false,
                        }
                    })
                    .collect()
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: self.chat,
                    need: "a group or channel",
                })
            }
        };
        let cache = self.client.peers();
        self.buffer.extend(members.into_iter().map(|mut member| {
            member.user = cache.get(member.peer).cloned();
            member
        }));
        Ok(())
    }
}

/// What members of a group may do. Each is allowed when `true`.
///
/// [`Permissions::default`] allows nothing; [`Permissions::all`] allows everything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Permissions {
    pub send_messages: bool,
    pub send_photos: bool,
    pub send_videos: bool,
    pub send_round_videos: bool,
    pub send_audios: bool,
    pub send_voices: bool,
    pub send_documents: bool,
    /// Stickers, GIFs, games and inline bots' results.
    pub send_stickers: bool,
    pub send_polls: bool,
    pub embed_links: bool,
    pub send_reactions: bool,
    pub change_info: bool,
    pub invite_users: bool,
    pub pin_messages: bool,
    pub manage_topics: bool,
}

impl Permissions {
    pub fn all() -> Self {
        Self {
            send_messages: true,
            send_photos: true,
            send_videos: true,
            send_round_videos: true,
            send_audios: true,
            send_voices: true,
            send_documents: true,
            send_stickers: true,
            send_polls: true,
            embed_links: true,
            send_reactions: true,
            change_info: true,
            invite_users: true,
            pin_messages: true,
            manage_topics: true,
        }
    }

    /// The rights that the server takes: what is *not* allowed, until a
    /// date (0 for always).
    pub fn to_banned_rights(self, until_date: i32) -> types::ChatBannedRights {
        let media = [
            self.send_photos,
            self.send_videos,
            self.send_round_videos,
            self.send_audios,
            self.send_voices,
            self.send_documents,
        ];
        let nothing_sent = !self.send_messages && !self.send_stickers && !self.send_polls && !media.contains(&true);
        types::ChatBannedRights {
            view_messages: false,
            send_messages: nothing_sent,
            send_media: !media.contains(&true),
            send_stickers: !self.send_stickers,
            send_gifs: !self.send_stickers,
            send_games: !self.send_stickers,
            send_inline: !self.send_stickers,
            embed_links: !self.embed_links,
            send_polls: !self.send_polls,
            change_info: !self.change_info,
            invite_users: !self.invite_users,
            pin_messages: !self.pin_messages,
            manage_topics: !self.manage_topics,
            send_photos: !self.send_photos,
            send_videos: !self.send_videos,
            send_roundvideos: !self.send_round_videos,
            send_audios: !self.send_audios,
            send_voices: !self.send_voices,
            send_docs: !self.send_documents,
            send_plain: !self.send_messages,
            edit_rank: false,
            send_reactions: !self.send_reactions,
            manage_linked_peers: false,
            until_date,
        }
    }
}

/// What an admin may do. [`AdminRights::default`] is nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdminRights {
    pub change_info: bool,
    /// In channels.
    pub post_messages: bool,
    /// Others' messages, in channels.
    pub edit_messages: bool,
    pub delete_messages: bool,
    pub ban_users: bool,
    pub invite_users: bool,
    pub pin_messages: bool,
    pub add_admins: bool,
    /// Posts as the group rather than as themselves.
    pub anonymous: bool,
    pub manage_call: bool,
    pub manage_topics: bool,
    pub post_stories: bool,
    pub edit_stories: bool,
    pub delete_stories: bool,
    pub manage_direct_messages: bool,
    /// Everything else an admin may do, such as seeing the admin log.
    pub other: bool,
}

impl AdminRights {
    /// Everything but staying anonymous.
    pub fn all() -> Self {
        Self {
            change_info: true,
            post_messages: true,
            edit_messages: true,
            delete_messages: true,
            ban_users: true,
            invite_users: true,
            pin_messages: true,
            add_admins: true,
            anonymous: false,
            manage_call: true,
            manage_topics: true,
            post_stories: true,
            edit_stories: true,
            delete_stories: true,
            manage_direct_messages: true,
            other: true,
        }
    }

    pub fn to_raw(self) -> types::ChatAdminRights {
        types::ChatAdminRights {
            change_info: self.change_info,
            post_messages: self.post_messages,
            edit_messages: self.edit_messages,
            delete_messages: self.delete_messages,
            ban_users: self.ban_users,
            invite_users: self.invite_users,
            pin_messages: self.pin_messages,
            add_admins: self.add_admins,
            anonymous: self.anonymous,
            manage_call: self.manage_call,
            other: self.other,
            manage_topics: self.manage_topics,
            post_stories: self.post_stories,
            edit_stories: self.edit_stories,
            delete_stories: self.delete_stories,
            manage_direct_messages: self.manage_direct_messages,
            manage_ranks: false,
            manage_linked_peers: false,
            manage_welcome_messages: false,
        }
    }
}

/// The hash of an invite link (`t.me/+HASH`, `t.me/joinchat/HASH`,
/// `tg://join?invite=HASH`), if it is one.
fn invite_hash(link: &str) -> Option<&str> {
    let link = link.trim();
    if let Some(hash) = link.strip_prefix("tg://join?invite=") {
        return Some(hash);
    }
    let path = link
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.");
    let path = ["t.me/", "telegram.me/", "telegram.dog/"]
        .iter()
        .find_map(|host| path.strip_prefix(host))
        .unwrap_or(path);
    path.strip_prefix('+')
        .or_else(|| path.strip_prefix("joinchat/"))
        .map(|hash| hash.trim_end_matches('/'))
        .filter(|hash| !hash.is_empty())
}

/// A username out of a `t.me` link, or as it is, without `@`.
fn username_of(target: &str) -> &str {
    let target = target.trim();
    let path = target
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.");
    let path = ["t.me/", "telegram.me/", "telegram.dog/"]
        .iter()
        .find_map(|host| path.strip_prefix(host))
        .unwrap_or(target);
    path.trim_start_matches('@')
        .split(['/', '?'])
        .next()
        .unwrap_or_default()
}

/// The groups and channels that some updates are about.
fn chats_in(updates: &enums::Updates) -> Vec<PeerId> {
    let chats = match updates {
        enums::Updates::Updates(updates) => &updates.chats,
        enums::Updates::Combined(updates) => &updates.chats,
        _ => return Vec::new(),
    };
    chats
        .iter()
        .filter_map(|chat| match chat {
            enums::Chat::Chat(chat) => Some(PeerId::Chat(chat.id)),
            enums::Chat::Forbidden(chat) => Some(PeerId::Chat(chat.id)),
            enums::Chat::Channel(chat) => Some(PeerId::Channel(chat.id)),
            enums::Chat::ChannelForbidden(chat) => Some(PeerId::Channel(chat.id)),
            _ => None,
        })
        .collect()
}

impl Client {
    /// The account's chats, as its chat list shows them, a hundred at a time.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client) -> Result<(), tg_client::Error> {
    /// let mut dialogs = client.dialogs();
    /// while let Some(dialog) = dialogs.next().await? {
    ///     println!("{} ({} unread)", dialog.chat.name, dialog.unread_count());
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Every chat goes into the peer cache, so requests can name it after.
    pub fn dialogs(&self) -> DialogIter {
        DialogIter {
            client: self.clone(),
            folder: None,
            offset_date: 0,
            offset_id: 0,
            offset_peer: enums::InputPeer::Empty,
            remaining: None,
            buffer: VecDeque::new(),
            seen: HashSet::new(),
            done: false,
        }
    }

    /// A user, group or channel, described in full: a bio or description,
    /// the member count, the pinned message and so on.
    pub async fn get_chat(&self, chat: PeerId) -> Result<ChatInfo, Error> {
        let (about, members_count, pinned_message_id, linked_chat, full) = match chat {
            PeerId::User(_) => {
                let id = match self.input_peer(chat).await? {
                    enums::InputPeer::InputPeerSelf => enums::InputUser::InputUserSelf,
                    _ => self.peers().input_user(chat).ok_or(Error::PeerNotCached(chat))?,
                };
                let enums::users::UserFull::UserFull(answer) =
                    self.invoke(&functions::users::GetFullUser { id }).await?;
                let enums::UserFull::UserFull(full) = answer.full_user;
                let pinned = full.pinned_msg_id;
                (full.about.clone(), None, pinned, None, FullChat::User(Box::new(full)))
            }
            PeerId::Chat(chat_id) | PeerId::Channel(chat_id) => {
                let enums::messages::ChatFull::ChatFull(answer) = match chat {
                    PeerId::Chat(_) => self.invoke(&functions::messages::GetFullChat { chat_id }).await?,
                    _ => {
                        let channel = self.input_channel(chat)?;
                        self.invoke(&functions::channels::GetFullChannel { channel }).await?
                    }
                };
                match answer.full_chat {
                    enums::ChatFull::ChatFull(full) => {
                        let count = match &full.participants {
                            enums::ChatParticipants::ChatParticipants(list) => Some(list.participants.len() as i32),
                            enums::ChatParticipants::Forbidden(_) => None,
                        };
                        let pinned = full.pinned_msg_id;
                        (
                            Some(full.about.clone()),
                            count,
                            pinned,
                            None,
                            FullChat::Group(Box::new(full)),
                        )
                    }
                    enums::ChatFull::ChannelFull(full) => {
                        let linked = full.linked_chat_id.map(PeerId::Channel);
                        let (count, pinned) = (full.participants_count, full.pinned_msg_id);
                        let about = Some(full.about.clone());
                        (about, count, pinned, linked, FullChat::Channel(Box::new(full)))
                    }
                    _ => return Err(Error::Unexpected("a chat's description is of an unknown kind")),
                }
            }
        };
        let chat = self.cached_peer(chat).ok_or(Error::PeerNotCached(chat))?;
        Ok(ChatInfo {
            chat,
            about: about.filter(|about| !about.is_empty()),
            members_count,
            pinned_message_id,
            linked_chat,
            full,
        })
    }

    /// The members of a group or channel. A channel lists them two hundred
    /// at a time; a basic group all at once.
    pub fn members(&self, chat: PeerId) -> MemberIter {
        MemberIter {
            client: self.clone(),
            chat,
            filter: MemberFilter::default(),
            offset: 0,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// One member of a group or channel; `None` if they aren't in it.
    pub async fn get_member(&self, chat: PeerId, member: PeerId) -> Result<Option<Member>, Error> {
        match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::GetParticipant {
                    channel: self.input_channel(chat)?,
                    participant: self.input_peer(member).await?,
                };
                match self.invoke(&request).await {
                    Ok(enums::channels::ChannelParticipant::ChannelParticipant(answer)) => {
                        let mut found = Member::of_channel(&answer.participant);
                        found.user = self.cached_peer(found.peer);
                        Ok(Some(found))
                    }
                    Err(Error::Rpc(error)) if error.is("USER_NOT_PARTICIPANT") => Ok(None),
                    Err(error) => Err(error),
                }
            }
            _ => {
                let mut members = self.members(chat);
                while let Some(found) = members.next().await? {
                    if found.peer == member {
                        return Ok(Some(found));
                    }
                }
                Ok(None)
            }
        }
    }

    /// The user as requests name it, for member changes.
    pub(super) async fn input_user(&self, user: PeerId) -> Result<enums::InputUser, Error> {
        match self.input_peer(user).await? {
            enums::InputPeer::InputPeerSelf => Ok(enums::InputUser::InputUserSelf),
            enums::InputPeer::User(_) | enums::InputPeer::UserFromMessage(_) => {
                self.peers().input_user(user).ok_or(Error::PeerNotCached(user))
            }
            _ => Err(Error::WrongPeer {
                peer: user,
                need: "a user",
            }),
        }
    }

    /// Adds users to a group or channel. Returns those who couldn't be
    /// added, as when their privacy settings don't allow it.
    pub async fn add_members(&self, chat: PeerId, users: &[PeerId]) -> Result<Vec<PeerId>, Error> {
        let mut input = Vec::with_capacity(users.len());
        for user in users {
            input.push(self.input_user(*user).await?);
        }
        let mut answers = Vec::new();
        match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::InviteToChannel {
                    channel: self.input_channel(chat)?,
                    users: input,
                };
                answers.push(self.invoke(&request).await?);
            }
            PeerId::Chat(chat_id) => {
                for user_id in input {
                    let request = functions::messages::AddChatUser {
                        chat_id,
                        user_id,
                        fwd_limit: 100,
                    };
                    answers.push(self.invoke(&request).await?);
                }
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: chat,
                    need: "a group or channel",
                })
            }
        }
        let mut missing = Vec::new();
        for enums::messages::InvitedUsers::InvitedUsers(answer) in answers {
            self.feed_updates(answer.updates);
            missing.extend(answer.missing_invitees.iter().map(|missing| {
                let enums::MissingInvitee::MissingInvitee(missing) = missing;
                PeerId::User(missing.user_id)
            }));
        }
        Ok(missing)
    }

    /// Removes a member from a group or channel. In a channel or
    /// supergroup they can't come back until unbanned, or until
    /// `until_date` (seconds since 1970) if given.
    pub async fn ban_member(&self, chat: PeerId, member: PeerId, until_date: Option<i32>) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                let mut rights = Permissions::default().to_banned_rights(until_date.unwrap_or(0));
                rights.view_messages = true;
                self.edit_banned(chat, member, rights).await
            }
            PeerId::Chat(chat_id) => {
                let request = functions::messages::DeleteChatUser {
                    revoke_history: false,
                    chat_id,
                    user_id: self.input_user(member).await?,
                };
                self.invoke(&request).await?;
                Ok(())
            }
            PeerId::User(_) => Err(Error::WrongPeer {
                peer: chat,
                need: "a group or channel",
            }),
        }
    }

    /// Lets a banned member come back, and lifts their restrictions. Basic
    /// groups have no bans, so there it does nothing.
    pub async fn unban_member(&self, chat: PeerId, member: PeerId) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                self.edit_banned(chat, member, Permissions::all().to_banned_rights(0))
                    .await
            }
            _ => Ok(()),
        }
    }

    /// Removes a member, who may come back: a ban, then an unban.
    pub async fn kick_member(&self, chat: PeerId, member: PeerId) -> Result<(), Error> {
        self.ban_member(chat, member, None).await?;
        self.unban_member(chat, member).await
    }

    /// Limits what one member of a supergroup may do, for good or until
    /// `until_date`.
    pub async fn restrict_member(
        &self,
        chat: PeerId,
        member: PeerId,
        permissions: Permissions,
        until_date: Option<i32>,
    ) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                self.edit_banned(chat, member, permissions.to_banned_rights(until_date.unwrap_or(0)))
                    .await
            }
            _ => Err(Error::WrongPeer {
                peer: chat,
                need: "a supergroup",
            }),
        }
    }

    async fn edit_banned(&self, chat: PeerId, member: PeerId, rights: types::ChatBannedRights) -> Result<(), Error> {
        let request = functions::channels::EditBanned {
            channel: self.input_channel(chat)?,
            participant: self.input_peer(member).await?,
            banned_rights: rights.into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// What every member of a group may do, unless an admin.
    pub async fn set_permissions(&self, chat: PeerId, permissions: Permissions) -> Result<(), Error> {
        let request = functions::messages::EditChatDefaultBannedRights {
            peer: self.input_peer(chat).await?,
            banned_rights: permissions.to_banned_rights(0).into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Makes a member an admin with these rights, or with none, no longer
    /// one. A basic group's admins all have the same rights, so there any
    /// right makes them an admin. `rank` is the title shown next to them.
    pub async fn promote_member(
        &self,
        chat: PeerId,
        user: PeerId,
        rights: AdminRights,
        rank: Option<&str>,
    ) -> Result<(), Error> {
        let user_id = self.input_user(user).await?;
        match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::EditAdmin {
                    channel: self.input_channel(chat)?,
                    user_id,
                    admin_rights: rights.to_raw().into(),
                    rank: rank.map(str::to_owned),
                };
                self.invoke(&request).await?;
            }
            PeerId::Chat(chat_id) => {
                let request = functions::messages::EditChatAdmin {
                    chat_id,
                    user_id,
                    is_admin: rights != AdminRights::default(),
                };
                self.invoke(&request).await?;
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: chat,
                    need: "a group or channel",
                })
            }
        }
        Ok(())
    }

    /// Creates a basic group with these users, and returns it.
    pub async fn create_group(&self, title: &str, users: &[PeerId]) -> Result<CachedPeer, Error> {
        let mut input = Vec::with_capacity(users.len());
        for user in users {
            input.push(self.input_user(*user).await?);
        }
        let request = functions::messages::CreateChat {
            users: input,
            title: title.to_owned(),
            ttl_period: None,
        };
        let enums::messages::InvitedUsers::InvitedUsers(answer) = self.invoke(&request).await?;
        let created = chats_in(&answer.updates).into_iter().next();
        self.feed_updates(answer.updates);
        created
            .and_then(|id| self.cached_peer(id))
            .ok_or(Error::Unexpected("the new group is not in the answer"))
    }

    /// Creates a channel, which only its admins post in.
    pub async fn create_channel(&self, title: &str, about: &str) -> Result<CachedPeer, Error> {
        self.create(title, about, true).await
    }

    /// Creates a supergroup.
    pub async fn create_supergroup(&self, title: &str, about: &str) -> Result<CachedPeer, Error> {
        self.create(title, about, false).await
    }

    async fn create(&self, title: &str, about: &str, broadcast: bool) -> Result<CachedPeer, Error> {
        let request = functions::channels::CreateChannel {
            broadcast,
            megagroup: !broadcast,
            for_import: false,
            forum: false,
            title: title.to_owned(),
            about: about.to_owned(),
            geo_point: None,
            address: None,
            ttl_period: None,
        };
        let updates = self.invoke(&request).await?;
        chats_in(&updates)
            .into_iter()
            .find_map(|id| self.cached_peer(id))
            .ok_or(Error::Unexpected("the new channel is not in the answer"))
    }

    /// Deletes a group or channel for everyone. Only its creator can.
    pub async fn delete_chat(&self, chat: PeerId) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                let channel = self.input_channel(chat)?;
                self.invoke(&functions::channels::DeleteChannel { channel }).await?;
            }
            PeerId::Chat(chat_id) => {
                self.invoke(&functions::messages::DeleteChat { chat_id }).await?;
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: chat,
                    need: "a group or channel",
                })
            }
        }
        Ok(())
    }

    pub async fn set_chat_title(&self, chat: PeerId, title: &str) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::EditTitle {
                    channel: self.input_channel(chat)?,
                    title: title.to_owned(),
                };
                self.invoke(&request).await?;
            }
            PeerId::Chat(chat_id) => {
                let request = functions::messages::EditChatTitle {
                    chat_id,
                    title: title.to_owned(),
                };
                self.invoke(&request).await?;
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: chat,
                    need: "a group or channel",
                })
            }
        }
        Ok(())
    }

    /// A group's or channel's description.
    pub async fn set_chat_about(&self, chat: PeerId, about: &str) -> Result<(), Error> {
        let request = functions::messages::EditChatAbout {
            peer: self.input_peer(chat).await?,
            about: about.to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// A group's or channel's photo, from an uploaded file; `None` removes it.
    pub async fn set_chat_photo(&self, chat: PeerId, photo: Option<enums::InputFile>) -> Result<(), Error> {
        let photo = match photo {
            Some(file) => types::InputChatUploadedPhoto {
                file: Some(file),
                video: None,
                video_start_ts: None,
                video_emoji_markup: None,
            }
            .into(),
            None => enums::InputChatPhoto::Empty,
        };
        match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::EditPhoto {
                    channel: self.input_channel(chat)?,
                    photo,
                };
                self.invoke(&request).await?;
            }
            PeerId::Chat(chat_id) => {
                self.invoke(&functions::messages::EditChatPhoto { chat_id, photo })
                    .await?;
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: chat,
                    need: "a group or channel",
                })
            }
        }
        Ok(())
    }

    /// Joins a public group or channel by username or `t.me` link, or any
    /// chat by invite link (`t.me/+...`, `t.me/joinchat/...`). Returns it.
    pub async fn join_chat(&self, target: &str) -> Result<CachedPeer, Error> {
        let answer = match invite_hash(target) {
            Some(hash) => {
                let request = functions::messages::ImportChatInvite { hash: hash.to_owned() };
                match self.invoke(&request).await {
                    Ok(answer) => answer,
                    // Already in it: the invite says which chat it is.
                    Err(Error::Rpc(error)) if error.is("USER_ALREADY_PARTICIPANT") => {
                        let request = functions::messages::CheckChatInvite { hash: hash.to_owned() };
                        return match self.invoke(&request).await? {
                            enums::ChatInvite::Already(already) => self.peer_of_chat(&already.chat),
                            enums::ChatInvite::Peek(peek) => self.peer_of_chat(&peek.chat),
                            enums::ChatInvite::ChatInvite(_) => Err(Error::Rpc(error)),
                        };
                    }
                    Err(error) => return Err(error),
                }
            }
            None => {
                let username = username_of(target);
                let chat = self
                    .resolve_username(username)
                    .await?
                    .ok_or(Error::Unexpected("nobody has that username"))?;
                return self.join_channel(chat.id).await;
            }
        };
        self.joined(answer)
    }

    /// Joins a group or channel the peer cache knows, by its id: a public
    /// one, or one whose invite was looked at.
    pub async fn join_channel(&self, chat: PeerId) -> Result<CachedPeer, Error> {
        if !matches!(chat, PeerId::Channel(_)) {
            return Err(Error::WrongPeer {
                peer: chat,
                need: "a public group or channel",
            });
        }
        let request = functions::channels::JoinChannel {
            for_news: false,
            channel: self.input_channel(chat)?,
        };
        let answer = self.invoke(&request).await?;
        self.joined(answer)
    }

    fn joined(&self, answer: enums::messages::ChatInviteJoinResult) -> Result<CachedPeer, Error> {
        let enums::messages::ChatInviteJoinResult::Ok(joined) = answer else {
            return Err(Error::Unexpected("joining needs a bot's web app"));
        };
        let chat = chats_in(&joined.updates).into_iter().next();
        self.feed_updates(joined.updates);
        chat.and_then(|id| self.cached_peer(id))
            .ok_or(Error::Unexpected("the joined chat is not in the answer"))
    }

    fn peer_of_chat(&self, chat: &enums::Chat) -> Result<CachedPeer, Error> {
        let mut cache = PeerCache::new();
        cache.add_chat(chat);
        let peer = cache.iter().next().cloned();
        peer.ok_or(Error::Unexpected("an invite to an unknown kind of chat"))
    }

    /// Leaves a group or channel.
    pub async fn leave_chat(&self, chat: PeerId) -> Result<(), Error> {
        match chat {
            PeerId::Channel(_) => {
                let channel = self.input_channel(chat)?;
                self.invoke(&functions::channels::LeaveChannel { channel }).await?;
            }
            PeerId::Chat(chat_id) => {
                let request = functions::messages::DeleteChatUser {
                    revoke_history: false,
                    chat_id,
                    user_id: enums::InputUser::InputUserSelf,
                };
                self.invoke(&request).await?;
            }
            PeerId::User(_) => {
                return Err(Error::WrongPeer {
                    peer: chat,
                    need: "a group or channel",
                })
            }
        }
        Ok(())
    }

    /// The chat's main invite link, for admins who may invite. With
    /// `new_link`, a new one that replaces it.
    pub async fn export_invite_link(&self, chat: PeerId, new_link: bool) -> Result<String, Error> {
        let request = functions::messages::ExportChatInvite {
            legacy_revoke_permanent: new_link,
            request_needed: false,
            peer: self.input_peer(chat).await?,
            expire_date: None,
            usage_limit: None,
            title: None,
            subscription_pricing: None,
        };
        match self.invoke(&request).await? {
            enums::ExportedChatInvite::ChatInviteExported(invite) => Ok(invite.link),
            enums::ExportedChatInvite::ChatInvitePublicJoinRequests => {
                Err(Error::Unexpected("the chat takes join requests, not links"))
            }
        }
    }

    /// Moves chats to the archive, or with `false`, out of it.
    pub async fn archive_chats(&self, chats: &[PeerId], archived: bool) -> Result<(), Error> {
        let mut folder_peers = Vec::with_capacity(chats.len());
        for chat in chats {
            folder_peers.push(
                types::InputFolderPeer {
                    peer: self.input_peer(*chat).await?,
                    folder_id: if archived { ARCHIVE } else { 0 },
                }
                .into(),
            );
        }
        self.invoke(&functions::folders::EditPeerFolders { folder_peers })
            .await?;
        Ok(())
    }

    /// Pins a chat to the top of the chat list, or with `false`, unpins it.
    pub async fn pin_chat(&self, chat: PeerId, pinned: bool) -> Result<(), Error> {
        let request = functions::messages::ToggleDialogPin {
            pinned,
            peer: types::InputDialogPeer {
                peer: self.input_peer(chat).await?,
            }
            .into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Marks a chat as unread, or with `false`, takes the mark away.
    pub async fn mark_chat_unread(&self, chat: PeerId, unread: bool) -> Result<(), Error> {
        let request = functions::messages::MarkDialogUnread {
            unread,
            parent_peer: None,
            peer: types::InputDialogPeer {
                peer: self.input_peer(chat).await?,
            }
            .into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_links_are_told_from_usernames() {
        for link in [
            "https://t.me/+AbCdEf123",
            "t.me/+AbCdEf123",
            "https://t.me/joinchat/AbCdEf123",
            "tg://join?invite=AbCdEf123",
            "https://telegram.me/joinchat/AbCdEf123/",
        ] {
            assert_eq!(invite_hash(link), Some("AbCdEf123"), "{link}");
        }
        for name in ["@news", "news", "https://t.me/news", "t.me/news/42"] {
            assert_eq!(invite_hash(name), None, "{name}");
            assert_eq!(username_of(name), "news", "{name}");
        }
    }

    #[test]
    fn permissions_become_what_is_not_allowed() {
        let read_only = Permissions::default().to_banned_rights(0);
        assert!(read_only.send_messages && read_only.send_plain && read_only.send_media && read_only.send_photos);
        assert!(!read_only.view_messages, "restricted, not banned");

        let text_only = Permissions {
            send_messages: true,
            ..Permissions::default()
        }
        .to_banned_rights(99);
        assert!(!text_only.send_messages && !text_only.send_plain);
        assert!(text_only.send_media && text_only.send_stickers && text_only.send_gifs);
        assert_eq!(text_only.until_date, 99);

        let everything = Permissions::all().to_banned_rights(0);
        assert!(!everything.send_messages && !everything.send_media && !everything.pin_messages);
    }
}
