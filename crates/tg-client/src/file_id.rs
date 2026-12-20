//! The Bot API's `file_id` and `file_unique_id`, read and written.
//!
//! A `file_id` names a file that Telegram stores, with what a request needs
//! to send or download it again: its id, access hash, file reference and
//! data centre. A `file_unique_id` is shorter, the same for every bot and
//! over time, and names the file only to tell files apart; it can't be used
//! to fetch one.
//!
//! ```
//! use tg_client::file_id::{FileId, FileType};
//!
//! let id = FileId::parse("BQACAgIAAxkDAAJih2shNggKMoLA-zYXpPC3a3V0OhMeAALHqAAC8w8ISapbcYxe68wVPQQ")?;
//! assert_eq!((id.file_type, id.dc_id), (FileType::Document, 2));
//! assert_eq!(id.unique_id().as_deref(), Some("AgADx6gAAvMPCEk"));
//! assert_eq!(id.to_string(), "BQACAgIAAxkDAAJih2shNggKMoLA-zYXpPC3a3V0OhMeAALHqAAC8w8ISapbcYxe68wVPQQ");
//! # Ok::<(), tg_client::file_id::FileIdError>(())
//! ```
//!
//! The layout is TDLib's, which the Bot API runs on: a type, the data
//! centre, the file reference, the file's id and access hash and, for a
//! photo, which size of which photo it is; then two version bytes. Runs of
//! zero bytes are shortened, and the result is written in URL-safe base64.

use std::fmt;

use tg_tl::{enums, types};

use crate::peers::PeerId;
use crate::FileLocation;

/// The version of the layout, the last byte.
const VERSION: u8 = 4;
/// The minor version that written ids carry, as the Bot API writes them now.
const SUB_VERSION: u8 = 61;
/// The first minor version in which a photo's size names itself, without
/// the volume and local ids of old.
const PHOTO_SOURCE_SUB_VERSION: u8 = 32;

const WEB_LOCATION_FLAG: u32 = 1 << 24;
const FILE_REFERENCE_FLAG: u32 = 1 << 25;

/// What kind of file an id names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileType {
    /// A smaller version of a photo or a file, as a video's preview.
    Thumbnail,
    /// A user's or chat's photo.
    ProfilePhoto,
    Photo,
    Voice,
    Video,
    Document,
    Encrypted,
    Temp,
    Sticker,
    Audio,
    Animation,
    EncryptedThumbnail,
    Wallpaper,
    VideoNote,
    SecureRaw,
    Secure,
    Background,
    DocumentAsFile,
    Ringtone,
    CallLog,
    PhotoStory,
    VideoStory,
    SelfDestructingPhoto,
    SelfDestructingVideo,
    SelfDestructingVideoNote,
    SelfDestructingVoiceNote,
}

impl FileType {
    const ALL: [Self; 26] = [
        Self::Thumbnail,
        Self::ProfilePhoto,
        Self::Photo,
        Self::Voice,
        Self::Video,
        Self::Document,
        Self::Encrypted,
        Self::Temp,
        Self::Sticker,
        Self::Audio,
        Self::Animation,
        Self::EncryptedThumbnail,
        Self::Wallpaper,
        Self::VideoNote,
        Self::SecureRaw,
        Self::Secure,
        Self::Background,
        Self::DocumentAsFile,
        Self::Ringtone,
        Self::CallLog,
        Self::PhotoStory,
        Self::VideoStory,
        Self::SelfDestructingPhoto,
        Self::SelfDestructingVideo,
        Self::SelfDestructingVideoNote,
        Self::SelfDestructingVoiceNote,
    ];

    pub fn from_id(id: u32) -> Option<Self> {
        Self::ALL.get(id as usize).copied()
    }

    pub fn id(self) -> u32 {
        Self::ALL.iter().position(|kind| *kind == self).expect("listed") as u32
    }

    /// Stored as a photo, in sizes, rather than as a document.
    pub fn is_photo(self) -> bool {
        matches!(
            self,
            Self::Thumbnail
                | Self::ProfilePhoto
                | Self::Photo
                | Self::EncryptedThumbnail
                | Self::Wallpaper
                | Self::PhotoStory
                | Self::SelfDestructingPhoto
        )
    }

