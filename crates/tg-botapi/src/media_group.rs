//! Albums handled as one: the messages of a media group, given to a
//! handler together once the last of them has come, as the media group
//! plugins of Telegraf and grammY do.
//!
//! Telegram sends each photo or video of an album as a message of its
//! own, with the same `media_group_id`. A handler added with
//! [`Dispatcher::on_media_group`](crate::dispatcher::Dispatcher::on_media_group)
//! gets them in one list, in order, once no more of them came for a while
//! (a second by default; see
//! [`media_group_wait`](crate::dispatcher::Dispatcher::media_group_wait)),
//! or as soon as there are ten, the most an album holds.
//!
//! ```no_run
//! # fn example() -> tg_botapi::dispatcher::Dispatcher {
//! use tg_botapi::dispatcher::{filters, Dispatcher};
//!
//! Dispatcher::new().on_media_group(filters::private(), |ctx, album| async move {
//!     let text = format!("{} photos and videos", album.len());
//!     ctx.bot.send_message(&album[0], text).await?;
//!     Ok(())
//! })
//! # }
//! ```

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

use crate::types::{Message, Update};

/// The most messages an album holds.
pub const MOST: usize = 10;

/// How long an album waits for more of its messages by default.
pub const WAIT: Duration = Duration::from_secs(1);

/// An album being put together.
struct Album {
    messages: Vec<Message>,
    /// When its last message came.
    last: Instant,
    more: Arc<Notify>,
}

/// The albums one handler is putting together, by chat and media group.
#[derive(Clone)]
pub(crate) struct Albums {
    wait: Duration,
    open: Arc<Mutex<HashMap<(i64, String), Album>>>,
}

/// What a message does for an album.
pub(crate) enum Joined {
    /// It started one, and its handler waits for the rest.
    Started((i64, String)),
    /// It was added to one already started.
    Added,
}

impl Albums {
    pub(crate) fn new(wait: Duration) -> Self {
        Self {
            wait,
            open: Arc::default(),
        }
    }

    /// Adds a message of a media group to its album, starting the album
    /// if it is the first, when `start` allows.
    pub(crate) fn join(&self, message: &Message, start: bool) -> Option<Joined> {
        let key = (message.chat.id, message.media_group_id.clone()?);
        let mut open = self.open.lock().unwrap();
        if let Some(album) = open.get_mut(&key) {
            album.messages.push(message.clone());
            album.last = Instant::now();
            album.more.notify_one();
            return Some(Joined::Added);
        }
        if !start {
            return None;
        }
        let album = Album {
            messages: vec![message.clone()],
            last: Instant::now(),
            more: Arc::default(),
        };
        open.insert(key.clone(), album);
        Some(Joined::Started(key))
    }

    /// Adds an update's message to an album already started; says whether
    /// it did. Messages that join one go only to it.
    pub(crate) fn take(&self, update: &Update) -> bool {
        messages(update).any(|message| matches!(self.join(message, false), Some(Joined::Added)))
    }

    /// Waits until the album is whole, and takes its messages, in order.
    pub(crate) async fn whole(&self, key: &(i64, String)) -> Vec<Message> {
        loop {
            let (deadline, more) = {
                let mut open = self.open.lock().unwrap();
                let album = open.get(key).expect("only its own waiter takes an album");
                let deadline = album.last + self.wait;
                if album.messages.len() >= MOST || Instant::now() >= deadline {
                    let mut messages = open.remove(key).expect("there").messages;
                    messages.sort_by_key(|message| message.message_id);
                    return messages;
                }
                (deadline, album.more.clone())
            };
            tokio::select! {
                () = tokio::time::sleep_until(deadline) => {}
                () = more.notified() => {}
            }
        }
    }
}

/// The new messages an update may hold: of chats, channels and business
/// accounts.
pub(crate) fn messages(update: &Update) -> impl Iterator<Item = &Message> {
    [&update.message, &update.channel_post, &update.business_message]
        .into_iter()
        .filter_map(|message| message.as_deref())
}
