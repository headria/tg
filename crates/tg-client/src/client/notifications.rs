//! Notification settings, for one chat or for every chat of a kind; the
//! chats Telegram ranks as most used; and counts that need no list.

use tg_tl::{enums, functions, types};

use super::messages::updates_of;
use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// Which chats notification settings are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotifyScope {
    Chat(PeerId),
    /// A forum topic, by the id of the message that started it.
    Topic(PeerId, i32),
    /// Every private chat without settings of its own.
    Users,
    /// Every group without settings of its own.
    Groups,
    /// Every channel without settings of its own.
    Channels,
}

/// A notification sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sound {
    /// The app's own sound.
    Default,
    /// Silence.
    None,
    /// A sound on the device, by a title and what the app keeps it as.
    Local { title: String, data: String },
    /// A sound uploaded to the account, by its document id.
    Ringtone(i64),
}

impl Sound {
    fn from_raw(sound: &enums::NotificationSound) -> Self {
        match sound {
            enums::NotificationSound::Default => Self::Default,
            enums::NotificationSound::None => Self::None,
            enums::NotificationSound::Local(local) => Self::Local {
                title: local.title.clone(),
                data: local.data.clone(),
            },
            enums::NotificationSound::Ringtone(ringtone) => Self::Ringtone(ringtone.id),
        }
    }

    fn to_raw(&self) -> enums::NotificationSound {
        match self {
            Self::Default => enums::NotificationSound::Default,
            Self::None => enums::NotificationSound::None,
            Self::Local { title, data } => types::NotificationSoundLocal {
                title: title.clone(),
                data: data.clone(),
            }
            .into(),
            Self::Ringtone(id) => types::NotificationSoundRingtone { id: *id }.into(),
        }
    }
}

/// How a chat notifies. What is `None` is left as it is when set, and
/// follows the defaults when read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotifySettings {
    /// Whether notifications show the message's text.
    pub show_previews: Option<bool>,
    /// Notifications without a sound.
    pub silent: Option<bool>,
    /// Muted until this time, in seconds since 1970; 0 is not muted.
    pub mute_until: Option<i32>,
    /// Read as this desktop's sound, or else a phone's.
    pub sound: Option<Sound>,
    pub stories_muted: Option<bool>,
    /// Story notifications that leave out who posted.
    pub stories_hide_sender: Option<bool>,
    pub stories_sound: Option<Sound>,
}

impl NotifySettings {
    /// Muted until Telegram's "forever".
    pub fn muted() -> Self {
        Self::muted_until(i32::MAX)
    }

    /// Muted until a time, in seconds since 1970.
    pub fn muted_until(until: i32) -> Self {
        Self {
            mute_until: Some(until),
            ..Self::default()
        }
    }

    pub fn unmuted() -> Self {
        Self::muted_until(0)
    }

    /// Whether these settings mute at a time, in seconds since 1970.
    pub fn is_muted_at(&self, now: i32) -> bool {
        self.mute_until.is_some_and(|until| until > now)
    }

    pub fn from_raw(settings: &enums::PeerNotifySettings) -> Self {
        let enums::PeerNotifySettings::PeerNotifySettings(settings) = settings;
        let sound = |other: &Option<enums::NotificationSound>,
                     android: &Option<enums::NotificationSound>,
                     ios: &Option<enums::NotificationSound>| {
            other
                .as_ref()
                .or(android.as_ref())
                .or(ios.as_ref())
                .map(Sound::from_raw)
        };
        Self {
            show_previews: settings.show_previews,
            silent: settings.silent,
            mute_until: settings.mute_until,
            sound: sound(&settings.other_sound, &settings.android_sound, &settings.ios_sound),
            stories_muted: settings.stories_muted,
            stories_hide_sender: settings.stories_hide_sender,
            stories_sound: sound(
                &settings.stories_other_sound,
                &settings.stories_android_sound,
                &settings.stories_ios_sound,
            ),
        }
    }