    /// The kind that a `file_unique_id` names, which is the same for all
    /// the types stored alike.
    fn unique_type(self) -> u32 {
        match self {
            _ if self.is_photo() => 1,
            Self::Secure | Self::SecureRaw => 3,
            Self::Encrypted => 4,
            Self::Temp => 5,
            _ => 2,
        }
    }
}

/// Which size of which photo a photo's id names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoSource {
    /// From before photos named their sizes.
    Legacy {
        secret: i64,
    },
    /// A size of a photo, or a preview of a file, by its type letter
    /// (`s`, `m`, `x`, `y`, `w` and so on). `file_type` is the kind of
    /// file it is a size of.
    Thumbnail {
        file_type: u32,
        thumbnail_type: u8,
    },
    /// A user's or chat's photo, by the Bot API id of the chat and its
    /// access hash.
    ChatPhotoSmall {
        chat_id: i64,
        access_hash: i64,
    },
    ChatPhotoBig {
        chat_id: i64,
        access_hash: i64,
    },
    /// A sticker set's preview.
    StickerSetThumbnail {
        set_id: i64,
        access_hash: i64,
    },
    FullLegacy {
        volume_id: i64,
        local_id: i32,
        secret: i64,
    },
    ChatPhotoSmallLegacy {
        chat_id: i64,
        access_hash: i64,
        volume_id: i64,
        local_id: i32,
    },
    ChatPhotoBigLegacy {
        chat_id: i64,
        access_hash: i64,
        volume_id: i64,
        local_id: i32,
    },
    StickerSetThumbnailLegacy {
        set_id: i64,
        access_hash: i64,
        volume_id: i64,
        local_id: i32,
    },
    /// A sticker set's preview, as it was at a version.
    StickerSetThumbnailVersion {
        set_id: i64,
        access_hash: i64,
        version: i32,
    },
}

/// Where a file id points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// A file on the web that Telegram serves.
    Web {
        url: String,
        access_hash: i64,
    },
    Photo {
        id: i64,
        access_hash: i64,
        source: PhotoSource,
    },
    Document {
        id: i64,
        access_hash: i64,
    },
}

/// A Bot API `file_id`, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileId {
    pub file_type: FileType,
    pub dc_id: i32,
    /// Proves the right to the file; it can go stale, and then the file
    /// must be fetched again where it was found.
    pub file_reference: Vec<u8>,
    pub location: Location,
}

/// Why a file id couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileIdError {
    /// Not URL-safe base64, or cut short.
    Malformed,
    /// A layout other than the fourth, or a type that isn't known.
    Unsupported(&'static str),
}

impl fmt::Display for FileIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str("the file id is malformed"),
            Self::Unsupported(what) => write!(f, "the file id is unsupported: {what}"),
        }
    }
}

impl std::error::Error for FileIdError {}

