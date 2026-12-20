//! Chat folders: lists of chats, picked by kind or one by one, that the
//! apps show as tabs over the chat list.

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// The lowest id a folder of the user's own may have: 0 is all chats and 1
/// the archive.
const FIRST_ID: i32 = 2;

/// A chat folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub id: i32,
    pub title: String,
    /// The emoji that the apps show for it.
    pub emoticon: Option<String>,
    /// The color of its tag, from 0 to 6.
    pub color: Option<i32>,
    /// Chats at its top, in order. They are in it too.
    pub pinned: Vec<PeerId>,
    /// Chats in it, whatever kind they are.
    pub included: Vec<PeerId>,
    /// Chats kept out of it, whatever kind they are.
    pub excluded: Vec<PeerId>,
    /// Every chat of these kinds is in it.
    pub contacts: bool,
    pub non_contacts: bool,
    pub groups: bool,
    pub broadcasts: bool,
    pub bots: bool,
    /// Leaves out chats that are muted, read, or archived.
    pub exclude_muted: bool,
    pub exclude_read: bool,
    pub exclude_archived: bool,
    /// A folder shared by an invite link, which only lists chats one by one.
    pub shared: bool,
}

impl Folder {
    /// An empty folder: add kinds of chats or chats to it.
    pub fn new(id: i32, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            ..Self::default()
        }
    }

    /// `None` for the folder of all chats, which holds nothing to edit.
    pub fn from_raw(filter: &enums::DialogFilter, me: Option<i64>) -> Option<Self> {
        let peers = |list: &[enums::InputPeer]| list.iter().filter_map(|peer| peer_of(peer, me)).collect();
        let title = |title: &enums::TextWithEntities| {
            let enums::TextWithEntities::TextWithEntities(title) = title;
            title.text.clone()
        };
        match filter {
            enums::DialogFilter::Default => None,
            enums::DialogFilter::DialogFilter(filter) => Some(Self {
                id: filter.id,
                title: title(&filter.title),
                emoticon: filter.emoticon.clone(),
                color: filter.color,
                pinned: peers(&filter.pinned_peers),
                included: peers(&filter.include_peers),
                excluded: peers(&filter.exclude_peers),
                contacts: filter.contacts,
                non_contacts: filter.non_contacts,
                groups: filter.groups,
                broadcasts: filter.broadcasts,
                bots: filter.bots,
                exclude_muted: filter.exclude_muted,
                exclude_read: filter.exclude_read,
                exclude_archived: filter.exclude_archived,
                shared: false,
            }),
            enums::DialogFilter::Chatlist(filter) => Some(Self {
                id: filter.id,
                title: title(&filter.title),
                emoticon: filter.emoticon.clone(),
                color: filter.color,
                pinned: peers(&filter.pinned_peers),
                included: peers(&filter.include_peers),
                shared: true,
                ..Self::default()
            }),
        }
    }
}

/// The peer that a folder names.
fn peer_of(peer: &enums::InputPeer, me: Option<i64>) -> Option<PeerId> {
    Some(match peer {
        enums::InputPeer::InputPeerSelf => PeerId::User(me?),
        enums::InputPeer::User(user) => PeerId::User(user.user_id),
        enums::InputPeer::UserFromMessage(user) => PeerId::User(user.user_id),
        enums::InputPeer::Chat(chat) => PeerId::Chat(chat.chat_id),
        enums::InputPeer::Channel(channel) => PeerId::Channel(channel.channel_id),
        enums::InputPeer::ChannelFromMessage(channel) => PeerId::Channel(channel.channel_id),
        enums::InputPeer::Empty => return None,
    })
}

impl Client {
    /// The account's chat folders, in order. The folder of all chats is
    /// left out.
    pub async fn folders(&self) -> Result<Vec<Folder>, Error> {
        let enums::messages::DialogFilters::DialogFilters(answer) =
            self.invoke(&functions::messages::GetDialogFilters {}).await?;
        let me = self.inner.state.lock().await.session.user_id;
        Ok(answer
            .filters
            .iter()
            .filter_map(|filter| Folder::from_raw(filter, me))
            .collect())
    }

