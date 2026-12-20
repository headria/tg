//! Sticker sets: reading, installing, and for their owners, making and
//! changing them.

use tg_tl::{enums, functions, types};

use super::Client;
use crate::peers::PeerId;
use crate::Error;

/// A sticker: a document, with the emoji it stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct Sticker {
    pub id: i64,
    pub access_hash: i64,
    pub file_reference: Vec<u8>,
    /// The emoji it stands for.
    pub emoji: String,
    pub mime_type: String,
    pub size: i64,
    /// The document as Telegram sent it.
    pub document: Box<types::Document>,
}

impl Sticker {
    pub fn from_raw(document: &enums::Document) -> Option<Self> {
        let enums::Document::Document(document) = document else {
            return None;
        };
        let emoji = document
            .attributes
            .iter()
            .find_map(|attribute| match attribute {
                enums::DocumentAttribute::Sticker(sticker) => Some(sticker.alt.clone()),
                enums::DocumentAttribute::CustomEmoji(emoji) => Some(emoji.alt.clone()),
                _ => None,
            })
            .unwrap_or_default();
        Some(Self {
            id: document.id,
            access_hash: document.access_hash,
            file_reference: document.file_reference.clone(),
            emoji,
            mime_type: document.mime_type.clone(),
            size: document.size,
            document: Box::new(document.clone()),
        })
    }

    /// The sticker as requests name it.
    pub fn input_document(&self) -> enums::InputDocument {
        types::InputDocument {
            id: self.id,
            access_hash: self.access_hash,
            file_reference: self.file_reference.clone(),
        }
        .into()
    }
}

/// A set of stickers or custom emoji.
#[derive(Debug, Clone, PartialEq)]
pub struct StickerSet {
    pub id: i64,
    pub access_hash: i64,
    pub title: String,
    /// The name in its link, `t.me/addstickers/NAME`.
    pub short_name: String,
    pub count: i32,
    pub official: bool,
    pub masks: bool,
    /// A set of custom emoji rather than stickers.
    pub emojis: bool,
    /// This account made it.
    pub creator: bool,
    pub installed: bool,
    pub archived: bool,
    /// The stickers, when the whole set was asked for.
    pub stickers: Vec<Sticker>,
}

impl StickerSet {
    pub fn from_raw(set: &enums::StickerSet) -> Self {
        let enums::StickerSet::StickerSet(set) = set;
        Self {
            id: set.id,
            access_hash: set.access_hash,
            title: set.title.clone(),
            short_name: set.short_name.clone(),
            count: set.count,
            official: set.official,
            masks: set.masks,
            emojis: set.emojis,
            creator: set.creator,
            installed: set.installed_date.is_some(),
            archived: set.archived,
            stickers: Vec::new(),
        }
    }
}

/// What kind of set to make.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StickerSetKind {
    #[default]
    Stickers,
    /// Stickers placed on faces in photos.
    Masks,
    /// Custom emoji.
    Emoji,
}

/// A sticker to put in a set: an uploaded document (see
/// [`Client::upload_sticker`]) and its emoji.
#[derive(Debug, Clone, PartialEq)]
pub struct NewSticker {
    pub document: enums::InputDocument,
    /// One or more emoji that it stands for.
    pub emoji: String,
    /// Words to find it by, comma-separated.
    pub keywords: Option<String>,
}

impl NewSticker {
    pub fn new(sticker: &Sticker, emoji: impl Into<String>) -> Self {
        Self {
            document: sticker.input_document(),
            emoji: emoji.into(),
            keywords: None,
        }
    }

    pub fn keywords(mut self, keywords: impl Into<String>) -> Self {
        self.keywords = Some(keywords.into());
        self
    }

    fn to_raw(&self) -> enums::InputStickerSetItem {
        types::InputStickerSetItem {
            document: self.document.clone(),
            emoji: self.emoji.clone(),
            mask_coords: None,
            keywords: self.keywords.clone(),
        }
        .into()
    }
}

