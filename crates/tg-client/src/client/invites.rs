//! Invite links, the people who joined by them, and requests to join.

use std::collections::VecDeque;

use tg_tl::{enums, functions};

use super::Client;
use crate::peers::{CachedPeer, PeerId};
use crate::Error;

/// How many links or joiners one request lists at most.
const BATCH: usize = 100;

/// An invite link to a group or channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteLink {
    pub link: String,
    /// The admin who made it.
    pub creator: PeerId,
    /// A name that only admins see.
    pub title: Option<String>,
    /// When it was made, in seconds since 1970.
    pub date: i32,
    /// When it stops working, if it does.
    pub expire_date: Option<i32>,
    /// How many may join by it, if that is limited.
    pub usage_limit: Option<i32>,
    /// How many joined by it.
    pub joined: i32,
    /// How many asked to join by it and wait for an admin.
    pub pending: i32,
    /// Joining by it needs an admin's approval.
    pub request_needed: bool,
    /// The chat's main link, which has no limits.
    pub permanent: bool,
    pub revoked: bool,
}

impl InviteLink {
    pub fn from_raw(invite: &enums::ExportedChatInvite) -> Option<Self> {
        let enums::ExportedChatInvite::ChatInviteExported(invite) = invite else {
            return None;
        };
        Some(Self {
            link: invite.link.clone(),
            creator: PeerId::User(invite.admin_id),
            title: invite.title.clone(),
            date: invite.date,
            expire_date: invite.expire_date,
            usage_limit: invite.usage_limit,
            joined: invite.usage.unwrap_or(0),
            pending: invite.requested.unwrap_or(0),
            request_needed: invite.request_needed,
            permanent: invite.permanent,
            revoked: invite.revoked,
        })
    }
}

fn link_of(invite: &enums::ExportedChatInvite) -> Result<InviteLink, Error> {
    InviteLink::from_raw(invite).ok_or(Error::Unexpected("the chat takes join requests, not links"))
}

/// What a new invite link is like, or what to change in one. Unset parts
/// are left as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InviteLinkSettings {
    title: Option<String>,
    expire_date: Option<i32>,
    usage_limit: Option<i32>,
    request_needed: Option<bool>,
}

impl InviteLinkSettings {
    pub fn new() -> Self {
        Self::default()
    }

    /// A name that only admins see.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// When the link stops working, in seconds since 1970; 0 for never.
    pub fn expire_date(mut self, date: i32) -> Self {
        self.expire_date = Some(date);
        self
    }

    /// How many may join by the link; 0 for no limit.
    pub fn usage_limit(mut self, limit: i32) -> Self {
        self.usage_limit = Some(limit);
        self
    }

    /// Whether joining needs an admin's approval. Such a link has no usage
    /// limit.
    pub fn request_needed(mut self, needed: bool) -> Self {
        self.request_needed = Some(needed);
        self
    }
}

/// Someone who joined by a link, or asked to.
#[derive(Debug, Clone, PartialEq)]
pub struct Joiner {
    pub user: PeerId,
    /// What the cache knows about them.
    pub peer: Option<CachedPeer>,
    /// When they joined or asked.
    pub date: i32,
    /// They asked, and wait for an admin.
    pub requested: bool,
    /// What they wrote when asking.
    pub about: Option<String>,
    /// The admin who let them in.
    pub approved_by: Option<PeerId>,
}

/// An admin's count of invite links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InviteAdmin {
    pub admin: PeerId,
    pub links: i32,
    pub revoked_links: i32,
}

/// What revoking a link did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revoked {
    pub link: InviteLink,
    /// When the chat's main link was revoked, the one that replaces it.
    pub replacement: Option<InviteLink>,
}

impl Client {
    /// Makes an invite link to a group or channel.
    pub async fn create_invite_link(&self, chat: PeerId, settings: InviteLinkSettings) -> Result<InviteLink, Error> {
        let request = functions::messages::ExportChatInvite {
            legacy_revoke_permanent: false,
            request_needed: settings.request_needed.unwrap_or(false),
            peer: self.input_peer(chat).await?,
            expire_date: settings.expire_date,
            usage_limit: settings.usage_limit,
            title: settings.title,
            subscription_pricing: None,
        };
        link_of(&self.invoke(&request).await?)
    }

