//! The tools' account, backed by a signed-in client.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use tg_client::{CachedPeer, Client, InputMessage, Message, PeerId, PeerKind, UserStatus};
use tg_tl::enums;

use crate::{Account, ChatDetails, ChatSummary, ContactInfo, Msg, Person};

/// How many chats are listed to learn the ones named by id that the
/// cache doesn't know yet.
const WARM_UP: usize = 500;

/// An [`Account`] that is a Telegram user account, through a client.
pub struct TelegramAccount {
    client: Client,
    warmed: AtomicBool,
    /// The account's own id, once known.
    me: OnceLock<i64>,
}

impl TelegramAccount {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            warmed: AtomicBool::new(false),
            me: OnceLock::new(),
        }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    /// The chat that the tools' way of naming one names.
    async fn peer(&self, chat: &str) -> Result<PeerId, String> {
        let chat = chat.trim();
        if chat.is_empty() {
            return Err("no chat named".into());
        }
        if ["me", "self", "saved", "saved messages"].contains(&chat.to_lowercase().as_str()) {
            return Ok(PeerId::User(self.me().await?.id));
        }
        if let Ok(id) = chat.parse::<i64>() {
            let peer = PeerId::from_bot_api_id(id).ok_or_else(|| format!("{id} isn't a chat id"))?;
            if self.client.cached_peer(peer).is_none() && !self.warmed.swap(true, Ordering::Relaxed) {
                let mut dialogs = self.client.dialogs().limit(WARM_UP);
                while dialogs.next().await.map_err(text)?.is_some() {}
            }
            if self.client.cached_peer(peer).is_none() {
                return Err(format!(
                    "no chat {id} among this account's chats; find it with list_chats"
                ));
            }
            return Ok(peer);
        }
        let username = chat
            .trim_start_matches("https://")
            .trim_start_matches("t.me/")
            .trim_start_matches('@');
        match self.client.resolve_username(username).await.map_err(text)? {
            Some(peer) => Ok(peer.id),
            None => Err(format!("nobody has the username {username}")),
        }
    }

    /// Learns the account's own id, for telling its messages apart.
    async fn know_me(&self) -> Result<(), String> {
        if self.me.get().is_none() {
            self.me().await?;
        }
        Ok(())
    }

    fn name_of(&self, peer: PeerId) -> Option<String> {
        self.client.cached_peer(peer).map(|peer| peer.name)
    }

    fn msg(&self, message: &Message) -> Msg {
        let chat = message.chat();
        let from = message.sender();
        Msg {
            id: message.id(),
            chat_id: chat.map_or(0, PeerId::bot_api_id),
            chat_title: chat.and_then(|chat| self.name_of(chat)),
            date: i64::from(message.date()),
            from_id: from.map(PeerId::bot_api_id),
            from_name: from.and_then(|from| self.name_of(from)),
            // In Saved Messages the server doesn't mark the account's own
            // messages as outgoing; who sent them says.
            outgoing: message.outgoing() || from.is_some_and(|from| Some(from.bot_api_id()) == self.me.get().copied()),
            text: message.text().to_owned(),
            media: message.media().map(media_kind),
            reply_to: message.reply_to_message_id(),
        }
    }

    async fn collect(&self, mut messages: tg_client::MessageIter, limit: usize) -> Result<Vec<Msg>, String> {
        let mut out = Vec::new();
        while out.len() < limit {
            match messages.next().await.map_err(text)? {
                Some(message) => out.push(self.msg(&message)),
                None => break,
            }
        }
        Ok(out)
    }
}

fn text(error: tg_client::Error) -> String {
    error.to_string()
}

fn kind(peer: &CachedPeer) -> &'static str {
    match peer.kind {
        PeerKind::User => "user",
        PeerKind::Bot => "bot",
        PeerKind::Group => "group",
        PeerKind::Broadcast => "channel",
        PeerKind::Megagroup => "supergroup",
    }
}

/// The kind of a message's media, by its constructor: "Photo", "Document"…
fn media_kind(media: &enums::MessageMedia) -> String {
    let shown = format!("{media:?}");
    shown.split(['(', ' ', '{']).next().unwrap_or("Other").to_owned()
}

fn status(status: &UserStatus) -> String {
    match status {
        UserStatus::Online { .. } => "online".into(),
        UserStatus::Offline { was_online } => format!("last seen {}", crate::time::iso(i64::from(*was_online))),
        UserStatus::Recently => "recently".into(),
        UserStatus::LastWeek => "within a week".into(),
        UserStatus::LastMonth => "within a month".into(),
        _ => "unknown".into(),
    }
}

