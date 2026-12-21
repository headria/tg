//! What newer bots do: ephemeral messages that only one user sees, widgets
//! in messages and on profiles, answers to guest chat and join request
//! queries, and managing other bots.

use tg_tl::{enums, functions, types};

use super::bots::{CallbackAnswer, InlineArticle};
use super::chat_tools::ReportResult;
use super::messages::{random_id, updates_of};
use super::{Client, InputMessage};
use crate::peers::PeerId;
use crate::{text, Error};

/// A message from a bot that only one user sees.
#[derive(Debug, Clone, PartialEq)]
pub struct EphemeralMessage {
    pub id: i32,
    pub from: PeerId,
    /// The chat it shows in; none for the bot's own chat with the user.
    pub chat: Option<PeerId>,
    /// The one user who sees it.
    pub receiver: PeerId,
    pub date: i32,
    pub text: String,
    pub entities: Vec<enums::MessageEntity>,
    pub media: Option<enums::MessageMedia>,
    pub reply_markup: Option<enums::ReplyMarkup>,
    /// The forum topic it is in.
    pub topic: Option<i32>,
    /// The message it is shown under.
    pub anchor_message_id: Option<i32>,
    pub chat_instance: Option<i64>,
    pub outgoing: bool,
    /// One of the welcome messages a chat shows to newcomers.
    pub welcome_template: bool,
    pub noforwards: bool,
    /// Its media is shown above its text.
    pub invert_media: bool,
}

impl EphemeralMessage {
    pub fn from_raw(message: &enums::EphemeralMessage) -> Self {
        let enums::EphemeralMessage::EphemeralMessage(message) = message;
        Self {
            id: message.id,
            from: PeerId::from_peer(&message.from_id),
            chat: message.peer_id.as_ref().map(PeerId::from_peer),
            receiver: PeerId::User(message.receiver_id),
            date: message.date,
            text: message.message.clone(),
            entities: message.entities.clone().unwrap_or_default(),
            media: message.media.clone(),
            reply_markup: message.reply_markup.clone(),
            topic: message.top_msg_id,
            anchor_message_id: message.anchor_msg_id,
            chat_instance: message.chat_instance,
            outgoing: message.out,
            welcome_template: message.welcome_template,
            noforwards: message.noforwards,
            invert_media: message.invert_media,
        }
    }

    /// Its text as HTML.
    pub fn html(&self) -> String {
        text::to_html(&self.text, &self.entities)
    }
}

/// How an ephemeral message is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EphemeralOptions {
    /// Kept as a welcome message, shown to each newcomer to the chat.
    pub welcome: bool,
    /// Shown under the message it replies to.
    pub anchor: bool,
    /// The callback query it answers.
    pub query_id: Option<i64>,
}

/// A widget to send in a message: a small web page that the bot can keep
/// up to date.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewWidget {
    pub html: String,
    pub width: i32,
    pub height: i32,
    /// Its page may ask the bot for data.
    pub allow_queries: bool,
    /// One widget for all the messages it is sent in, rather than a copy for each.
    pub shared: bool,
    /// Data every viewer sees, and data for this chat.
    pub public_data: Option<String>,
    pub chat_data: Option<String>,
}

impl NewWidget {
    pub fn new(html: impl Into<String>, width: i32, height: i32) -> Self {
        Self {
            html: html.into(),
            width,
            height,
            ..Self::default()
        }
    }
}

impl InputMessage {
    /// Sends a widget.
    pub fn widget(self, widget: NewWidget) -> Self {
        self.media(types::InputMediaWidget {
            allow_queries: widget.allow_queries,
            shared_widget: widget.shared,
            width: widget.width,
            height: widget.height,
            html: widget.html,
            public_data: widget.public_data,
            chat_data: widget.chat_data,
        })
    }

    /// Sends a shared widget again, by its id, with data for this chat.
    pub fn widget_id(self, widget_id: i64, chat_data: Option<String>) -> Self {
        self.media(types::InputMediaWidgetId { widget_id, chat_data })
    }
}

/// How a bot answers a request to join a chat that it decides on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinRequestAnswer {
    Approve,
    Decline,
    /// Leaves it for the chat's admins.
    Queue,
    /// Opens a web page for the user, to decide there.
    WebView(String),
}

