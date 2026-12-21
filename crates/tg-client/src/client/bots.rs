//! Bots: inline queries and buttons from both sides, and a bot's commands
//! and profile.

use tg_tl::{enums, functions, types};

use super::messages::{random_id, sent_messages, updates_of};
use super::{Client, InputMessage, Message};
use crate::peers::PeerId;
use crate::Error;

/// What a bot answers when a button under its message is pressed: a
/// notice at the top of the chat, an alert to dismiss, or a link to open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CallbackAnswer {
    pub message: Option<String>,
    /// Shown as an alert, rather than as a notice that goes away by itself.
    pub alert: bool,
    pub url: Option<String>,
    /// How long, in seconds, the app may keep the answer and not ask again.
    pub cache_time: i32,
}

impl CallbackAnswer {
    /// A notice at the top of the chat.
    pub fn text(message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            ..Self::default()
        }
    }

    /// Opens a link: a game's, or `t.me/your_bot?start=…`.
    pub fn url(url: impl Into<String>) -> Self {
        Self {
            url: Some(url.into()),
            ..Self::default()
        }
    }

    pub fn alert(mut self) -> Self {
        self.alert = true;
        self
    }

    pub fn cache_time(mut self, seconds: i32) -> Self {
        self.cache_time = seconds;
        self
    }
}

/// A result that a bot offered for an inline query.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineResult {
    /// The query that it answers, to send it with.
    pub query_id: i64,
    pub raw: enums::BotInlineResult,
}

impl InlineResult {
    pub fn id(&self) -> &str {
        match &self.raw {
            enums::BotInlineResult::BotInlineResult(result) => &result.id,
            enums::BotInlineResult::BotInlineMediaResult(result) => &result.id,
        }
    }

    /// `article`, `photo`, `gif`, `video`, `audio`, `voice`, `document`,
    /// `sticker`, `location`, `venue`, `contact` or `game`.
    pub fn kind(&self) -> &str {
        match &self.raw {
            enums::BotInlineResult::BotInlineResult(result) => &result.r#type,
            enums::BotInlineResult::BotInlineMediaResult(result) => &result.r#type,
        }
    }

    pub fn title(&self) -> Option<&str> {
        match &self.raw {
            enums::BotInlineResult::BotInlineResult(result) => result.title.as_deref(),
            enums::BotInlineResult::BotInlineMediaResult(result) => result.title.as_deref(),
        }
    }

    pub fn description(&self) -> Option<&str> {
        match &self.raw {
            enums::BotInlineResult::BotInlineResult(result) => result.description.as_deref(),
            enums::BotInlineResult::BotInlineMediaResult(result) => result.description.as_deref(),
        }
    }

    pub fn url(&self) -> Option<&str> {
        match &self.raw {
            enums::BotInlineResult::BotInlineResult(result) => result.url.as_deref(),
            enums::BotInlineResult::BotInlineMediaResult(_) => None,
        }
    }
}

/// A bot's answer to an inline query, from [`Client::inline_query`].
#[derive(Debug, Clone, PartialEq)]
pub struct InlineResults {
    pub query_id: i64,
    pub results: Vec<InlineResult>,
    /// Passed as `offset` for more results; `None` when there are no more.
    pub next_offset: Option<String>,
    /// Shown as a grid of pictures rather than a list.
    pub gallery: bool,
    pub cache_time: i32,
    /// A button above the results that opens a chat with the bot: its
    /// text and the `start` parameter.
    pub switch_pm: Option<(String, String)>,
}