impl Account for TelegramAccount {
    async fn me(&self) -> Result<Person, String> {
        let me = self.client.get_me().await.map_err(text)?;
        let id = match &me {
            enums::User::User(user) => user.id,
            enums::User::Empty(user) => user.id,
        };
        let _ = self.me.set(id);
        match me {
            enums::User::User(user) => Ok(Person {
                id: user.id,
                name: [user.first_name, user.last_name]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" "),
                username: user.username,
            }),
            enums::User::Empty(user) => Ok(Person {
                id: user.id,
                name: String::new(),
                username: None,
            }),
        }
    }

    async fn chats(&self, limit: usize, archived: bool) -> Result<Vec<ChatSummary>, String> {
        self.know_me().await?;
        let mut dialogs = self.client.dialogs().limit(limit);
        if archived {
            dialogs = dialogs.archived();
        }
        let mut out = Vec::new();
        while let Some(dialog) = dialogs.next().await.map_err(text)? {
            out.push(ChatSummary {
                id: dialog.chat.id.bot_api_id(),
                title: dialog.chat.name.clone(),
                kind: kind(&dialog.chat).into(),
                username: dialog.chat.username.clone(),
                unread: dialog.unread_count(),
                unread_mentions: dialog.unread_mentions_count(),
                // A deleted message leaves an empty one in its place.
                last_message: dialog
                    .last_message
                    .as_ref()
                    .filter(|message| !matches!(message.raw, enums::Message::Empty(_)))
                    .map(|message| self.msg(message)),
            });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    async fn messages(&self, chat: &str, limit: usize, before: Option<i32>) -> Result<Vec<Msg>, String> {
        self.know_me().await?;
        let mut history = self.client.history(self.peer(chat).await?).limit(limit);
        if let Some(before) = before {
            history = history.offset_id(before);
        }
        self.collect(history, limit).await
    }

    async fn search(&self, chat: Option<&str>, query: &str, limit: usize) -> Result<Vec<Msg>, String> {
        self.know_me().await?;
        let found = match chat {
            Some(chat) => self.client.search_messages(self.peer(chat).await?, query),
            None => self.client.search_global(query),
        };
        self.collect(found.limit(limit), limit).await
    }

    async fn chat(&self, chat: &str) -> Result<ChatDetails, String> {
        let info = self.client.get_chat(self.peer(chat).await?).await.map_err(text)?;
        Ok(ChatDetails {
            id: info.chat.id.bot_api_id(),
            title: info.chat.name.clone(),
            kind: kind(&info.chat).into(),
            username: info.chat.username.clone(),
            about: info.about.filter(|about| !about.is_empty()),
            members: info.members_count,
            pinned_message_id: info.pinned_message_id,
        })
    }

    async fn contacts(&self) -> Result<Vec<ContactInfo>, String> {
        let contacts = self.client.contacts().await.map_err(text)?;
        Ok(contacts
            .into_iter()
            .map(|contact| ContactInfo {
                person: Person {
                    id: contact.user.id.bot_api_id(),
                    name: contact.user.name.clone(),
                    username: contact.user.username.clone(),
                },
                mutual: contact.mutual,
                status: status(&contact.status),
            })
            .collect())
    }

    async fn send(&self, chat: &str, body: &str, reply_to: Option<i32>) -> Result<Msg, String> {
        self.know_me().await?;
        let peer = self.peer(chat).await?;
        let mut message = InputMessage::text(body);
        if let Some(reply_to) = reply_to {
            message = message.reply_to(reply_to);
        }
        let sent = self.client.send_message(peer, message).await.map_err(text)?;
        Ok(self.msg(&sent))
    }

    async fn edit(&self, chat: &str, message_id: i32, body: &str) -> Result<Msg, String> {
        self.know_me().await?;
        let peer = self.peer(chat).await?;
        let edited = self
            .client
            .edit_message(peer, message_id, InputMessage::text(body))
            .await
            .map_err(text)?;
        Ok(self.msg(&edited))
    }

    async fn delete(&self, chat: &str, message_ids: &[i32], for_everyone: bool) -> Result<usize, String> {
        let peer = self.peer(chat).await?;
        self.client
            .delete_messages(peer, message_ids, for_everyone)
            .await
            .map_err(text)
    }

    async fn forward(&self, from: &str, to: &str, message_ids: &[i32]) -> Result<Vec<Msg>, String> {
        self.know_me().await?;
        let (from, to) = (self.peer(from).await?, self.peer(to).await?);
        let sent = self
            .client
            .forward_messages(to, from, message_ids)
            .await
            .map_err(text)?;
        Ok(sent.iter().flatten().map(|message| self.msg(message)).collect())
    }

    async fn mark_read(&self, chat: &str) -> Result<(), String> {
        let peer = self.peer(chat).await?;
        self.client.read_history(peer, 0).await.map_err(text)
    }
}
