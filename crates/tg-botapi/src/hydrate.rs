//! Methods on the Bot API's objects, as grammY's hydrate plugin gives
//! them: a message replies to itself, edits and deletes itself, a button
//! press answers itself, a join request is approved from itself. Each one
//! is the request that [`Bot`] would make, for the object's chat, message
//! or query, with its optional parameters still to set before it is
//! awaited:
//!
//! ```no_run
//! # async fn example(bot: tg_botapi::Bot, message: tg_botapi::types::Message) -> Result<(), tg_botapi::Error> {
//! use tg_botapi::ParseMode;
//!
//! message.reply_text(&bot, "<b>Got it</b>").parse_mode(ParseMode::Html).await?;
//! message.react(&bot, "👍").await?;
//! # Ok(())
//! # }
//! ```
//!
//! Messages of a [business account](crate::types::BusinessConnection)
//! are answered, edited and pinned through its connection, and messages in
//! a forum topic or a channel's direct messages topic are answered in it.

use crate::bot::Request;
use crate::methods::*;
use crate::types::*;
use crate::{ApiError, Bot, Error};

/// Sets an optional parameter when there is a value for it.
fn with<R, V>(request: R, value: Option<V>, set: impl FnOnce(R, V) -> R) -> R {
    match value {
        Some(value) => set(request, value),
        None => request,
    }
}

impl Message {
    fn business(&self) -> Option<String> {
        self.business_connection_id.clone()
    }

    /// Sends a text in the message's chat, in its topic if it is in one.
    pub fn answer(&self, bot: &Bot, text: impl Into<String>) -> Request<SendMessage> {
        let request = bot.send_message(self.chat.id, text);
        let request = with(request, self.business(), |r, v| r.business_connection_id(v));
        let thread = self.message_thread_id.filter(|_| self.is_topic_message);
        let request = with(request, thread, |r, v| r.message_thread_id(v));
        with(
            request,
            self.direct_messages_topic.as_ref().map(|topic| topic.topic_id),
            |r, v| r.direct_messages_topic_id(v),
        )
    }

    /// Sends a text in reply to the message, as [`answer`](Self::answer) does.
    pub fn reply_text(&self, bot: &Bot, text: impl Into<String>) -> Request<SendMessage> {
        self.answer(bot, text).reply_parameters(self.reply())
    }

    /// Changes the message's text.
    pub fn edit_text(&self, bot: &Bot, text: impl Into<String>) -> Request<EditMessageText> {
        let request = bot
            .edit_message_text(text)
            .chat_id(self.chat.id)
            .message_id(self.message_id);
        with(request, self.business(), |r, v| r.business_connection_id(v))
    }

    /// Changes the message's caption.
    pub fn edit_caption(&self, bot: &Bot, caption: impl Into<String>) -> Request<EditMessageCaption> {
        let request = bot
            .edit_message_caption()
            .chat_id(self.chat.id)
            .message_id(self.message_id)
            .caption(caption);
        with(request, self.business(), |r, v| r.business_connection_id(v))
    }

    /// Changes the message's buttons; `None` takes them away.
    pub fn edit_reply_markup(
        &self,
        bot: &Bot,
        markup: Option<InlineKeyboardMarkup>,
    ) -> Request<EditMessageReplyMarkup> {
        let request = bot
            .edit_message_reply_markup()
            .chat_id(self.chat.id)
            .message_id(self.message_id);
        let request = with(request, self.business(), |r, v| r.business_connection_id(v));
        with(request, markup, |r, v| r.reply_markup(v))
    }

    pub fn delete(&self, bot: &Bot) -> Request<DeleteMessage> {
        bot.delete_message(self.chat.id, self.message_id)
    }

    /// Forwards the message to a chat.
    pub fn forward_to(&self, bot: &Bot, chat: impl Into<ChatId>) -> Request<ForwardMessage> {
        bot.forward_message(chat, self.chat.id, self.message_id)
    }

    /// Copies the message to a chat, without a link to the original.
    pub fn copy_to(&self, bot: &Bot, chat: impl Into<ChatId>) -> Request<CopyMessage> {
        bot.copy_message(chat, self.chat.id, self.message_id)
    }

    pub fn pin(&self, bot: &Bot) -> Request<PinChatMessage> {
        let request = bot.pin_chat_message(self.chat.id, self.message_id);
        with(request, self.business(), |r, v| r.business_connection_id(v))
    }

    pub fn unpin(&self, bot: &Bot) -> Request<UnpinChatMessage> {
        let request = bot.unpin_chat_message(self.chat.id).message_id(self.message_id);
        with(request, self.business(), |r, v| r.business_connection_id(v))
    }

    /// Reacts with an emoji; an empty one takes the bot's reaction away.
    pub fn react(&self, bot: &Bot, emoji: &str) -> Request<SetMessageReaction> {
        let reactions = if emoji.is_empty() {
            Vec::new()
        } else {
            vec![ReactionType::Emoji(ReactionTypeEmoji::new(emoji))]
        };
        bot.set_message_reaction(self.chat.id, self.message_id)
            .reaction(reactions)
    }
}

