//! More about chats: pinned and chosen dialogs, the bar a chat shows at
//! its top, members' tags and reactions, a user's personal channel,
//! contact notes, and the backdrops for sharing.

use tg_tl::{enums, functions, types};

use super::chat_tools::{saved_dialogs, SavedDialog};
use super::messages::messages_of;
use super::{ChatInfo, Client, Dialog, FullChat, Message};
use crate::peers::PeerId;
use crate::Error;

/// What the bar at the top of a chat offers, and what Telegram says of the
/// user or chat to help decide.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerSettings {
    pub report_spam: bool,
    pub add_contact: bool,
    pub block_contact: bool,
    pub share_contact: bool,
    /// Asks to make an exception from privacy settings for the contact.
    pub need_contacts_exception: bool,
    pub report_geo: bool,
    /// Archived on its own, as from someone new.
    pub autoarchived: bool,
    pub invite_members: bool,
    /// The user asked to join a group or channel: its title and when.
    pub join_request: Option<(String, i32, bool)>,
    /// How far away the user is, in metres, for a chat found nearby.
    pub geo_distance: Option<i32>,
    /// The business bot that answers in the chat, and its settings link.
    pub business_bot: Option<(PeerId, String)>,
    pub business_bot_paused: bool,
    pub business_bot_can_reply: bool,
    /// Marked as spam by Telegram.
    pub spam: bool,
    /// The Stars each message to this user costs.
    pub paid_message_stars: Option<i64>,
    /// When the account was made, as `MM.YYYY`.
    pub registration_month: Option<String>,
    /// The country of the user's phone number.
    pub phone_country: Option<String>,
    /// When the user last changed their name, and their photo.
    pub name_change_date: Option<i32>,
    pub photo_change_date: Option<i32>,
    /// The bot that added this account to the group, and a bot's owner.
    pub bot_inviter: Option<PeerId>,
    pub bot_owner: Option<PeerId>,
}

impl PeerSettings {
    pub fn from_raw(settings: &enums::PeerSettings) -> Self {
        let enums::PeerSettings::PeerSettings(s) = settings;
        Self {
            report_spam: s.report_spam,
            add_contact: s.add_contact,
            block_contact: s.block_contact,
            share_contact: s.share_contact,
            need_contacts_exception: s.need_contacts_exception,
            report_geo: s.report_geo,
            autoarchived: s.autoarchived,
            invite_members: s.invite_members,
            join_request: s
                .request_chat_title
                .clone()
                .map(|title| (title, s.request_chat_date.unwrap_or(0), s.request_chat_broadcast)),
            geo_distance: s.geo_distance,
            business_bot: s
                .business_bot_id
                .map(|id| (PeerId::User(id), s.business_bot_manage_url.clone().unwrap_or_default())),
            business_bot_paused: s.business_bot_paused,
            business_bot_can_reply: s.business_bot_can_reply,
            spam: s.spam,
            paid_message_stars: s.charge_paid_message_stars,
            registration_month: s.registration_month.clone(),
            phone_country: s.phone_country.clone(),
            name_change_date: s.name_change_date,
            photo_change_date: s.photo_change_date,
            bot_inviter: s.bot_inviter_id.map(PeerId::User),
            bot_owner: s.bot_owner_id.map(PeerId::User),
        }
    }
}

/// A backdrop for sharing, with its colours as RGB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeBackdrop {
    pub id: i32,
    pub name: String,
    pub center_color: i32,
    pub edge_color: i32,
    pub pattern_color: i32,
    pub text_color: i32,
}

fn chats_of(answer: enums::messages::Chats) -> Vec<enums::Chat> {
    match answer {
        enums::messages::Chats::Chats(answer) => answer.chats,
        enums::messages::Chats::Slice(answer) => answer.chats,
    }
}