impl FileId {
    pub fn parse(file_id: &str) -> Result<Self, FileIdError> {
        let bytes = rle_decode(&base64_decode(file_id).ok_or(FileIdError::Malformed)?);
        let [rest @ .., sub_version, version] = &bytes[..] else {
            return Err(FileIdError::Malformed);
        };
        if *version != VERSION {
            return Err(FileIdError::Unsupported("a layout other than the fourth"));
        }
        let mut reader = Reader(rest);
        let type_id = reader.u32()?;
        let file_type = FileType::from_id(type_id & !(WEB_LOCATION_FLAG | FILE_REFERENCE_FLAG))
            .ok_or(FileIdError::Unsupported("a file type that isn't known"))?;
        let dc_id = reader.i32()?;
        let file_reference = if type_id & FILE_REFERENCE_FLAG != 0 {
            reader.bytes()?
        } else {
            Vec::new()
        };
        let location = if type_id & WEB_LOCATION_FLAG != 0 {
            let url = String::from_utf8(reader.bytes()?).map_err(|_| FileIdError::Malformed)?;
            Location::Web {
                url,
                access_hash: reader.i64()?,
            }
        } else {
            let id = reader.i64()?;
            let access_hash = reader.i64()?;
            if file_type.is_photo() {
                if *sub_version < PHOTO_SOURCE_SUB_VERSION {
                    return Err(FileIdError::Unsupported(
                        "a photo id from before photos named their sizes",
                    ));
                }
                Location::Photo {
                    id,
                    access_hash,
                    source: reader.photo_source()?,
                }
            } else {
                Location::Document { id, access_hash }
            }
        };
        Ok(Self {
            file_type,
            dc_id,
            file_reference,
            location,
        })
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut type_id = self.file_type.id();
        if matches!(self.location, Location::Web { .. }) {
            type_id |= WEB_LOCATION_FLAG;
        }
        if !self.file_reference.is_empty() {
            type_id |= FILE_REFERENCE_FLAG;
        }
        out.extend(type_id.to_le_bytes());
        out.extend(self.dc_id.to_le_bytes());
        if !self.file_reference.is_empty() {
            put_bytes(&mut out, &self.file_reference);
        }
        match &self.location {
            Location::Web { url, access_hash } => {
                put_bytes(&mut out, url.as_bytes());
                out.extend(access_hash.to_le_bytes());
            }
            Location::Document { id, access_hash } => {
                out.extend(id.to_le_bytes());
                out.extend(access_hash.to_le_bytes());
            }
            Location::Photo {
                id,
                access_hash,
                source,
            } => {
                out.extend(id.to_le_bytes());
                out.extend(access_hash.to_le_bytes());
                put_photo_source(&mut out, source);
            }
        }
        out.extend([SUB_VERSION, VERSION]);
        out
    }

    /// The file's `file_unique_id`. `None` for a photo from before photos
    /// named their sizes, which has none that can be worked out.
    pub fn unique_id(&self) -> Option<String> {
        let mut out = Vec::new();
        match &self.location {
            Location::Web { url, .. } => {
                out.extend(0u32.to_le_bytes());
                put_bytes(&mut out, url.as_bytes());
            }
            Location::Document { id, .. } => {
                out.extend(self.file_type.unique_type().to_le_bytes());
                out.extend(id.to_le_bytes());
            }
            Location::Photo { id, source, .. } => {
                out.extend(self.file_type.unique_type().to_le_bytes());
                match *source {
                    PhotoSource::Legacy { .. } => return None,
                    PhotoSource::FullLegacy {
                        volume_id, local_id, ..
                    }
                    | PhotoSource::ChatPhotoSmallLegacy {
                        volume_id, local_id, ..
                    }
                    | PhotoSource::ChatPhotoBigLegacy {
                        volume_id, local_id, ..
                    }
                    | PhotoSource::StickerSetThumbnailLegacy {
                        volume_id, local_id, ..
                    } => {
                        out.extend(volume_id.to_le_bytes());
                        out.extend(local_id.to_le_bytes());
                    }
                    // The size letters are moved up by 5, past the marks below.
                    PhotoSource::Thumbnail { thumbnail_type, .. } => {
                        out.extend(id.to_le_bytes());
                        out.push(thumbnail_type.wrapping_add(5));
                    }
                    PhotoSource::ChatPhotoSmall { .. } => {
                        out.extend(id.to_le_bytes());
                        out.push(0);
                    }
                    PhotoSource::ChatPhotoBig { .. } => {
                        out.extend(id.to_le_bytes());
                        out.push(1);
                    }
                    PhotoSource::StickerSetThumbnail { set_id, .. } => {
                        out.extend(set_id.to_le_bytes());
                        out.push(2);
                    }
                    PhotoSource::StickerSetThumbnailVersion { set_id, version, .. } => {
                        out.extend(set_id.to_le_bytes());
                        out.push(2);
                        out.extend(version.to_le_bytes());
                    }
                }
            }
        }
        Some(base64_encode(&rle_encode(&out)))
    }

    /// The id of a photo in one of its sizes, by type letter.
    pub fn photo(photo: &types::Photo, size: &str) -> Self {
        Self {
            file_type: FileType::Photo,
            dc_id: photo.dc_id,
            file_reference: photo.file_reference.clone(),
            location: Location::Photo {
                id: photo.id,
                access_hash: photo.access_hash,
                source: PhotoSource::Thumbnail {
                    file_type: FileType::Photo.id(),
                    thumbnail_type: size.bytes().next().unwrap_or(b'x'),
                },
            },
        }
    }

