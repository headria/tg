//! The account's profile beyond its name and photo: an emoji status, a
//! birthday, a personal channel and colors. Channels have some of these too.

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// An emoji shown next to a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmojiStatus {
    /// A custom emoji.
    Emoji {
        /// The custom emoji's document.
        document_id: i64,
        /// When it goes away, if it does.
        until: Option<i32>,
    },
    /// A collectible: an upgraded gift worn as a status.
    Collectible {
        collectible_id: i64,
        /// The custom emoji's document.
        document_id: i64,
        title: String,
        /// Its name in `t.me/nft/` links.
        slug: String,
        until: Option<i32>,
    },
}

impl EmojiStatus {
    /// A custom emoji, kept until it is changed.
    pub fn emoji(document_id: i64) -> Self {
        Self::Emoji {
            document_id,
            until: None,
        }
    }

    /// `None` for no status.
    pub fn from_raw(status: &enums::EmojiStatus) -> Option<Self> {
        match status {
            enums::EmojiStatus::EmojiStatus(status) => Some(Self::Emoji {
                document_id: status.document_id,
                until: status.until,
            }),
            enums::EmojiStatus::Collectible(status) => Some(Self::Collectible {
                collectible_id: status.collectible_id,
                document_id: status.document_id,
                title: status.title.clone(),
                slug: status.slug.clone(),
                until: status.until,
            }),
            enums::EmojiStatus::InputEmojiStatusCollectible(status) => Some(Self::Collectible {
                collectible_id: status.collectible_id,
                document_id: 0,
                title: String::new(),
                slug: String::new(),
                until: status.until,
            }),
            enums::EmojiStatus::Empty => None,
        }
    }

    /// The status as requests set it.
    pub fn to_raw(&self) -> enums::EmojiStatus {
        match self {
            Self::Emoji { document_id, until } => types::EmojiStatus {
                document_id: *document_id,
                until: *until,
            }
            .into(),
            Self::Collectible {
                collectible_id, until, ..
            } => types::InputEmojiStatusCollectible {
                collectible_id: *collectible_id,
                until: *until,
            }
            .into(),
        }
    }

    /// When it goes away, if it does.
    pub fn until(&self) -> Option<i32> {
        match self {
            Self::Emoji { until, .. } | Self::Collectible { until, .. } => *until,
        }
    }
}

fn raw_status(status: Option<&EmojiStatus>) -> enums::EmojiStatus {
    status.map_or(enums::EmojiStatus::Empty, EmojiStatus::to_raw)
}

fn statuses(answer: enums::account::EmojiStatuses) -> Vec<EmojiStatus> {
    match answer {
        enums::account::EmojiStatuses::EmojiStatuses(answer) => {
            answer.statuses.iter().filter_map(EmojiStatus::from_raw).collect()
        }
        enums::account::EmojiStatuses::NotModified => Vec::new(),
    }
}

/// A day of the year, and maybe the year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Birthday {
    pub day: i32,
    pub month: i32,
    pub year: Option<i32>,
}

impl Birthday {
    pub fn from_raw(birthday: &enums::Birthday) -> Self {
        let enums::Birthday::Birthday(birthday) = birthday;
        Self {
            day: birthday.day,
            month: birthday.month,
            year: birthday.year,
        }
    }

    pub fn to_raw(self) -> enums::Birthday {
        types::Birthday {
            day: self.day,
            month: self.month,
            year: self.year,
        }
        .into()
    }
}

/// The colors of a name, or of a profile's background.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileColor {
    /// One of the colors that `help.getPeerColors` lists, or none for the default.
    pub color: Option<i32>,
    /// A custom emoji drawn as a pattern behind it.
    pub background_emoji_id: Option<i64>,
}

