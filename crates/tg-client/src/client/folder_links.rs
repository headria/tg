//! Links that share a chat folder: whoever opens one can add the folder,
//! and join its chats, at once.

use tg_tl::{enums, functions, types};

use super::{Client, Folder};
use crate::peers::PeerId;
use crate::Error;

/// A link to a shared folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderLink {
    pub title: String,
    /// Its t.me/addlist/… address.
    pub url: String,
    /// The chats that it shares.
    pub chats: Vec<PeerId>,
}

impl FolderLink {
    pub fn from_raw(link: &enums::ExportedChatlistInvite) -> Self {
        let enums::ExportedChatlistInvite::ExportedChatlistInvite(link) = link;
        Self {
            title: link.title.clone(),
            url: link.url.clone(),
            chats: link.peers.iter().map(PeerId::from_peer).collect(),
        }
    }

    /// The part of its address after t.me/addlist/.
    pub fn slug(&self) -> &str {
        slug(&self.url)
    }
}

/// What a folder link holds, from [`Client::check_folder_link`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderLinkInfo {
    /// A folder that this account doesn't have yet.
    New {
        title: String,
        emoticon: Option<String>,
        chats: Vec<PeerId>,
    },
    /// A folder that this account added already.
    Added {
        folder_id: i32,
        /// Chats that the link has and the folder doesn't, to join.
        missing: Vec<PeerId>,
        /// Chats that the folder has already.
        joined: Vec<PeerId>,
    },
}

/// The slug of a t.me/addlist/… link, or the slug itself.
fn slug(link: &str) -> &str {
    let link = link.trim_end_matches('/');
    if let Some((_, query)) = link.split_once("addlist?slug=") {
        return query.split('&').next().unwrap_or(query);
    }
    link.rsplit_once("/addlist/").map_or(link, |(_, slug)| slug)
}

fn chatlist(folder_id: i32) -> enums::InputChatlist {
    types::InputChatlistDialogFilter { filter_id: folder_id }.into()
}

fn peers(list: &[enums::Peer]) -> Vec<PeerId> {
    list.iter().map(PeerId::from_peer).collect()
}

impl Client {
    async fn input_peers(&self, chats: &[PeerId]) -> Result<Vec<enums::InputPeer>, Error> {
        let mut input = Vec::with_capacity(chats.len());
        for chat in chats {
            input.push(self.input_peer(*chat).await?);
        }
        Ok(input)
    }

    /// Makes a link that shares a folder with some of its chats (groups
    /// and channels that this account may invite to). The folder becomes
    /// a shared one, which only lists chats one by one; it comes back as
    /// it is now.
    pub async fn create_folder_link(
        &self,
        folder_id: i32,
        title: &str,
        chats: &[PeerId],
    ) -> Result<(Folder, FolderLink), Error> {
        let request = functions::chatlists::ExportChatlistInvite {
            chatlist: chatlist(folder_id),
            title: title.to_owned(),
            peers: self.input_peers(chats).await?,
        };
        let enums::chatlists::ExportedChatlistInvite::ExportedChatlistInvite(answer) = self.invoke(&request).await?;
        let me = self.inner.state.lock().await.session.user_id;
        let folder = Folder::from_raw(&answer.filter, me).ok_or(Error::Unexpected("the answer holds no folder"))?;
        Ok((folder, FolderLink::from_raw(&answer.invite)))
    }

    /// Renames a folder link, or changes the chats that it shares.
    pub async fn edit_folder_link(
        &self,
        folder_id: i32,
        link: &str,
        title: Option<&str>,
        chats: Option<&[PeerId]>,
    ) -> Result<FolderLink, Error> {
        let peers = match chats {
            Some(chats) => Some(self.input_peers(chats).await?),
            None => None,
        };
        let request = functions::chatlists::EditExportedInvite {
            chatlist: chatlist(folder_id),
            slug: slug(link).to_owned(),
            title: title.map(str::to_owned),
            peers,
        };
        Ok(FolderLink::from_raw(&self.invoke(&request).await?))
    }

