//! What the client knows about users, groups and channels.
//!
//! Most requests that name a user or a channel need its access hash: a
//! number, different for each account, that shows that the account has seen
//! the peer. Telegram sends it only along with something that mentions the
//! peer, such as a message or a member list, so the client keeps every hash
//! that it is sent. [`PeerCache`] is that store: it takes the users and
//! chats out of results and updates, and builds the `InputPeer` that a
//! request needs from a peer's id.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use tg_tl::{enums, types, PeerSink};

/// A peer's identity: what it is, and its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PeerId {
    User(i64),
    /// A basic group.
    Chat(i64),
    /// A channel, a supergroup or a gigagroup.
    Channel(i64),
}

/// The Bot API's channel ids are this far below zero.
const CHANNEL_OFFSET: i64 = 1_000_000_000_000;

impl PeerId {
    /// The id as the Bot API writes it: users as they are, basic groups
    /// negative, and channels below -10¹².
    pub fn bot_api_id(self) -> i64 {
        match self {
            Self::User(id) => id,
            Self::Chat(id) => -id,
            Self::Channel(id) => -(CHANNEL_OFFSET + id),
        }
    }

    /// Reads an id that [`bot_api_id`](Self::bot_api_id) wrote.
    pub fn from_bot_api_id(id: i64) -> Option<Self> {
        match id {
            0 => None,
            id if id > 0 => Some(Self::User(id)),
            id if id > -CHANNEL_OFFSET => Some(Self::Chat(-id)),
            id if id < -CHANNEL_OFFSET => Some(Self::Channel(-id - CHANNEL_OFFSET)),
            _ => None,
        }
    }

    /// The id of a peer as messages give it.
    pub fn from_peer(peer: &enums::Peer) -> Self {
        match peer {
            enums::Peer::User(peer) => Self::User(peer.user_id),
            enums::Peer::Chat(peer) => Self::Chat(peer.chat_id),
            enums::Peer::Channel(peer) => Self::Channel(peer.channel_id),
        }
    }

    /// The peer as messages name it.
    pub fn to_peer(self) -> enums::Peer {
        match self {
            Self::User(user_id) => types::PeerUser { user_id }.into(),
            Self::Chat(chat_id) => types::PeerChat { chat_id }.into(),
            Self::Channel(channel_id) => types::PeerChannel { channel_id }.into(),
        }
    }

    /// The bare id, without the kind of peer.
    pub fn id(self) -> i64 {
        match self {
            Self::User(id) | Self::Chat(id) | Self::Channel(id) => id,
        }
    }
}

impl fmt::Display for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.bot_api_id())
    }
}

/// What kind of user or chat a peer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerKind {
    User,
    Bot,
    /// A basic group.
    Group,
    /// A channel that only its admins post in.
    Broadcast,
    /// A supergroup or a gigagroup.
    Megagroup,
}

/// What is known about one peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedPeer {
    pub id: PeerId,
    pub kind: PeerKind,
    /// The hash that requests about the peer need. Basic groups have none,
    /// and peers that were only seen in part ("min" peers) have none yet.
    pub access_hash: Option<i64>,
    /// Whether the peer was only seen in part, as an author in a large group
    /// is. Such a peer can be named only along with a message that it is in.
    pub min: bool,
    /// The primary username, without `@`.
    pub username: Option<String>,
    /// Other active usernames.
    pub other_usernames: Vec<String>,
    /// The phone number, for users who share it, without `+`.
    pub phone: Option<String>,
    /// The name, or a group's or channel's title.
    pub name: String,
}

impl CachedPeer {
    /// The peer, as a request names it, if its hash is known.
    pub fn input_peer(&self) -> Option<enums::InputPeer> {
        Some(match self.id {
            PeerId::User(user_id) => types::InputPeerUser {
                user_id,
                access_hash: self.access_hash?,
            }
            .into(),
            PeerId::Chat(chat_id) => types::InputPeerChat { chat_id }.into(),
            PeerId::Channel(channel_id) => types::InputPeerChannel {
                channel_id,
                access_hash: self.access_hash?,
            }
            .into(),
        })
    }

    /// The user, as a request names it, if this is a user whose hash is known.
    pub fn input_user(&self) -> Option<enums::InputUser> {
        match self.id {
            PeerId::User(user_id) => Some(
                types::InputUser {
                    user_id,
                    access_hash: self.access_hash?,
                }
                .into(),
            ),
            _ => None,
        }
    }

