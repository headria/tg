//! Less common things to do with messages: scheduled messages, comments
//! and discussions, mentions, views and counts, translation, paid
//! reactions, bots' web apps, albums and a channel's admin log.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::messages::{messages_of, now, random_id};
use super::{Client, Message};
use crate::peers::PeerId;
use crate::Error;

/// How many admin log events one request lists at most.
const BATCH: usize = 100;

/// The platform that web apps are asked for, which decides how they look.
const PLATFORM: &str = "android";

/// A post's or message's comments: the message that starts them in the
/// discussion group, and how far they are read.
#[derive(Debug, Clone, PartialEq)]
pub struct Discussion {
    /// The message in the discussion group (an album gives several).
    pub messages: Vec<Message>,
    /// The newest comment.
    pub max_id: Option<i32>,
    /// The newest comment that this account read.
    pub read_inbox_max_id: Option<i32>,
    /// The newest of its own comments that others read.
    pub read_outbox_max_id: Option<i32>,
    pub unread_count: i32,
}

impl Discussion {
    /// The discussion group, where comments are sent with
    /// [`InputMessage::reply_to`](crate::InputMessage::reply_to) the first message.
    pub fn chat(&self) -> Option<PeerId> {
        self.messages.first()?.chat()
    }
}

/// How often a message was seen, forwarded and replied to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessageViews {
    pub views: Option<i32>,
    pub forwards: Option<i32>,
    pub replies: Option<i32>,
}

/// Something that an admin did in a group or channel.
#[derive(Debug, Clone, PartialEq)]
pub struct AdminLogEvent {
    pub id: i64,
    pub date: i32,
    /// The admin, or the user who joined or left.
    pub user: PeerId,
    pub action: enums::ChannelAdminLogEventAction,
}

impl AdminLogEvent {
    pub fn from_raw(event: &enums::ChannelAdminLogEvent) -> Self {
        let enums::ChannelAdminLogEvent::ChannelAdminLogEvent(event) = event;
        Self {
            id: event.id,
            date: event.date,
            user: PeerId::User(event.user_id),
            action: event.action.clone(),
        }
    }
}

/// A web app that a bot opens, by the link Telegram made for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebApp {
    pub url: String,
    /// For apps opened from a chat's keyboard or menu: the id that the
    /// bot answers the app's query with.
    pub query_id: Option<i64>,
}

impl WebApp {
    fn from_raw(result: enums::WebViewResult) -> Self {
        let enums::WebViewResult::Url(result) = result;
        Self {
            url: result.url,
            query_id: result.query_id,
        }
    }
}

/// How a web app is asked for: where it opens and what it starts with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebAppOptions {
    /// A link that the bot gave, as on a button.
    pub url: Option<String>,
    pub start_param: Option<String>,
    /// The app's colours, as JSON.
    pub theme_params: Option<String>,
}

fn theme(json: Option<String>) -> Option<enums::DataJSON> {
    json.map(|data| types::DataJSON { data }.into())
}

impl Client {
    /// A request answered how far it got: what's left is asked for again
    /// until nothing is. Outside channels, the answer also took up numbers
    /// in the update sequence.
    async fn until_done<R>(&self, chat: PeerId, request: impl Fn() -> R) -> Result<(), Error>
    where
        R: tg_tl::RemoteCall<Return = enums::messages::AffectedHistory>,
    {
        loop {
            let enums::messages::AffectedHistory::AffectedHistory(affected) = self.invoke(&request()).await?;
            if !matches!(chat, PeerId::Channel(_)) {
                let placeholder = types::UpdateReadMessagesContents {
                    messages: Vec::new(),
                    pts: affected.pts,
                    pts_count: affected.pts_count,
                    date: None,
                };
                self.feed_update(placeholder.into(), now());
            }
            if affected.offset <= 0 {
                return Ok(());
            }
        }
    }

    /// The messages scheduled in a chat, to be sent later.
    pub async fn scheduled_messages(&self, chat: PeerId) -> Result<Vec<Message>, Error> {
        let request = functions::messages::GetScheduledHistory {
            peer: self.input_peer(chat).await?,
            hash: 0,
        };
        Ok(messages_of(self.invoke(&request).await?))
    }

