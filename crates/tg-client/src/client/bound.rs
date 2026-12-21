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

    /// Changes the caption of the message's media; the same as its text.
    pub async fn edit_caption(&self, client: &Client, caption: impl Into<String>) -> Result<Message, Error> {
        self.edit_text(client, caption).await
    }

    /// Changes only the message's buttons; `None` takes them away.
    pub async fn edit_reply_markup(
        &self,
        client: &Client,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<Message, Error> {
        client
            .edit_message_reply_markup(self.chat_or_error()?, self.id(), reply_markup)
            .await
    }

    /// Changes only the message's media, keeping its caption, with the
    /// buttons given.
    pub async fn edit_media(
        &self,
        client: &Client,
        media: impl Into<enums::InputMedia>,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<Message, Error> {
        client
            .edit_message_media(self.chat_or_error()?, self.id(), media, reply_markup)
            .await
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

    /// The story as a new one to post: its media, caption and entities,
    /// seen by everyone unless changed. `None` for a story whose media
    /// didn't come.
    pub fn to_new_story(&self) -> Option<super::NewStory> {
        let media = super::messages::input_media(self.media.as_ref()?)?;
        let mut story = super::NewStory::media(media);
        story.caption = self.caption.clone();
        story.entities = self.entities.clone();
        Some(story)
    }

    /// Posts the story again as a new one of `to`'s, this account's or a
    /// channel's, as Kurigram's `copy`; [`to_new_story`](Self::to_new_story)
    /// to change it first.
    pub async fn copy(&self, client: &Client, to: PeerId) -> Result<super::Story, Error> {
        let story = self
            .to_new_story()
            .ok_or(Error::Unexpected("the story's media didn't come"))?;
        client.send_story(to, story).await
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

/// Kurigram's bound methods on received gifts, each a request of
/// [`Client`] for the gift's [reference](super::SavedGift::reference).
impl super::SavedGift {
    fn reference_or_error(&self) -> Result<&super::GiftRef, Error> {
        self.reference
            .as_ref()
            .ok_or(Error::Unexpected("the gift carries no reference to it"))
    }

    /// Shows the gift on its owner's profile.
    pub async fn show(&self, client: &Client) -> Result<(), Error> {
        client.show_gift(self.reference_or_error()?, true).await
    }

    /// Hides the gift from its owner's profile.
    pub async fn hide(&self, client: &Client) -> Result<(), Error> {
        client.show_gift(self.reference_or_error()?, false).await
    }

    /// Turns the gift into Stars.
    pub async fn convert(&self, client: &Client) -> Result<(), Error> {
        client.convert_gift(self.reference_or_error()?).await
    }

    /// Makes the gift unique, as [`Client::upgrade_gift`] does.
    pub async fn upgrade(
        &self,
        client: &Client,
        keep_original_details: bool,
        pay: bool,
    ) -> Result<enums::Updates, Error> {
        client
            .upgrade_gift(self.reference_or_error()?, keep_original_details, pay)
            .await
    }

    /// Gives the unique gift to someone else, as [`Client::transfer_gift`] does.
    pub async fn transfer(&self, client: &Client, to: PeerId, pay: bool) -> Result<enums::Updates, Error> {
        client.transfer_gift(self.reference_or_error()?, to, pay).await
    }

    /// Puts the unique gift up for resale at a price, or with `None`, takes
    /// it off.
    pub async fn set_price(&self, client: &Client, price: Option<super::StarsAmount>) -> Result<(), Error> {
        client.set_gift_price(self.reference_or_error()?, price).await
    }
}

/// Kurigram's bound methods on folders, each one changing the folder and
/// [saving](Client::save_folder) it.
impl super::Folder {
    /// Saves the folder as it is now.
    pub async fn save(&self, client: &Client) -> Result<(), Error> {
        client.save_folder(self).await
    }

    pub async fn delete(&self, client: &Client) -> Result<(), Error> {
        client.delete_folder(self.id).await
    }

    /// Adds a chat to the folder, out of those kept out of it. A pinned
    /// chat is in it already.
    pub async fn include_chat(&mut self, client: &Client, chat: PeerId) -> Result<(), Error> {
        self.excluded.retain(|excluded| *excluded != chat);
        if !self.included.contains(&chat) && !self.pinned.contains(&chat) {
            self.included.push(chat);
        }
        self.save(client).await
    }

    /// Keeps a chat out of the folder, even if its kind is in it.
    pub async fn exclude_chat(&mut self, client: &Client, chat: PeerId) -> Result<(), Error> {
        self.included.retain(|included| *included != chat);
        self.pinned.retain(|pinned| *pinned != chat);
        if !self.excluded.contains(&chat) {
            self.excluded.push(chat);
        }
        self.save(client).await
    }

    /// Pins a chat at the folder's top, after those pinned already, which
    /// puts it in the folder.
    pub async fn pin_chat(&mut self, client: &Client, chat: PeerId) -> Result<(), Error> {
        self.excluded.retain(|excluded| *excluded != chat);
        self.included.retain(|included| *included != chat);
        if !self.pinned.contains(&chat) {
            self.pinned.push(chat);
        }
        self.save(client).await
    }

    /// Takes a chat out of the folder's own lists: neither in it by name,
    /// nor pinned, nor kept out.
    pub async fn remove_chat(&mut self, client: &Client, chat: PeerId) -> Result<(), Error> {
        self.included.retain(|included| *included != chat);
        self.pinned.retain(|pinned| *pinned != chat);
        self.excluded.retain(|excluded| *excluded != chat);
        self.save(client).await
    }

    /// Sets the color of the folder's tag, from 0 to 6, or none.
    pub async fn update_color(&mut self, client: &Client, color: Option<i32>) -> Result<(), Error> {
        self.color = color;
        self.save(client).await
    }

    /// Makes a link that shares the folder with some of its chats, as
    /// [`Client::create_folder_link`] does. The folder becomes the shared
    /// one that comes back.
    pub async fn create_invite_link(
        &mut self,
        client: &Client,
        title: &str,
        chats: &[PeerId],
    ) -> Result<super::FolderLink, Error> {
        let (folder, link) = client.create_folder_link(self.id, title, chats).await?;
        *self = folder;
        Ok(link)
    }
}

/// Kurigram's bound methods on users and chats. The ones about a user
/// (`block`, `common_chats`) and about a group or channel (`ban_member`,
/// `set_title`, `join`) answer with the server's error when the peer is
/// the wrong kind, as the requests they make do.
impl crate::peers::CachedPeer {
    /// Moves the chat to the archive.
    pub async fn archive(&self, client: &Client) -> Result<(), Error> {
        client.archive_chats(&[self.id], true).await
    }

    /// Moves the chat out of the archive.
    pub async fn unarchive(&self, client: &Client) -> Result<(), Error> {
        client.archive_chats(&[self.id], false).await
    }

    pub async fn block(&self, client: &Client) -> Result<(), Error> {
        client.block(self.id).await
    }

    pub async fn unblock(&self, client: &Client) -> Result<(), Error> {
        client.unblock(self.id).await
    }

    /// The groups and channels that the account and this user are both in.
    pub async fn common_chats(&self, client: &Client) -> Result<Vec<crate::peers::CachedPeer>, Error> {
        client.common_chats(self.id).await
    }

    pub async fn set_title(&self, client: &Client, title: &str) -> Result<(), Error> {
        client.set_chat_title(self.id, title).await
    }

    pub async fn set_description(&self, client: &Client, description: &str) -> Result<(), Error> {
        client.set_chat_about(self.id, description).await
    }

    /// Sets the group's or channel's photo from an uploaded file, or removes
    /// it with `None`.
    pub async fn set_photo(&self, client: &Client, photo: Option<enums::InputFile>) -> Result<(), Error> {
        client.set_chat_photo(self.id, photo).await
    }

    /// Makes new messages delete themselves after `seconds`, or stop doing
    /// so with 0.
    pub async fn set_ttl(&self, client: &Client, seconds: i32) -> Result<(), Error> {
        client.set_chat_ttl(self.id, seconds).await
    }

    pub async fn ban_member(&self, client: &Client, member: PeerId, until_date: Option<i32>) -> Result<(), Error> {
        client.ban_member(self.id, member, until_date).await
    }

    pub async fn unban_member(&self, client: &Client, member: PeerId) -> Result<(), Error> {
        client.unban_member(self.id, member).await
    }

    pub async fn restrict_member(
        &self,
        client: &Client,
        member: PeerId,
        permissions: super::Permissions,
        until_date: Option<i32>,
    ) -> Result<(), Error> {
        client.restrict_member(self.id, member, permissions, until_date).await
    }

    pub async fn promote_member(
        &self,
        client: &Client,
        member: PeerId,
        rights: super::AdminRights,
        rank: Option<&str>,
    ) -> Result<(), Error> {
        client.promote_member(self.id, member, rights, rank).await
    }

    /// Joins the group or channel.
    pub async fn join(&self, client: &Client) -> Result<crate::peers::CachedPeer, Error> {
        client.join_channel(self.id).await
    }

    pub async fn leave(&self, client: &Client) -> Result<(), Error> {
        client.leave_chat(self.id).await
    }

    /// The chat's primary invite link, made anew.
    pub async fn export_invite_link(&self, client: &Client) -> Result<String, Error> {
        client.export_invite_link(self.id, true).await
    }

    pub async fn get_member(&self, client: &Client, member: PeerId) -> Result<Option<super::Member>, Error> {
        client.get_member(self.id, member).await
    }

    pub fn get_members(&self, client: &Client) -> super::MemberIter {
        client.members(self.id)
    }

    /// Adds users to the group or channel, answering with those who could
    /// not be added.
    pub async fn add_members(&self, client: &Client, users: &[PeerId]) -> Result<Vec<PeerId>, Error> {
        client.add_members(self.id, users).await
    }

    /// Marks the chat as unread by hand, or no longer so.
    pub async fn mark_unread(&self, client: &Client, unread: bool) -> Result<(), Error> {
        client.mark_chat_unread(self.id, unread).await
    }

    /// Stops or lets messages be forwarded and saved from the chat.
    pub async fn set_protected_content(&self, client: &Client, protected: bool) -> Result<(), Error> {
        client.set_protected_content(self.id, protected).await
    }

    pub async fn unpin_all_messages(&self, client: &Client) -> Result<(), Error> {
        client.unpin_all_messages(self.id, None).await
    }

    /// Mutes the chat for good, or until a Unix time.
    pub async fn mute(&self, client: &Client, until: Option<i32>) -> Result<(), Error> {
        client.mute_chat(self.id, until).await
    }

    pub async fn unmute(&self, client: &Client) -> Result<(), Error> {
        client.unmute_chat(self.id).await
    }
}

/// Kurigram's bound methods on gifts: those sold for Stars, and unique
/// ones, which can also be worn, bought on resale and offered for.
impl super::Gift {
    fn unique_or_error(&self) -> Result<&super::UniqueGift, Error> {
        self.unique
            .as_ref()
            .ok_or(Error::Unexpected("only a unique gift can do that"))
    }

    /// Buys the gift for a user or channel with this account's Stars.
    pub async fn send(
        &self,
        client: &Client,
        to: PeerId,
        options: super::GiftOptions,
    ) -> Result<enums::Updates, Error> {
        client.send_gift(to, self.id, options).await
    }

    /// Buys a unique gift on resale, for this account or as a gift, in
    /// Stars or with `ton` in TON.
    pub async fn buy(&self, client: &Client, to: PeerId, ton: bool) -> Result<enums::Updates, Error> {
        client.buy_resale_gift(&self.unique_or_error()?.slug, to, ton).await
    }

    /// Wears a unique gift as this account's emoji status, until `until` or
    /// for good.
    pub async fn wear(&self, client: &Client, until: Option<i32>) -> Result<(), Error> {
        let unique = self.unique_or_error()?;
        let status = super::EmojiStatus::Collectible {
            collectible_id: self.id,
            document_id: 0,
            title: self.title.clone().unwrap_or_default(),
            slug: unique.slug.clone(),
            until,
        };
        client.set_emoji_status(Some(&status)).await
    }

    /// The auction it is sold at, and this account's bid, for a gift sold
    /// at auction.
    pub async fn auction_state(&self, client: &Client) -> Result<super::GiftAuction, Error> {
        let slug = self
            .auction_slug
            .clone()
            .ok_or(Error::Unexpected("the gift is not sold at auction"))?;
        client.gift_auction(super::AuctionRef::Slug(slug), 0).await
    }

    /// Offers to buy a unique gift from its owner, for a price that stands
    /// for `duration` seconds.
    pub async fn send_purchase_offer(
        &self,
        client: &Client,
        price: super::StarsAmount,
        duration: i32,
        paid_stars: Option<i64>,
    ) -> Result<enums::Updates, Error> {
        let unique = self.unique_or_error()?;
        let owner = unique.owner.ok_or(Error::Unexpected("the gift's owner is hidden"))?;
        client
            .offer_to_buy_gift(owner, &unique.slug, price, duration, paid_stars)
            .await
    }
}

impl super::SavedGif {
    /// Saves the GIF, as Kurigram's `add_to_gifs`, or takes it away.
    pub async fn save(&self, client: &Client, save: bool) -> Result<(), Error> {
        client.save_gif(self.input_document(), save).await
    }
}

impl crate::dispatcher::CallbackQuery {
    /// Answers with a notice that shows at the top of the chat.
    pub async fn answer_text(&self, client: &Client, text: impl Into<String>) -> Result<(), Error> {
        self.answer(client, CallbackAnswer::text(text)).await
    }

    /// Edits the text of the message whose button was pressed.
    pub async fn edit_message_text(&self, client: &Client, text: impl Into<String>) -> Result<(), Error> {
        self.edit_message(client, InputMessage::text(text)).await
    }

    /// Changes the caption of the message whose button was pressed.
    pub async fn edit_message_caption(&self, client: &Client, caption: impl Into<String>) -> Result<(), Error> {
        self.edit_message_text(client, caption).await
    }

    /// Changes only the buttons of the message whose button was pressed;
    /// `None` takes them away.
    pub async fn edit_message_reply_markup(
        &self,
        client: &Client,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<(), Error> {
        match (&self.inline_message_id, self.chat, self.message_id) {
            (Some(id), _, _) => client.edit_inline_reply_markup(id, reply_markup).await,
            (None, Some(chat), Some(id)) => client.edit_message_reply_markup(chat, id, reply_markup).await.map(drop),
            _ => Err(Error::Unexpected("the query names no message")),
        }
    }

    /// Changes only the media of the message whose button was pressed,
    /// keeping its caption, with the buttons given.
    pub async fn edit_message_media(
        &self,
        client: &Client,
        media: impl Into<enums::InputMedia>,
        reply_markup: Option<enums::ReplyMarkup>,
    ) -> Result<(), Error> {
        let media = media.into();
        match (&self.inline_message_id, self.chat, self.message_id) {
            (Some(id), _, _) => client.edit_inline_media(id, media, reply_markup).await,
            (None, Some(chat), Some(id)) => client.edit_message_media(chat, id, media, reply_markup).await.map(drop),
            _ => Err(Error::Unexpected("the query names no message")),
        }
    }
}