/// A result to offer for an inline query, from a bot, with
/// [`Client::answer_inline_query`].
#[derive(Debug, Clone, PartialEq)]
pub struct InlineArticle {
    id: String,
    kind: &'static str,
    title: Option<String>,
    description: Option<String>,
    url: Option<String>,
    thumb_url: Option<String>,
    content: Option<(String, &'static str)>,
    cached: Option<Cached>,
    pub(super) message: InputMessage,
}

#[derive(Debug, Clone, PartialEq)]
enum Cached {
    Photo(enums::InputPhoto),
    Document(enums::InputDocument),
}

impl InlineArticle {
    fn new(id: impl Into<String>, kind: &'static str, message: InputMessage) -> Self {
        Self {
            id: id.into(),
            kind,
            title: None,
            description: None,
            url: None,
            thumb_url: None,
            content: None,
            cached: None,
            message,
        }
    }

    /// A result that sends a message: its title in the list, and what
    /// choosing it sends.
    pub fn article(id: impl Into<String>, title: impl Into<String>, message: impl Into<InputMessage>) -> Self {
        let mut article = Self::new(id, "article", message.into());
        article.title = Some(title.into());
        article
    }

    /// A photo on the web, a JPEG, sent with `caption`.
    pub fn photo_url(id: impl Into<String>, url: impl Into<String>, caption: impl Into<InputMessage>) -> Self {
        let url = url.into();
        let mut article = Self::new(id, "photo", caption.into());
        article.thumb_url = Some(url.clone());
        article.content = Some((url, "image/jpeg"));
        article
    }

    /// A file on the web of this type, such as `application/pdf` or
    /// `video/mp4`, sent with `caption`.
    pub fn document_url(
        id: impl Into<String>,
        title: impl Into<String>,
        url: impl Into<String>,
        mime_type: &'static str,
        caption: impl Into<InputMessage>,
    ) -> Self {
        let mut article = Self::new(id, "file", caption.into());
        article.title = Some(title.into());
        article.content = Some((url.into(), mime_type));
        article
    }

    /// A photo that Telegram already has, as a message carried it.
    pub fn photo(id: impl Into<String>, photo: enums::InputPhoto, caption: impl Into<InputMessage>) -> Self {
        let mut article = Self::new(id, "photo", caption.into());
        article.cached = Some(Cached::Photo(photo));
        article
    }

    /// A file that Telegram already has, as a message carried it; `kind`
    /// is one of `file`, `video`, `gif`, `audio`, `voice` or `sticker`.
    pub fn document(
        id: impl Into<String>,
        kind: &'static str,
        document: enums::InputDocument,
        caption: impl Into<InputMessage>,
    ) -> Self {
        let mut article = Self::new(id, kind, caption.into());
        article.cached = Some(Cached::Document(document));
        article
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The link that the result is about.
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// A picture shown next to it in the list, a JPEG.
    pub fn thumb_url(mut self, url: impl Into<String>) -> Self {
        self.thumb_url = Some(url.into());
        self
    }

    pub(super) fn into_raw(self, entities: Option<Vec<enums::MessageEntity>>) -> enums::InputBotInlineResult {
        let message = self.message;
        let send_message: enums::InputBotInlineMessage = if let Some(rich) = message.rich {
            types::InputBotInlineMessageRichMessage {
                reply_markup: message.reply_markup,
                rich_message: rich,
            }
            .into()
        } else if self.kind == "article" {
            types::InputBotInlineMessageText {
                no_webpage: message.no_webpage,
                invert_media: message.invert_media,
                message: message.text,
                entities,
                reply_markup: message.reply_markup,
            }
            .into()
        } else {
            types::InputBotInlineMessageMediaAuto {
                invert_media: message.invert_media,
                message: message.text,
                entities,
                reply_markup: message.reply_markup,
            }
            .into()
        };
        let web = |url: String, mime_type: &str| {
            enums::InputWebDocument::from(types::InputWebDocument {
                url,
                size: 0,
                mime_type: mime_type.to_owned(),
                attributes: Vec::new(),
            })
        };
        match self.cached {
            Some(Cached::Photo(photo)) => types::InputBotInlineResultPhoto {
                id: self.id,
                r#type: self.kind.to_owned(),
                photo,
                send_message,
            }
            .into(),
            Some(Cached::Document(document)) => types::InputBotInlineResultDocument {
                id: self.id,
                r#type: self.kind.to_owned(),
                title: self.title,
                description: self.description,
                document,
                send_message,
            }
            .into(),
            None => types::InputBotInlineResult {
                id: self.id,
                r#type: self.kind.to_owned(),
                title: self.title,
                description: self.description,
                url: self.url,
                thumb: self.thumb_url.map(|url| web(url, "image/jpeg")),
                content: self.content.map(|(url, mime_type)| web(url, mime_type)),
                send_message,
            }
            .into(),
        }
    }
}

/// How a bot answers an inline query, besides the results themselves.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InlineAnswer {
    /// How long, in seconds, the server may keep the answer for the same query.
    pub cache_time: i32,
    /// Kept for the user who asked only, as when the results are theirs.
    pub personal: bool,
    /// Shown as a grid of pictures rather than a list.
    pub gallery: bool,
    /// What the app sends as `offset` for more results; none for no more.
    pub next_offset: Option<String>,
    /// A button above the results that opens a chat with the bot: its
    /// text and the `start` parameter.
    pub switch_pm: Option<(String, String)>,
}

/// Who a bot's commands are listed for, in [`Client::set_bot_commands`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandScope {
    /// Everyone, unless a narrower scope has commands.
    Default,
    /// Private chats.
    AllPrivateChats,
    /// Groups and supergroups.
    AllGroupChats,
    /// Administrators of groups and supergroups.
    AllChatAdministrators,
    Chat(PeerId),
    ChatAdministrators(PeerId),
    /// One member of one group.
    ChatMember(PeerId, PeerId),
}