    /// Sends scheduled messages now.
    pub async fn send_scheduled_now(&self, chat: PeerId, ids: &[i32]) -> Result<(), Error> {
        let request = functions::messages::SendScheduledMessages {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        let updates = self.invoke(&request).await?;
        self.feed_updates(updates);
        Ok(())
    }

    /// Deletes scheduled messages before they are sent.
    pub async fn delete_scheduled_messages(&self, chat: PeerId, ids: &[i32]) -> Result<(), Error> {
        let request = functions::messages::DeleteScheduledMessages {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
        };
        let updates = self.invoke(&request).await?;
        self.feed_updates(updates);
        Ok(())
    }

    /// Where a channel post's comments are, or a group message's thread.
    pub async fn discussion(&self, chat: PeerId, message_id: i32) -> Result<Discussion, Error> {
        let request = functions::messages::GetDiscussionMessage {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
        };
        let enums::messages::DiscussionMessage::DiscussionMessage(answer) = self.invoke(&request).await?;
        Ok(Discussion {
            messages: answer
                .messages
                .into_iter()
                .filter(|message| !matches!(message, enums::Message::Empty(_)))
                .map(Message::from)
                .collect(),
            max_id: answer.max_id,
            read_inbox_max_id: answer.read_inbox_max_id,
            read_outbox_max_id: answer.read_outbox_max_id,
            unread_count: answer.unread_count,
        })
    }

    /// Marks a thread's replies read, up to this one. `message_id` is the
    /// message the thread replies to, in the chat that holds the thread.
    pub async fn read_discussion(&self, chat: PeerId, message_id: i32, read_max_id: i32) -> Result<(), Error> {
        let request = functions::messages::ReadDiscussion {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            read_max_id,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Marks every mention of this account in a chat (or one forum topic)
    /// as read.
    pub async fn read_mentions(&self, chat: PeerId, topic: Option<i32>) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        self.until_done(chat, || functions::messages::ReadMentions {
            peer: peer.clone(),
            top_msg_id: topic,
        })
        .await
    }

    /// Marks every reaction to this account's messages in a chat (or one
    /// forum topic) as seen.
    pub async fn read_reactions(&self, chat: PeerId, topic: Option<i32>) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        self.until_done(chat, || functions::messages::ReadReactions {
            peer: peer.clone(),
            top_msg_id: topic,
            saved_peer_id: None,
        })
        .await
    }

    /// Deletes a private chat's or basic group's whole history: for both
    /// sides if `revoke`, or only clears it here if `just_clear`.
    pub async fn delete_history(&self, chat: PeerId, revoke: bool, just_clear: bool) -> Result<(), Error> {
        if let PeerId::Channel(_) = chat {
            let request = functions::channels::DeleteHistory {
                for_everyone: revoke,
                channel: self.input_channel(chat)?,
                max_id: 0,
            };
            let updates = self.invoke(&request).await?;
            self.feed_updates(updates);
            return Ok(());
        }
        let peer = self.input_peer(chat).await?;
        self.until_done(chat, || functions::messages::DeleteHistory {
            just_clear,
            revoke,
            peer: peer.clone(),
            max_id: 0,
            min_date: None,
            max_date: None,
        })
        .await
    }

    /// How often messages were seen, forwarded and replied to; with
    /// `increment`, this account's look counts as a view.
    pub async fn message_views(&self, chat: PeerId, ids: &[i32], increment: bool) -> Result<Vec<MessageViews>, Error> {
        let request = functions::messages::GetMessagesViews {
            peer: self.input_peer(chat).await?,
            id: ids.to_vec(),
            increment,
        };
        let enums::messages::MessageViews::MessageViews(answer) = self.invoke(&request).await?;
        Ok(answer
            .views
            .iter()
            .map(|enums::MessageViews::MessageViews(views)| MessageViews {
                views: views.views,
                forwards: views.forwards,
                replies: views
                    .replies
                    .as_ref()
                    .map(|enums::MessageReplies::MessageReplies(replies)| replies.replies),
            })
            .collect())
    }

    /// How many messages a chat holds.
    pub async fn message_count(&self, chat: PeerId) -> Result<i32, Error> {
        let request = functions::messages::GetHistory {
            peer: self.input_peer(chat).await?,
            offset_id: 0,
            offset_date: 0,
            add_offset: 0,
            limit: 1,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::Messages::Messages(all) => all.messages.len() as i32,
            enums::messages::Messages::Slice(slice) => slice.count,
            enums::messages::Messages::ChannelMessages(channel) => channel.count,
            enums::messages::Messages::NotModified(not_modified) => not_modified.count,
        })
    }