    /// The id of a document, as the type that its attributes say: a
    /// sticker, an animation, a round video, a video, a voice message, a
    /// song, or a file.
    pub fn document(document: &types::Document) -> Self {
        Self {
            file_type: document_type(document),
            dc_id: document.dc_id,
            file_reference: document.file_reference.clone(),
            location: Location::Document {
                id: document.id,
                access_hash: document.access_hash,
            },
        }
    }

    /// The id of a document's preview, in one of its sizes.
    pub fn document_thumbnail(document: &types::Document, size: &str) -> Self {
        Self {
            file_type: FileType::Thumbnail,
            dc_id: document.dc_id,
            file_reference: document.file_reference.clone(),
            location: Location::Photo {
                id: document.id,
                access_hash: document.access_hash,
                source: PhotoSource::Thumbnail {
                    file_type: FileType::Thumbnail.id(),
                    thumbnail_type: size.bytes().next().unwrap_or(b'm'),
                },
            },
        }
    }

    /// The photo or document of a message's media, as the Bot API names it:
    /// a photo in its largest size.
    pub fn media(media: &enums::MessageMedia) -> Option<Self> {
        match media {
            enums::MessageMedia::Photo(media) => match media.photo.as_ref()? {
                enums::Photo::Photo(photo) => {
                    let location = FileLocation::photo(photo, None)?;
                    let enums::InputFileLocation::InputPhotoFileLocation(location) = location.location else {
                        return None;
                    };
                    Some(Self::photo(photo, &location.thumb_size))
                }
                enums::Photo::Empty(_) => None,
            },
            enums::MessageMedia::Document(media) => match media.document.as_ref()? {
                enums::Document::Document(document) => Some(Self::document(document)),
                enums::Document::Empty(_) => None,
            },
            _ => None,
        }
    }

    /// What to send to send the file again, as a photo or a document.
    /// `None` for a file that can't be sent so: a size of a chat's photo, a
    /// preview, or a file on the web.
    pub fn to_input_media(&self) -> Option<enums::InputMedia> {
        match &self.location {
            Location::Photo { id, access_hash, .. } if self.file_type == FileType::Photo => Some(
                types::InputMediaPhoto {
                    spoiler: false,
                    live_photo: false,
                    id: types::InputPhoto {
                        id: *id,
                        access_hash: *access_hash,
                        file_reference: self.file_reference.clone(),
                    }
                    .into(),
                    ttl_seconds: None,
                    video: None,
                }
                .into(),
            ),
            Location::Document { id, access_hash } => Some(
                types::InputMediaDocument {
                    spoiler: false,
                    id: types::InputDocument {
                        id: *id,
                        access_hash: *access_hash,
                        file_reference: self.file_reference.clone(),
                    }
                    .into(),
                    video_cover: None,
                    video_timestamp: None,
                    ttl_seconds: None,
                    query: None,
                }
                .into(),
            ),
            _ => None,
        }
    }

