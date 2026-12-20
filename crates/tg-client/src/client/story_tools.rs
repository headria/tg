//! More on stories: how they did, hiding a chat's, how many more may be
//! posted; and the extra usernames that accounts, bots and channels have.

use tg_tl::{enums, functions};

use super::{Client, Reaction, ReactionCount};
use crate::peers::PeerId;
use crate::Error;

/// How a story did. See [`Client::story_views`].
#[derive(Debug, Clone, PartialEq)]
pub struct StoryViews {
    pub views: i32,
    pub forwards: Option<i32>,
    /// All reactions, and by kind.
    pub reactions_count: Option<i32>,
    pub reactions: Vec<ReactionCount>,
    /// Some who saw it last.
    pub recent_viewers: Vec<PeerId>,
    /// Whether the full list of viewers can be read, with [`Client::story_viewers`].
    pub has_viewers: bool,
}

impl StoryViews {
    fn from_raw(views: &enums::StoryViews) -> Self {
        let enums::StoryViews::StoryViews(views) = views;
        Self {
            views: views.views_count,
            forwards: views.forwards_count,
            reactions_count: views.reactions_count,
            reactions: views
                .reactions
                .iter()
                .flatten()
                .filter_map(ReactionCount::from_raw)
                .collect(),
            recent_viewers: views
                .recent_viewers
                .iter()
                .flatten()
                .map(|&id| PeerId::User(id))
                .collect(),
            has_viewers: views.has_viewers,
        }
    }
}

impl Client {
    /// How a chat's stories did, by id, in the same order.
    pub async fn story_views(&self, chat: PeerId, ids: &[i32]) -> Result<Vec<StoryViews>, Error> {
        let request = functions::stories::GetStoriesViews {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        let enums::stories::StoryViews::StoryViews(answer) = self.invoke(&request).await?;
        Ok(answer.views.iter().map(StoryViews::from_raw).collect())
    }

    /// Reacts to a story, or with `None`, takes the reaction back.
    /// `add_to_recent` puts the reaction among the recently used ones.
    pub async fn react_to_story(
        &self,
        chat: PeerId,
        story_id: i32,
        reaction: Option<Reaction>,
        add_to_recent: bool,
    ) -> Result<(), Error> {
        let request = functions::stories::SendReaction {
            add_to_recent,
            peer: self.input_peer(chat).await?,
            story_id,
            reaction: reaction.map_or(enums::Reaction::Empty, |reaction| reaction.to_raw()),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Moves a chat's stories out of the list at the top, into the
    /// archived ones, or back.
    pub async fn hide_chat_stories(&self, chat: PeerId, hidden: bool) -> Result<(), Error> {
        let request = functions::stories::TogglePeerStoriesHidden {
            peer: self.input_peer(chat).await?,
            hidden,
        };
        self.invoke(&request).await.map(drop)
    }

    /// How many more stories the account may post, as itself or for a
    /// channel. An error says why it may post none.
    pub async fn can_post_stories(&self, chat: PeerId) -> Result<i32, Error> {
        let request = functions::stories::CanSendStory {
            peer: self.input_peer(chat).await?,
        };
        let enums::stories::CanSendStoryCount::CanSendStoryCount(count) = self.invoke(&request).await?;
        Ok(count.count_remains)
    }

    async fn is_me(&self, user: i64) -> bool {
        self.inner.state.lock().await.session.user_id == Some(user)
    }

    /// Turns one of the extra usernames of this account, a bot it owns or
    /// a channel on or off. An inactive one stays reserved.
    pub async fn set_username_active(&self, chat: PeerId, username: &str, active: bool) -> Result<(), Error> {
        let username = username.trim_start_matches('@').to_owned();
        match chat {
            PeerId::User(id) if self.is_me(id).await => {
                self.invoke(&functions::account::ToggleUsername { username, active })
                    .await
            }
            PeerId::User(_) => {
                let request = functions::bots::ToggleUsername {
                    bot: self.input_user(chat).await?,
                    username,
                    active,
                };
                self.invoke(&request).await
            }
            _ => {
                let request = functions::channels::ToggleUsername {
                    channel: self.input_channel(chat)?,
                    username,
                    active,
                };
                self.invoke(&request).await
            }
        }
        .map(drop)
    }

    /// Puts the active usernames of this account, a bot it owns or a
    /// channel in this order.
    pub async fn reorder_usernames(&self, chat: PeerId, order: &[&str]) -> Result<(), Error> {
        let order: Vec<String> = order
            .iter()
            .map(|username| username.trim_start_matches('@').to_owned())
            .collect();
        match chat {
            PeerId::User(id) if self.is_me(id).await => {
                self.invoke(&functions::account::ReorderUsernames { order }).await
            }
            PeerId::User(_) => {
                let request = functions::bots::ReorderUsernames {
                    bot: self.input_user(chat).await?,
                    order,
                };
                self.invoke(&request).await
            }
            _ => {
                let request = functions::channels::ReorderUsernames {
                    channel: self.input_channel(chat)?,
                    order,
                };
                self.invoke(&request).await
            }
        }
        .map(drop)
    }

    /// Turns off every extra username of a channel.
    pub async fn deactivate_all_usernames(&self, chat: PeerId) -> Result<(), Error> {
        let request = functions::channels::DeactivateAllUsernames {
            channel: self.input_channel(chat)?,
        };
        self.invoke(&request).await.map(drop)
    }
}