    /// Changes an invite link: what `settings` sets.
    pub async fn edit_invite_link(
        &self,
        chat: PeerId,
        link: &str,
        settings: InviteLinkSettings,
    ) -> Result<InviteLink, Error> {
        let request = functions::messages::EditExportedChatInvite {
            revoked: false,
            peer: self.input_peer(chat).await?,
            link: link.to_owned(),
            expire_date: settings.expire_date,
            usage_limit: settings.usage_limit,
            request_needed: settings.request_needed,
            title: settings.title,
        };
        match self.invoke(&request).await? {
            enums::messages::ExportedChatInvite::ExportedChatInvite(edited) => link_of(&edited.invite),
            enums::messages::ExportedChatInvite::Replaced(replaced) => link_of(&replaced.new_invite),
        }
    }

    /// Stops a link from working. Revoking the chat's main link makes a new one.
    pub async fn revoke_invite_link(&self, chat: PeerId, link: &str) -> Result<Revoked, Error> {
        let request = functions::messages::EditExportedChatInvite {
            revoked: true,
            peer: self.input_peer(chat).await?,
            link: link.to_owned(),
            expire_date: None,
            usage_limit: None,
            request_needed: None,
            title: None,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::ExportedChatInvite::ExportedChatInvite(revoked) => Revoked {
                link: link_of(&revoked.invite)?,
                replacement: None,
            },
            enums::messages::ExportedChatInvite::Replaced(replaced) => Revoked {
                link: link_of(&replaced.invite)?,
                replacement: Some(link_of(&replaced.new_invite)?),
            },
        })
    }

    /// Deletes a revoked link.
    pub async fn delete_invite_link(&self, chat: PeerId, link: &str) -> Result<(), Error> {
        let request = functions::messages::DeleteExportedChatInvite {
            peer: self.input_peer(chat).await?,
            link: link.to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes every revoked link that an admin made.
    pub async fn delete_revoked_invite_links(&self, chat: PeerId, admin: PeerId) -> Result<(), Error> {
        let request = functions::messages::DeleteRevokedExportedChatInvites {
            peer: self.input_peer(chat).await?,
            admin_id: self.input_user(admin).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// One invite link, as it is now.
    pub async fn get_invite_link(&self, chat: PeerId, link: &str) -> Result<InviteLink, Error> {
        let request = functions::messages::GetExportedChatInvite {
            peer: self.input_peer(chat).await?,
            link: link.to_owned(),
        };
        match self.invoke(&request).await? {
            enums::messages::ExportedChatInvite::ExportedChatInvite(found) => link_of(&found.invite),
            enums::messages::ExportedChatInvite::Replaced(replaced) => link_of(&replaced.invite),
        }
    }

    /// The links that an admin made, newest first: those that work, or with
    /// `revoked`, those that were revoked.
    pub fn invite_links(&self, chat: PeerId, admin: PeerId, revoked: bool) -> InviteLinkIter {
        InviteLinkIter {
            client: self.clone(),
            chat,
            admin,
            revoked,
            offset: None,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// The admins who made links, with how many each made.
    pub async fn invite_link_admins(&self, chat: PeerId) -> Result<Vec<InviteAdmin>, Error> {
        let request = functions::messages::GetAdminsWithInvites {
            peer: self.input_peer(chat).await?,
        };
        let enums::messages::ChatAdminsWithInvites::ChatAdminsWithInvites(answer) = self.invoke(&request).await?;
        Ok(answer
            .admins
            .iter()
            .map(|enums::ChatAdminWithInvites::ChatAdminWithInvites(admin)| InviteAdmin {
                admin: PeerId::User(admin.admin_id),
                links: admin.invites_count,
                revoked_links: admin.revoked_invites_count,
            })
            .collect())
    }

    /// Who joined by a link, or by any link without one, newest first.
    pub fn invite_link_joiners(&self, chat: PeerId, link: Option<&str>) -> JoinerIter {
        JoinerIter::new(self, chat, false, link.map(str::to_owned), None)
    }

    /// Who asked to join and waits for an admin: by a link, or by any.
    /// Names can be searched with [`JoinerIter::search`].
    pub fn join_requests(&self, chat: PeerId, link: Option<&str>) -> JoinerIter {
        JoinerIter::new(self, chat, true, link.map(str::to_owned), None)
    }

    /// Lets someone who asked join, or with `false`, turns them away.
    pub async fn answer_join_request(&self, chat: PeerId, user: PeerId, approve: bool) -> Result<(), Error> {
        let request = functions::messages::HideChatJoinRequest {
            approved: approve,
            peer: self.input_peer(chat).await?,
            user_id: self.input_user(user).await?,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Answers every request to join: those by a link, or all of them.
    pub async fn answer_all_join_requests(&self, chat: PeerId, link: Option<&str>, approve: bool) -> Result<(), Error> {
        let request = functions::messages::HideAllChatJoinRequests {
            approved: approve,
            peer: self.input_peer(chat).await?,
            link: link.map(str::to_owned),
        };
        self.invoke(&request).await?;
        Ok(())
    }
}

/// An admin's invite links. See [`Client::invite_links`].
pub struct InviteLinkIter {
    client: Client,
    chat: PeerId,
    admin: PeerId,
    revoked: bool,
    /// The last link read, and its date: the next page starts after it.
    offset: Option<(i32, String)>,
    remaining: Option<usize>,
    buffer: VecDeque<InviteLink>,
    done: bool,
}

impl InviteLinkIter {
    /// Reads no more than this many links.
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<InviteLink>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let link = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&link, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(link)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let request = functions::messages::GetExportedChatInvites {
            revoked: self.revoked,
            peer: self.client.input_peer(self.chat).await?,
            admin_id: self.client.input_user(self.admin).await?,
            offset_date: self.offset.as_ref().map(|(date, _)| *date),
            offset_link: self.offset.as_ref().map(|(_, link)| link.clone()),
            limit: limit as i32,
        };
        let enums::messages::ExportedChatInvites::ExportedChatInvites(page) = self.client.invoke(&request).await?;
        let links: Vec<InviteLink> = page.invites.iter().filter_map(InviteLink::from_raw).collect();
        self.done = page.invites.len() < limit;
        match links.last() {
            Some(last) => self.offset = Some((last.date, last.link.clone())),
            None => self.done = true,
        }
        self.buffer.extend(links);
        Ok(())
    }
}

/// People who joined, or asked to. See [`Client::invite_link_joiners`] and
/// [`Client::join_requests`].
pub struct JoinerIter {
    client: Client,
    chat: PeerId,
    requested: bool,
    link: Option<String>,
    query: Option<String>,
    /// The last one read: the next page starts after them.
    offset: Option<(i32, PeerId)>,
    remaining: Option<usize>,
    buffer: VecDeque<Joiner>,
    done: bool,
}

impl JoinerIter {
    fn new(client: &Client, chat: PeerId, requested: bool, link: Option<String>, query: Option<String>) -> Self {
        Self {
            client: client.clone(),
            chat,
            requested,
            link,
            query,
            offset: None,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Reads no more than this many.
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    /// Only those whose name matches, among join requests.
    pub fn search(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    pub async fn next(&mut self) -> Result<Option<Joiner>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let joiner = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&joiner, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(joiner)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let (offset_date, offset_user) = match self.offset {
            Some((date, user)) => (date, self.client.input_user(user).await?),
            None => (0, enums::InputUser::Empty),
        };
        let request = functions::messages::GetChatInviteImporters {
            requested: self.requested,
            subscription_expired: false,
            peer: self.client.input_peer(self.chat).await?,
            link: self.link.clone(),
            q: self.query.clone(),
            offset_date,
            offset_user,
            limit: limit as i32,
        };
        let enums::messages::ChatInviteImporters::ChatInviteImporters(page) = self.client.invoke(&request).await?;
        let cache = self.client.peers();
        let joiners: Vec<Joiner> = page
            .importers
            .iter()
            .map(|enums::ChatInviteImporter::ChatInviteImporter(importer)| {
                let user = PeerId::User(importer.user_id);
                Joiner {
                    user,
                    peer: cache.get(user).cloned(),
                    date: importer.date,
                    requested: importer.requested,
                    about: importer.about.clone(),
                    approved_by: importer.approved_by.map(PeerId::User),
                }
            })
            .collect();
        drop(cache);
        self.done = joiners.len() < limit;
        match joiners.last() {
            Some(last) => self.offset = Some((last.date, last.user)),
            None => self.done = true,
        }
        self.buffer.extend(joiners);
        Ok(())
    }
}