fn chat_id(chat: &enums::Chat) -> Option<PeerId> {
    Some(match chat {
        enums::Chat::Empty(chat) => PeerId::Chat(chat.id),
        enums::Chat::Chat(chat) => PeerId::Chat(chat.id),
        enums::Chat::Forbidden(chat) => PeerId::Chat(chat.id),
        enums::Chat::Channel(chat) => PeerId::Channel(chat.id),
        enums::Chat::ChannelForbidden(chat) => PeerId::Channel(chat.id),
        _ => return None,
    })
}

impl ChatInfo {
    /// The note this account wrote on a contact, with its formatting.
    pub fn contact_note(&self) -> Option<(String, Vec<enums::MessageEntity>)> {
        let FullChat::User(full) = &self.full else {
            return None;
        };
        let enums::TextWithEntities::TextWithEntities(note) = full.note.clone()?;
        Some((note.text, note.entities))
    }
}

impl Client {
    /// The dialogs of a `messages.PeerDialogs` answer, described from the
    /// cache, which the answer's users and chats are already in.
    fn peer_dialogs(&self, answer: enums::messages::PeerDialogs) -> Vec<Dialog> {
        let enums::messages::PeerDialogs::PeerDialogs(answer) = answer;
        let messages = messages_of(
            types::messages::Messages {
                messages: answer.messages,
                topics: Vec::new(),
                chats: Vec::new(),
                users: Vec::new(),
            }
            .into(),
        );
        answer
            .dialogs
            .into_iter()
            .filter_map(|dialog| {
                let enums::Dialog::Dialog(dialog) = dialog else {
                    // Folders group other chats.
                    return None;
                };
                let id = PeerId::from_peer(&dialog.peer);
                let chat = self.cached_peer(id)?;
                let last_message = messages
                    .iter()
                    .find(|message| message.chat() == Some(id) && message.id() == dialog.top_message)
                    .cloned();
                Some(Dialog {
                    chat,
                    last_message,
                    raw: dialog,
                })
            })
            .collect()
    }

    /// The pinned chats of the main list with folder 0, or of the archive
    /// with 1.
    pub async fn pinned_dialogs(&self, folder_id: i32) -> Result<Vec<Dialog>, Error> {
        let answer = self
            .invoke(&functions::messages::GetPinnedDialogs { folder_id })
            .await?;
        Ok(self.peer_dialogs(answer))
    }

    /// Groups and channels by id, fresh from the server, in the order
    /// asked; `None` for a user's id or a chat that the answer leaves out.
    /// Channels need their access hash in the cache.
    pub async fn get_chats(&self, chats: &[PeerId]) -> Result<Vec<Option<enums::Chat>>, Error> {
        let mut groups = Vec::new();
        let mut channels = Vec::new();
        for chat in chats {
            match chat {
                PeerId::Chat(id) => groups.push(*id),
                PeerId::Channel(_) => channels.push(self.input_channel(*chat)?),
                PeerId::User(_) => {}
            }
        }
        let mut found = Vec::new();
        if !groups.is_empty() {
            found.extend(chats_of(
                self.invoke(&functions::messages::GetChats { id: groups }).await?,
            ));
        }
        if !channels.is_empty() {
            found.extend(chats_of(
                self.invoke(&functions::channels::GetChannels { id: channels }).await?,
            ));
        }
        Ok(chats
            .iter()
            .map(|chat| found.iter().find(|raw| chat_id(raw) == Some(*chat)).cloned())
            .collect())
    }

    /// These chats as the chat list shows them.
    pub async fn dialogs_of(&self, chats: &[PeerId]) -> Result<Vec<Dialog>, Error> {
        let mut peers = Vec::with_capacity(chats.len());
        for chat in chats {
            peers.push(
                types::InputDialogPeer {
                    peer: self.input_peer(*chat).await?,
                }
                .into(),
            );
        }
        let answer = self.invoke(&functions::messages::GetPeerDialogs { peers }).await?;
        Ok(self.peer_dialogs(answer))
    }