    /// The channel, as a request names it, if this is a channel whose hash is known.
    pub fn input_channel(&self) -> Option<enums::InputChannel> {
        match self.id {
            PeerId::Channel(channel_id) => Some(
                types::InputChannel {
                    channel_id,
                    access_hash: self.access_hash?,
                }
                .into(),
            ),
            _ => None,
        }
    }

    fn usernames(&self) -> impl Iterator<Item = &String> {
        self.username.iter().chain(&self.other_usernames)
    }
}

/// See [the module](self).
#[derive(Debug, Clone, Default)]
pub struct PeerCache {
    peers: BTreeMap<PeerId, CachedPeer>,
    /// Lowercase username to peer.
    usernames: HashMap<String, PeerId>,
    /// Phone number, digits only, to user.
    phones: HashMap<String, PeerId>,
}

fn digits(phone: &str) -> String {
    phone.chars().filter(char::is_ascii_digit).collect()
}

fn usernames_of(primary: &Option<String>, all: &Option<Vec<enums::Username>>) -> (Option<String>, Vec<String>) {
    let mut others: Vec<String> = all
        .iter()
        .flatten()
        .map(|enums::Username::Username(username)| username)
        .filter(|username| username.active)
        .map(|username| username.username.clone())
        .collect();
    // Without a primary one, the first active username stands in.
    let primary = match primary {
        Some(primary) => Some(primary.clone()),
        None if !others.is_empty() => Some(others.remove(0)),
        None => None,
    };
    others.retain(|other| Some(other) != primary.as_ref());
    (primary, others)
}

impl PeerCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.peers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peers.is_empty()
    }

    pub fn get(&self, id: PeerId) -> Option<&CachedPeer> {
        self.peers.get(&id)
    }

    /// Finds a peer by one of its usernames, with or without `@`, in any case.
    pub fn by_username(&self, username: &str) -> Option<&CachedPeer> {
        let username = username.trim_start_matches('@').to_lowercase();
        self.get(*self.usernames.get(&username)?)
    }

    /// Finds a user by phone number, in any format.
    pub fn by_phone(&self, phone: &str) -> Option<&CachedPeer> {
        self.get(*self.phones.get(&digits(phone))?)
    }

    /// Every peer, in order of id.
    pub fn iter(&self) -> impl Iterator<Item = &CachedPeer> {
        self.peers.values()
    }

    /// Adds or updates a peer, following the rules for partial ("min") peers:
    /// they never replace what was learned from a whole one.
    pub fn insert(&mut self, peer: CachedPeer) {
        let peer = match self.peers.get(&peer.id) {
            Some(known) if peer.min && !known.min => {
                // Only the name of a partial peer is worth keeping.
                CachedPeer {
                    name: peer.name,
                    ..known.clone()
                }
            }
            Some(known) if peer.access_hash.is_none() => CachedPeer {
                access_hash: known.access_hash,
                min: known.min && peer.min,
                phone: peer.phone.or_else(|| known.phone.clone()),
                ..peer
            },
            _ => peer,
        };
        if let Some(old) = self.peers.remove(&peer.id) {
            for username in old.usernames() {
                self.usernames.remove(&username.to_lowercase());
            }
            if let Some(phone) = &old.phone {
                self.phones.remove(phone);
            }
        }
        for username in peer.usernames() {
            self.usernames.insert(username.to_lowercase(), peer.id);
        }
        if let Some(phone) = &peer.phone {
            self.phones.insert(digits(phone), peer.id);
        }
        self.peers.insert(peer.id, peer);
    }

    pub fn remove(&mut self, id: PeerId) -> Option<CachedPeer> {
        let peer = self.peers.remove(&id)?;
        for username in peer.usernames() {
            self.usernames.remove(&username.to_lowercase());
        }
        if let Some(phone) = &peer.phone {
            self.phones.remove(phone);
        }
        Some(peer)
    }

    /// Takes in a user.
    pub fn add_user(&mut self, user: &enums::User) {
        let enums::User::User(user) = user else {
            return;
        };
        let (username, other_usernames) = usernames_of(&user.username, &user.usernames);
        let name = match (&user.first_name, &user.last_name) {
            (Some(first), Some(last)) => format!("{first} {last}"),
            (Some(name), None) | (None, Some(name)) => name.clone(),
            (None, None) => String::new(),
        };
        self.insert(CachedPeer {
            id: PeerId::User(user.id),
            kind: if user.bot { PeerKind::Bot } else { PeerKind::User },
            // The hash in a partial user is not this account's to use.
            access_hash: if user.min { None } else { user.access_hash },
            min: user.min,
            username,
            other_usernames,
            phone: user.phone.as_deref().map(digits),
            name,
        });
    }

    /// Takes in a group or channel.
    pub fn add_chat(&mut self, chat: &enums::Chat) {
        let peer = match chat {
            // Communities group other chats and are not peers that messages
            // go to. Nothing names them by `InputPeer`.
            enums::Chat::Empty(_) | enums::Chat::Community(_) | enums::Chat::CommunityForbidden(_) => return,
            enums::Chat::Chat(chat) => CachedPeer {
                id: PeerId::Chat(chat.id),
                kind: PeerKind::Group,
                access_hash: None,
                min: false,
                username: None,
                other_usernames: Vec::new(),
                phone: None,
                name: chat.title.clone(),
            },
            enums::Chat::Forbidden(chat) => CachedPeer {
                id: PeerId::Chat(chat.id),
                kind: PeerKind::Group,
                access_hash: None,
                min: false,
                username: None,
                other_usernames: Vec::new(),
                phone: None,
                name: chat.title.clone(),
            },
            enums::Chat::Channel(channel) => {
                let (username, other_usernames) = usernames_of(&channel.username, &channel.usernames);
                CachedPeer {
                    id: PeerId::Channel(channel.id),
                    kind: if channel.broadcast {
                        PeerKind::Broadcast
                    } else {
                        PeerKind::Megagroup
                    },
                    access_hash: if channel.min { None } else { channel.access_hash },
                    min: channel.min,
                    username,
                    other_usernames,
                    phone: None,
                    name: channel.title.clone(),
                }
            }
            enums::Chat::ChannelForbidden(channel) => CachedPeer {
                id: PeerId::Channel(channel.id),
                kind: if channel.broadcast {
                    PeerKind::Broadcast
                } else {
                    PeerKind::Megagroup
                },
                access_hash: Some(channel.access_hash),
                min: false,
                username: None,
                other_usernames: Vec::new(),
                phone: None,
                name: channel.title.clone(),
            },
        };
        self.insert(peer);
    }

    /// Takes in every user and chat in a value, such as a request's result.
    pub fn extend_from(&mut self, value: &impl tg_tl::CollectPeers) {
        value.collect_peers(self);
    }

    /// The access hash of a channel, if it is known.
    pub fn channel_hash(&self, channel_id: i64) -> Option<i64> {
        self.get(PeerId::Channel(channel_id))?.access_hash
    }
}