impl Client {
    /// Sets this account's emoji status, or with `None` removes it. Needs Premium.
    pub async fn set_emoji_status(&self, status: Option<&EmojiStatus>) -> Result<(), Error> {
        let request = functions::account::UpdateEmojiStatus {
            emoji_status: raw_status(status),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Sets a channel's emoji status, or with `None` removes it. The
    /// channel needs a high enough boost level.
    pub async fn set_chat_emoji_status(&self, chat: PeerId, status: Option<&EmojiStatus>) -> Result<(), Error> {
        let request = functions::channels::UpdateEmojiStatus {
            channel: self.input_channel(chat)?,
            emoji_status: raw_status(status),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The statuses that Telegram suggests.
    pub async fn default_emoji_statuses(&self) -> Result<Vec<EmojiStatus>, Error> {
        let answer = self
            .invoke(&functions::account::GetDefaultEmojiStatuses { hash: 0 })
            .await?;
        Ok(statuses(answer))
    }

    /// The statuses this account used last.
    pub async fn recent_emoji_statuses(&self) -> Result<Vec<EmojiStatus>, Error> {
        let answer = self
            .invoke(&functions::account::GetRecentEmojiStatuses { hash: 0 })
            .await?;
        Ok(statuses(answer))
    }

    /// Forgets the statuses this account used last.
    pub async fn clear_recent_emoji_statuses(&self) -> Result<(), Error> {
        self.invoke(&functions::account::ClearRecentEmojiStatuses {}).await?;
        Ok(())
    }

    /// The collectibles this account owns that it can wear as a status.
    pub async fn collectible_emoji_statuses(&self) -> Result<Vec<EmojiStatus>, Error> {
        let answer = self
            .invoke(&functions::account::GetCollectibleEmojiStatuses { hash: 0 })
            .await?;
        Ok(statuses(answer))
    }

    /// Sets this account's birthday, or with `None` removes it.
    pub async fn set_birthday(&self, birthday: Option<Birthday>) -> Result<(), Error> {
        let request = functions::account::UpdateBirthday {
            birthday: birthday.map(Birthday::to_raw),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Suggests to a contact the birthday that they could show.
    pub async fn suggest_birthday(&self, user: PeerId, birthday: Birthday) -> Result<(), Error> {
        let request = functions::users::SuggestBirthday {
            id: self.input_user(user).await?,
            birthday: birthday.to_raw(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The contacts with a birthday around today, with the day.
    pub async fn contact_birthdays(&self) -> Result<Vec<(PeerId, Birthday)>, Error> {
        let enums::contacts::ContactBirthdays::ContactBirthdays(answer) =
            self.invoke(&functions::contacts::GetBirthdays {}).await?;
        Ok(answer
            .contacts
            .iter()
            .map(|enums::ContactBirthday::ContactBirthday(contact)| {
                (PeerId::User(contact.contact_id), Birthday::from_raw(&contact.birthday))
            })
            .collect())
    }

    /// Shows a channel on this account's profile, or with `None` stops.
    pub async fn set_personal_channel(&self, channel: Option<PeerId>) -> Result<(), Error> {
        let channel = match channel {
            Some(channel) => self.input_channel(channel)?,
            None => enums::InputChannel::Empty,
        };
        self.invoke(&functions::account::UpdatePersonalChannel { channel })
            .await?;
        Ok(())
    }

    /// Sets the color of this account's name, or with `profile`, of its
    /// profile page. Needs Premium.
    pub async fn set_profile_color(&self, color: ProfileColor, profile: bool) -> Result<(), Error> {
        let color = (color != ProfileColor::default()).then(|| {
            types::PeerColor {
                color: color.color,
                background_emoji_id: color.background_emoji_id,
            }
            .into()
        });
        let request = functions::account::UpdateColor {
            for_profile: profile,
            color,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Sets the color of a channel's name, or with `profile`, of its page.
    pub async fn set_chat_color(&self, chat: PeerId, color: ProfileColor, profile: bool) -> Result<(), Error> {
        let request = functions::channels::UpdateColor {
            for_profile: profile,
            channel: self.input_channel(chat)?,
            color: color.color,
            background_emoji_id: color.background_emoji_id,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Whether a channel or supergroup can take a username.
    pub async fn check_chat_username(&self, chat: PeerId, username: &str) -> Result<bool, Error> {
        let request = functions::channels::CheckUsername {
            channel: self.input_channel(chat)?,
            username: username.trim_start_matches('@').to_owned(),
        };
        match self.invoke(&request).await {
            Ok(free) => Ok(free),
            Err(Error::Rpc(error)) if error.is("USERNAME_OCCUPIED") || error.is("USERNAME_INVALID") => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Sets a channel's or supergroup's username, or with "" removes it.
    pub async fn set_chat_username(&self, chat: PeerId, username: &str) -> Result<(), Error> {
        let request = functions::channels::UpdateUsername {
            channel: self.input_channel(chat)?,
            username: username.trim_start_matches('@').to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }
}