    /// How many messages of each kind a chat holds, such as
    /// `InputMessagesFilterPhotos`, in the order asked.
    pub async fn search_counts(&self, chat: PeerId, filters: &[enums::MessagesFilter]) -> Result<Vec<i32>, Error> {
        let request = functions::messages::GetSearchCounters {
            peer: self.input_peer(chat).await?,
            saved_peer_id: None,
            top_msg_id: None,
            filters: filters.to_vec(),
        };
        let counters = self.invoke(&request).await?;
        Ok(counters
            .iter()
            .map(|enums::messages::SearchCounter::SearchCounter(counter)| counter.count)
            .collect())
    }

    /// Texts translated to a language (two letters, such as "en"), each
    /// with its formatting.
    pub async fn translate(
        &self,
        texts: &[(String, Vec<enums::MessageEntity>)],
        to_lang: &str,
    ) -> Result<Vec<(String, Vec<enums::MessageEntity>)>, Error> {
        let mut text = Vec::with_capacity(texts.len());
        for (body, entities) in texts {
            text.push(
                types::TextWithEntities {
                    text: body.clone(),
                    entities: self.input_entities(entities).await?.unwrap_or_default(),
                }
                .into(),
            );
        }
        let request = functions::messages::TranslateText {
            peer: None,
            id: None,
            text: Some(text),
            to_lang: to_lang.to_owned(),
            tone: None,
        };
        self.translated(request).await
    }

    /// Messages' texts translated to a language.
    pub async fn translate_messages(
        &self,
        chat: PeerId,
        ids: &[i32],
        to_lang: &str,
    ) -> Result<Vec<(String, Vec<enums::MessageEntity>)>, Error> {
        let request = functions::messages::TranslateText {
            peer: Some(self.input_peer(chat).await?),
            id: Some(ids.to_vec()),
            text: None,
            to_lang: to_lang.to_owned(),
            tone: None,
        };
        self.translated(request).await
    }

    async fn translated(
        &self,
        request: functions::messages::TranslateText,
    ) -> Result<Vec<(String, Vec<enums::MessageEntity>)>, Error> {
        let enums::messages::TranslatedText::TranslateResult(answer) = self.invoke(&request).await?;
        Ok(answer
            .result
            .into_iter()
            .map(|enums::TextWithEntities::TextWithEntities(text)| (text.text, text.entities))
            .collect())
    }

    /// Reacts to a channel post with Stars, which go to the channel;
    /// `anonymous` leaves this account off the list of top senders.
    pub async fn send_paid_reaction(
        &self,
        chat: PeerId,
        message_id: i32,
        stars: i32,
        anonymous: bool,
    ) -> Result<(), Error> {
        let request = functions::messages::SendPaidReaction {
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            count: stars,
            random_id: random_id(),
            private: Some(if anonymous {
                enums::PaidReactionPrivacy::Anonymous
            } else {
                enums::PaidReactionPrivacy::Default
            }),
        };
        let updates = self.invoke(&request).await?;
        self.feed_updates(updates);
        Ok(())
    }

    /// A bot's web app, opened in a chat, as from a keyboard button or the
    /// chat's menu button.
    pub async fn web_app(&self, bot: PeerId, chat: PeerId, options: WebAppOptions) -> Result<WebApp, Error> {
        let request = functions::messages::RequestWebView {
            from_bot_menu: options.url.is_none(),
            silent: false,
            compact: false,
            fullscreen: false,
            peer: self.input_peer(chat).await?,
            bot: self.input_user(bot).await?,
            url: options.url,
            start_param: options.start_param,
            theme_params: theme(options.theme_params),
            platform: PLATFORM.to_owned(),
            reply_to: None,
            send_as: None,
        };
        Ok(WebApp::from_raw(self.invoke(&request).await?))
    }

    /// A bot's web app opened outside a chat, as from an inline button,
    /// the attachment menu or a link.
    pub async fn simple_web_app(&self, bot: PeerId, options: WebAppOptions) -> Result<WebApp, Error> {
        let request = functions::messages::RequestSimpleWebView {
            from_switch_webview: false,
            from_side_menu: options.url.is_none(),
            compact: false,
            fullscreen: false,
            bot: self.input_user(bot).await?,
            url: options.url,
            start_param: options.start_param,
            theme_params: theme(options.theme_params),
            platform: PLATFORM.to_owned(),
        };
        Ok(WebApp::from_raw(self.invoke(&request).await?))
    }

