//! Statistics of channels, supergroups, posts and stories, for their
//! admins. They live on a data centre of their own, which Telegram names
//! with `STATS_MIGRATE_X`; graphs that come later load from the same one.

use std::collections::VecDeque;

use tg_tl::{enums, functions, CollectPeers, RemoteCall};

use super::{Client, Message, Story};
use crate::peers::PeerId;
use crate::Error;

const BATCH: usize = 100;

/// A number now, and in the period before.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StatsValue {
    pub current: f64,
    pub previous: f64,
}

impl StatsValue {
    pub fn from_raw(value: &enums::StatsAbsValueAndPrev) -> Self {
        let enums::StatsAbsValueAndPrev::StatsAbsValueAndPrev(value) = value;
        Self {
            current: value.current,
            previous: value.previous,
        }
    }
}

/// A graph, as JSON for a chart, or a token to load it with
/// [`Client::load_stats_graph`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatsGraph {
    Ready {
        json: String,
        /// Loads a closer look at one point.
        zoom_token: Option<String>,
    },
    Pending {
        token: String,
    },
    Error(String),
}

impl StatsGraph {
    pub fn from_raw(graph: &enums::StatsGraph) -> Self {
        match graph {
            enums::StatsGraph::StatsGraph(graph) => {
                let enums::DataJSON::DataJSON(json) = &graph.json;
                Self::Ready {
                    json: json.data.clone(),
                    zoom_token: graph.zoom_token.clone(),
                }
            }
            enums::StatsGraph::Async(graph) => Self::Pending {
                token: graph.token.clone(),
            },
            enums::StatsGraph::Error(graph) => Self::Error(graph.error.clone()),
        }
    }
}

fn graph(graph: &enums::StatsGraph) -> StatsGraph {
    StatsGraph::from_raw(graph)
}

fn value(value: &enums::StatsAbsValueAndPrev) -> StatsValue {
    StatsValue::from_raw(value)
}

/// What a post or story got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostInteractions {
    /// A message's id, or with `story`, a story's.
    pub id: i32,
    pub story: bool,
    pub views: i32,
    pub forwards: i32,
    pub reactions: i32,
}

/// A channel's statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelStats {
    /// The data centre they came from, where their graphs load.
    pub dc_id: i32,
    /// The period they cover, as Unix times.
    pub period: (i32, i32),
    pub followers: StatsValue,
    pub views_per_post: StatsValue,
    pub shares_per_post: StatsValue,
    pub reactions_per_post: StatsValue,
    pub views_per_story: StatsValue,
    pub shares_per_story: StatsValue,
    pub reactions_per_story: StatsValue,
    /// The share of followers with notifications on, in percent.
    pub notifications_enabled: f64,
    pub growth_graph: StatsGraph,
    pub followers_graph: StatsGraph,
    pub mute_graph: StatsGraph,
    pub top_hours_graph: StatsGraph,
    pub interactions_graph: StatsGraph,
    pub instant_view_graph: StatsGraph,
    pub views_by_source_graph: StatsGraph,
    pub new_followers_by_source_graph: StatsGraph,
    pub languages_graph: StatsGraph,
    pub reactions_by_emotion_graph: StatsGraph,
    pub story_interactions_graph: StatsGraph,
    pub story_reactions_by_emotion_graph: StatsGraph,
    pub recent_posts: Vec<PostInteractions>,
}

/// A supergroup member who posted the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopPoster {
    pub user: PeerId,
    pub messages: i32,
    pub average_chars: i32,
}

/// A supergroup admin, with what they did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopAdmin {
    pub user: PeerId,
    pub deleted: i32,
    pub kicked: i32,
    pub banned: i32,
}

/// A supergroup's statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupStats {
    pub dc_id: i32,
    pub period: (i32, i32),
    pub members: StatsValue,
    pub messages: StatsValue,
    pub viewers: StatsValue,
    pub posters: StatsValue,
    pub growth_graph: StatsGraph,
    pub members_graph: StatsGraph,
    pub new_members_by_source_graph: StatsGraph,
    pub languages_graph: StatsGraph,
    pub messages_graph: StatsGraph,
    pub actions_graph: StatsGraph,
    pub top_hours_graph: StatsGraph,
    pub weekdays_graph: StatsGraph,
    pub top_posters: Vec<TopPoster>,
    pub top_admins: Vec<TopAdmin>,
    /// Members who invited the most, and how many.
    pub top_inviters: Vec<(PeerId, i32)>,
}

/// A post's or story's statistics.
#[derive(Debug, Clone, PartialEq)]
pub struct PostStats {
    pub dc_id: i32,
    pub views_graph: StatsGraph,
    pub reactions_by_emotion_graph: StatsGraph,
}

