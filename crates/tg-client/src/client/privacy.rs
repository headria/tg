//! Privacy settings: who may see the account's details or reach it, and
//! when an unused account or session is deleted.

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// What a privacy setting is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrivacyKey {
    /// When the account was last online.
    LastSeen,
    PhoneNumber,
    /// Who may find the account by its phone number.
    FindByPhone,
    ProfilePhoto,
    /// Who may link to the account in forwards of its messages.
    Forwards,
    Calls,
    /// Who may use peer-to-peer connections in calls.
    CallsPeerToPeer,
    /// Who may add the account to groups and channels.
    ChatInvites,
    VoiceMessages,
    Bio,
    Birthday,
    /// Whose gifts are shown on the profile without asking.
    GiftsAutoSave,
    /// Who may write without paying, when messages from others cost Stars.
    NoPaidMessages,
    SavedMusic,
}

impl PrivacyKey {
    fn to_raw(self) -> enums::InputPrivacyKey {
        match self {
            Self::LastSeen => enums::InputPrivacyKey::StatusTimestamp,
            Self::PhoneNumber => enums::InputPrivacyKey::PhoneNumber,
            Self::FindByPhone => enums::InputPrivacyKey::AddedByPhone,
            Self::ProfilePhoto => enums::InputPrivacyKey::ProfilePhoto,
            Self::Forwards => enums::InputPrivacyKey::Forwards,
            Self::Calls => enums::InputPrivacyKey::PhoneCall,
            Self::CallsPeerToPeer => enums::InputPrivacyKey::PhoneP2P,
            Self::ChatInvites => enums::InputPrivacyKey::ChatInvite,
            Self::VoiceMessages => enums::InputPrivacyKey::VoiceMessages,
            Self::Bio => enums::InputPrivacyKey::About,
            Self::Birthday => enums::InputPrivacyKey::Birthday,
            Self::GiftsAutoSave => enums::InputPrivacyKey::StarGiftsAutoSave,
            Self::NoPaidMessages => enums::InputPrivacyKey::NoPaidMessages,
            Self::SavedMusic => enums::InputPrivacyKey::SavedMusic,
        }
    }
}

/// One rule of a privacy setting. The first rule that names someone
/// decides for them; a setting usually ends with one for everyone else
/// (`AllowAll`, `AllowContacts` or `DisallowAll`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrivacyRule {
    AllowAll,
    AllowContacts,
    AllowCloseFriends,
    AllowPremium,
    AllowBots,
    AllowUsers(Vec<PeerId>),
    /// The members of these groups and channels, by their ids.
    AllowChatMembers(Vec<i64>),
    DisallowAll,
    DisallowContacts,
    DisallowBots,
    DisallowUsers(Vec<PeerId>),
    DisallowChatMembers(Vec<i64>),
}

impl PrivacyRule {
    pub fn from_raw(rule: &enums::PrivacyRule) -> Self {
        let users = |users: &[i64]| users.iter().map(|id| PeerId::User(*id)).collect();
        match rule {
            enums::PrivacyRule::PrivacyValueAllowAll => Self::AllowAll,
            enums::PrivacyRule::PrivacyValueAllowContacts => Self::AllowContacts,
            enums::PrivacyRule::PrivacyValueAllowCloseFriends => Self::AllowCloseFriends,
            enums::PrivacyRule::PrivacyValueAllowPremium => Self::AllowPremium,
            enums::PrivacyRule::PrivacyValueAllowBots => Self::AllowBots,
            enums::PrivacyRule::PrivacyValueAllowUsers(rule) => Self::AllowUsers(users(&rule.users)),
            enums::PrivacyRule::PrivacyValueAllowChatParticipants(rule) => Self::AllowChatMembers(rule.chats.clone()),
            enums::PrivacyRule::PrivacyValueDisallowAll => Self::DisallowAll,
            enums::PrivacyRule::PrivacyValueDisallowContacts => Self::DisallowContacts,
            enums::PrivacyRule::PrivacyValueDisallowBots => Self::DisallowBots,
            enums::PrivacyRule::PrivacyValueDisallowUsers(rule) => Self::DisallowUsers(users(&rule.users)),
            enums::PrivacyRule::PrivacyValueDisallowChatParticipants(rule) => {
                Self::DisallowChatMembers(rule.chats.clone())
            }
        }
    }
}

impl Client {
    pub(super) async fn input_users(&self, users: &[PeerId]) -> Result<Vec<enums::InputUser>, Error> {
        let mut input = Vec::with_capacity(users.len());
        for user in users {
            input.push(self.input_user(*user).await?);
        }
        Ok(input)
    }