/// A set by its short name, or by its `t.me/addstickers/…` or
/// `t.me/addemoji/…` link.
pub(super) fn by_name(name: &str) -> enums::InputStickerSet {
    let short_name = ["addstickers/", "addemoji/"]
        .iter()
        .find_map(|path| name.split_once(path).map(|(_, rest)| rest))
        .unwrap_or(name)
        .trim_end_matches('/');
    types::InputStickerSetShortName {
        short_name: short_name.to_owned(),
    }
    .into()
}

pub(super) fn covered_sets(sets: &[enums::StickerSetCovered]) -> Vec<StickerSet> {
    sets.iter()
        .map(|covered| {
            StickerSet::from_raw(match covered {
                enums::StickerSetCovered::StickerSetCovered(covered) => &covered.set,
                enums::StickerSetCovered::StickerSetMultiCovered(covered) => &covered.set,
                enums::StickerSetCovered::StickerSetFullCovered(covered) => &covered.set,
                enums::StickerSetCovered::StickerSetNoCovered(covered) => &covered.set,
            })
        })
        .collect()
}

fn whole_set(answer: enums::messages::StickerSet) -> Result<StickerSet, Error> {
    let enums::messages::StickerSet::StickerSet(answer) = answer else {
        return Err(Error::Unexpected(
            "a sticker set that was not modified, though none was cached",
        ));
    };
    let mut set = StickerSet::from_raw(&answer.set);
    set.stickers = answer.documents.iter().filter_map(Sticker::from_raw).collect();
    Ok(set)
}

/// The type that a sticker file is sent as, by its extension.
pub(super) fn sticker_mime_type(file_name: &str) -> &'static str {
    match file_name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("tgs") => "application/x-tgsticker",
        Some("webm") => "video/webm",
        Some("png") => "image/png",
        _ => "image/webp",
    }
}

impl Client {
    /// A sticker set and its stickers, by short name or link.
    pub async fn get_sticker_set(&self, name: &str) -> Result<StickerSet, Error> {
        let request = functions::messages::GetStickerSet {
            stickerset: by_name(name),
            hash: 0,
        };
        whole_set(self.invoke(&request).await?)
    }

    /// The sticker sets that the account installed, in order, without
    /// their stickers.
    pub async fn installed_sticker_sets(&self) -> Result<Vec<StickerSet>, Error> {
        match self.invoke(&functions::messages::GetAllStickers { hash: 0 }).await? {
            enums::messages::AllStickers::AllStickers(all) => Ok(all.sets.iter().map(StickerSet::from_raw).collect()),
            enums::messages::AllStickers::NotModified => Ok(Vec::new()),
        }
    }