impl Message {
    /// The `file_id` of the message's photo (its largest size), animation,
    /// audio, file, video, round video, voice note or sticker.
    pub fn file_id(&self) -> Option<&str> {
        let id = self
            .photo
            .iter()
            .max_by_key(|size| size.width * size.height)
            .map(|size| &size.file_id)
            .or(self.animation.as_ref().map(|file| &file.file_id))
            .or(self.audio.as_ref().map(|file| &file.file_id))
            .or(self.document.as_ref().map(|file| &file.file_id))
            .or(self.video.as_ref().map(|file| &file.file_id))
            .or(self.video_note.as_ref().map(|file| &file.file_id))
            .or(self.voice.as_ref().map(|file| &file.file_id))
            .or(self.sticker.as_ref().map(|file| &file.file_id))?;
        Some(id)
    }

    /// Downloads the message's [file](Self::file_id).
    pub async fn download(&self, bot: &Bot) -> Result<bytes::Bytes, Error> {
        bot.download_file(self.file_or_error()?).await
    }

    /// Downloads the message's [file](Self::file_id) to disk. See
    /// [`Bot::download_to`].
    pub async fn download_to(&self, bot: &Bot, destination: impl AsRef<std::path::Path>) -> Result<u64, Error> {
        bot.download_file_to(self.file_or_error()?, destination).await
    }

    fn file_or_error(&self) -> Result<&str, Error> {
        self.file_id().ok_or_else(|| {
            Error::Api(ApiError {
                code: 400,
                description: "the message has no file".into(),
                retry_after: None,
                migrate_to_chat_id: None,
            })
        })
    }
}

impl CallbackQuery {
    /// Answers the press; every press needs an answer, if only an empty one.
    pub fn answer(&self, bot: &Bot) -> Request<AnswerCallbackQuery> {
        bot.answer_callback_query(self.id.clone())
    }

    /// Answers the press with a notification at the top of the chat.
    pub fn answer_text(&self, bot: &Bot, text: impl Into<String>) -> Request<AnswerCallbackQuery> {
        self.answer(bot).text(text)
    }

    /// Changes the text of the message whose button was pressed, sent by
    /// the bot or inline.
    pub fn edit_text(&self, bot: &Bot, text: impl Into<String>) -> Request<EditMessageText> {
        let request = bot.edit_message_text(text);
        match (&self.inline_message_id, self.message.as_deref()) {
            (Some(id), _) => request.inline_message_id(id.clone()),
            (None, Some(message)) => {
                let request = request.chat_id(message.chat().id).message_id(message.message_id());
                with(request, business_of(message), |r, v| r.business_connection_id(v))
            }
            // The Bot API will say that the message is missing.
            (None, None) => request,
        }
    }

    /// Changes the buttons of the message whose button was pressed; `None`
    /// takes them away.
    pub fn edit_reply_markup(
        &self,
        bot: &Bot,
        markup: Option<InlineKeyboardMarkup>,
    ) -> Request<EditMessageReplyMarkup> {
        let request = bot.edit_message_reply_markup();
        let request = match (&self.inline_message_id, self.message.as_deref()) {
            (Some(id), _) => request.inline_message_id(id.clone()),
            (None, Some(message)) => {
                let request = request.chat_id(message.chat().id).message_id(message.message_id());
                with(request, business_of(message), |r, v| r.business_connection_id(v))
            }
            (None, None) => request,
        };
        with(request, markup, |r, v| r.reply_markup(v))
    }
}

fn business_of(message: &MaybeInaccessibleMessage) -> Option<String> {
    match message {
        MaybeInaccessibleMessage::Message(message) => message.business_connection_id.clone(),
        MaybeInaccessibleMessage::InaccessibleMessage(_) => None,
    }
}

impl InlineQuery {
    pub fn answer(&self, bot: &Bot, results: Vec<InlineQueryResult>) -> Request<AnswerInlineQuery> {
        bot.answer_inline_query(self.id.clone(), results)
    }
}

impl PreCheckoutQuery {
    /// Says that the order can go ahead.
    pub fn accept(&self, bot: &Bot) -> Request<AnswerPreCheckoutQuery> {
        bot.answer_pre_checkout_query(self.id.clone(), true)
    }

    /// Says that it can't, and why, for the user to read.
    pub fn reject(&self, bot: &Bot, reason: impl Into<String>) -> Request<AnswerPreCheckoutQuery> {
        bot.answer_pre_checkout_query(self.id.clone(), false)
            .error_message(reason)
    }
}

impl ShippingQuery {
    /// Offers ways to ship to the address.
    pub fn accept(&self, bot: &Bot, options: Vec<ShippingOption>) -> Request<AnswerShippingQuery> {
        bot.answer_shipping_query(self.id.clone(), true)
            .shipping_options(options)
    }

    /// Says that nothing ships there, and why.
    pub fn reject(&self, bot: &Bot, reason: impl Into<String>) -> Request<AnswerShippingQuery> {
        bot.answer_shipping_query(self.id.clone(), false).error_message(reason)
    }
}

impl ChatJoinRequest {
    pub fn approve(&self, bot: &Bot) -> Request<ApproveChatJoinRequest> {
        bot.approve_chat_join_request(self.chat.id, self.from.id)
    }

    pub fn decline(&self, bot: &Bot) -> Request<DeclineChatJoinRequest> {
        bot.decline_chat_join_request(self.chat.id, self.from.id)
    }
}
