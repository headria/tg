//! Contacts, blocked peers, users and the account's own profile.

use std::collections::HashMap;

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::{CachedPeer, PeerId};
use crate::Error;

/// How many blocked peers, photos or common chats one request lists at most.
const BATCH: usize = 100;

/// When a user was last seen, as far as their privacy settings tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserStatus {
    /// Online until this time, in seconds since 1970.
    Online { expires: i32 },
    /// Last online at this time.
    Offline { was_online: i32 },
    /// Hidden, but within the last few days.
    Recently,
    /// Hidden, but within the last week.
    LastWeek,
    /// Hidden, but within the last month.
    LastMonth,
    /// Not seen for a long time, or never shown, as for bots.
    Unknown,
}

impl UserStatus {
    pub fn from_raw(status: Option<&enums::UserStatus>) -> Self {
        match status {
            Some(enums::UserStatus::Online(online)) => Self::Online {
                expires: online.expires,
            },
            Some(enums::UserStatus::Offline(offline)) => Self::Offline {
                was_online: offline.was_online,
            },
            Some(enums::UserStatus::Recently(_)) => Self::Recently,
            Some(enums::UserStatus::LastWeek(_)) => Self::LastWeek,
            Some(enums::UserStatus::LastMonth(_)) => Self::LastMonth,
            Some(enums::UserStatus::Empty) | None => Self::Unknown,
        }
    }

    /// A user's status.
    pub fn of(user: &enums::User) -> Self {
        match user {
            enums::User::User(user) => Self::from_raw(user.status.as_ref()),
            enums::User::Empty(_) => Self::Unknown,
        }
    }
}

/// One of the account's contacts.
#[derive(Debug, Clone, PartialEq)]
pub struct Contact {
    pub user: CachedPeer,
    /// Whether they have this account in their contacts too.
    pub mutual: bool,
    pub status: UserStatus,
}

/// A phone number to add as a contact, under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewContact {
    /// With the country code, with or without `+`.
    pub phone: String,
    pub first_name: String,
    pub last_name: String,
}

impl NewContact {
    pub fn new(phone: impl Into<String>, first_name: impl Into<String>, last_name: impl Into<String>) -> Self {
        Self {
            phone: phone.into(),
            first_name: first_name.into(),
            last_name: last_name.into(),
        }
    }
}

/// What contacts and searches found, and the users that came with them.
fn users_by_id(users: &[enums::User]) -> HashMap<i64, &enums::User> {
    users
        .iter()
        .filter_map(|user| match user {
            enums::User::User(whole) => Some((whole.id, user)),
            enums::User::Empty(_) => None,
        })
        .collect()
}

impl Client {
    /// The account's contacts.
    pub async fn contacts(&self) -> Result<Vec<Contact>, Error> {
        let enums::contacts::Contacts::Contacts(answer) =
            self.invoke(&functions::contacts::GetContacts { hash: 0 }).await?
        else {
            return Ok(Vec::new());
        };
        let users = users_by_id(&answer.users);
        Ok(answer
            .contacts
            .iter()
            .filter_map(|contact| {
                let enums::Contact::Contact(contact) = contact;
                let id = PeerId::User(contact.user_id);
                Some(Contact {
                    user: self.cached_peer(id)?,
                    mutual: contact.mutual,
                    status: users
                        .get(&contact.user_id)
                        .map_or(UserStatus::Unknown, |user| UserStatus::of(user)),
                })
            })
            .collect())
    }