impl JoinRequestAnswer {
    fn to_raw(&self) -> enums::JoinChatBotResult {
        match self {
            Self::Approve => enums::JoinChatBotResult::Approved,
            Self::Decline => enums::JoinChatBotResult::Declined,
            Self::Queue => enums::JoinChatBotResult::Queued,
            Self::WebView(url) => types::JoinChatBotResultWebView { url: url.clone() }.into(),
        }
    }
}

fn ephemeral_in(updates: &enums::Updates) -> Option<EphemeralMessage> {
    updates_of(updates).iter().find_map(|update| match update {
        enums::Update::NewEphemeralMessage(update) => Some(EphemeralMessage::from_raw(&update.message)),
        enums::Update::EditEphemeralMessage(update) => Some(EphemeralMessage::from_raw(&update.message)),
        _ => None,
    })
}

impl Client {
    async fn optional_peer(&self, chat: Option<PeerId>) -> Result<Option<enums::InputPeer>, Error> {
        match chat {
            Some(chat) => Ok(Some(self.input_peer(chat).await?)),
            None => Ok(None),
        }
    }

    /// From a bot: sends a message that only `receiver` sees, in a chat or,
    /// with none, in the bot's own chat with them.
    pub async fn send_ephemeral_message(
        &self,
        chat: Option<PeerId>,
        receiver: PeerId,
        message: impl Into<InputMessage>,
        options: EphemeralOptions,
    ) -> Result<EphemeralMessage, Error> {
        let message = self.with_defaults(message.into());
        let request = functions::ephemeral::SendMessage {
            invert_media: message.invert_media,
            welcome: options.welcome,
            anchor: options.anchor,
            noforwards: message.noforwards,
            peer: self.optional_peer(chat).await?,
            receiver_id: self.input_user(receiver).await?,
            query_id: options.query_id,
            entities: self.input_entities(&message.entities).await?,
            message: message.text.clone(),
            media: message.media.clone(),
            reply_markup: message.reply_markup.clone(),
            rich_message: message.rich.clone(),
            random_id: random_id(),
            reply_to: message.input_reply_to(),
        };
        let updates = self.invoke(&request).await?;
        ephemeral_in(&updates).ok_or(Error::Unexpected("the sent message is not in the answer"))
    }

    /// From a bot: edits an ephemeral message.
    pub async fn edit_ephemeral_message(
        &self,
        chat: Option<PeerId>,
        receiver: PeerId,
        message_id: i32,
        message: impl Into<InputMessage>,
        welcome: bool,
    ) -> Result<EphemeralMessage, Error> {
        let message = self.with_defaults(message.into());
        let request = functions::ephemeral::EditMessage {
            invert_media: message.invert_media,
            welcome,
            peer: self.optional_peer(chat).await?,
            receiver_id: self.input_user(receiver).await?,
            id: message_id,
            entities: Some(self.input_entities(&message.entities).await?.unwrap_or_default()),
            message: Some(message.text.clone()),
            media: message.media.clone(),
            reply_markup: message.reply_markup.clone(),
            rich_message: message.rich.clone(),
        };
        let updates = self.invoke(&request).await?;
        ephemeral_in(&updates).ok_or(Error::Unexpected("the edited message is not in the answer"))
    }