impl PeerSink for PeerCache {
    fn user(&mut self, user: &enums::User) {
        self.add_user(user);
    }

    fn chat(&mut self, chat: &enums::Chat) {
        self.add_chat(chat);
    }
}

/// The session file's line for a peer, and back.
pub(crate) mod text {
    use super::*;

    fn field(value: &Option<String>) -> &str {
        value.as_deref().filter(|value| !value.is_empty()).unwrap_or("-")
    }

    /// `peer KIND ID HASH MIN USERNAMES PHONE NAME`, with `-` for what is
    /// missing, usernames joined by commas, and the name, which may hold
    /// spaces, last.
    pub fn write(peer: &CachedPeer) -> String {
        let kind = match peer.kind {
            PeerKind::User => "u",
            PeerKind::Bot => "b",
            PeerKind::Group => "g",
            PeerKind::Broadcast => "c",
            PeerKind::Megagroup => "s",
        };
        let hash = peer.access_hash.map_or("-".to_owned(), |hash| hash.to_string());
        let usernames: Vec<&str> = peer.usernames().map(String::as_str).collect();
        let usernames = if usernames.is_empty() {
            "-".to_owned()
        } else {
            usernames.join(",")
        };
        // A name can't break the line.
        let name: String = peer
            .name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        format!(
            "peer {kind} {} {hash} {} {usernames} {} {name}",
            peer.id.id(),
            peer.min as u8,
            field(&peer.phone)
        )
    }