    /// Where to download the file from. `None` for a file on the web, which
    /// is downloaded another way, and an id from before photos named their sizes.
    pub fn to_location(&self) -> Option<FileLocation> {
        let location: enums::InputFileLocation = match &self.location {
            Location::Web { .. } => return None,
            Location::Document { id, access_hash } => types::InputDocumentFileLocation {
                id: *id,
                access_hash: *access_hash,
                file_reference: self.file_reference.clone(),
                thumb_size: String::new(),
            }
            .into(),
            Location::Photo {
                id,
                access_hash,
                source,
            } => match *source {
                PhotoSource::Thumbnail {
                    file_type,
                    thumbnail_type,
                } => {
                    let thumb_size = char::from(thumbnail_type).to_string();
                    let of_photo = FileType::from_id(file_type).is_some_and(|kind| {
                        kind.is_photo() && kind != FileType::Thumbnail && kind != FileType::EncryptedThumbnail
                    });
                    if of_photo {
                        types::InputPhotoFileLocation {
                            id: *id,
                            access_hash: *access_hash,
                            file_reference: self.file_reference.clone(),
                            thumb_size,
                        }
                        .into()
                    } else {
                        types::InputDocumentFileLocation {
                            id: *id,
                            access_hash: *access_hash,
                            file_reference: self.file_reference.clone(),
                            thumb_size,
                        }
                        .into()
                    }
                }
                PhotoSource::ChatPhotoSmall { chat_id, access_hash }
                | PhotoSource::ChatPhotoSmallLegacy {
                    chat_id, access_hash, ..
                } => types::InputPeerPhotoFileLocation {
                    big: false,
                    peer: input_peer(chat_id, access_hash)?,
                    photo_id: *id,
                }
                .into(),
                PhotoSource::ChatPhotoBig { chat_id, access_hash }
                | PhotoSource::ChatPhotoBigLegacy {
                    chat_id, access_hash, ..
                } => types::InputPeerPhotoFileLocation {
                    big: true,
                    peer: input_peer(chat_id, access_hash)?,
                    photo_id: *id,
                }
                .into(),
                PhotoSource::StickerSetThumbnail { set_id, access_hash }
                | PhotoSource::StickerSetThumbnailLegacy {
                    set_id, access_hash, ..
                } => types::InputStickerSetThumb {
                    stickerset: types::InputStickerSetID {
                        id: set_id,
                        access_hash,
                    }
                    .into(),
                    thumb_version: 0,
                }
                .into(),
                PhotoSource::StickerSetThumbnailVersion {
                    set_id,
                    access_hash,
                    version,
                } => types::InputStickerSetThumb {
                    stickerset: types::InputStickerSetID {
                        id: set_id,
                        access_hash,
                    }
                    .into(),
                    thumb_version: version,
                }
                .into(),
                PhotoSource::Legacy { .. } | PhotoSource::FullLegacy { .. } => return None,
            },
        };
        Some(FileLocation {
            location,
            dc_id: Some(self.dc_id),
            size: None,
        })
    }
}

impl fmt::Display for FileId {
    /// The id as the Bot API writes it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&base64_encode(&rle_encode(&self.to_bytes())))
    }
}

impl std::str::FromStr for FileId {
    type Err = FileIdError;

    fn from_str(file_id: &str) -> Result<Self, Self::Err> {
        Self::parse(file_id)
    }
}

/// A peer as requests name it, from its Bot API id and access hash.
fn input_peer(chat_id: i64, access_hash: i64) -> Option<enums::InputPeer> {
    Some(match PeerId::from_bot_api_id(chat_id)? {
        PeerId::User(user_id) => types::InputPeerUser { user_id, access_hash }.into(),
        PeerId::Chat(chat_id) => types::InputPeerChat { chat_id }.into(),
        PeerId::Channel(channel_id) => types::InputPeerChannel {
            channel_id,
            access_hash,
        }
        .into(),
    })
}