    /// A bot's main web app, as from its profile.
    pub async fn main_web_app(&self, bot: PeerId, chat: PeerId, options: WebAppOptions) -> Result<WebApp, Error> {
        let request = functions::messages::RequestMainWebView {
            compact: false,
            fullscreen: false,
            peer: self.input_peer(chat).await?,
            bot: self.input_user(bot).await?,
            start_param: options.start_param,
            theme_params: theme(options.theme_params),
            platform: PLATFORM.to_owned(),
        };
        Ok(WebApp::from_raw(self.invoke(&request).await?))
    }

    /// One of a bot's named web apps, as t.me/{bot}/{name} opens it;
    /// `write_allowed` lets the bot write to this account.
    pub async fn named_web_app(
        &self,
        bot: PeerId,
        name: &str,
        chat: PeerId,
        write_allowed: bool,
        options: WebAppOptions,
    ) -> Result<WebApp, Error> {
        let request = functions::messages::RequestAppWebView {
            write_allowed,
            compact: false,
            fullscreen: false,
            peer: self.input_peer(chat).await?,
            app: types::InputBotAppShortName {
                bot_id: self.input_user(bot).await?,
                short_name: name.to_owned(),
            }
            .into(),
            start_param: options.start_param,
            theme_params: theme(options.theme_params),
            platform: PLATFORM.to_owned(),
        };
        Ok(WebApp::from_raw(self.invoke(&request).await?))
    }

    /// What admins did in a supergroup or channel in the last two days,
    /// newest first.
    pub fn admin_log(&self, chat: PeerId) -> AdminLogIter {
        AdminLogIter {
            client: self.clone(),
            chat,
            query: String::new(),
            filter: None,
            admins: None,
            max_id: 0,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// The messages of an album, from any one of them.
    pub async fn media_group(&self, chat: PeerId, message_id: i32) -> Result<Vec<Message>, Error> {
        // An album holds ten messages at most, so they are all this close.
        let ids: Vec<i32> = (message_id - 9..=message_id + 9).filter(|id| *id > 0).collect();
        let around = self.get_messages(chat, &ids).await?;
        let grouped_id = around
            .iter()
            .flatten()
            .find(|message| message.id() == message_id)
            .ok_or(Error::Unexpected("no such message"))?
            .grouped_id();
        Ok(match grouped_id {
            None => around
                .into_iter()
                .flatten()
                .filter(|message| message.id() == message_id)
                .collect(),
            Some(grouped_id) => around
                .into_iter()
                .flatten()
                .filter(|message| message.grouped_id() == Some(grouped_id))
                .collect(),
        })
    }
}

/// A channel's admin log, page by page. See [`Client::admin_log`].
pub struct AdminLogIter {
    client: Client,
    chat: PeerId,
    query: String,
    filter: Option<types::ChannelAdminLogEventsFilter>,
    admins: Option<Vec<PeerId>>,
    /// Older than this event; 0 for the newest.
    max_id: i64,
    remaining: Option<usize>,
    buffer: VecDeque<AdminLogEvent>,
    done: bool,
}

impl AdminLogIter {
    /// Only events with this text, such as in edited messages.
    pub fn query(mut self, query: impl Into<String>) -> Self {
        self.query = query.into();
        self
    }

    /// Only events of these kinds.
    pub fn filter(mut self, filter: types::ChannelAdminLogEventsFilter) -> Self {
        self.filter = Some(filter);
        self
    }

    /// Only what these admins did.
    pub fn admins(mut self, admins: Vec<PeerId>) -> Self {
        self.admins = Some(admins);
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<AdminLogEvent>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let event = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&event, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(event)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let limit = self.remaining.unwrap_or(BATCH).min(BATCH);
        let admins = match &self.admins {
            Some(admins) => {
                let mut input = Vec::with_capacity(admins.len());
                for admin in admins {
                    input.push(self.client.input_user(*admin).await?);
                }
                Some(input)
            }
            None => None,
        };
        let request = functions::channels::GetAdminLog {
            channel: self.client.input_channel(self.chat)?,
            q: self.query.clone(),
            events_filter: self.filter.clone().map(Into::into),
            admins,
            max_id: self.max_id,
            min_id: 0,
            limit: limit as i32,
        };
        let enums::channels::AdminLogResults::AdminLogResults(page) = self.client.invoke(&request).await?;
        self.done = page.events.len() < limit;
        let events: Vec<AdminLogEvent> = page.events.iter().map(AdminLogEvent::from_raw).collect();
        match events.last() {
            Some(last) => self.max_id = last.id,
            None => self.done = true,
        }
        self.buffer.extend(events);
        Ok(())
    }
}