    /// These chats' dialogs in Saved Messages or, with a `parent` channel,
    /// in its direct messages.
    pub async fn saved_dialogs_of(&self, parent: Option<PeerId>, chats: &[PeerId]) -> Result<Vec<SavedDialog>, Error> {
        let mut ids = Vec::with_capacity(chats.len());
        for chat in chats {
            ids.push(self.input_peer(*chat).await?);
        }
        let parent_peer = match parent {
            Some(parent) => Some(self.input_peer(parent).await?),
            None => None,
        };
        let answer = self
            .invoke(&functions::messages::GetSavedDialogsByID { parent_peer, ids })
            .await?;
        Ok(saved_dialogs(answer).0)
    }

    /// What the bar at the top of a chat offers.
    pub async fn peer_settings(&self, chat: PeerId) -> Result<PeerSettings, Error> {
        let request = functions::messages::GetPeerSettings {
            peer: self.input_peer(chat).await?,
        };
        let enums::messages::PeerSettings::PeerSettings(answer) = self.invoke(&request).await?;
        Ok(PeerSettings::from_raw(&answer.settings))
    }

    /// Gives a member of a group a tag, shown by their name; an empty one
    /// takes it away.
    pub async fn set_member_tag(&self, chat: PeerId, member: PeerId, tag: &str) -> Result<(), Error> {
        let request = functions::messages::EditChatParticipantRank {
            peer: self.input_peer(chat).await?,
            participant: self.input_peer(member).await?,
            rank: tag.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Takes away a member's reaction to one message or, with `None`, all
    /// their reactions in the chat.
    pub async fn delete_member_reactions(
        &self,
        chat: PeerId,
        member: PeerId,
        message_id: Option<i32>,
    ) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        let participant = self.input_peer(member).await?;
        match message_id {
            Some(msg_id) => self
                .invoke(&functions::messages::DeleteParticipantReaction {
                    peer,
                    msg_id,
                    participant,
                })
                .await
                .map(drop),
            None => self
                .invoke(&functions::messages::DeleteParticipantReactions { peer, participant })
                .await
                .map(drop),
        }
    }

    /// The posts of the channel that a user shows on their profile, newest
    /// first: no more than `limit`, older than `max_id` and newer than
    /// `min_id` when those aren't 0.
    pub async fn personal_channel_posts(
        &self,
        user: PeerId,
        limit: i32,
        max_id: i32,
        min_id: i32,
    ) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetPersonalChannelHistory {
            user_id: self.input_user(user).await?,
            limit,
            max_id,
            min_id,
            hash: 0,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// Writes a note on a contact, which only this account sees; an empty
    /// one takes it away.
    pub async fn set_contact_note(
        &self,
        user: PeerId,
        note: &str,
        entities: Vec<enums::MessageEntity>,
    ) -> Result<(), Error> {
        let request = functions::contacts::UpdateContactNote {
            id: self.input_user(user).await?,
            note: types::TextWithEntities {
                text: note.to_owned(),
                entities,
            }
            .into(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The backdrops that apps offer for sharing.
    pub async fn theme_backdrops(&self) -> Result<Vec<ThemeBackdrop>, Error> {
        match self
            .invoke(&functions::messages::GetShareThemeBackdrops { hash: 0 })
            .await?
        {
            enums::ShareThemeBackdrops::ShareThemeBackdrops(answer) => Ok(answer
                .backdrops
                .into_iter()
                .map(
                    |enums::ShareThemeBackdropOption::ShareThemeBackdropOption(b)| ThemeBackdrop {
                        id: b.backdrop_id,
                        name: b.name,
                        center_color: b.center_color,
                        edge_color: b.edge_color,
                        pattern_color: b.pattern_color,
                        text_color: b.text_color,
                    },
                )
                .collect()),
            // Only with a hash, which this doesn't send.
            enums::ShareThemeBackdrops::NotModified => Ok(Vec::new()),
        }
    }
}