    /// Installs a set, or with `archived`, puts it straight in the archive.
    pub async fn install_sticker_set(&self, name: &str, archived: bool) -> Result<(), Error> {
        let request = functions::messages::InstallStickerSet {
            stickerset: by_name(name),
            archived,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    pub async fn uninstall_sticker_set(&self, name: &str) -> Result<(), Error> {
        let request = functions::messages::UninstallStickerSet {
            stickerset: by_name(name),
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Uploads a sticker file (WEBP or PNG, animated TGS, or WEBM video) to
    /// put in a set.
    pub async fn upload_sticker(&self, file_name: &str, bytes: Vec<u8>) -> Result<Sticker, Error> {
        let file = self.upload_bytes(file_name, bytes).await?;
        let media: enums::InputMedia = types::InputMediaUploadedDocument {
            nosound_video: false,
            force_file: true,
            spoiler: false,
            file,
            thumb: None,
            mime_type: sticker_mime_type(file_name).to_owned(),
            attributes: vec![types::DocumentAttributeFilename {
                file_name: file_name.to_owned(),
            }
            .into()],
            stickers: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        }
        .into();
        let request = functions::messages::UploadMedia {
            business_connection_id: None,
            peer: enums::InputPeer::InputPeerSelf,
            media,
        };
        match self.invoke(&request).await? {
            enums::MessageMedia::Document(media) => media
                .document
                .as_ref()
                .and_then(Sticker::from_raw)
                .ok_or(Error::Unexpected("an upload that came back without its document")),
            _ => Err(Error::Unexpected("an upload that came back as something else")),
        }
    }

    /// Makes a sticker set owned by `owner`: the account itself, or for a
    /// bot, the user it makes the set for. A bot's set's short name has to
    /// end in `_by_<bot username>`.
    pub async fn create_sticker_set(
        &self,
        owner: PeerId,
        title: &str,
        short_name: &str,
        kind: StickerSetKind,
        stickers: &[NewSticker],
    ) -> Result<StickerSet, Error> {
        let request = functions::stickers::CreateStickerSet {
            masks: kind == StickerSetKind::Masks,
            emojis: kind == StickerSetKind::Emoji,
            text_color: false,
            user_id: self.input_user(owner).await?,
            title: title.to_owned(),
            short_name: short_name.to_owned(),
            thumb: None,
            stickers: stickers.iter().map(NewSticker::to_raw).collect(),
            software: None,
        };
        whole_set(self.invoke(&request).await?)
    }

    /// Whether a short name is free for a new set.
    pub async fn sticker_set_name_free(&self, short_name: &str) -> Result<bool, Error> {
        let request = functions::stickers::CheckShortName {
            short_name: short_name.to_owned(),
        };
        match self.invoke(&request).await {
            Ok(free) => Ok(free),
            Err(Error::Rpc(error)) if error.is("SHORT_NAME_OCCUPIED") => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub async fn add_sticker_to_set(&self, name: &str, sticker: &NewSticker) -> Result<StickerSet, Error> {
        let request = functions::stickers::AddStickerToSet {
            stickerset: by_name(name),
            sticker: sticker.to_raw(),
        };
        whole_set(self.invoke(&request).await?)
    }

    pub async fn remove_sticker_from_set(&self, sticker: &Sticker) -> Result<StickerSet, Error> {
        let request = functions::stickers::RemoveStickerFromSet {
            sticker: sticker.input_document(),
        };
        whole_set(self.invoke(&request).await?)
    }

    /// Moves a sticker to a place in its set, from 0.
    pub async fn move_sticker(&self, sticker: &Sticker, position: i32) -> Result<StickerSet, Error> {
        let request = functions::stickers::ChangeStickerPosition {
            sticker: sticker.input_document(),
            position,
        };
        whole_set(self.invoke(&request).await?)
    }

    /// Puts another sticker in one's place.
    pub async fn replace_sticker(&self, sticker: &Sticker, new: &NewSticker) -> Result<StickerSet, Error> {
        let request = functions::stickers::ReplaceSticker {
            sticker: sticker.input_document(),
            new_sticker: new.to_raw(),
        };
        whole_set(self.invoke(&request).await?)
    }

    pub async fn rename_sticker_set(&self, name: &str, title: &str) -> Result<StickerSet, Error> {
        let request = functions::stickers::RenameStickerSet {
            stickerset: by_name(name),
            title: title.to_owned(),
        };
        whole_set(self.invoke(&request).await?)
    }

    pub async fn delete_sticker_set(&self, name: &str) -> Result<(), Error> {
        let request = functions::stickers::DeleteStickerSet {
            stickerset: by_name(name),
        };
        self.invoke(&request).await?;
        Ok(())
    }
}

fn stickers(documents: &[enums::Document]) -> Vec<Sticker> {
    documents.iter().filter_map(Sticker::from_raw).collect()
}

/// Stickers found by a search, and where the next page starts.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundStickers {
    pub stickers: Vec<Sticker>,
    /// The offset of the next page, when there is one.
    pub next_offset: Option<i32>,
}

impl Client {
    /// The stickers this account marked as favorites.
    pub async fn favorite_stickers(&self) -> Result<Vec<Sticker>, Error> {
        match self.invoke(&functions::messages::GetFavedStickers { hash: 0 }).await? {
            enums::messages::FavedStickers::FavedStickers(faved) => Ok(stickers(&faved.stickers)),
            enums::messages::FavedStickers::NotModified => Ok(Vec::new()),
        }
    }

    /// Marks a sticker as a favorite, or with `false`, stops.
    pub async fn set_favorite_sticker(&self, sticker: &Sticker, favorite: bool) -> Result<(), Error> {
        let request = functions::messages::FaveSticker {
            id: sticker.input_document(),
            unfave: !favorite,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// The stickers this account sent last, or with `attached`, put on
    /// photos and videos.
    pub async fn recent_stickers(&self, attached: bool) -> Result<Vec<Sticker>, Error> {
        match self
            .invoke(&functions::messages::GetRecentStickers { attached, hash: 0 })
            .await?
        {
            enums::messages::RecentStickers::RecentStickers(recent) => Ok(stickers(&recent.stickers)),
            enums::messages::RecentStickers::NotModified => Ok(Vec::new()),
        }
    }

    /// Puts a sticker first among the recent ones, or with `recent: false`,
    /// takes it out.
    pub async fn set_recent_sticker(&self, sticker: &Sticker, attached: bool, recent: bool) -> Result<(), Error> {
        let request = functions::messages::SaveRecentSticker {
            attached,
            id: sticker.input_document(),
            unsave: !recent,
        };
        self.invoke(&request).await?;
        Ok(())
    }

    /// Forgets the recent stickers, or with `attached`, those put on media.
    pub async fn clear_recent_stickers(&self, attached: bool) -> Result<(), Error> {
        self.invoke(&functions::messages::ClearRecentStickers { attached })
            .await?;
        Ok(())
    }

    /// The stickers, from installed sets and beyond, that stand for an emoji.
    pub async fn stickers_for_emoji(&self, emoji: &str) -> Result<Vec<Sticker>, Error> {
        let request = functions::messages::GetStickers {
            emoticon: emoji.to_owned(),
            hash: 0,
        };
        match self.invoke(&request).await? {
            enums::messages::Stickers::Stickers(found) => Ok(stickers(&found.stickers)),
            enums::messages::Stickers::NotModified => Ok(Vec::new()),
        }
    }

    /// Searches stickers, or with `emojis`, custom emoji, by words or an
    /// emoji. Pass the `next_offset` of one page to get the next.
    pub async fn search_stickers(
        &self,
        query: &str,
        emojis: bool,
        offset: i32,
        limit: usize,
    ) -> Result<FoundStickers, Error> {
        let request = functions::messages::SearchStickers {
            emojis,
            q: query.to_owned(),
            emoticon: String::new(),
            lang_code: Vec::new(),
            offset,
            limit: limit.min(i32::MAX as usize) as i32,
            hash: 0,
        };
        Ok(match self.invoke(&request).await? {
            enums::messages::FoundStickers::FoundStickers(found) => FoundStickers {
                stickers: stickers(&found.stickers),
                next_offset: found.next_offset,
            },
            enums::messages::FoundStickers::NotModified(found) => FoundStickers {
                stickers: Vec::new(),
                next_offset: found.next_offset,
            },
        })
    }

    /// Searches sticker sets by name, without their stickers.
    pub async fn search_sticker_sets(&self, query: &str) -> Result<Vec<StickerSet>, Error> {
        let request = functions::messages::SearchStickerSets {
            exclude_featured: false,
            q: query.to_owned(),
            hash: 0,
        };
        let sets = match self.invoke(&request).await? {
            enums::messages::FoundStickerSets::FoundStickerSets(found) => found.sets,
            enums::messages::FoundStickerSets::NotModified => Vec::new(),
        };
        Ok(covered_sets(&sets))
    }

    /// Changes a sticker in a set this account made: its emoji (one or
    /// more, together), its search words (comma-separated), or both.
    pub async fn edit_sticker(
        &self,
        sticker: &Sticker,
        emoji: Option<&str>,
        keywords: Option<&str>,
    ) -> Result<StickerSet, Error> {
        let request = functions::stickers::ChangeSticker {
            sticker: sticker.input_document(),
            emoji: emoji.map(str::to_owned),
            mask_coords: None,
            keywords: keywords.map(str::to_owned),
        };
        whole_set(self.invoke(&request).await?)
    }

    /// Sets a sticker set's thumbnail to one of its stickers, or back to
    /// its first.
    pub async fn set_sticker_set_thumb(&self, name: &str, thumb: Option<&Sticker>) -> Result<StickerSet, Error> {
        let request = functions::stickers::SetStickerSetThumb {
            stickerset: by_name(name),
            thumb: thumb.map(Sticker::input_document),
            thumb_document_id: None,
        };
        whole_set(self.invoke(&request).await?)
    }

    /// Sets a custom emoji set's thumbnail to one of its emoji, by document
    /// id, or back to its first.
    pub async fn set_emoji_set_thumb(&self, name: &str, emoji_id: Option<i64>) -> Result<StickerSet, Error> {
        let request = functions::stickers::SetStickerSetThumb {
            stickerset: by_name(name),
            thumb: None,
            // 0 takes the thumbnail away.
            thumb_document_id: Some(emoji_id.unwrap_or(0)),
        };
        whole_set(self.invoke(&request).await?)
    }

    /// A free name for a new sticker set, from its title.
    pub async fn suggest_sticker_set_name(&self, title: &str) -> Result<String, Error> {
        let request = functions::stickers::SuggestShortName {
            title: title.to_owned(),
        };
        let enums::stickers::SuggestedShortName::SuggestedShortName(suggested) = self.invoke(&request).await?;
        Ok(suggested.short_name)
    }

    /// The sticker sets this account made, a hundred at most.
    pub async fn my_sticker_sets(&self) -> Result<Vec<StickerSet>, Error> {
        let request = functions::messages::GetMyStickers {
            offset_id: 0,
            limit: 100,
        };
        let enums::messages::MyStickers::MyStickers(mine) = self.invoke(&request).await?;
        Ok(covered_sets(&mine.sets))
    }

    /// Puts the installed sets of a kind in this order, by id.
    pub async fn reorder_sticker_sets(&self, kind: StickerSetKind, order: &[i64]) -> Result<(), Error> {
        let request = functions::messages::ReorderStickerSets {
            masks: kind == StickerSetKind::Masks,
            emojis: kind == StickerSetKind::Emoji,
            order: order.to_vec(),
        };
        self.invoke(&request).await.map(drop)
    }

    /// Custom emoji by their document ids, as message entities and emoji
    /// statuses name them. Unknown ids are left out.
    pub async fn custom_emoji(&self, ids: &[i64]) -> Result<Vec<Sticker>, Error> {
        let request = functions::messages::GetCustomEmojiDocuments {
            document_id: ids.to_vec(),
        };
        Ok(stickers(&self.invoke(&request).await?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_are_named_by_short_name_or_link() {
        let name = |set: enums::InputStickerSet| match set {
            enums::InputStickerSet::ShortName(set) => set.short_name,
            other => panic!("{other:?}"),
        };
        assert_eq!(name(by_name("Animals")), "Animals");
        assert_eq!(name(by_name("https://t.me/addstickers/Animals")), "Animals");
        assert_eq!(name(by_name("t.me/addemoji/Faces/")), "Faces");
        assert_eq!(sticker_mime_type("cat.TGS"), "application/x-tgsticker");
        assert_eq!(sticker_mime_type("cat.webm"), "video/webm");
        assert_eq!(sticker_mime_type("cat.png"), "image/png");
        assert_eq!(sticker_mime_type("cat"), "image/webp");
    }
}