impl Client {
    async fn command_scope(&self, scope: CommandScope) -> Result<enums::BotCommandScope, Error> {
        Ok(match scope {
            CommandScope::Default => enums::BotCommandScope::Default,
            CommandScope::AllPrivateChats => enums::BotCommandScope::Users,
            CommandScope::AllGroupChats => enums::BotCommandScope::Chats,
            CommandScope::AllChatAdministrators => enums::BotCommandScope::ChatAdmins,
            CommandScope::Chat(chat) => types::BotCommandScopePeer {
                peer: self.input_peer(chat).await?,
            }
            .into(),
            CommandScope::ChatAdministrators(chat) => types::BotCommandScopePeerAdmins {
                peer: self.input_peer(chat).await?,
            }
            .into(),
            CommandScope::ChatMember(chat, user) => types::BotCommandScopePeerUser {
                peer: self.input_peer(chat).await?,
                user_id: self.input_user(user).await?,
            }
            .into(),
        })
    }

    /// Asks a bot for results to a query, as typing `@bot query` does.
    /// `offset` is empty for the first page, then each answer's
    /// [`next_offset`](InlineResults::next_offset).
    pub async fn inline_query(
        &self,
        bot: PeerId,
        chat: PeerId,
        query: &str,
        offset: &str,
    ) -> Result<InlineResults, Error> {
        let request = functions::messages::GetInlineBotResults {
            bot: self.input_user(bot).await?,
            peer: self.input_peer(chat).await?,
            geo_point: None,
            query: query.to_owned(),
            offset: offset.to_owned(),
        };
        let enums::messages::BotResults::BotResults(answer) = self.invoke(&request).await?;
        Ok(InlineResults {
            query_id: answer.query_id,
            results: answer
                .results
                .into_iter()
                .map(|raw| InlineResult {
                    query_id: answer.query_id,
                    raw,
                })
                .collect(),
            next_offset: answer.next_offset.filter(|offset| !offset.is_empty()),
            gallery: answer.gallery,
            cache_time: answer.cache_time,
            switch_pm: answer
                .switch_pm
                .map(|enums::InlineBotSwitchPM::InlineBotSwitchPM(switch)| (switch.text, switch.start_param)),
        })
    }