    /// Folders that Telegram suggests, each with why.
    pub async fn suggested_folders(&self) -> Result<Vec<(Folder, String)>, Error> {
        let suggested = self.invoke(&functions::messages::GetSuggestedDialogFilters {}).await?;
        let me = self.inner.state.lock().await.session.user_id;
        Ok(suggested
            .iter()
            .filter_map(|enums::DialogFilterSuggested::DialogFilterSuggested(suggested)| {
                Some((Folder::from_raw(&suggested.filter, me)?, suggested.description.clone()))
            })
            .collect())
    }

    /// An id that no folder has yet, for a new one. `None` when there is
    /// no room for more.
    pub async fn free_folder_id(&self) -> Result<Option<i32>, Error> {
        let taken: Vec<i32> = self.folders().await?.iter().map(|folder| folder.id).collect();
        Ok((FIRST_ID..=255).find(|id| !taken.contains(id)))
    }

    /// Makes a folder, or replaces the one with the same id. Its chats
    /// must be known to the peer cache.
    pub async fn save_folder(&self, folder: &Folder) -> Result<(), Error> {
        if folder.id < FIRST_ID {
            return Err(Error::Unexpected("folders 0 and 1 are all chats and the archive"));
        }
        let mut pinned_peers = Vec::with_capacity(folder.pinned.len());
        for peer in &folder.pinned {
            pinned_peers.push(self.input_peer(*peer).await?);
        }
        let mut include_peers = Vec::with_capacity(folder.included.len());
        for peer in &folder.included {
            include_peers.push(self.input_peer(*peer).await?);
        }
        let mut exclude_peers = Vec::with_capacity(folder.excluded.len());
        for peer in &folder.excluded {
            exclude_peers.push(self.input_peer(*peer).await?);
        }
        let title: enums::TextWithEntities = types::TextWithEntities {
            text: folder.title.clone(),
            entities: Vec::new(),
        }
        .into();
        let filter: enums::DialogFilter = if folder.shared {
            types::DialogFilterChatlist {
                has_my_invites: false,
                title_noanimate: false,
                id: folder.id,
                title,
                emoticon: folder.emoticon.clone(),
                color: folder.color,
                pinned_peers,
                include_peers,
            }
            .into()
        } else {
            types::DialogFilter {
                contacts: folder.contacts,
                non_contacts: folder.non_contacts,
                groups: folder.groups,
                broadcasts: folder.broadcasts,
                bots: folder.bots,
                exclude_muted: folder.exclude_muted,
                exclude_read: folder.exclude_read,
                exclude_archived: folder.exclude_archived,
                title_noanimate: false,
                id: folder.id,
                title,
                emoticon: folder.emoticon.clone(),
                color: folder.color,
                pinned_peers,
                include_peers,
                exclude_peers,
            }
            .into()
        };
        let request = functions::messages::UpdateDialogFilter {
            id: folder.id,
            filter: Some(filter),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Deletes a folder. Its chats stay in the chat list.
    pub async fn delete_folder(&self, id: i32) -> Result<(), Error> {
        self.invoke(&functions::messages::UpdateDialogFilter { id, filter: None })
            .await?;
        Ok(())
    }

    /// Puts the folders in this order, by id.
    pub async fn reorder_folders(&self, order: &[i32]) -> Result<(), Error> {
        let request = functions::messages::UpdateDialogFiltersOrder { order: order.to_vec() };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Shows folders as tags on chats in the chat list, or with `false`, doesn't.
    pub async fn show_folder_tags(&self, shown: bool) -> Result<(), Error> {
        self.invoke(&functions::messages::ToggleDialogFilterTags { enabled: shown })
            .await?;
        Ok(())
    }
}
