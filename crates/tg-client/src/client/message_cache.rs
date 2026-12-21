//! The messages that the client saw last, as Kurigram's message cache:
//! those that came in updates, that requests sent, and that were fetched.
//! A reply's message and a button press's message are looked up here
//! before they are asked for.

use std::collections::{BTreeMap, HashMap};

use tg_tl::{enums, functions, types};

use super::messages::messages_of;
use super::{Client, Message};
use crate::dispatcher::CallbackQuery;
use crate::peers::PeerId;
use crate::Error;

type Key = (PeerId, i32);

/// At most `capacity` messages, the one stored longest ago going first.
#[derive(Default)]
pub(crate) struct MessageCache {
    capacity: usize,
    next: u64,
    messages: HashMap<Key, (u64, Message)>,
    order: BTreeMap<u64, Key>,
}

impl MessageCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            ..Self::default()
        }
    }

    /// Keeps a message, in place of what was kept for it before.
    pub fn insert(&mut self, message: &Message) {
        if self.capacity == 0 || matches!(message.raw, enums::Message::Empty(_)) {
            return;
        }
        let Some(chat) = message.chat() else { return };
        let key = (chat, message.id());
        self.next += 1;
        if let Some((stamp, _)) = self.messages.insert(key, (self.next, message.clone())) {
            self.order.remove(&stamp);
        }
        self.order.insert(self.next, key);
        while self.messages.len() > self.capacity {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.messages.remove(&oldest);
        }
    }

    pub fn get(&self, chat: PeerId, id: i32) -> Option<Message> {
        self.messages.get(&(chat, id)).map(|(_, message)| message.clone())
    }

    pub fn remove(&mut self, chat: PeerId, id: i32) {
        if let Some((stamp, _)) = self.messages.remove(&(chat, id)) {
            self.order.remove(&stamp);
        }
    }

    /// Keeps the new and edited messages among updates, and forgets the
    /// deleted ones. Deletions outside channels don't say the chat, so
    /// those messages are forgotten in every chat.
    pub fn take_from(&mut self, updates: &[enums::Update]) {
        for update in updates {
            match update {
                enums::Update::NewMessage(u) => self.insert(&u.message.clone().into()),
                enums::Update::NewChannelMessage(u) => self.insert(&u.message.clone().into()),
                enums::Update::EditMessage(u) => self.insert(&u.message.clone().into()),
                enums::Update::EditChannelMessage(u) => self.insert(&u.message.clone().into()),
                enums::Update::DeleteChannelMessages(u) => {
                    for id in &u.messages {
                        self.remove(PeerId::Channel(u.channel_id), *id);
                    }
                }
                enums::Update::DeleteMessages(u) => {
                    let gone: Vec<Key> = self
                        .messages
                        .keys()
                        .filter(|(chat, id)| !matches!(chat, PeerId::Channel(_)) && u.messages.contains(id))
                        .copied()
                        .collect();
                    for (chat, id) in gone {
                        self.remove(chat, id);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The updates among an answer's, however it came.
pub(crate) fn updates_in(updates: &enums::Updates) -> &[enums::Update] {
    match updates {
        enums::Updates::Updates(u) => &u.updates,
        enums::Updates::Combined(u) => &u.updates,
        _ => &[],
    }
}

impl Client {
    pub(crate) fn remember_messages<'a>(&self, messages: impl IntoIterator<Item = &'a Message>) {
        let mut cache = self.inner.messages.lock().expect("never poisoned");
        for message in messages {
            cache.insert(message);
        }
    }

    /// A message as the client last saw it, in an update, in an answer
    /// or fetched, if it is among the last
    /// [`message_cache_size`](crate::Config::message_cache_size) kept.
    /// Asks the server nothing.
    pub fn cached_message(&self, chat: PeerId, id: i32) -> Option<Message> {
        self.inner.messages.lock().expect("never poisoned").get(chat, id)
    }

    /// The message that one replies to, as Kurigram's
    /// `reply_to_message`: from the cache if it is there, otherwise asked
    /// for (and kept). `None` for a message that replies to nothing, or
    /// to one that is gone.
    pub async fn replied_message(&self, message: &Message) -> Result<Option<Message>, Error> {
        let Some(chat) = message.chat() else { return Ok(None) };
        let reply_to = match &message.raw {
            enums::Message::Message(m) => m.reply_to.as_ref(),
            enums::Message::Service(m) => m.reply_to.as_ref(),
            enums::Message::Empty(_) => None,
        };
        let Some(enums::MessageReplyHeader::MessageReplyHeader(header)) = reply_to else {
            return Ok(None);
        };
        let Some(reply_id) = header.reply_to_msg_id else {
            return Ok(None);
        };
        let replied_chat = header.reply_to_peer_id.as_ref().map_or(chat, PeerId::from_peer);
        if let Some(found) = self.cached_message(replied_chat, reply_id) {
            return Ok(Some(found));
        }
        let id = vec![types::InputMessageReplyTo { id: message.id() }.into()];
        let answer = match chat {
            PeerId::Channel(_) => {
                let request = functions::channels::GetMessages {
                    channel: self.input_channel(chat)?,
                    id,
                };
                self.invoke(&request).await?
            }
            _ => self.invoke(&functions::messages::GetMessages { id }).await?,
        };
        let found = messages_of(answer).into_iter().next();
        self.remember_messages(&found);
        Ok(found)
    }

    /// The message whose button was pressed: from the cache, otherwise
    /// fetched. `None` for a message sent inline, or one that is gone.
    pub async fn callback_message(&self, query: &CallbackQuery) -> Result<Option<Message>, Error> {
        let (Some(chat), Some(id)) = (query.chat, query.message_id) else {
            return Ok(None);
        };
        if let Some(found) = self.cached_message(chat, id) {
            return Ok(Some(found));
        }
        Ok(self.get_messages(chat, &[id]).await?.pop().flatten())
    }
}

impl Message {
    /// The message that this one replies to. See [`Client::replied_message`].
    pub async fn replied(&self, client: &Client) -> Result<Option<Message>, Error> {
        client.replied_message(self).await
    }
}

impl CallbackQuery {
    /// The message whose button was pressed. See [`Client::callback_message`].
    pub async fn message(&self, client: &Client) -> Result<Option<Message>, Error> {
        client.callback_message(self).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(chat: i64, id: i32, text: &str) -> Message {
        let short = crate::updates::ShortFields {
            out: false,
            mentioned: false,
            media_unread: false,
            silent: false,
            id,
            message: text.into(),
            date: 0,
            fwd_from: None,
            via_bot_id: None,
            reply_to: None,
            entities: None,
            ttl_period: None,
        };
        let peer: enums::Peer = types::PeerUser { user_id: chat }.into();
        crate::updates::message_from_short(short, peer.clone(), peer).into()
    }

    #[test]
    fn the_oldest_goes_first() {
        let mut cache = MessageCache::new(2);
        cache.insert(&message(1, 1, "a"));
        cache.insert(&message(1, 2, "b"));
        // Stored again: now the newest.
        cache.insert(&message(1, 1, "a2"));
        cache.insert(&message(2, 1, "c"));
        assert_eq!(cache.get(PeerId::User(1), 1).unwrap().text(), "a2");
        assert!(cache.get(PeerId::User(1), 2).is_none());
        assert_eq!(cache.get(PeerId::User(2), 1).unwrap().text(), "c");
        assert_eq!((cache.messages.len(), cache.order.len()), (2, 2));
        cache.remove(PeerId::User(2), 1);
        assert_eq!((cache.messages.len(), cache.order.len()), (1, 1));

        // A message that is gone is not kept.
        let mut cache = MessageCache::new(5);
        let empty = enums::Message::Empty(types::MessageEmpty {
            id: 3,
            peer_id: Some(types::PeerUser { user_id: 1 }.into()),
        });
        cache.insert(&empty.into());
        assert!(cache.get(PeerId::User(1), 3).is_none());

        let mut off = MessageCache::new(0);
        off.insert(&message(1, 1, "a"));
        assert!(off.get(PeerId::User(1), 1).is_none());
    }

    #[test]
    fn deletions_forget() {
        let mut cache = MessageCache::new(10);
        let channel = |id: i32| -> Message {
            let mut message = message(1, id, "post");
            let enums::Message::Message(m) = &mut message.raw else {
                unreachable!()
            };
            m.peer_id = types::PeerChannel { channel_id: 7 }.into();
            message
        };
        for id in [1, 2] {
            cache.insert(&message(1, id, "a"));
            cache.insert(&message(2, id, "b"));
            cache.insert(&channel(id));
        }
        cache.take_from(&[types::UpdateDeleteMessages {
            messages: vec![1],
            pts: 0,
            pts_count: 0,
        }
        .into()]);
        // Gone in every chat but channels, whose deletions say the channel.
        assert!(cache.get(PeerId::User(1), 1).is_none() && cache.get(PeerId::User(2), 1).is_none());
        assert!(cache.get(PeerId::Channel(7), 1).is_some());
        assert!(cache.get(PeerId::User(1), 2).is_some());
        cache.take_from(&[types::UpdateDeleteChannelMessages {
            channel_id: 7,
            messages: vec![2],
            pts: 0,
            pts_count: 0,
        }
        .into()]);
        assert!(cache.get(PeerId::Channel(7), 2).is_none());
        assert!(cache.get(PeerId::Channel(7), 1).is_some() && cache.get(PeerId::User(1), 2).is_some());
        assert_eq!(cache.messages.len(), cache.order.len());
    }
}