/// The Bot API's type of a document, by its attributes.
pub fn document_type(document: &types::Document) -> FileType {
    let mut kind = FileType::Document;
    for attribute in &document.attributes {
        match attribute {
            enums::DocumentAttribute::Sticker(_) | enums::DocumentAttribute::CustomEmoji(_) => {
                return FileType::Sticker
            }
            enums::DocumentAttribute::Animated => return FileType::Animation,
            enums::DocumentAttribute::Video(video) if video.round_message => kind = FileType::VideoNote,
            enums::DocumentAttribute::Video(_) if kind == FileType::Document => kind = FileType::Video,
            enums::DocumentAttribute::Audio(audio) if audio.voice => kind = FileType::Voice,
            enums::DocumentAttribute::Audio(_) if kind == FileType::Document => kind = FileType::Audio,
            _ => {}
        }
    }
    kind
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], FileIdError> {
        if self.0.len() < N {
            return Err(FileIdError::Malformed);
        }
        let (head, rest) = self.0.split_at(N);
        self.0 = rest;
        Ok(head.try_into().expect("N bytes"))
    }

    fn u32(&mut self) -> Result<u32, FileIdError> {
        self.take().map(u32::from_le_bytes)
    }

    fn i32(&mut self) -> Result<i32, FileIdError> {
        self.take().map(i32::from_le_bytes)
    }

    fn i64(&mut self) -> Result<i64, FileIdError> {
        self.take().map(i64::from_le_bytes)
    }

    /// TL `bytes`: a length, the bytes, and padding to four.
    fn bytes(&mut self) -> Result<Vec<u8>, FileIdError> {
        let [first] = self.take()?;
        let (len, header) = if first == 254 {
            let [a, b, c] = self.take()?;
            (u32::from_le_bytes([a, b, c, 0]) as usize, 4)
        } else {
            (first as usize, 1)
        };
        let padded = (header + len).div_ceil(4) * 4 - header;
        if self.0.len() < padded {
            return Err(FileIdError::Malformed);
        }
        let bytes = self.0[..len].to_vec();
        self.0 = &self.0[padded..];
        Ok(bytes)
    }

    fn photo_source(&mut self) -> Result<PhotoSource, FileIdError> {
        Ok(match self.u32()? {
            0 => PhotoSource::Legacy { secret: self.i64()? },
            1 => PhotoSource::Thumbnail {
                file_type: self.u32()?,
                thumbnail_type: u8::try_from(self.i32()?).map_err(|_| FileIdError::Malformed)?,
            },
            2 => PhotoSource::ChatPhotoSmall {
                chat_id: self.i64()?,
                access_hash: self.i64()?,
            },
            3 => PhotoSource::ChatPhotoBig {
                chat_id: self.i64()?,
                access_hash: self.i64()?,
            },
            4 => PhotoSource::StickerSetThumbnail {
                set_id: self.i64()?,
                access_hash: self.i64()?,
            },
            5 => PhotoSource::FullLegacy {
                volume_id: self.i64()?,
                secret: self.i64()?,
                local_id: self.i32()?,
            },
            6 => PhotoSource::ChatPhotoSmallLegacy {
                chat_id: self.i64()?,
                access_hash: self.i64()?,
                volume_id: self.i64()?,
                local_id: self.i32()?,
            },
            7 => PhotoSource::ChatPhotoBigLegacy {
                chat_id: self.i64()?,
                access_hash: self.i64()?,
                volume_id: self.i64()?,
                local_id: self.i32()?,
            },
            8 => PhotoSource::StickerSetThumbnailLegacy {
                set_id: self.i64()?,
                access_hash: self.i64()?,
                volume_id: self.i64()?,
                local_id: self.i32()?,
            },
            9 => PhotoSource::StickerSetThumbnailVersion {
                set_id: self.i64()?,
                access_hash: self.i64()?,
                version: self.i32()?,
            },
            _ => return Err(FileIdError::Unsupported("a photo size of a kind that isn't known")),
        })
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    let header = if bytes.len() < 254 {
        out.push(bytes.len() as u8);
        1
    } else {
        out.push(254);
        out.extend(&(bytes.len() as u32).to_le_bytes()[..3]);
        4
    };
    out.extend(bytes);
    let padding = (header + bytes.len()).div_ceil(4) * 4 - (header + bytes.len());
    out.extend(std::iter::repeat(0).take(padding));
}

fn put_photo_source(out: &mut Vec<u8>, source: &PhotoSource) {
    let mut put = |kind: u32, longs: &[i64], ints: &[i32]| {
        out.extend(kind.to_le_bytes());
        for long in longs {
            out.extend(long.to_le_bytes());
        }
        for int in ints {
            out.extend(int.to_le_bytes());
        }
    };
    match *source {
        PhotoSource::Legacy { secret } => put(0, &[secret], &[]),
        PhotoSource::Thumbnail {
            file_type,
            thumbnail_type,
        } => put(1, &[], &[file_type as i32, i32::from(thumbnail_type)]),
        PhotoSource::ChatPhotoSmall { chat_id, access_hash } => put(2, &[chat_id, access_hash], &[]),
        PhotoSource::ChatPhotoBig { chat_id, access_hash } => put(3, &[chat_id, access_hash], &[]),
        PhotoSource::StickerSetThumbnail { set_id, access_hash } => put(4, &[set_id, access_hash], &[]),
        PhotoSource::FullLegacy {
            volume_id,
            local_id,
            secret,
        } => put(5, &[volume_id, secret], &[local_id]),
        PhotoSource::ChatPhotoSmallLegacy {
            chat_id,
            access_hash,
            volume_id,
            local_id,
        } => put(6, &[chat_id, access_hash, volume_id], &[local_id]),
        PhotoSource::ChatPhotoBigLegacy {
            chat_id,
            access_hash,
            volume_id,
            local_id,
        } => put(7, &[chat_id, access_hash, volume_id], &[local_id]),
        PhotoSource::StickerSetThumbnailLegacy {
            set_id,
            access_hash,
            volume_id,
            local_id,
        } => put(8, &[set_id, access_hash, volume_id], &[local_id]),
        PhotoSource::StickerSetThumbnailVersion {
            set_id,
            access_hash,
            version,
        } => put(9, &[set_id, access_hash], &[version]),
    }
}