    /// Adds phone numbers to the contacts. Returns, for each, the user who
    /// has that number, or `None` when nobody has it, or the server asked
    /// to try that one again later.
    pub async fn import_contacts(&self, contacts: &[NewContact]) -> Result<Vec<Option<CachedPeer>>, Error> {
        let request = functions::contacts::ImportContacts {
            contacts: contacts
                .iter()
                .enumerate()
                .map(|(i, contact)| {
                    types::InputPhoneContact {
                        // The index, to tell which number each answer is for.
                        client_id: i as i64,
                        phone: contact.phone.clone(),
                        first_name: contact.first_name.clone(),
                        last_name: contact.last_name.clone(),
                        note: None,
                    }
                    .into()
                })
                .collect(),
        };
        let enums::contacts::ImportedContacts::ImportedContacts(answer) = self.invoke(&request).await?;
        let mut found = vec![None; contacts.len()];
        for imported in &answer.imported {
            let enums::ImportedContact::ImportedContact(imported) = imported;
            if let Some(slot) = usize::try_from(imported.client_id).ok().and_then(|i| found.get_mut(i)) {
                *slot = self.cached_peer(PeerId::User(imported.user_id));
            }
        }
        Ok(found)
    }

    /// Adds a user to the contacts under a name, or renames them. With
    /// `share_phone`, they can see this account's phone number.
    pub async fn add_contact(
        &self,
        user: PeerId,
        first_name: &str,
        last_name: &str,
        phone: Option<&str>,
        share_phone: bool,
    ) -> Result<(), Error> {
        let request = functions::contacts::AddContact {
            add_phone_privacy_exception: share_phone,
            id: self.input_user(user).await?,
            first_name: first_name.to_owned(),
            last_name: last_name.to_owned(),
            phone: phone.unwrap_or_default().to_owned(),
            note: None,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    pub async fn delete_contacts(&self, users: &[PeerId]) -> Result<(), Error> {
        let mut id = Vec::with_capacity(users.len());
        for user in users {
            id.push(self.input_user(*user).await?);
        }
        self.invoke(&functions::contacts::DeleteContacts { id }).await?;
        Ok(())
    }

    /// When each contact was last seen.
    pub async fn contact_statuses(&self) -> Result<Vec<(PeerId, UserStatus)>, Error> {
        let statuses = self.invoke(&functions::contacts::GetStatuses {}).await?;
        Ok(statuses
            .iter()
            .map(|status| {
                let enums::ContactStatus::ContactStatus(status) = status;
                (PeerId::User(status.user_id), UserStatus::from_raw(Some(&status.status)))
            })
            .collect())
    }

    /// Users, groups and channels whose name or username starts with the
    /// query: the account's own contacts and chats first, then public ones.
    pub async fn search_contacts(&self, query: &str, limit: usize) -> Result<Vec<CachedPeer>, Error> {
        let request = functions::contacts::Search {
            broadcasts: false,
            bots: false,
            q: query.to_owned(),
            limit: limit.min(i32::MAX as usize) as i32,
        };
        let enums::contacts::Found::Found(found) = self.invoke(&request).await?;
        Ok(found
            .my_results
            .iter()
            .chain(&found.results)
            .filter_map(|peer| self.cached_peer(PeerId::from_peer(peer)))
            .collect())
    }

    /// Stops a user, or a channel sending as itself, from messaging this account.
    pub async fn block(&self, peer: PeerId) -> Result<(), Error> {
        let request = functions::contacts::Block {
            my_stories_from: false,
            id: self.input_peer(peer).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    pub async fn unblock(&self, peer: PeerId) -> Result<(), Error> {
        let request = functions::contacts::Unblock {
            my_stories_from: false,
            id: self.input_peer(peer).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Everyone this account blocked, with when.
    pub async fn blocked(&self) -> Result<Vec<(PeerId, i32)>, Error> {
        let mut all = Vec::new();
        loop {
            let request = functions::contacts::GetBlocked {
                my_stories_from: false,
                offset: all.len() as i32,
                limit: BATCH as i32,
            };
            let (whole, count, blocked) = match self.invoke(&request).await? {
                enums::contacts::Blocked::Blocked(page) => (true, 0, page.blocked),
                enums::contacts::Blocked::Slice(page) => (false, page.count, page.blocked),
            };
            let page_len = blocked.len();
            all.extend(blocked.into_iter().map(|blocked| {
                let enums::PeerBlocked::PeerBlocked(blocked) = blocked;
                (PeerId::from_peer(&blocked.peer_id), blocked.date)
            }));
            if whole || page_len < BATCH || all.len() >= count.max(0) as usize {
                return Ok(all);
            }
        }
    }

    /// Users by id, fresh from the server. `None` for one that is gone.
    pub async fn get_users(&self, users: &[PeerId]) -> Result<Vec<Option<enums::User>>, Error> {
        let mut found = Vec::with_capacity(users.len());
        for chunk in users.chunks(BATCH) {
            let mut id = Vec::with_capacity(chunk.len());
            for user in chunk {
                id.push(self.input_user(*user).await?);
            }
            let answer = self.invoke(&functions::users::GetUsers { id }).await?;
            let by_id = users_by_id(&answer);
            // The account itself is asked for as "self", and comes back with its id.
            let me = self.inner.state.lock().await.session.user_id;
            found.extend(chunk.iter().map(|user| {
                let id = match user {
                    PeerId::User(id) => *id,
                    _ => return None,
                };
                by_id
                    .get(&id)
                    .or_else(|| me.filter(|me| *me == id).and_then(|me| by_id.get(&me)))
                    .map(|user| (*user).clone())
            }));
        }
        Ok(found)
    }

    /// The groups and channels that this account and a user are both in.
    pub async fn common_chats(&self, user: PeerId) -> Result<Vec<CachedPeer>, Error> {
        let user_id = self.input_user(user).await?;
        let mut all = Vec::new();
        let mut max_id = 0;
        loop {
            let request = functions::messages::GetCommonChats {
                user_id: user_id.clone(),
                max_id,
                limit: BATCH as i32,
            };
            let chats = match self.invoke(&request).await? {
                enums::messages::Chats::Chats(page) => page.chats,
                enums::messages::Chats::Slice(page) => page.chats,
            };
            let page_len = chats.len();
            let ids: Vec<PeerId> = chats
                .iter()
                .filter_map(|chat| match chat {
                    enums::Chat::Chat(chat) => Some(PeerId::Chat(chat.id)),
                    enums::Chat::Channel(chat) => Some(PeerId::Channel(chat.id)),
                    _ => None,
                })
                .collect();
            let before = max_id;
            if let Some(last) = ids.last() {
                max_id = last.id();
            }
            all.extend(ids.into_iter().filter_map(|id| self.cached_peer(id)));
            // A page that doesn't move on would come again forever.
            if page_len < BATCH || max_id == before {
                return Ok(all);
            }
        }
    }

    /// A user's profile photos, newest first: the current one, then the
    /// ones before it. Each can be downloaded with [`FileLocation::photo`](super::FileLocation::photo).
    pub async fn profile_photos(&self, user: PeerId) -> Result<Vec<types::Photo>, Error> {
        let user_id = self.input_user(user).await?;
        let mut all = Vec::new();
        loop {
            let request = functions::photos::GetUserPhotos {
                user_id: user_id.clone(),
                offset: all.len() as i32,
                max_id: 0,
                limit: BATCH as i32,
            };
            let (whole, count, photos) = match self.invoke(&request).await? {
                enums::photos::Photos::Photos(page) => (true, 0, page.photos),
                enums::photos::Photos::Slice(page) => (false, page.count, page.photos),
            };
            let page_len = photos.len();
            all.extend(photos.into_iter().filter_map(|photo| match photo {
                enums::Photo::Photo(photo) => Some(photo),
                enums::Photo::Empty(_) => None,
            }));
            if whole || page_len < BATCH || all.len() >= count.max(0) as usize {
                return Ok(all);
            }
        }
    }

    /// Makes an uploaded photo the account's profile photo, and returns it.
    pub async fn set_profile_photo(&self, file: enums::InputFile) -> Result<types::Photo, Error> {
        let request = functions::photos::UploadProfilePhoto {
            fallback: false,
            bot: None,
            file: Some(file),
            video: None,
            video_start_ts: None,
            video_emoji_markup: None,
        };
        let enums::photos::Photo::Photo(answer) = self.invoke(&request).await?;
        match answer.photo {
            enums::Photo::Photo(photo) => Ok(photo),
            enums::Photo::Empty(_) => Err(Error::Unexpected("the new profile photo came back empty")),
        }
    }

    /// Makes one of the account's earlier profile photos the current one,
    /// or with `fallback`, the one shown to those who may not see it; or
    /// with a `bot` it owns, that bot's.
    pub async fn reuse_profile_photo(
        &self,
        photo: &types::Photo,
        fallback: bool,
        bot: Option<PeerId>,
    ) -> Result<types::Photo, Error> {
        let bot = match bot {
            Some(bot) => Some(self.input_user(bot).await?),
            None => None,
        };
        let request = functions::photos::UpdateProfilePhoto {
            fallback,
            bot,
            id: types::InputPhoto {
                id: photo.id,
                access_hash: photo.access_hash,
                file_reference: photo.file_reference.clone(),
            }
            .into(),
        };
        let enums::photos::Photo::Photo(answer) = self.invoke(&request).await?;
        match answer.photo {
            enums::Photo::Photo(photo) => Ok(photo),
            enums::Photo::Empty(_) => Err(Error::Unexpected("the profile photo came back empty")),
        }
    }

    /// Deletes some of the account's profile photos.
    pub async fn delete_profile_photos(&self, photos: &[types::Photo]) -> Result<(), Error> {
        let request = functions::photos::DeletePhotos {
            id: photos
                .iter()
                .map(|photo| {
                    types::InputPhoto {
                        id: photo.id,
                        access_hash: photo.access_hash,
                        file_reference: photo.file_reference.clone(),
                    }
                    .into()
                })
                .collect(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Changes the account's name or bio. `None` leaves that one as it is.
    /// Returns the account as it now is.
    pub async fn update_profile(
        &self,
        first_name: Option<&str>,
        last_name: Option<&str>,
        about: Option<&str>,
    ) -> Result<CachedPeer, Error> {
        let request = functions::account::UpdateProfile {
            first_name: first_name.map(str::to_owned),
            last_name: last_name.map(str::to_owned),
            about: about.map(str::to_owned),
        };
        let user = self.invoke(&request).await?;
        self.own_peer(&user)
    }

    /// Whether a username is free for this account to take.
    pub async fn check_username(&self, username: &str) -> Result<bool, Error> {
        let request = functions::account::CheckUsername {
            username: username.trim_start_matches('@').to_owned(),
        };
        match self.invoke(&request).await {
            Ok(free) => Ok(free),
            Err(Error::Rpc(error)) if error.is("USERNAME_OCCUPIED") || error.is("USERNAME_INVALID") => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Sets the account's username, or with "" removes it. Returns the
    /// account as it now is.
    pub async fn set_username(&self, username: &str) -> Result<CachedPeer, Error> {
        let request = functions::account::UpdateUsername {
            username: username.trim_start_matches('@').to_owned(),
        };
        let user = self.invoke(&request).await?;
        self.own_peer(&user)
    }

    /// Shows this account as online, or with `false`, as gone. Official
    /// apps send it every few minutes while they are open.
    pub async fn set_online(&self, online: bool) -> Result<(), Error> {
        self.invoke(&functions::account::UpdateStatus { offline: !online })
            .await?;
        Ok(())
    }

    fn own_peer(&self, user: &enums::User) -> Result<CachedPeer, Error> {
        let enums::User::User(user) = user else {
            return Err(Error::Unexpected("the account came back empty"));
        };
        let id = PeerId::User(user.id);
        let mut peer = self.cached_peer(id).ok_or(Error::PeerNotCached(id))?;
        // A user's own username can be absent from what the cache keeps.
        if peer.username.is_none() {
            peer.username = user.username.clone();
        }
        Ok(peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_say_what_privacy_allows() {
        let online: enums::UserStatus = types::UserStatusOnline { expires: 5 }.into();
        assert_eq!(UserStatus::from_raw(Some(&online)), UserStatus::Online { expires: 5 });
        let week: enums::UserStatus = types::UserStatusLastWeek { by_me: false }.into();
        assert_eq!(UserStatus::from_raw(Some(&week)), UserStatus::LastWeek);
        assert_eq!(UserStatus::from_raw(None), UserStatus::Unknown);
    }
}