    /// Sends a result of an inline query to a chat, and returns the message.
    pub async fn send_inline_result(&self, chat: PeerId, result: &InlineResult) -> Result<Message, Error> {
        let random_id = random_id();
        let request = functions::messages::SendInlineBotResult {
            silent: false,
            background: false,
            clear_draft: true,
            hide_via: false,
            peer: self.input_peer(chat).await?,
            reply_to: None,
            random_id,
            query_id: result.query_id,
            id: result.id().to_owned(),
            schedule_date: None,
            send_as: None,
            quick_reply_shortcut: None,
            allow_paid_stars: None,
        };
        let updates = self.invoke(&request).await?;
        sent_messages(&updates_of(&updates), &[random_id])
            .pop()
            .flatten()
            .ok_or(Error::Unexpected("the sent message is not in the answer"))
    }

    /// Presses a button with callback data under a bot's message, and
    /// returns what the bot answered. See [`keyboard::callback_data`](crate::keyboard::callback_data).
    pub async fn press_button(&self, chat: PeerId, message_id: i32, data: &[u8]) -> Result<CallbackAnswer, Error> {
        let request = functions::messages::GetBotCallbackAnswer {
            game: false,
            peer: self.input_peer(chat).await?,
            msg_id: message_id,
            data: Some(data.to_vec()),
            password: None,
        };
        let enums::messages::BotCallbackAnswer::BotCallbackAnswer(answer) = self.invoke(&request).await?;
        Ok(CallbackAnswer {
            message: answer.message,
            alert: answer.alert,
            url: answer.url,
            cache_time: answer.cache_time,
        })
    }