/// Each run of zero bytes becomes a zero and the run's length.
fn rle_encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut zeros = 0u8;
    for &byte in bytes {
        if byte == 0 {
            zeros += 1;
            if zeros == u8::MAX {
                out.extend([0, zeros]);
                zeros = 0;
            }
            continue;
        }
        if zeros > 0 {
            out.extend([0, zeros]);
            zeros = 0;
        }
        out.push(byte);
    }
    if zeros > 0 {
        out.extend([0, zeros]);
    }
    out
}

fn rle_decode(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 2);
    let mut zero = false;
    for &byte in bytes {
        if zero {
            out.extend(std::iter::repeat(0).take(byte as usize));
            zero = false;
        } else if byte == 0 {
            zero = true;
        } else {
            out.push(byte);
        }
    }
    out
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// URL-safe base64 without padding.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// Takes the standard alphabet and padding too.
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut n = 0u32;
    let mut bits = 0;
    for byte in text.trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        n = n << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the Bot API's answers to `sendPhoto`, `sendDocument` and
    /// `sendMediaGroup`: each `file_id` with its `file_unique_id`.
    const REAL: [(&str, &str); 8] = [
        (
            "AgACAgIAAxkDAAJiTWshBlfwq3XXbA77rHeLSUuArzDfAAIdJmsb8w8ISTV3wzI41OC_AQADAgADcwADPQQ",
            "AQADHSZrG_MPCEl4",
        ),
        (
            "AgACAgIAAxkDAAJiTWshBlfwq3XXbA77rHeLSUuArzDfAAIdJmsb8w8ISTV3wzI41OC_AQADAgADbQADPQQ",
            "AQADHSZrG_MPCEly",
        ),
        (
            "AgACAgIAAxkDAAJiTWshBlfwq3XXbA77rHeLSUuArzDfAAIdJmsb8w8ISTV3wzI41OC_AQADAgADeAADPQQ",
            "AQADHSZrG_MPCEl9",
        ),
        (
            "AgACAgIAAxkDAAJiTWshBlfwq3XXbA77rHeLSUuArzDfAAIdJmsb8w8ISTV3wzI41OC_AQADAgADeQADPQQ",
            "AQADHSZrG_MPCEl-",
        ),
        (
            "AgACAgIAAxkDAAJiTWshBlfwq3XXbA77rHeLSUuArzDfAAIdJmsb8w8ISTV3wzI41OC_AQADAgADdwADPQQ",
            "AQADHSZrG_MPCEl8",
        ),
        (
            "BQACAgIAAxkDAAJih2shNggKMoLA-zYXpPC3a3V0OhMeAALHqAAC8w8ISapbcYxe68wVPQQ",
            "AgADx6gAAvMPCEk",
        ),
        (
            "AAMCAgADFQdrITYiwJT7MP5tJIog71PLMqXSKAACy6gAAvMPCElAAZqgvWGGwgEAB20AAz0E",
            "AQADy6gAAvMPCEly",
        ),
        (
            "BAACAgIAAxUHayE2IsCU-zD-bSSKIO9TyzKl0igAAsuoAALzDwhJQAGaoL1hhsI9BA",
            "AgADy6gAAvMPCEk",
        ),
    ];

    #[test]
    fn real_ids_read_back_and_give_their_unique_ids() {
        for (file_id, unique_id) in REAL {
            let parsed = FileId::parse(file_id).unwrap();
            assert_eq!(parsed.to_string(), file_id);
            assert_eq!(parsed.unique_id().as_deref(), Some(unique_id), "{file_id}");
        }
    }

    #[test]
    fn a_photo_id_says_which_size() {
        let id = FileId::parse(REAL[0].0).unwrap();
        assert_eq!(
            (id.file_type, id.dc_id, id.file_reference.len()),
            (FileType::Photo, 2, 25)
        );
        let Location::Photo {
            id: photo_id, source, ..
        } = id.location
        else {
            panic!("not a photo")
        };
        assert_eq!(photo_id, 0x4908_0ff3_1b6b_261d);
        assert_eq!(
            source,
            PhotoSource::Thumbnail {
                file_type: 2,
                thumbnail_type: b's'
            }
        );
        let location = id.to_location().unwrap();
        assert!(matches!(
            location.location,
            enums::InputFileLocation::InputPhotoFileLocation(ref photo) if photo.thumb_size == "s"
        ));
        assert!(matches!(id.to_input_media(), Some(enums::InputMedia::Photo(_))));
    }

    #[test]
    fn a_video_and_its_preview() {
        let video = FileId::parse(REAL[7].0).unwrap();
        assert_eq!(video.file_type, FileType::Video);
        assert!(matches!(video.to_input_media(), Some(enums::InputMedia::Document(_))));
        // The preview is a size of the video, which is a document.
        let preview = FileId::parse(REAL[6].0).unwrap();
        assert_eq!(preview.file_type, FileType::Thumbnail);
        assert!(preview.to_input_media().is_none());
        assert!(matches!(
            preview.to_location().unwrap().location,
            enums::InputFileLocation::InputDocumentFileLocation(ref document) if document.thumb_size == "m"
        ));
    }

    #[test]
    fn ids_made_here_read_back() {
        let ids = [
            FileId {
                file_type: FileType::ProfilePhoto,
                dc_id: 4,
                file_reference: Vec::new(),
                location: Location::Photo {
                    id: 1,
                    access_hash: -2,
                    source: PhotoSource::ChatPhotoBig {
                        chat_id: -1_000_000_001_234,
                        access_hash: 77,
                    },
                },
            },
            FileId {
                file_type: FileType::Thumbnail,
                dc_id: 1,
                file_reference: vec![7; 300],
                location: Location::Photo {
                    id: 0,
                    access_hash: 0,
                    source: PhotoSource::StickerSetThumbnailVersion {
                        set_id: 5,
                        access_hash: 6,
                        version: 3,
                    },
                },
            },
            FileId {
                file_type: FileType::Document,
                dc_id: 5,
                file_reference: vec![1, 0, 0, 2],
                location: Location::Web {
                    url: "https://example.org/a.pdf".to_owned(),
                    access_hash: 9,
                },
            },
        ];
        for id in ids {
            assert_eq!(FileId::parse(&id.to_string()).unwrap(), id);
        }
        let Some(FileLocation {
            location: enums::InputFileLocation::InputPeerPhotoFileLocation(photo),
            ..
        }) = FileId::parse(&ids_first()).unwrap().to_location()
        else {
            panic!("not a chat photo")
        };
        assert!(photo.big);
        assert!(matches!(photo.peer, enums::InputPeer::Channel(channel) if channel.channel_id == 1234));
    }

    fn ids_first() -> String {
        FileId {
            file_type: FileType::ProfilePhoto,
            dc_id: 4,
            file_reference: Vec::new(),
            location: Location::Photo {
                id: 1,
                access_hash: -2,
                source: PhotoSource::ChatPhotoBig {
                    chat_id: -1_000_000_001_234,
                    access_hash: 77,
                },
            },
        }
        .to_string()
    }

    #[test]
    fn long_zero_runs_and_bad_input() {
        let bytes: Vec<u8> = [vec![1], vec![0; 600], vec![2]].concat();
        assert_eq!(rle_decode(&rle_encode(&bytes)), bytes);
        // A run is at most 255 long.
        assert_eq!(rle_encode(&[0; 300]), [0, 255, 0, 45]);
        assert_eq!(FileId::parse("!!"), Err(FileIdError::Malformed));
        assert_eq!(FileId::parse(""), Err(FileIdError::Malformed));
        assert!(matches!(FileId::parse("AQADAQAAAAI"), Err(FileIdError::Unsupported(_))));
    }
}
