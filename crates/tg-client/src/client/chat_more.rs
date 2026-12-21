//! More for channels, contacts and communities: broadcast groups, news
//! channels, locations, message links, inactive and left channels,
//! authors of signed posts, spam reports, boosts that lift restrictions,
//! group sticker sets, translation, the forum view, contact tokens,
//! close friends, people nearby, saved phone contacts, sponsored peers and
//! the communities that gather chats.

use tg_tl::{enums, functions};

use super::messages::{geo_point, updates_of};
use super::stickers::by_name;
use super::{Client, Takeout};
use crate::peers::{CachedPeer, PeerId};
use crate::Error;

/// A link to a channel post, with the HTML to embed it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageLink {
    pub link: String,
    pub html: String,
}

/// A channel or group this account didn't use for long, with when it
/// last did.
#[derive(Debug, Clone, PartialEq)]
pub struct InactiveChat {
    pub chat: enums::Chat,
    pub last_active: i32,
}

/// A link that adds this account as a contact, or lets someone write to it
/// without paying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactToken {
    /// To pass to [`Client::import_contact_token`] or
    /// [`Client::import_free_messages_token`].
    pub token: String,
    pub url: String,
    pub expires: Option<i32>,
}

/// Someone or a chat near a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nearby {
    pub peer: PeerId,
    /// In metres.
    pub distance: i32,
    pub expires: i32,
}

/// A phone contact that the server keeps for this account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedPhoneContact {
    pub phone: String,
    pub first_name: String,
    pub last_name: String,
    pub date: i32,
}

/// A chat that Telegram shows as an ad among search results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SponsoredPeer {
    /// To report that it was seen or clicked by.
    pub random_id: Vec<u8>,
    pub peer: PeerId,
    pub sponsor_info: Option<String>,
    pub additional_info: Option<String>,
}

/// The chats that a member of a community joined or made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberChats {
    pub created: Vec<i64>,
    pub joined: Vec<i64>,
}

/// A request to add a chat to a community.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRequest {
    pub peer: PeerId,
    pub requested_by: i64,
    pub date: i32,
    /// Shown in the community once approved.
    pub visible: bool,
}

/// A page of requests to add chats to a community.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRequests {
    pub total: i32,
    pub requests: Vec<LinkRequest>,
    /// To pass for the next page; `None` after the last one.
    pub next_offset: Option<String>,
}

/// How a chat shows in a community.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommunityLink {
    Visible,
    Hidden,
    /// Taken out of the community.
    Deleted,
}

/// The token at the end of a link such as `https://t.me/contact/<token>`.
fn token_of(url: &str) -> &str {
    url.trim_end_matches('/')
        .rsplit_once('/')
        .map_or(url, |(_, token)| token)
}

fn chats_in(answer: enums::messages::Chats) -> Vec<enums::Chat> {
    match answer {
        enums::messages::Chats::Chats(answer) => answer.chats,
        enums::messages::Chats::Slice(answer) => answer.chats,
    }
}