/// Where a post or story was shared in public.
#[derive(Debug, Clone, PartialEq)]
pub enum PublicForward {
    Message(Box<Message>),
    Story(Box<Story>),
}

fn period(period: &enums::StatsDateRangeDays) -> (i32, i32) {
    let enums::StatsDateRangeDays::StatsDateRangeDays(period) = period;
    (period.min_date, period.max_date)
}

impl Client {
    /// Runs a statistics request where it belongs: here, or on the data
    /// centre that a `STATS_MIGRATE` names. Returns where it ran too.
    pub(super) async fn invoke_stats<R: RemoteCall>(&self, request: &R) -> Result<(R::Return, i32), Error>
    where
        R::Return: CollectPeers,
    {
        match self.invoke(request).await {
            Ok(answer) => Ok((answer, self.dc_id().await)),
            Err(Error::Rpc(error)) if error.is("STATS_MIGRATE") && error.value.is_some() => {
                let dc_id = error.value.expect("checked") as i32;
                Ok((self.invoke_in_dc(dc_id, request).await?, dc_id))
            }
            Err(error) => Err(error),
        }
    }

    /// A channel's statistics. `dark` draws graphs for a dark theme.
    pub async fn channel_stats(&self, chat: PeerId, dark: bool) -> Result<ChannelStats, Error> {
        let request = functions::stats::GetBroadcastStats {
            dark,
            channel: self.input_channel(chat)?,
        };
        let (enums::stats::BroadcastStats::BroadcastStats(stats), dc_id) = self.invoke_stats(&request).await?;
        let enums::StatsPercentValue::StatsPercentValue(notifications) = &stats.enabled_notifications;
        Ok(ChannelStats {
            dc_id,
            period: period(&stats.period),
            followers: value(&stats.followers),
            views_per_post: value(&stats.views_per_post),
            shares_per_post: value(&stats.shares_per_post),
            reactions_per_post: value(&stats.reactions_per_post),
            views_per_story: value(&stats.views_per_story),
            shares_per_story: value(&stats.shares_per_story),
            reactions_per_story: value(&stats.reactions_per_story),
            notifications_enabled: if notifications.total > 0.0 {
                notifications.part / notifications.total * 100.0
            } else {
                0.0
            },
            growth_graph: graph(&stats.growth_graph),
            followers_graph: graph(&stats.followers_graph),
            mute_graph: graph(&stats.mute_graph),
            top_hours_graph: graph(&stats.top_hours_graph),
            interactions_graph: graph(&stats.interactions_graph),
            instant_view_graph: graph(&stats.iv_interactions_graph),
            views_by_source_graph: graph(&stats.views_by_source_graph),
            new_followers_by_source_graph: graph(&stats.new_followers_by_source_graph),
            languages_graph: graph(&stats.languages_graph),
            reactions_by_emotion_graph: graph(&stats.reactions_by_emotion_graph),
            story_interactions_graph: graph(&stats.story_interactions_graph),
            story_reactions_by_emotion_graph: graph(&stats.story_reactions_by_emotion_graph),
            recent_posts: stats
                .recent_posts_interactions
                .iter()
                .map(|post| match post {
                    enums::PostInteractionCounters::Message(post) => PostInteractions {
                        id: post.msg_id,
                        story: false,
                        views: post.views,
                        forwards: post.forwards,
                        reactions: post.reactions,
                    },
                    enums::PostInteractionCounters::Story(post) => PostInteractions {
                        id: post.story_id,
                        story: true,
                        views: post.views,
                        forwards: post.forwards,
                        reactions: post.reactions,
                    },
                })
                .collect(),
        })
    }

    /// A supergroup's statistics. `dark` draws graphs for a dark theme.
    pub async fn group_stats(&self, chat: PeerId, dark: bool) -> Result<GroupStats, Error> {
        let request = functions::stats::GetMegagroupStats {
            dark,
            channel: self.input_channel(chat)?,
        };
        let (enums::stats::MegagroupStats::MegagroupStats(stats), dc_id) = self.invoke_stats(&request).await?;
        Ok(GroupStats {
            dc_id,
            period: period(&stats.period),
            members: value(&stats.members),
            messages: value(&stats.messages),
            viewers: value(&stats.viewers),
            posters: value(&stats.posters),
            growth_graph: graph(&stats.growth_graph),
            members_graph: graph(&stats.members_graph),
            new_members_by_source_graph: graph(&stats.new_members_by_source_graph),
            languages_graph: graph(&stats.languages_graph),
            messages_graph: graph(&stats.messages_graph),
            actions_graph: graph(&stats.actions_graph),
            top_hours_graph: graph(&stats.top_hours_graph),
            weekdays_graph: graph(&stats.weekdays_graph),
            top_posters: stats
                .top_posters
                .iter()
                .map(|enums::StatsGroupTopPoster::StatsGroupTopPoster(top)| TopPoster {
                    user: PeerId::User(top.user_id),
                    messages: top.messages,
                    average_chars: top.avg_chars,
                })
                .collect(),
            top_admins: stats
                .top_admins
                .iter()
                .map(|enums::StatsGroupTopAdmin::StatsGroupTopAdmin(top)| TopAdmin {
                    user: PeerId::User(top.user_id),
                    deleted: top.deleted,
                    kicked: top.kicked,
                    banned: top.banned,
                })
                .collect(),
            top_inviters: stats
                .top_inviters
                .iter()
                .map(|enums::StatsGroupTopInviter::StatsGroupTopInviter(top)| {
                    (PeerId::User(top.user_id), top.invitations)
                })
                .collect(),
        })
    }