    /// Starts a bot in a chat, with a parameter as from a `?start=` link.
    /// In a group, this adds the bot too.
    pub async fn start_bot(&self, bot: PeerId, chat: PeerId, parameter: &str) -> Result<(), Error> {
        let request = functions::messages::StartBot {
            bot: self.input_user(bot).await?,
            peer: self.input_peer(chat).await?,
            random_id: random_id(),
            start_param: parameter.to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: answers a callback query, which a user's press of a
    /// button sent. Every query needs an answer, if only an empty one, or
    /// the app shows the button as loading.
    pub async fn answer_callback_query(&self, query_id: i64, answer: CallbackAnswer) -> Result<(), Error> {
        let request = functions::messages::SetBotCallbackAnswer {
            alert: answer.alert,
            query_id,
            message: answer.message,
            url: answer.url,
            cache_time: answer.cache_time,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: answers an inline query with these results.
    pub async fn answer_inline_query(
        &self,
        query_id: i64,
        results: Vec<InlineArticle>,
        answer: InlineAnswer,
    ) -> Result<(), Error> {
        let mut raw = Vec::with_capacity(results.len());
        for result in results {
            let entities = self.input_entities(&result.message.entities).await?;
            raw.push(result.into_raw(entities));
        }
        let request = functions::messages::SetInlineBotResults {
            gallery: answer.gallery,
            private: answer.personal,
            query_id,
            results: raw,
            cache_time: answer.cache_time,
            next_offset: answer.next_offset,
            switch_pm: answer
                .switch_pm
                .map(|(text, start_param)| types::InlineBotSwitchPM { text, start_param }.into()),
            switch_webview: None,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: edits a message that was sent through it inline. Such a
    /// message lives on the data centre that its id names, where the
    /// request goes.
    pub async fn edit_inline_message(
        &self,
        id: &enums::InputBotInlineMessageID,
        message: impl Into<InputMessage>,
    ) -> Result<(), Error> {
        let message = self.with_defaults(message.into());
        let dc_id = inline_dc(id);
        let request = functions::messages::EditInlineBotMessage {
            no_webpage: message.no_webpage,
            invert_media: message.invert_media,
            id: id.clone(),
            message: Some(message.text.clone()),
            media: message.media.clone(),
            reply_markup: message.reply_markup.clone(),
            entities: Some(self.input_entities(&message.entities).await?.unwrap_or_default()),
            rich_message: message.rich.clone(),
        };
        self.invoke_in_dc(dc_id, &request).await?;
        Ok(())
    }

    /// From a bot: changes only the buttons of a message sent through it
    /// inline, keeping its text; `None` takes them away.
    pub async fn edit_inline_reply_markup(
        &self,
        id: &enums::InputBotInlineMessageID,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<(), Error> {
        self.edit_inline_only(id, None, reply_markup).await
    }

    /// From a bot: changes only the media of a message sent through it
    /// inline, keeping its caption, with the buttons given.
    pub async fn edit_inline_media(
        &self,
        id: &enums::InputBotInlineMessageID,
        media: impl Into<enums::InputMedia>,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<(), Error> {
        self.edit_inline_only(id, Some(media.into()), reply_markup).await
    }

    async fn edit_inline_only(
        &self,
        id: &enums::InputBotInlineMessageID,
        media: Option<enums::InputMedia>,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<(), Error> {
        let request = functions::messages::EditInlineBotMessage {
            no_webpage: false,
            invert_media: false,
            id: id.clone(),
            message: None,
            media,
            reply_markup,
            entities: None,
            rich_message: None,
        };
        self.invoke_in_dc(inline_dc(id), &request).await?;
        Ok(())
    }

    /// From a bot: answers the last check before a payment: `None` lets
    /// it go ahead, an error message stops it.
    pub async fn answer_pre_checkout_query(&self, query_id: i64, error: Option<&str>) -> Result<(), Error> {
        let request = functions::messages::SetBotPrecheckoutResults {
            success: error.is_none(),
            query_id,
            error: error.map(str::to_owned),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: its commands, as `(command, description)`, for a scope
    /// and a language (two letters), or for every language with "".
    pub async fn set_bot_commands(
        &self,
        commands: &[(&str, &str)],
        scope: CommandScope,
        lang_code: &str,
    ) -> Result<(), Error> {
        let request = functions::bots::SetBotCommands {
            scope: self.command_scope(scope).await?,
            lang_code: lang_code.to_owned(),
            commands: commands
                .iter()
                .map(|(command, description)| {
                    types::BotCommand {
                        ephemeral: false,
                        command: command.trim_start_matches('/').to_owned(),
                        description: (*description).to_owned(),
                    }
                    .into()
                })
                .collect(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: its commands for a scope and language.
    pub async fn bot_commands(&self, scope: CommandScope, lang_code: &str) -> Result<Vec<(String, String)>, Error> {
        let request = functions::bots::GetBotCommands {
            scope: self.command_scope(scope).await?,
            lang_code: lang_code.to_owned(),
        };
        Ok(self
            .invoke(&request)
            .await?
            .into_iter()
            .map(|enums::BotCommand::BotCommand(command)| (command.command, command.description))
            .collect())
    }

    /// From a bot: takes its commands for a scope and language away.
    pub async fn delete_bot_commands(&self, scope: CommandScope, lang_code: &str) -> Result<(), Error> {
        let request = functions::bots::ResetBotCommands {
            scope: self.command_scope(scope).await?,
            lang_code: lang_code.to_owned(),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// From a bot: its name, its short "about" text in its profile, and
    /// the description shown in an empty chat with it, for a language or
    /// for every language with "". `None` leaves one as it is.
    pub async fn set_bot_info(
        &self,
        lang_code: &str,
        name: Option<&str>,
        about: Option<&str>,
        description: Option<&str>,
    ) -> Result<(), Error> {
        self.update_bot_info(None, lang_code, name, about, description).await
    }

    /// The same, from a user, for a bot it owns.
    pub async fn set_owned_bot_info(
        &self,
        bot: PeerId,
        lang_code: &str,
        name: Option<&str>,
        about: Option<&str>,
        description: Option<&str>,
    ) -> Result<(), Error> {
        self.update_bot_info(Some(bot), lang_code, name, about, description)
            .await
    }

    async fn update_bot_info(
        &self,
        bot: Option<PeerId>,
        lang_code: &str,
        name: Option<&str>,
        about: Option<&str>,
        description: Option<&str>,
    ) -> Result<(), Error> {
        let bot = match bot {
            Some(bot) => Some(self.input_user(bot).await?),
            None => None,
        };
        let request = functions::bots::SetBotInfo {
            bot,
            lang_code: lang_code.to_owned(),
            name: name.map(str::to_owned),
            about: about.map(str::to_owned),
            description: description.map(str::to_owned),
        };
        self.invoke(&request).await.map(drop)
    }

    /// A bot's name, "about" text and description for a language, or for
    /// every language with "": this bot's own, or with `bot`, one this
    /// user owns.
    pub async fn bot_info(&self, bot: Option<PeerId>, lang_code: &str) -> Result<BotInfo, Error> {
        let bot = match bot {
            Some(bot) => Some(self.input_user(bot).await?),
            None => None,
        };
        let request = functions::bots::GetBotInfo {
            bot,
            lang_code: lang_code.to_owned(),
        };
        let enums::bots::BotInfo::BotInfo(info) = self.invoke(&request).await?;
        Ok(BotInfo {
            name: info.name,
            about: info.about,
            description: info.description,
        })
    }

    /// The bots this user owns.
    pub async fn owned_bots(&self) -> Result<Vec<enums::User>, Error> {
        self.invoke(&functions::bots::GetAdminedBots {}).await
    }
}

/// A bot's texts for one language. See [`Client::bot_info`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotInfo {
    pub name: String,
    /// The short text in its profile.
    pub about: String,
    /// What an empty chat with it shows.
    pub description: String,
}

/// The data centre that holds a message sent inline.
pub(super) fn inline_dc(id: &enums::InputBotInlineMessageID) -> i32 {
    match id {
        enums::InputBotInlineMessageID::InputBotInlineMessageID(id) => id.dc_id,
        enums::InputBotInlineMessageID::InputBotInlineMessageID64(id) => id.dc_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn articles_send_text_and_photos_send_media() {
        let enums::InputBotInlineResult::InputBotInlineResult(article) =
            InlineArticle::article("1", "Hello", "hi there")
                .description("says hi")
                .into_raw(None)
        else {
            panic!("not a plain result")
        };
        assert_eq!(
            (article.r#type.as_str(), article.title.as_deref()),
            ("article", Some("Hello"))
        );
        assert!(matches!(article.send_message, enums::InputBotInlineMessage::Text(_)));

        let enums::InputBotInlineResult::InputBotInlineResult(photo) =
            InlineArticle::photo_url("2", "https://x.org/a.jpg", "caption").into_raw(None)
        else {
            panic!("not a plain result")
        };
        assert!(matches!(photo.send_message, enums::InputBotInlineMessage::MediaAuto(_)));
        let Some(enums::InputWebDocument::InputWebDocument(content)) = photo.content else {
            panic!("no content")
        };
        assert_eq!(
            (content.url.as_str(), content.mime_type.as_str()),
            ("https://x.org/a.jpg", "image/jpeg")
        );

        let enums::InputBotInlineResult::InputBotInlineResult(rich) =
            InlineArticle::article("3", "Rich", InputMessage::default().rich_markdown("# Hi")).into_raw(None)
        else {
            panic!("not a plain result")
        };
        let enums::InputBotInlineMessage::RichMessage(rich) = rich.send_message else {
            panic!("not a rich message")
        };
        assert!(matches!(
            rich.rich_message,
            enums::InputRichMessage::Markdown(ref text) if text.markdown == "# Hi"
        ));
    }
}