    fn to_raw(&self) -> enums::InputPeerNotifySettings {
        types::InputPeerNotifySettings {
            show_previews: self.show_previews,
            silent: self.silent,
            mute_until: self.mute_until,
            sound: self.sound.as_ref().map(Sound::to_raw),
            stories_muted: self.stories_muted,
            stories_hide_sender: self.stories_hide_sender,
            stories_sound: self.stories_sound.as_ref().map(Sound::to_raw),
        }
        .into()
    }
}

/// A kind of chat that Telegram ranks by use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TopPeerCategory {
    /// People written to most.
    Correspondents,
    /// Bots chatted with.
    BotsPm,
    /// Bots used inline.
    BotsInline,
    /// Bots whose mini apps are opened.
    BotsApp,
    BotsGuestChat,
    PhoneCalls,
    /// People forwarded to.
    ForwardUsers,
    /// Groups and channels forwarded to.
    ForwardChats,
    Groups,
    Channels,
}

impl TopPeerCategory {
    pub const ALL: [Self; 10] = [
        Self::Correspondents,
        Self::BotsPm,
        Self::BotsInline,
        Self::BotsApp,
        Self::BotsGuestChat,
        Self::PhoneCalls,
        Self::ForwardUsers,
        Self::ForwardChats,
        Self::Groups,
        Self::Channels,
    ];

    fn from_raw(category: &enums::TopPeerCategory) -> Self {
        match category {
            enums::TopPeerCategory::Correspondents => Self::Correspondents,
            enums::TopPeerCategory::BotsPM => Self::BotsPm,
            enums::TopPeerCategory::BotsInline => Self::BotsInline,
            enums::TopPeerCategory::BotsApp => Self::BotsApp,
            enums::TopPeerCategory::BotsGuestChat => Self::BotsGuestChat,
            enums::TopPeerCategory::PhoneCalls => Self::PhoneCalls,
            enums::TopPeerCategory::ForwardUsers => Self::ForwardUsers,
            enums::TopPeerCategory::ForwardChats => Self::ForwardChats,
            enums::TopPeerCategory::Groups => Self::Groups,
            enums::TopPeerCategory::Channels => Self::Channels,
        }
    }

    fn to_raw(self) -> enums::TopPeerCategory {
        match self {
            Self::Correspondents => enums::TopPeerCategory::Correspondents,
            Self::BotsPm => enums::TopPeerCategory::BotsPM,
            Self::BotsInline => enums::TopPeerCategory::BotsInline,
            Self::BotsApp => enums::TopPeerCategory::BotsApp,
            Self::BotsGuestChat => enums::TopPeerCategory::BotsGuestChat,
            Self::PhoneCalls => enums::TopPeerCategory::PhoneCalls,
            Self::ForwardUsers => enums::TopPeerCategory::ForwardUsers,
            Self::ForwardChats => enums::TopPeerCategory::ForwardChats,
            Self::Groups => enums::TopPeerCategory::Groups,
            Self::Channels => enums::TopPeerCategory::Channels,
        }
    }
}

/// Chats of one kind, the most used first. See [`Client::top_peers`].
#[derive(Debug, Clone, PartialEq)]
pub struct TopPeers {
    pub category: TopPeerCategory,
    /// How many there are in all.
    pub count: i32,
    /// With how much each is used, by Telegram's measure.
    pub peers: Vec<(PeerId, f64)>,
}

impl Client {
    async fn input_notify_peer(&self, scope: NotifyScope) -> Result<enums::InputNotifyPeer, Error> {
        Ok(match scope {
            NotifyScope::Chat(chat) => types::InputNotifyPeer {
                peer: self.input_peer(chat).await?,
            }
            .into(),
            NotifyScope::Topic(chat, top_msg_id) => types::InputNotifyForumTopic {
                peer: self.input_peer(chat).await?,
                top_msg_id,
            }
            .into(),
            NotifyScope::Users => enums::InputNotifyPeer::InputNotifyUsers,
            NotifyScope::Groups => enums::InputNotifyPeer::InputNotifyChats,
            NotifyScope::Channels => enums::InputNotifyPeer::InputNotifyBroadcasts,
        })
    }

