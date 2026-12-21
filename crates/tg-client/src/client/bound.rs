//! Kurigram's bound methods on messages: what a message can do through a
//! client, as `message.reply_text(&client, "Hi")`, each one a request of
//! [`Client`] for the message's chat and id.

use std::path::Path;

use tg_tl::enums;

use super::ai_tools::Formatted;
use super::bots::{CallbackAnswer, InlineResult};
use super::message_tools::MessageViews;
use super::messages::InputMessage;
use super::polls::{PollResults, Reaction};
use super::{Client, Message};
use crate::peers::PeerId;
use crate::Error;

impl Message {
    fn chat_or_error(&self) -> Result<PeerId, Error> {
        self.chat()
            .ok_or(Error::Unexpected("the message doesn't say which chat it is in"))
    }

    /// Sends a message in reply to this one, in its chat.
    pub async fn reply(&self, client: &Client, message: impl Into<InputMessage>) -> Result<Message, Error> {
        let chat = self.chat_or_error()?;
        client.send_message(chat, message.into().reply_to(self.id())).await
    }

    /// Sends a message in the message's chat, not as a reply: Kurigram's
    /// `answer`.
    pub async fn answer(&self, client: &Client, message: impl Into<InputMessage>) -> Result<Message, Error> {
        client.send_message(self.chat_or_error()?, message).await
    }

    /// Sends an inline bot's result in the message's chat.
    pub async fn answer_inline_result(&self, client: &Client, result: &InlineResult) -> Result<Message, Error> {
        client.send_inline_result(self.chat_or_error()?, result).await
    }

    /// Shows an action, such as typing, in the message's chat.
    pub async fn send_action(&self, client: &Client, action: enums::SendMessageAction) -> Result<(), Error> {
        client.send_chat_action(self.chat_or_error()?, action).await
    }

    /// Sends a text in reply to this message.
    pub async fn reply_text(&self, client: &Client, text: impl Into<String>) -> Result<Message, Error> {
        self.reply(client, InputMessage::text(text)).await
    }

    /// Changes the message, as [`Client::edit_message`] does. Returns it
    /// as it now is.
    pub async fn edit(&self, client: &Client, message: impl Into<InputMessage>) -> Result<Message, Error> {
        client.edit_message(self.chat_or_error()?, self.id(), message).await
    }

    /// Changes the message's text.
    pub async fn edit_text(&self, client: &Client, text: impl Into<String>) -> Result<Message, Error> {
        self.edit(client, InputMessage::text(text)).await
    }

    /// Deletes the message, for everyone with `revoke`. Says whether it was
    /// deleted.
    pub async fn delete(&self, client: &Client, revoke: bool) -> Result<bool, Error> {
        let deleted = client
            .delete_messages(self.chat_or_error()?, &[self.id()], revoke)
            .await?;
        Ok(deleted > 0)
    }

    /// Forwards the message to a chat.
    pub async fn forward(&self, client: &Client, to: PeerId) -> Result<Option<Message>, Error> {
        let from = self.chat_or_error()?;
        Ok(client.forward_messages(to, from, &[self.id()]).await?.pop().flatten())
    }

    /// Sends a copy of the message to a chat, without saying where it came
    /// from.
    pub async fn copy(&self, client: &Client, to: PeerId) -> Result<Message, Error> {
        client.copy_message(to, self).await
    }

    /// Pins the message in its chat; `silent` tells no one.
    pub async fn pin(&self, client: &Client, silent: bool) -> Result<(), Error> {
        client.pin_message(self.chat_or_error()?, self.id(), silent).await
    }

    pub async fn unpin(&self, client: &Client) -> Result<(), Error> {
        client.unpin_message(self.chat_or_error()?, self.id()).await
    }

    /// Sets this account's reactions to the message; none takes them away.
    pub async fn react(&self, client: &Client, reactions: &[Reaction], big: bool) -> Result<(), Error> {
        client.react(self.chat_or_error()?, self.id(), reactions, big).await
    }

    /// Marks the chat read up to this message.
    pub async fn read(&self, client: &Client) -> Result<(), Error> {
        client.read_history(self.chat_or_error()?, self.id()).await
    }

    /// The messages of the album that this message is in, itself included.
    pub async fn media_group(&self, client: &Client) -> Result<Vec<Message>, Error> {
        client.media_group(self.chat_or_error()?, self.id()).await
    }

    /// Votes in the message's poll. See [`Client::vote`].
    pub async fn vote(&self, client: &Client, answers: &[usize]) -> Result<PollResults, Error> {
        client.vote(self, answers).await
    }

    /// Takes this account's vote in the message's poll back.
    pub async fn retract_vote(&self, client: &Client) -> Result<PollResults, Error> {
        client.vote(self, &[]).await
    }

    /// Counts a view of the message, as an app does when it is shown, and
    /// returns its views, forwards and replies.
    pub async fn view(&self, client: &Client) -> Result<Option<MessageViews>, Error> {
        let mut views = client.message_views(self.chat_or_error()?, &[self.id()], true).await?;
        Ok((!views.is_empty()).then(|| views.swap_remove(0)))
    }