    /// Deletes a folder link.
    pub async fn delete_folder_link(&self, folder_id: i32, link: &str) -> Result<(), Error> {
        let request = functions::chatlists::DeleteExportedInvite {
            chatlist: chatlist(folder_id),
            slug: slug(link).to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The links that share a folder.
    pub async fn folder_links(&self, folder_id: i32) -> Result<Vec<FolderLink>, Error> {
        let request = functions::chatlists::GetExportedInvites {
            chatlist: chatlist(folder_id),
        };
        let enums::chatlists::ExportedInvites::ExportedInvites(answer) = self.invoke(&request).await?;
        Ok(answer.invites.iter().map(FolderLink::from_raw).collect())
    }

    /// What a folder link holds, by its address or slug.
    pub async fn check_folder_link(&self, link: &str) -> Result<FolderLinkInfo, Error> {
        let request = functions::chatlists::CheckChatlistInvite {
            slug: slug(link).to_owned(),
        };
        Ok(match self.invoke(&request).await? {
            enums::chatlists::ChatlistInvite::ChatlistInvite(invite) => {
                let enums::TextWithEntities::TextWithEntities(title) = invite.title;
                FolderLinkInfo::New {
                    title: title.text,
                    emoticon: invite.emoticon,
                    chats: peers(&invite.peers),
                }
            }
            enums::chatlists::ChatlistInvite::Already(already) => FolderLinkInfo::Added {
                folder_id: already.filter_id,
                missing: peers(&already.missing_peers),
                joined: peers(&already.already_peers),
            },
        })
    }

    /// Adds the folder of a link, joining these of its chats (all of them,
    /// from [`check_folder_link`](Self::check_folder_link), or some).
    pub async fn join_folder_link(&self, link: &str, chats: &[PeerId]) -> Result<(), Error> {
        let request = functions::chatlists::JoinChatlistInvite {
            slug: slug(link).to_owned(),
            peers: self.input_peers(chats).await?,
        };
        let updates = self.invoke(&request).await?;
        self.feed_updates(updates);
        Ok(())
    }

    /// Chats that were added to a shared folder's links since this account
    /// added it, and that it hasn't joined.
    pub async fn folder_updates(&self, folder_id: i32) -> Result<Vec<PeerId>, Error> {
        let request = functions::chatlists::GetChatlistUpdates {
            chatlist: chatlist(folder_id),
        };
        let enums::chatlists::ChatlistUpdates::ChatlistUpdates(answer) = self.invoke(&request).await?;
        Ok(peers(&answer.missing_peers))
    }

    /// Joins some of those chats, adding them to the folder.
    pub async fn join_folder_updates(&self, folder_id: i32, chats: &[PeerId]) -> Result<(), Error> {
        let request = functions::chatlists::JoinChatlistUpdates {
            chatlist: chatlist(folder_id),
            peers: self.input_peers(chats).await?,
        };
        let updates = self.invoke(&request).await?;
        self.feed_updates(updates);
        Ok(())
    }

    /// Stops suggesting those chats.
    pub async fn hide_folder_updates(&self, folder_id: i32) -> Result<(), Error> {
        let request = functions::chatlists::HideChatlistUpdates {
            chatlist: chatlist(folder_id),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The chats of a shared folder that Telegram suggests leaving with it.
    pub async fn leave_folder_suggestions(&self, folder_id: i32) -> Result<Vec<PeerId>, Error> {
        let request = functions::chatlists::GetLeaveChatlistSuggestions {
            chatlist: chatlist(folder_id),
        };
        Ok(peers(&self.invoke(&request).await?))
    }

    /// Removes a shared folder, and leaves these of its chats.
    pub async fn leave_folder(&self, folder_id: i32, leave: &[PeerId]) -> Result<(), Error> {
        let request = functions::chatlists::LeaveChatlist {
            chatlist: chatlist(folder_id),
            peers: self.input_peers(leave).await?,
        };
        let updates = self.invoke(&request).await?;
        self.feed_updates(updates);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slugs_come_from_links() {
        assert_eq!(slug("https://t.me/addlist/AbC123"), "AbC123");
        assert_eq!(slug("t.me/addlist/AbC123/"), "AbC123");
        assert_eq!(slug("tg://addlist?slug=x&y=1"), "x");
        assert_eq!(slug("AbC123"), "AbC123");
    }
}