    /// A privacy rule as Telegram takes it. Its users must be known to
    /// the peer cache.
    pub async fn input_privacy_rule(&self, rule: &PrivacyRule) -> Result<enums::InputPrivacyRule, Error> {
        Ok(match rule {
            PrivacyRule::AllowAll => enums::InputPrivacyRule::InputPrivacyValueAllowAll,
            PrivacyRule::AllowContacts => enums::InputPrivacyRule::InputPrivacyValueAllowContacts,
            PrivacyRule::AllowCloseFriends => enums::InputPrivacyRule::InputPrivacyValueAllowCloseFriends,
            PrivacyRule::AllowPremium => enums::InputPrivacyRule::InputPrivacyValueAllowPremium,
            PrivacyRule::AllowBots => enums::InputPrivacyRule::InputPrivacyValueAllowBots,
            PrivacyRule::AllowUsers(users) => types::InputPrivacyValueAllowUsers {
                users: self.input_users(users).await?,
            }
            .into(),
            PrivacyRule::AllowChatMembers(chats) => {
                types::InputPrivacyValueAllowChatParticipants { chats: chats.clone() }.into()
            }
            PrivacyRule::DisallowAll => enums::InputPrivacyRule::InputPrivacyValueDisallowAll,
            PrivacyRule::DisallowContacts => enums::InputPrivacyRule::InputPrivacyValueDisallowContacts,
            PrivacyRule::DisallowBots => enums::InputPrivacyRule::InputPrivacyValueDisallowBots,
            PrivacyRule::DisallowUsers(users) => types::InputPrivacyValueDisallowUsers {
                users: self.input_users(users).await?,
            }
            .into(),
            PrivacyRule::DisallowChatMembers(chats) => {
                types::InputPrivacyValueDisallowChatParticipants { chats: chats.clone() }.into()
            }
        })
    }

    /// The rules of one of the account's privacy settings.
    pub async fn privacy(&self, key: PrivacyKey) -> Result<Vec<PrivacyRule>, Error> {
        let request = functions::account::GetPrivacy { key: key.to_raw() };
        let enums::account::PrivacyRules::PrivacyRules(answer) = self.invoke(&request).await?;
        Ok(answer.rules.iter().map(PrivacyRule::from_raw).collect())
    }

    /// Replaces the rules of a privacy setting, and returns them as
    /// Telegram stored them.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, ada: tg_client::PeerId) -> Result<(), tg_client::Error> {
    /// use tg_client::{PrivacyKey, PrivacyRule};
    ///
    /// // Contacts see the photo, but Ada doesn't.
    /// let rules = [PrivacyRule::DisallowUsers(vec![ada]), PrivacyRule::AllowContacts];
    /// client.set_privacy(PrivacyKey::ProfilePhoto, &rules).await?;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn set_privacy(&self, key: PrivacyKey, rules: &[PrivacyRule]) -> Result<Vec<PrivacyRule>, Error> {
        let mut input = Vec::with_capacity(rules.len());
        for rule in rules {
            input.push(self.input_privacy_rule(rule).await?);
        }
        let request = functions::account::SetPrivacy {
            key: key.to_raw(),
            rules: input,
        };
        let enums::account::PrivacyRules::PrivacyRules(answer) = self.invoke(&request).await?;
        Ok(answer.rules.iter().map(PrivacyRule::from_raw).collect())
    }

    /// Settings for chats with people who aren't contacts, read receipts
    /// and gifts, as Telegram gives them.
    pub async fn global_privacy_settings(&self) -> Result<types::GlobalPrivacySettings, Error> {
        let enums::GlobalPrivacySettings::GlobalPrivacySettings(settings) =
            self.invoke(&functions::account::GetGlobalPrivacySettings {}).await?;
        Ok(settings)
    }

    /// Changes them; read them first, and change what should change.
    pub async fn set_global_privacy_settings(
        &self,
        settings: types::GlobalPrivacySettings,
    ) -> Result<types::GlobalPrivacySettings, Error> {
        let request = functions::account::SetGlobalPrivacySettings {
            settings: settings.into(),
        };
        let enums::GlobalPrivacySettings::GlobalPrivacySettings(settings) = self.invoke(&request).await?;
        Ok(settings)
    }

    /// After how many days without coming online the account is deleted.
    pub async fn account_ttl(&self) -> Result<i32, Error> {
        let enums::AccountDaysTTL::AccountDaysTTL(ttl) = self.invoke(&functions::account::GetAccountTTL {}).await?;
        Ok(ttl.days)
    }

    /// Sets it: from 30 to 730 days.
    pub async fn set_account_ttl(&self, days: i32) -> Result<(), Error> {
        let request = functions::account::SetAccountTTL {
            ttl: types::AccountDaysTTL { days }.into(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// After how many days without use the account's other sessions are
    /// ended.
    pub async fn set_session_ttl(&self, days: i32) -> Result<(), Error> {
        let request = functions::account::SetAuthorizationTTL {
            authorization_ttl_days: days,
        };
        self.invoke(&request).await?;
        Ok(())
    }
}
