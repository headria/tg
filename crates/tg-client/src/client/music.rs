//! Profile music: the songs users keep on their profiles, and which tab a
//! profile opens on.

use std::collections::VecDeque;

use tg_tl::{enums, functions, types};

use super::Client;
use crate::file_id::FileId;
use crate::peers::PeerId;
use crate::Error;

/// A song on a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Song {
    pub id: i64,
    pub title: Option<String>,
    pub performer: Option<String>,
    /// In seconds.
    pub duration: i32,
    pub mime_type: String,
    pub size: i64,
    /// The document as Telegram sent it.
    pub document: Box<types::Document>,
}

impl Song {
    pub fn from_raw(document: &enums::Document) -> Option<Self> {
        let enums::Document::Document(document) = document else {
            return None;
        };
        let audio = document.attributes.iter().find_map(|attribute| match attribute {
            enums::DocumentAttribute::Audio(audio) => Some(audio),
            _ => None,
        });
        Some(Self {
            id: document.id,
            title: audio.and_then(|audio| audio.title.clone()),
            performer: audio.and_then(|audio| audio.performer.clone()),
            duration: audio.map_or(0, |audio| audio.duration),
            mime_type: document.mime_type.clone(),
            size: document.size,
            document: Box::new(document.clone()),
        })
    }

    /// The song as requests name it.
    pub fn input_document(&self) -> enums::InputDocument {
        types::InputDocument {
            id: self.document.id,
            access_hash: self.document.access_hash,
            file_reference: self.document.file_reference.clone(),
        }
        .into()
    }

    /// A Bot API file id, to send it with [`InputMessage::file_id`](super::InputMessage::file_id).
    pub fn file_id(&self) -> String {
        FileId::document(&self.document).to_string()
    }
}

/// How many there are, how many documents came, and the songs among them.
fn songs(answer: enums::users::SavedMusic) -> (i32, usize, Vec<Song>) {
    match answer {
        enums::users::SavedMusic::SavedMusic(saved) => (
            saved.count,
            saved.documents.len(),
            saved.documents.iter().filter_map(Song::from_raw).collect(),
        ),
        // Only with a hash, which this doesn't send.
        enums::users::SavedMusic::NotModified(saved) => (saved.count, 0, Vec::new()),
    }
}

impl Client {
    /// The songs on a user's profile, the one shown first first.
    pub fn profile_music(&self, user: PeerId) -> SongIter {
        SongIter {
            client: self.clone(),
            user,
            offset: 0,
            remaining: None,
            buffer: VecDeque::new(),
            done: false,
        }
    }

    /// Songs on a user's profile, by the documents they are.
    pub async fn profile_music_by_id(
        &self,
        user: PeerId,
        documents: &[enums::InputDocument],
    ) -> Result<Vec<Song>, Error> {
        let request = functions::users::GetSavedMusicByID {
            id: self.input_user(user).await?,
            documents: documents.to_vec(),
        };
        Ok(songs(self.invoke(&request).await?).2)
    }

    /// The ids of the songs on this account's profile.
    pub async fn profile_music_ids(&self) -> Result<Vec<i64>, Error> {
        match self.invoke(&functions::account::GetSavedMusicIds { hash: 0 }).await? {
            enums::account::SavedMusicIds::SavedMusicIds(saved) => Ok(saved.ids),
            enums::account::SavedMusicIds::NotModified => Ok(Vec::new()),
        }
    }

    /// Puts a song on this account's profile: first, or after another.
    pub async fn add_profile_music(
        &self,
        song: enums::InputDocument,
        after: Option<enums::InputDocument>,
    ) -> Result<(), Error> {
        let request = functions::account::SaveMusic {
            unsave: false,
            id: song,
            after_id: after,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Takes a song off this account's profile.
    pub async fn remove_profile_music(&self, song: enums::InputDocument) -> Result<(), Error> {
        let request = functions::account::SaveMusic {
            unsave: true,
            id: song,
            after_id: None,
        };
        self.invoke(&request).await.map(drop)
    }

    /// Tells Telegram how long a song was listened to, in seconds.
    pub async fn report_music_listen(&self, song: enums::InputDocument, seconds: i32) -> Result<(), Error> {
        let request = functions::messages::ReportMusicListen {
            id: song,
            listened_duration: seconds,
        };
        self.invoke(&request).await.map(drop)
    }

    /// The tab this account's profile opens on, or with `channel`, the
    /// channel's. A full chat's info says which it is (`main_tab`).
    pub async fn set_main_profile_tab(&self, channel: Option<PeerId>, tab: enums::ProfileTab) -> Result<(), Error> {
        match channel {
            Some(channel) => {
                let request = functions::channels::SetMainProfileTab {
                    channel: self.input_channel(channel)?,
                    tab,
                };
                self.invoke(&request).await.map(drop)
            }
            None => self
                .invoke(&functions::account::SetMainProfileTab { tab })
                .await
                .map(drop),
        }
    }
}

/// How many songs one request lists at most.
const BATCH: usize = 100;

/// The songs on a profile, page by page. See [`Client::profile_music`].
pub struct SongIter {
    client: Client,
    user: PeerId,
    offset: usize,
    remaining: Option<usize>,
    buffer: VecDeque<Song>,
    done: bool,
}

impl SongIter {
    pub fn limit(mut self, limit: usize) -> Self {
        self.remaining = Some(limit);
        self
    }

    pub async fn next(&mut self) -> Result<Option<Song>, Error> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        if self.buffer.is_empty() && !self.done {
            self.fetch().await?;
        }
        let song = self.buffer.pop_front();
        if let (Some(_), Some(remaining)) = (&song, &mut self.remaining) {
            *remaining -= 1;
        }
        Ok(song)
    }

    async fn fetch(&mut self) -> Result<(), Error> {
        let request = functions::users::GetSavedMusic {
            id: self.client.input_user(self.user).await?,
            offset: self.offset as i32,
            limit: self.remaining.unwrap_or(BATCH).min(BATCH) as i32,
            hash: 0,
        };
        let (count, came, songs) = songs(self.client.invoke(&request).await?);
        self.offset += came;
        self.done = came == 0 || self.offset >= count.max(0) as usize;
        self.buffer.extend(songs);
        Ok(())
    }
}