    /// A channel post's statistics.
    pub async fn post_stats(&self, chat: PeerId, message_id: i32, dark: bool) -> Result<PostStats, Error> {
        let request = functions::stats::GetMessageStats {
            dark,
            channel: self.input_channel(chat)?,
            msg_id: message_id,
        };
        let (enums::stats::MessageStats::MessageStats(stats), dc_id) = self.invoke_stats(&request).await?;
        Ok(PostStats {
            dc_id,
            views_graph: graph(&stats.views_graph),
            reactions_by_emotion_graph: graph(&stats.reactions_by_emotion_graph),
        })
    }

    /// A story's statistics, for a channel's or this account's story.
    pub async fn story_stats(&self, chat: PeerId, story_id: i32, dark: bool) -> Result<PostStats, Error> {
        let request = functions::stats::GetStoryStats {
            dark,
            peer: self.input_peer(chat).await?,
            id: story_id,
        };
        let (enums::stats::StoryStats::StoryStats(stats), dc_id) = self.invoke_stats(&request).await?;
        Ok(PostStats {
            dc_id,
            views_graph: graph(&stats.views_graph),
            reactions_by_emotion_graph: graph(&stats.reactions_by_emotion_graph),
        })
    }

    /// Loads a graph that came as a token, or a closer look at point `x`
    /// of one, from the data centre that the statistics came from.
    pub async fn load_stats_graph(&self, dc_id: i32, token: &str, x: Option<i64>) -> Result<StatsGraph, Error> {
        let request = functions::stats::LoadAsyncGraph {
            token: token.to_owned(),
            x,
        };
        let answer = if dc_id == self.dc_id().await {
            self.invoke(&request).await?
        } else {
            self.invoke_in_dc(dc_id, &request).await?
        };
        Ok(StatsGraph::from_raw(&answer))
    }

    /// Where a channel post was shared in public, page by page.
    pub fn post_public_forwards(&self, chat: PeerId, message_id: i32) -> PublicForwardIter {
        PublicForwardIter::new(self, chat, message_id, false)
    }

    /// Where a story was shared in public, page by page.
    pub fn story_public_forwards(&self, chat: PeerId, story_id: i32) -> PublicForwardIter {
        PublicForwardIter::new(self, chat, story_id, true)
    }
}

/// Public shares of a post or story, page by page.
pub struct PublicForwardIter {
    client: Client,
    chat: PeerId,
    id: i32,
    story: bool,
    offset: String,
    remaining: Option<usize>,
    buffer: VecDeque<PublicForward>,
    done: bool,
}

impl PublicForwardIter {
    fn new(client: &Client, chat: PeerId, id: i32, story: bool) -> Self {
        Self {
            client: client.clone(),
            chat,
            id,
            story,
            offset: String::new(),
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<PublicForward>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        // A page can hold only stories deleted since, which are skipped.
        while self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let forward = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&forward, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(forward)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH) as i32;
        let (enums::stats::PublicForwards::PublicForwards(page), _) = if self.story {
            let request = functions::stats::GetStoryPublicForwards {
                peer: self.client.input_peer(self.chat).await?,
                id: self.id,
                offset: self.offset.clone(),
                limit,
            };
            self.client.invoke_stats(&request).await?
        } else {
            let request = functions::stats::GetMessagePublicForwards {
                channel: self.client.input_channel(self.chat)?,
                msg_id: self.id,
                offset: self.offset.clone(),
                limit,
            };
            self.client.invoke_stats(&request).await?
        };
        match page.next_offset {
            Some(offset) if !page.forwards.is_empty() => self.offset = offset,
            _ => self.done = true,
        }
        self.buffer.extend(page.forwards.iter().filter_map(|forward| {
            match forward {
                enums::PublicForward::Message(forward) => {
                    Some(PublicForward::Message(Box::new(Message::from(forward.message.clone()))))
                }
                enums::PublicForward::Story(forward) => {
                    Story::from_raw(PeerId::from_peer(&forward.peer), &forward.story)
                        .map(|story| PublicForward::Story(Box::new(story)))
                }
            }
        }));
        Ok(())
    }
}