    /// From a bot: deletes an ephemeral message.
    pub async fn delete_ephemeral_message(
        &self,
        chat: Option<PeerId>,
        receiver: PeerId,
        message_id: i32,
    ) -> Result<(), Error> {
        let request = functions::ephemeral::DeleteMessage {
            peer: self.optional_peer(chat).await?,
            receiver_id: self.input_user(receiver).await?,
            id: message_id,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Presses a button under an ephemeral message that this account sees.
    pub async fn press_ephemeral_button(
        &self,
        chat: PeerId,
        message_id: i32,
        data: &[u8],
    ) -> Result<CallbackAnswer, Error> {
        let request = functions::ephemeral::GetCallbackAnswer {
            peer: self.input_peer(chat).await?,
            id: message_id,
            data: Some(data.to_vec()),
        };
        let enums::messages::BotCallbackAnswer::BotCallbackAnswer(answer) = self.invoke(&request).await?;
        Ok(CallbackAnswer {
            message: answer.message,
            alert: answer.alert,
            url: answer.url,
            cache_time: answer.cache_time,
        })
    }

    /// Reports an ephemeral message. Start with an empty `option`, then
    /// follow what each answer asks for.
    pub async fn report_ephemeral_message(
        &self,
        chat: PeerId,
        message_id: i32,
        option: &[u8],
        comment: &str,
    ) -> Result<ReportResult, Error> {
        let request = functions::ephemeral::ReportMessage {
            peer: self.input_peer(chat).await?,
            id: message_id,
            option: option.to_vec(),
            message: comment.to_owned(),
        };
        Ok(ReportResult::from_raw(self.invoke(&request).await?))
    }

    /// From a bot: the welcome messages that a chat shows to newcomers.
    pub async fn welcome_messages(&self, chat: PeerId) -> Result<Vec<EphemeralMessage>, Error> {
        let request = functions::ephemeral::GetWelcomeMessages {
            peer: self.input_peer(chat).await?,
            hash: 0,
        };
        match self.invoke(&request).await? {
            enums::ephemeral::WelcomeMessages::WelcomeMessages(answer) => {
                Ok(answer.messages.iter().map(EphemeralMessage::from_raw).collect())
            }
            // Only with a hash, which this doesn't send.
            enums::ephemeral::WelcomeMessages::NotModified => Ok(Vec::new()),
        }
    }

    /// From a bot: deletes one of a chat's welcome messages, or with
    /// `None`, all of them.
    pub async fn delete_welcome_messages(&self, chat: PeerId, message_id: Option<i32>) -> Result<(), Error> {
        let peer = self.input_peer(chat).await?;
        match message_id {
            Some(id) => self
                .invoke(&functions::ephemeral::DeleteWelcomeMessage { peer, id })
                .await
                .map(drop),
            None => self
                .invoke(&functions::ephemeral::DeleteAllWelcomeMessages { peer })
                .await
                .map(drop),
        }
    }

    /// From a bot: answers a widget's query, with data or none.
    pub async fn answer_widget_query(&self, query_id: i64, result: Option<&str>) -> Result<(), Error> {
        let request = functions::messages::SetBotWidgetQueryAnswer {
            query_id,
            result: result.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: changes the data of a widget in a message: what every
    /// viewer sees, or what this chat sees; `None` keeps each as it is.
    pub async fn edit_widget_data(
        &self,
        chat: PeerId,
        message_id: i32,
        public_data: Option<&str>,
        chat_data: Option<&str>,
    ) -> Result<(), Error> {
        let request = functions::messages::EditMessageWidgetData {
            peer: self.input_peer(chat).await?,
            id: message_id,
            public_data: public_data.map(str::to_owned),
            chat_data: chat_data.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: changes the data of a widget in a message sent inline,
    /// on the data centre that holds it.
    pub async fn edit_inline_widget_data(
        &self,
        id: &enums::InputBotInlineMessageID,
        public_data: Option<&str>,
        chat_data: Option<&str>,
    ) -> Result<(), Error> {
        let dc_id = match id {
            enums::InputBotInlineMessageID::InputBotInlineMessageID(id) => id.dc_id,
            enums::InputBotInlineMessageID::InputBotInlineMessageID64(id) => id.dc_id,
        };
        let request = functions::messages::EditInlineBotMessageWidgetData {
            id: id.clone(),
            public_data: public_data.map(str::to_owned),
            chat_data: chat_data.map(str::to_owned),
        };
        self.invoke_in_dc(dc_id, &request).await.map(drop)
    }

    /// From a bot: changes the data that a shared widget shows everywhere,
    /// and how long apps may keep it, in seconds.
    pub async fn edit_shared_widget_data(
        &self,
        widget_id: i64,
        public_data: &str,
        cache_time: Option<i32>,
    ) -> Result<(), Error> {
        let request = functions::messages::EditWidgetData {
            widget_id,
            public_data: public_data.to_owned(),
            cache_time,
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: the data its profile's widget shows everyone, and how
    /// long apps may keep it.
    pub async fn set_profile_widget_data(&self, public_data: &str, cache_time: Option<i32>) -> Result<(), Error> {
        let request = functions::bots::EditProfileWidgetData {
            cache_time,
            public_data: public_data.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// From a bot: the data its profile's widget shows one user.
    pub async fn set_profile_widget_chat_data(&self, user: PeerId, chat_data: &str) -> Result<(), Error> {
        let request = functions::bots::EditProfileWidgetChatData {
            user_id: self.input_user(user).await?,
            chat_data: chat_data.to_owned(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// The data a bot's profile widget shows everyone, and for how many
    /// seconds it holds.
    pub async fn profile_widget_data(&self, bot: PeerId) -> Result<Option<(String, i32)>, Error> {
        let request = functions::bots::GetProfileWidgetPublicData {
            bot: self.input_user(bot).await?,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::WidgetPublicData::WidgetPublicData(answer) => Some((answer.data, answer.period)),
            // Only with a hash, which this doesn't send.
            enums::messages::WidgetPublicData::NotModified(_) => None,
        })
    }

    /// Asks a bot's profile widget for data, as its page does.
    pub async fn query_profile_widget(
        &self,
        bot: PeerId,
        query_type: enums::WidgetQueryType,
        data: &[u8],
    ) -> Result<Option<String>, Error> {
        let request = functions::bots::GetProfileWidgetQueryAnswer {
            bot: self.input_user(bot).await?,
            query_type,
            data: data.to_vec(),
        };
        let enums::messages::BotWidgetQueryAnswer::BotWidgetQueryAnswer(answer) = self.invoke(&request).await?;
        Ok(answer.result)
    }

    /// From a bot: answers a guest chat query with a message, which is
    /// sent where the query came from. Returns the message's id, to edit it.
    pub async fn answer_guest_chat_query(
        &self,
        query_id: i64,
        result: InlineArticle,
    ) -> Result<enums::InputBotInlineMessageID, Error> {
        let entities = self.input_entities(&result.message.entities).await?;
        let request = functions::messages::SetBotGuestChatResult {
            query_id,
            result: result.into_raw(entities),
        };
        self.invoke(&request).await
    }

    /// From a bot: decides on a request to join a chat that the bot handles.
    pub async fn answer_join_request_query(&self, query_id: i64, answer: JoinRequestAnswer) -> Result<(), Error> {
        let request = functions::bots::SetJoinChatResults {
            query_id,
            result: answer.to_raw(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Whether a username may be taken by a new bot; `additional` for a
    /// username beyond its first.
    pub async fn check_bot_username(&self, username: &str, additional: bool) -> Result<bool, Error> {
        let request = functions::bots::CheckUsername {
            additional,
            username: username.to_owned(),
        };
        self.invoke(&request).await
    }

    /// Makes a bot that `manager` (a bot) manages. `via_deeplink` when a
    /// link to the manager asked for it.
    pub async fn create_bot(
        &self,
        name: &str,
        username: &str,
        manager: PeerId,
        via_deeplink: bool,
    ) -> Result<enums::User, Error> {
        let request = functions::bots::CreateBot {
            via_deeplink,
            name: name.to_owned(),
            username: username.to_owned(),
            manager_id: self.input_user(manager).await?,
        };
        self.invoke(&request).await
    }

    /// A managed bot's token; `revoke` makes a new one, so the old stops working.
    pub async fn bot_token(&self, bot: PeerId, revoke: bool) -> Result<String, Error> {
        let request = functions::bots::ExportBotToken {
            bot: self.input_user(bot).await?,
            revoke,
        };
        let enums::bots::ExportedBotToken::ExportedBotToken(answer) = self.invoke(&request).await?;
        Ok(answer.token)
    }

    /// Whether only some users may use a managed bot, and which.
    pub async fn bot_access_settings(&self, bot: PeerId) -> Result<(bool, Vec<PeerId>), Error> {
        let request = functions::bots::GetAccessSettings {
            bot: self.input_user(bot).await?,
        };
        let enums::bots::AccessSettings::AccessSettings(answer) = self.invoke(&request).await?;
        let users = answer
            .add_users
            .unwrap_or_default()
            .iter()
            .filter_map(|user| match user {
                enums::User::User(user) => Some(PeerId::User(user.id)),
                enums::User::Empty(_) => None,
            })
            .collect();
        Ok((answer.restricted, users))
    }

    /// Lets only these users use a managed bot, or with `restricted`
    /// false, everyone.
    pub async fn set_bot_access_settings(&self, bot: PeerId, restricted: bool, users: &[PeerId]) -> Result<(), Error> {
        let add_users = if users.is_empty() {
            None
        } else {
            Some(self.input_users(users).await?)
        };
        let request = functions::bots::EditAccessSettings {
            restricted,
            bot: self.input_user(bot).await?,
            add_users,
        };
        self.invoke(&request).await.map(drop)
    }
}