    /// Sums the message up, in `to_lang` or its own language.
    pub async fn summarize(&self, client: &Client, to_lang: Option<&str>) -> Result<Formatted, Error> {
        client
            .summarize_message(self.chat_or_error()?, self.id(), to_lang, None)
            .await
    }

    /// Accepts the offer to buy a gift that this service message carries.
    pub async fn accept_gift_offer(&self, client: &Client) -> Result<enums::Updates, Error> {
        client.accept_gift_offer(self.id()).await
    }

    /// Declines the offer to buy a gift that this service message carries.
    pub async fn decline_gift_offer(&self, client: &Client) -> Result<enums::Updates, Error> {
        client.decline_gift_offer(self.id()).await
    }

    /// Presses the button with callback data at this row and column under
    /// the message, and returns what the bot answered.
    pub async fn click(&self, client: &Client, row: usize, column: usize) -> Result<CallbackAnswer, Error> {
        let markup = match &self.raw {
            tg_tl::enums::Message::Message(message) => message.reply_markup.as_ref(),
            _ => None,
        };
        let data = markup
            .map(crate::keyboard::callback_data)
            .and_then(|mut rows| rows.get_mut(row)?.get_mut(column)?.1.take())
            .ok_or(Error::Unexpected("no button with callback data there"))?;
        client.press_button(self.chat_or_error()?, self.id(), &data).await
    }

    /// Downloads the message's photo or file into memory; `None` for a
    /// message without one.
    pub async fn download(&self, client: &Client) -> Result<Option<Vec<u8>>, Error> {
        match self.file() {
            Some(location) => client.download_to_vec(&location).await.map(Some),
            None => Ok(None),
        }
    }

    /// Downloads the message's photo or file to a path, returning its size;
    /// `None` for a message without one.
    pub async fn download_to(&self, client: &Client, path: impl AsRef<Path>) -> Result<Option<u64>, Error> {
        match self.file() {
            Some(location) => client.download_to_file(&location, path).await.map(Some),
            None => Ok(None),
        }
    }
}

/// Kurigram's bound methods on stories, each a request of [`Client`] for
/// the story's poster and id.
impl super::Story {
    /// Sends a message in reply to the story, in its poster's chat.
    pub async fn reply(&self, client: &Client, message: impl Into<InputMessage>) -> Result<Message, Error> {
        let message = message
            .into()
            .reply_to_story(client.input_peer(self.chat).await?, self.id);
        client.send_message(self.chat, message).await
    }

    /// Sends a text in reply to the story.
    pub async fn reply_text(&self, client: &Client, text: impl Into<String>) -> Result<Message, Error> {
        self.reply(client, InputMessage::text(text)).await
    }

    /// Sends the story to a chat, as a message that shows it.
    pub async fn forward(&self, client: &Client, to: PeerId) -> Result<Message, Error> {
        let media = tg_tl::types::InputMediaStory {
            peer: client.input_peer(self.chat).await?,
            id: self.id,
        };
        client.send_message(to, InputMessage::default().media(media)).await
    }

    /// Changes the story, as [`Client::edit_story`] does.
    pub async fn edit(&self, client: &Client, edit: super::StoryEdit) -> Result<super::Story, Error> {
        client.edit_story(self.chat, self.id, edit).await
    }

    /// Deletes the story. Says whether it was deleted.
    pub async fn delete(&self, client: &Client) -> Result<bool, Error> {
        Ok(client.delete_stories(self.chat, &[self.id]).await?.contains(&self.id))
    }

    /// Keeps the story on the profile after it expires, or not.
    pub async fn pin(&self, client: &Client, pinned: bool) -> Result<(), Error> {
        client.pin_stories(self.chat, &[self.id], pinned).await.map(drop)
    }

    /// Reacts to the story; `None` takes the reaction back.
    pub async fn react(&self, client: &Client, reaction: Option<Reaction>) -> Result<(), Error> {
        client.react_to_story(self.chat, self.id, reaction, true).await
    }

    /// Marks the poster's stories seen up to this one.
    pub async fn read(&self, client: &Client) -> Result<(), Error> {
        client.read_stories(self.chat, self.id).await.map(drop)
    }

    /// Counts a view of the story.
    pub async fn view(&self, client: &Client) -> Result<(), Error> {
        client.view_stories(self.chat, &[self.id]).await
    }

    /// A link to the story.
    pub async fn link(&self, client: &Client) -> Result<String, Error> {
        client.story_link(self.chat, self.id).await
    }

    /// Downloads the story's photo or video into memory; `None` for a
    /// story without it, as a skipped one.
    pub async fn download(&self, client: &Client) -> Result<Option<Vec<u8>>, Error> {
        match self.file() {
            Some(location) => client.download_to_vec(&location).await.map(Some),
            None => Ok(None),
        }
    }

    /// Downloads the story's photo or video to a path, returning its size.
    pub async fn download_to(&self, client: &Client, path: impl AsRef<Path>) -> Result<Option<u64>, Error> {
        match self.file() {
            Some(location) => client.download_to_file(&location, path).await.map(Some),
            None => Ok(None),
        }
    }
}