    /// Reads the part of a line after `peer `.
    pub fn read(rest: &str) -> Option<CachedPeer> {
        let mut parts = rest.splitn(7, ' ');
        let kind = parts.next()?;
        let id: i64 = parts.next()?.parse().ok()?;
        let (kind, id) = match kind {
            "u" => (PeerKind::User, PeerId::User(id)),
            "b" => (PeerKind::Bot, PeerId::User(id)),
            "g" => (PeerKind::Group, PeerId::Chat(id)),
            "c" => (PeerKind::Broadcast, PeerId::Channel(id)),
            "s" => (PeerKind::Megagroup, PeerId::Channel(id)),
            _ => return None,
        };
        let access_hash = match parts.next()? {
            "-" => None,
            hash => Some(hash.parse().ok()?),
        };
        let min = parts.next()? == "1";
        let mut usernames: Vec<String> = match parts.next()? {
            "-" => Vec::new(),
            names => names.split(',').map(str::to_owned).collect(),
        };
        let phone = match parts.next()? {
            "-" => None,
            phone => Some(phone.to_owned()),
        };
        let name = parts.next().unwrap_or_default().to_owned();
        let username = if usernames.is_empty() {
            None
        } else {
            Some(usernames.remove(0))
        };
        Some(CachedPeer {
            id,
            kind,
            access_hash,
            min,
            username,
            other_usernames: usernames,
            phone,
            name,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_tl::Deserializable;

    /// A user, built from bytes so that the test doesn't list the struct's
    /// fifty fields. `min` users carry a hash that is not to be used.
    pub(crate) fn user(id: i64, hash: i64, min: bool, username: Option<&str>, phone: Option<&str>) -> enums::User {
        use tg_tl::Serializable;
        const ACCESS_HASH: u32 = 1 << 0;
        const FIRST_NAME: u32 = 1 << 1;
        const USERNAME: u32 = 1 << 3;
        const PHONE: u32 = 1 << 4;
        const MIN: u32 = 1 << 20;
        let mut flags = ACCESS_HASH | FIRST_NAME;
        flags |= if username.is_some() { USERNAME } else { 0 };
        flags |= if phone.is_some() { PHONE } else { 0 };
        flags |= if min { MIN } else { 0 };
        let mut bytes = Vec::new();
        0xb1b8cc83u32.serialize(&mut bytes);
        flags.serialize(&mut bytes);
        0u32.serialize(&mut bytes);
        id.serialize(&mut bytes);
        hash.serialize(&mut bytes);
        "Ada".serialize(&mut bytes);
        if let Some(username) = username {
            username.serialize(&mut bytes);
        }
        if let Some(phone) = phone {
            phone.serialize(&mut bytes);
        }
        enums::User::from_bytes(&bytes).unwrap()
    }

    fn channel(id: i64, hash: Option<i64>, min: bool) -> enums::Chat {
        use tg_tl::Serializable;
        const BROADCAST: u32 = 1 << 5;
        const USERNAME: u32 = 1 << 6;
        const MIN: u32 = 1 << 12;
        const ACCESS_HASH: u32 = 1 << 13;
        let mut flags = BROADCAST | USERNAME;
        flags |= if min { MIN } else { 0 };
        flags |= if hash.is_some() { ACCESS_HASH } else { 0 };
        let mut bytes = Vec::new();
        0x7ad15240u32.serialize(&mut bytes);
        flags.serialize(&mut bytes);
        0u32.serialize(&mut bytes);
        id.serialize(&mut bytes);
        if let Some(hash) = hash {
            hash.serialize(&mut bytes);
        }
        "News".serialize(&mut bytes);
        "NewsRoom".serialize(&mut bytes);
        // chatPhotoEmpty, then the date.
        0x37c1011cu32.serialize(&mut bytes);
        1_700_000_000i32.serialize(&mut bytes);
        enums::Chat::from_bytes(&bytes).unwrap()
    }

    #[test]
    fn bot_api_ids() {
        for (peer, id) in [
            (PeerId::User(777000), 777000),
            (PeerId::Chat(123), -123),
            (PeerId::Channel(1_234_567_890), -1_001_234_567_890),
        ] {
            assert_eq!(peer.bot_api_id(), id);
            assert_eq!(PeerId::from_bot_api_id(id), Some(peer));
        }
        assert_eq!(PeerId::from_bot_api_id(0), None);
        assert_eq!(PeerId::from_bot_api_id(-1_000_000_000_000), None);
        assert_eq!(PeerId::Channel(5).to_string(), "-1000000000005");
    }

    #[test]
    fn users_and_channels_are_found_by_id_username_and_phone() {
        let mut cache = PeerCache::new();
        cache.add_user(&user(1, 11, false, Some("Ada_L"), Some("+44 20 7946 0000")));
        cache.add_chat(&channel(2, Some(22), false));

        let ada = cache.get(PeerId::User(1)).unwrap();
        assert_eq!(
            (ada.kind, ada.access_hash, ada.name.as_str()),
            (PeerKind::User, Some(11), "Ada")
        );
        assert_eq!(cache.by_username("@ada_l").unwrap().id, PeerId::User(1));
        assert_eq!(cache.by_phone("442079460000").unwrap().id, PeerId::User(1));
        assert_eq!(cache.by_username("newsroom").unwrap().kind, PeerKind::Broadcast);

        assert_eq!(
            ada.input_peer(),
            Some(
                types::InputPeerUser {
                    user_id: 1,
                    access_hash: 11
                }
                .into()
            )
        );
        assert_eq!(ada.input_channel(), None);
        let news = cache.get(PeerId::Channel(2)).unwrap();
        assert_eq!(
            news.input_channel(),
            Some(
                types::InputChannel {
                    channel_id: 2,
                    access_hash: 22
                }
                .into()
            )
        );
        assert_eq!(cache.channel_hash(2), Some(22));
    }

    #[test]
    fn a_partial_peer_never_replaces_a_whole_one() {
        let mut cache = PeerCache::new();
        cache.add_user(&user(1, 11, false, Some("ada"), None));
        cache.add_user(&user(1, 99, true, None, None));
        let ada = cache.get(PeerId::User(1)).unwrap();
        assert_eq!((ada.access_hash, ada.min), (Some(11), false));
        assert!(cache.by_username("ada").is_some());

        // Alone, it is known but can't be named.
        cache.add_chat(&channel(2, Some(99), true));
        let news = cache.get(PeerId::Channel(2)).unwrap();
        assert_eq!((news.access_hash, news.min), (None, true));
        assert_eq!(news.input_peer(), None);

        // The whole one replaces it.
        cache.add_chat(&channel(2, Some(22), false));
        assert_eq!(cache.channel_hash(2), Some(22));
    }

    #[test]
    fn a_renamed_user_loses_the_old_username() {
        let mut cache = PeerCache::new();
        cache.add_user(&user(1, 11, false, Some("old"), Some("100")));
        cache.add_user(&user(1, 11, false, Some("new"), Some("200")));
        assert!(cache.by_username("old").is_none());
        assert!(cache.by_phone("100").is_none());
        assert_eq!(cache.by_username("NEW").unwrap().id, PeerId::User(1));
        assert_eq!(cache.by_phone("200").unwrap().id, PeerId::User(1));

        cache.remove(PeerId::User(1));
        assert!(cache.by_username("new").is_none());
        assert!(cache.is_empty());
    }

    #[test]
    fn peers_are_found_deep_inside_results() {
        let difference: enums::updates::Difference = types::updates::Difference {
            topics: None,
            new_messages: Vec::new(),
            new_encrypted_messages: Vec::new(),
            other_updates: Vec::new(),
            chats: vec![channel(2, Some(22), false)],
            users: vec![user(1, 11, false, None, None), user(3, 33, false, None, None)],
            state: types::updates::State {
                pts: 1,
                qts: 0,
                date: 0,
                seq: 0,
                unread_count: 0,
            }
            .into(),
        }
        .into();
        let mut cache = PeerCache::new();
        cache.extend_from(&difference);
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.get(PeerId::User(3)).unwrap().access_hash, Some(33));
    }

    #[test]
    fn the_text_form_reads_back() {
        let mut cache = PeerCache::new();
        cache.add_user(&user(1, -11, false, Some("ada"), Some("4420")));
        cache.add_user(&user(4, 44, true, None, None));
        cache.add_chat(&channel(2, Some(22), false));
        cache.insert(CachedPeer {
            id: PeerId::Chat(3),
            kind: PeerKind::Group,
            access_hash: None,
            min: false,
            username: None,
            other_usernames: Vec::new(),
            phone: None,
            name: "Family  chat\nwith a line break".into(),
        });
        for peer in cache.iter() {
            let line = text::write(peer);
            assert!(!line.contains('\n'), "{line}");
            let read = text::read(line.strip_prefix("peer ").unwrap()).unwrap();
            let expected = CachedPeer {
                name: peer.name.replace('\n', " "),
                ..peer.clone()
            };
            assert_eq!(read, expected, "{line}");
        }
    }
}