impl Client {
    /// Makes a supergroup a broadcast group, which takes far more members
    /// but where only admins write.
    pub async fn convert_to_broadcast_group(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::channels::ConvertToGigagroup {
            channel: self.input_channel(chat)?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Marks a channel as one for news, or not.
    pub async fn set_news_channel(&self, chat: PeerId, news: bool) -> Result<(), Error> {
        let request = functions::channels::EditChannelNews {
            channel: self.input_channel(chat)?,
            news,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sets where a location-based group is.
    pub async fn set_chat_location(
        &self,
        chat: PeerId,
        latitude: f64,
        longitude: f64,
        address: &str,
    ) -> Result<(), Error> {
        let request = functions::channels::EditLocation {
            channel: self.input_channel(chat)?,
            geo_point: geo_point(latitude, longitude),
            address: address.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The link to a post of a channel or supergroup; `grouped` to the whole
    /// album, `thread` to it within its comments or topic.
    pub async fn message_link(
        &self,
        chat: PeerId,
        message_id: i32,
        grouped: bool,
        thread: bool,
    ) -> Result<MessageLink, Error> {
        let request = functions::channels::ExportMessageLink {
            grouped,
            thread,
            channel: self.input_channel(chat)?,
            id: message_id,
        };
        let enums::ExportedMessageLink::ExportedMessageLink(link) = self.invoke(&request).await?;
        Ok(MessageLink {
            link: link.link,
            html: link.html,
        })
    }

    /// The channels and groups this account didn't use for long, offered
    /// for leaving when it is in too many.
    pub async fn inactive_chats(&self) -> Result<Vec<InactiveChat>, Error> {
        let enums::messages::InactiveChats::InactiveChats(answer) =
            self.invoke(&functions::channels::GetInactiveChannels {}).await?;
        Ok(answer
            .chats
            .into_iter()
            .zip(answer.dates)
            .map(|(chat, last_active)| InactiveChat { chat, last_active })
            .collect())
    }

    /// Who wrote a signed post in a channel.
    pub async fn post_author(&self, chat: PeerId, message_id: i32) -> Result<enums::User, Error> {
        let request = functions::channels::GetMessageAuthor {
            channel: self.input_channel(chat)?,
            id: message_id,
        };
        self.invoke(&request).await
    }

    /// Tells the anti-spam system that it took a message for spam wrongly.
    pub async fn report_anti_spam_mistake(&self, chat: PeerId, message_id: i32) -> Result<(), Error> {
        let request = functions::channels::ReportAntiSpamFalsePositive {
            channel: self.input_channel(chat)?,
            msg_id: message_id,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Reports messages of a supergroup member as spam.
    pub async fn report_member_spam(&self, chat: PeerId, member: PeerId, message_ids: &[i32]) -> Result<(), Error> {
        let request = functions::channels::ReportSpam {
            channel: self.input_channel(chat)?,
            participant: self.input_peer(member).await?,
            id: message_ids.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// How many boosts free a member of the supergroup's restrictions.
    pub async fn set_boosts_to_unrestrict(&self, chat: PeerId, boosts: i32) -> Result<(), Error> {
        let request = functions::channels::SetBoostsToUnblockRestrictions {
            channel: self.input_channel(chat)?,
            boosts,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sets the sticker set that a supergroup's members may all use, or with
    /// `None` takes it away.
    pub async fn set_group_sticker_set(&self, chat: PeerId, name: Option<&str>) -> Result<(), Error> {
        let request = functions::channels::SetStickers {
            channel: self.input_channel(chat)?,
            stickerset: name.map_or(enums::InputStickerSet::Empty, by_name),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Sets the custom emoji set that a supergroup's members may all use,
    /// or with `None` takes it away.
    pub async fn set_group_emoji_set(&self, chat: PeerId, name: Option<&str>) -> Result<(), Error> {
        let request = functions::channels::SetEmojiStickers {
            channel: self.input_channel(chat)?,
            stickerset: name.map_or(enums::InputStickerSet::Empty, by_name),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Translates a channel's posts for its readers on their own, or stops.
    pub async fn set_auto_translation(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleAutotranslation {
            channel: self.input_channel(chat)?,
            enabled,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Shows a forum to this account as one stream of messages, or as topics.
    pub async fn view_forum_as_messages(&self, chat: PeerId, enabled: bool) -> Result<(), Error> {
        let request = functions::channels::ToggleViewForumAsMessages {
            channel: self.input_channel(chat)?,
            enabled,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Shares this account's phone number with a user who added it without
    /// knowing it.
    pub async fn accept_contact(&self, user: PeerId) -> Result<(), Error> {
        let request = functions::contacts::AcceptContact {
            id: self.input_user(user).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Blocks the sender of a message in the replies channel, deleting the
    /// message, everything the sender wrote there, and reporting spam, as
    /// asked.
    pub async fn block_from_replies(
        &self,
        message_id: i32,
        delete_message: bool,
        delete_history: bool,
        report_spam: bool,
    ) -> Result<(), Error> {
        let request = functions::contacts::BlockFromReplies {
            delete_message,
            delete_history,
            report_spam,
            msg_id: message_id,
        };
        self.invoke(&request).await.map(drop)
    }

    pub async fn delete_contacts_by_phone(&self, phones: &[&str]) -> Result<(), Error> {
        let request = functions::contacts::DeleteByPhones {
            phones: phones.iter().map(|phone| (*phone).to_owned()).collect(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Makes these contacts this account's close friends, and only them.
    pub async fn set_close_friends(&self, user_ids: &[i64]) -> Result<(), Error> {
        let request = functions::contacts::EditCloseFriends { id: user_ids.to_vec() };
        self.invoke(&request).await.map(drop)
    }

    /// A link that adds this account as a contact.
    pub async fn export_contact_token(&self) -> Result<ContactToken, Error> {
        let enums::ExportedContactToken::ExportedContactToken(token) =
            self.invoke(&functions::contacts::ExportContactToken {}).await?;
        Ok(ContactToken {
            token: token_of(&token.url).to_owned(),
            url: token.url,
            expires: Some(token.expires),
        })
    }

    /// Adds the account that a contact link was for.
    pub async fn import_contact_token(&self, token: &str) -> Result<enums::User, Error> {
        let request = functions::contacts::ImportContactToken {
            token: token.to_owned(),
        };
        self.invoke(&request).await
    }

    /// A link that lets someone write to this account without paying for
    /// messages; `temporary` makes it expire, `revoke` voids those before.
    pub async fn export_free_messages_token(&self, temporary: bool, revoke: bool) -> Result<ContactToken, Error> {
        let request = functions::contacts::ExportNoPaidMessagesToken { revoke, temporary };
        let enums::ExportedNoPaidMessagesToken::ExportedNoPaidMessagesToken(token) = self.invoke(&request).await?;
        Ok(ContactToken {
            token: token.token,
            url: token.url,
            expires: token.expires,
        })
    }

    /// Uses a link from a user that lets this account write without paying.
    pub async fn import_free_messages_token(&self, user: PeerId, token: &str) -> Result<enums::User, Error> {
        let request = functions::contacts::ImportNoPaidMessagesToken {
            user_id: self.input_user(user).await?,
            token: token.to_owned(),
        };
        self.invoke(&request).await
    }

    /// The ids of this account's contacts.
    pub async fn contact_ids(&self) -> Result<Vec<i32>, Error> {
        self.invoke(&functions::contacts::GetContactIDs { hash: 0 }).await
    }

    /// People and groups near a place. With `share_for`, this account shows
    /// to others there for that many seconds (0 to stop).
    pub async fn nearby(
        &self,
        latitude: f64,
        longitude: f64,
        share_for: Option<i32>,
        background: bool,
    ) -> Result<Vec<Nearby>, Error> {
        let request = functions::contacts::GetLocated {
            background,
            geo_point: geo_point(latitude, longitude),
            self_expires: share_for,
        };
        let updates = self.invoke(&request).await?;
        Ok(updates_of(&updates)
            .iter()
            .filter_map(|update| match update {
                enums::Update::PeerLocated(update) => Some(&update.peers),
                _ => None,
            })
            .flatten()
            .filter_map(|located| match located {
                enums::PeerLocated::PeerLocated(located) => Some(Nearby {
                    peer: PeerId::from_peer(&located.peer),
                    distance: located.distance,
                    expires: located.expires,
                }),
                enums::PeerLocated::PeerSelfLocated(_) => None,
            })
            .collect())
    }

    /// Drops the phone contacts that the server keeps.
    pub async fn reset_saved_phone_contacts(&self) -> Result<(), Error> {
        self.invoke(&functions::contacts::ResetSaved {}).await.map(drop)
    }

    /// The chats shown as ads for a search.
    pub async fn sponsored_peers(&self, query: &str) -> Result<Vec<SponsoredPeer>, Error> {
        let request = functions::contacts::GetSponsoredPeers { q: query.to_owned() };
        Ok(match self.invoke(&request).await? {
            enums::contacts::SponsoredPeers::SponsoredPeers(answer) => answer
                .peers
                .into_iter()
                .map(|enums::SponsoredPeer::SponsoredPeer(peer)| SponsoredPeer {
                    random_id: peer.random_id,
                    peer: PeerId::from_peer(&peer.peer),
                    sponsor_info: peer.sponsor_info,
                    additional_info: peer.additional_info,
                })
                .collect(),
            enums::contacts::SponsoredPeers::Empty => Vec::new(),
        })
    }

    /// Blocks exactly these, as the first `limit` of the list, unblocking the
    /// rest; `stories` for the list of those who don't see this account's
    /// stories.
    pub async fn set_blocked(&self, peers: &[PeerId], limit: i32, stories: bool) -> Result<(), Error> {
        let mut id = Vec::with_capacity(peers.len());
        for peer in peers {
            id.push(self.input_peer(*peer).await?);
        }
        let request = functions::contacts::SetBlocked {
            my_stories_from: stories,
            id,
            limit,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Makes a community out of a chat this account owns.
    pub async fn create_community(
        &self,
        chat: PeerId,
        title: &str,
        about: Option<&str>,
        hidden: bool,
    ) -> Result<Vec<enums::Update>, Error> {
        let request = functions::communities::Create {
            hidden,
            title: title.to_owned(),
            about: about.map(str::to_owned),
            peer: self.input_peer(chat).await?,
        };
        Ok(updates_of(&self.invoke(&request).await?))
    }

    /// The communities this account is in.
    pub async fn joined_communities(&self) -> Result<Vec<CachedPeer>, Error> {
        let answer = self.invoke(&functions::communities::GetJoinedCommunities {}).await?;
        Ok(self.chats_of(answer))
    }

    /// The chats of a community that one of its members made or joined.
    pub async fn member_chats(&self, community: PeerId, member: PeerId) -> Result<MemberChats, Error> {
        let request = functions::communities::GetParticipantJoinedChats {
            community: self.input_channel(community)?,
            participant: self.input_peer(member).await?,
        };
        let enums::communities::ParticipantJoinedChats::ParticipantJoinedChats(answer) = self.invoke(&request).await?;
        Ok(MemberChats {
            created: answer.creator_chat_ids,
            joined: answer.joined_chat_ids,
        })
    }

    /// The requests to add chats to a community, a page at a time.
    pub async fn link_requests(&self, community: PeerId, offset: &str, limit: i32) -> Result<LinkRequests, Error> {
        let request = functions::communities::GetPeerLinkRequests {
            community: self.input_channel(community)?,
            offset: offset.to_owned(),
            limit,
        };
        let enums::communities::PeerLinkRequests::PeerLinkRequests(answer) = self.invoke(&request).await?;
        Ok(LinkRequests {
            total: answer.total_count,
            requests: answer
                .requests
                .iter()
                .map(
                    |enums::CommunityPeerRequest::CommunityPeerRequest(request)| LinkRequest {
                        peer: PeerId::from_peer(&request.peer),
                        requested_by: request.requested_by,
                        date: request.date,
                        visible: request.visible,
                    },
                )
                .collect(),
            next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
        })
    }

    /// Approves a request to add a chat to a community, or rejects it.
    pub async fn answer_link_request(&self, community: PeerId, chat: PeerId, approve: bool) -> Result<(), Error> {
        let request = functions::communities::TogglePeerLinkRequestApproval {
            reject: !approve,
            community: self.input_channel(community)?,
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Approves every request to add a chat to a community, or rejects them.
    pub async fn answer_all_link_requests(&self, community: PeerId, approve: bool) -> Result<(), Error> {
        let request = functions::communities::ToggleAllPeerLinkRequestApproval {
            reject: !approve,
            community: self.input_channel(community)?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Shows a chat in a community, hides it, or takes it out.
    pub async fn set_community_link(&self, community: PeerId, chat: PeerId, link: CommunityLink) -> Result<(), Error> {
        let request = functions::communities::TogglePeerLink {
            visible: link == CommunityLink::Visible,
            hidden: link == CommunityLink::Hidden,
            deleted: link == CommunityLink::Deleted,
            community: self.input_channel(community)?,
            peer: self.input_peer(chat).await?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Shows a community's chats folded into one entry of the chat list, or
    /// each on its own.
    pub async fn collapse_community(&self, community: PeerId, collapsed: bool) -> Result<(), Error> {
        let request = functions::communities::ToggleCommunityCollapsedInDialogs {
            collapsed,
            community: self.input_channel(community)?,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Bans a member from every chat of a community, or lifts the ban.
    pub async fn ban_from_community(&self, community: PeerId, member: PeerId, banned: bool) -> Result<(), Error> {
        let request = functions::communities::ToggleParticipantBanned {
            unban: !banned,
            community: self.input_channel(community)?,
            participant: self.input_peer(member).await?,
        };
        self.invoke(&request).await.map(drop)
    }
}

impl Takeout {
    /// The channels and supergroups that this account left, from `offset`.
    /// Telegram answers this only in a takeout session.
    pub async fn left_channels(&self, offset: i32) -> Result<Vec<enums::Chat>, Error> {
        Ok(chats_in(
            self.invoke(&functions::channels::GetLeftChannels { offset }).await?,
        ))
    }

    /// The phone contacts that the server keeps, to suggest. Telegram
    /// answers this only in a takeout session.
    pub async fn saved_phone_contacts(&self) -> Result<Vec<SavedPhoneContact>, Error> {
        Ok(self
            .invoke(&functions::contacts::GetSaved {})
            .await?
            .into_iter()
            .map(|enums::SavedContact::SavedPhoneContact(contact)| SavedPhoneContact {
                phone: contact.phone,
                first_name: contact.first_name,
                last_name: contact.last_name,
                date: contact.date,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::token_of;

    #[test]
    fn token_from_link() {
        assert_eq!(token_of("https://t.me/contact/abc123"), "abc123");
        assert_eq!(token_of("https://t.me/contact/abc123/"), "abc123");
        assert_eq!(token_of("abc123"), "abc123");
    }
}