    /// How a chat, or chats of a kind, notify.
    pub async fn notify_settings(&self, scope: NotifyScope) -> Result<NotifySettings, Error> {
        let peer = self.input_notify_peer(scope).await?;
        let settings = self.invoke(&functions::account::GetNotifySettings { peer }).await?;
        Ok(NotifySettings::from_raw(&settings))
    }

    /// Changes how a chat, or chats of a kind, notify. Fields left `None`
    /// stay as they are.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, chat: tg_client::PeerId) -> Result<(), tg_client::Error> {
    /// use tg_client::{NotifyScope, NotifySettings};
    ///
    /// client.set_notify_settings(NotifyScope::Chat(chat), &NotifySettings::muted()).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn set_notify_settings(&self, scope: NotifyScope, settings: &NotifySettings) -> Result<(), Error> {
        let request = functions::account::UpdateNotifySettings {
            peer: self.input_notify_peer(scope).await?,
            settings: settings.to_raw(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Mutes a chat until a time, in seconds since 1970, or for good.
    pub async fn mute_chat(&self, chat: PeerId, until: Option<i32>) -> Result<(), Error> {
        let settings = until.map_or_else(NotifySettings::muted, NotifySettings::muted_until);
        self.set_notify_settings(NotifyScope::Chat(chat), &settings).await
    }

    pub async fn unmute_chat(&self, chat: PeerId) -> Result<(), Error> {
        self.set_notify_settings(NotifyScope::Chat(chat), &NotifySettings::unmuted())
            .await
    }

    /// Puts every notification setting back as it was at first, chats'
    /// own included.
    pub async fn reset_notify_settings(&self) -> Result<(), Error> {
        self.invoke(&functions::account::ResetNotifySettings {}).await.map(drop)
    }

    /// The chats with notification settings of their own: those of one
    /// kind, or all of them.
    pub async fn notify_exceptions(&self, scope: Option<NotifyScope>) -> Result<Vec<(PeerId, NotifySettings)>, Error> {
        let peer = match scope {
            Some(scope) => Some(self.input_notify_peer(scope).await?),
            None => None,
        };
        let request = functions::account::GetNotifyExceptions {
            compare_sound: false,
            compare_stories: false,
            peer,
        };
        let updates = self.invoke(&request).await?;
        Ok(updates_of(&updates)
            .iter()
            .filter_map(|update| match update {
                enums::Update::NotifySettings(update) => match &update.peer {
                    enums::NotifyPeer::NotifyPeer(peer) => Some((
                        PeerId::from_peer(&peer.peer),
                        NotifySettings::from_raw(&update.notify_settings),
                    )),
                    _ => None,
                },
                _ => None,
            })
            .collect())
    }

    /// The chats of some kinds that the account uses most, up to `limit`
    /// of each. `None` when the account turned this off.
    pub async fn top_peers(&self, categories: &[TopPeerCategory], limit: i32) -> Result<Option<Vec<TopPeers>>, Error> {
        let has = |category| categories.contains(&category);
        let request = functions::contacts::GetTopPeers {
            correspondents: has(TopPeerCategory::Correspondents),
            bots_pm: has(TopPeerCategory::BotsPm),
            bots_inline: has(TopPeerCategory::BotsInline),
            phone_calls: has(TopPeerCategory::PhoneCalls),
            forward_users: has(TopPeerCategory::ForwardUsers),
            forward_chats: has(TopPeerCategory::ForwardChats),
            groups: has(TopPeerCategory::Groups),
            channels: has(TopPeerCategory::Channels),
            bots_app: has(TopPeerCategory::BotsApp),
            bots_guestchat: has(TopPeerCategory::BotsGuestChat),
            offset: 0,
            limit,
            hash: 0,
        };
        match self.invoke(&request).await? {
            enums::contacts::TopPeers::Disabled => Ok(None),
            // Only with a hash, which this doesn't send.
            enums::contacts::TopPeers::NotModified => Ok(Some(Vec::new())),
            enums::contacts::TopPeers::TopPeers(answer) => Ok(Some(
                answer
                    .categories
                    .iter()
                    .map(|category| {
                        let enums::TopPeerCategoryPeers::TopPeerCategoryPeers(category) = category;
                        TopPeers {
                            category: TopPeerCategory::from_raw(&category.category),
                            count: category.count,
                            peers: category
                                .peers
                                .iter()
                                .map(|peer| {
                                    let enums::TopPeer::TopPeer(peer) = peer;
                                    (PeerId::from_peer(&peer.peer), peer.rating)
                                })
                                .collect(),
                        }
                    })
                    .collect(),
            )),
        }
    }

    /// Takes a chat out of a top peers list, until it is used again.
    pub async fn reset_top_peer(&self, category: TopPeerCategory, chat: PeerId) -> Result<(), Error> {
        let request = functions::contacts::ResetTopPeerRating {
            category: category.to_raw(),
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Turns top peers on or off for the account. Off forgets them.
    pub async fn set_top_peers_enabled(&self, enabled: bool) -> Result<(), Error> {
        self.invoke(&functions::contacts::ToggleTopPeers { enabled })
            .await
            .map(drop)
    }

    /// How many chats are in the chat list, or in a folder by id (1 is
    /// the archive).
    pub async fn dialogs_count(&self, folder: Option<i32>) -> Result<i32, Error> {
        let request = functions::messages::GetDialogs {
            exclude_pinned: false,
            folder_id: folder,
            offset_date: 0,
            offset_id: 0,
            offset_peer: enums::InputPeer::Empty,
            limit: 1,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::Dialogs::Dialogs(dialogs) => dialogs.dialogs.len() as i32,
            enums::messages::Dialogs::Slice(slice) => slice.count,
            enums::messages::Dialogs::NotModified(unchanged) => unchanged.count,
        })
    }

    /// How many members a group or channel has, as far as the account
    /// may see.
    pub async fn members_count(&self, chat: PeerId) -> Result<i32, Error> {
        Ok(self.get_chat(chat).await?.members_count.unwrap_or(0))
    }

    /// How many profile photos a user has.
    pub async fn profile_photos_count(&self, user: PeerId) -> Result<i32, Error> {
        let request = functions::photos::GetUserPhotos {
            user_id: self.input_user(user).await?,
            offset: 0,
            max_id: 0,
            limit: 1,
        };
        Ok(match self.invoke(&request).await? {
            enums::photos::Photos::Photos(photos) => photos.photos.len() as i32,
            enums::photos::Photos::Slice(slice) => slice.count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muting() {
        assert!(NotifySettings::muted().is_muted_at(2_000_000_000));
        let until = NotifySettings::muted_until(100);
        assert!(until.is_muted_at(99) && !until.is_muted_at(100));
        assert!(!NotifySettings::unmuted().is_muted_at(0));
        assert!(!NotifySettings::default().is_muted_at(0));
        assert_eq!(NotifySettings::unmuted().mute_until, Some(0));
    }

    #[test]
    fn categories_go_both_ways() {
        for category in TopPeerCategory::ALL {
            assert_eq!(TopPeerCategory::from_raw(&category.to_raw()), category);
        }
    }

    #[test]
    fn sounds_go_both_ways() {
        for sound in [
            Sound::Default,
            Sound::None,
            Sound::Local {
                title: "Bell".into(),
                data: "bell.ogg".into(),
            },
            Sound::Ringtone(9),
        ] {
            assert_eq!(Sound::from_raw(&sound.to_raw()), sound);
        }
    }
}
