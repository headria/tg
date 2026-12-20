//! Media by kind: audio, voice notes, videos, round videos, animations and
//! stickers, each an uploaded file with the attributes that make Telegram
//! show it as that kind.

use std::path::Path;

use tg_tl::{enums, types};

use super::messages::mime_type;
use super::stickers::sticker_mime_type;
use super::{Client, InputMessage, Message};
use crate::peers::PeerId;
use crate::Error;

/// What a player shows for a piece of music.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioInfo {
    /// In seconds.
    pub duration: i32,
    pub title: Option<String>,
    pub performer: Option<String>,
}

/// A video's size and length. Zeros are allowed: apps then work them out.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VideoInfo {
    /// In seconds.
    pub duration: f64,
    pub width: i32,
    pub height: i32,
    /// Whether it can be played while it downloads.
    pub supports_streaming: bool,
}

fn uploaded(
    file: enums::InputFile,
    mime_type: &str,
    attributes: Vec<enums::DocumentAttribute>,
    nosound_video: bool,
) -> types::InputMediaUploadedDocument {
    types::InputMediaUploadedDocument {
        nosound_video,
        force_file: false,
        spoiler: false,
        file,
        thumb: None,
        mime_type: mime_type.to_owned(),
        attributes,
        stickers: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
    }
}

fn name(file_name: &str) -> enums::DocumentAttribute {
    types::DocumentAttributeFilename {
        file_name: file_name.to_owned(),
    }
    .into()
}

fn video_attribute(info: VideoInfo, round: bool) -> enums::DocumentAttribute {
    types::DocumentAttributeVideo {
        round_message: round,
        supports_streaming: info.supports_streaming,
        nosound: false,
        duration: info.duration,
        w: info.width,
        h: info.height,
        preload_prefix_size: None,
        video_start_ts: None,
        video_codec: None,
    }
    .into()
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned())
}

impl InputMessage {
    /// An uploaded piece of music, shown in a player.
    pub fn audio(self, file: enums::InputFile, file_name: &str, info: AudioInfo) -> Self {
        let audio = types::DocumentAttributeAudio {
            voice: false,
            duration: info.duration,
            title: info.title,
            performer: info.performer,
            waveform: None,
        };
        self.media(uploaded(
            file,
            mime_type(file_name),
            vec![audio.into(), name(file_name)],
            false,
        ))
    }

    /// An uploaded voice note: Ogg with Opus inside, this many seconds
    /// long, and maybe the waveform to draw (5-bit values, packed).
    pub fn voice(self, file: enums::InputFile, duration: i32, waveform: Option<Vec<u8>>) -> Self {
        let voice = types::DocumentAttributeAudio {
            voice: true,
            duration,
            title: None,
            performer: None,
            waveform,
        };
        self.media(uploaded(file, "audio/ogg", vec![voice.into()], false))
    }

    /// An uploaded video, shown in a player.
    pub fn video(self, file: enums::InputFile, file_name: &str, info: VideoInfo) -> Self {
        let attributes = vec![video_attribute(info, false), name(file_name)];
        self.media(uploaded(file, mime_type(file_name), attributes, false))
    }

    /// An uploaded round video: square MP4, `length` pixels a side, at
    /// most a minute long.
    pub fn video_note(self, file: enums::InputFile, duration: i32, length: i32) -> Self {
        let info = VideoInfo {
            duration: f64::from(duration),
            width: length,
            height: length,
            supports_streaming: false,
        };
        self.media(uploaded(file, "video/mp4", vec![video_attribute(info, true)], false))
    }

    /// An uploaded animation: a GIF, or a video without sound that loops.
    pub fn animation(self, file: enums::InputFile, file_name: &str, info: VideoInfo) -> Self {
        let mut attributes = vec![types::DocumentAttributeAnimated {}.into(), name(file_name)];
        let mime_type = mime_type(file_name);
        if mime_type != "image/gif" {
            attributes.insert(0, video_attribute(info, false));
        }
        self.media(uploaded(file, mime_type, attributes, true))
    }

    /// An uploaded sticker: WebP or PNG, WebM, or TGS, standing for `emoji`.
    pub fn sticker(self, file: enums::InputFile, file_name: &str, emoji: &str) -> Self {
        let sticker = types::DocumentAttributeSticker {
            mask: false,
            alt: emoji.to_owned(),
            stickerset: enums::InputStickerSet::Empty,
            mask_coords: None,
        };
        let mime_type = sticker_mime_type(file_name);
        self.media(uploaded(file, mime_type, vec![sticker.into(), name(file_name)], false))
    }

    /// A thumbnail for the uploaded file: a JPEG at most 320 pixels a
    /// side. Other media have none.
    pub fn thumb(mut self, thumb: enums::InputFile) -> Self {
        if let Some(enums::InputMedia::UploadedDocument(media)) = &mut self.media {
            media.thumb = Some(thumb);
        }
        self
    }

    /// Covers the photo or video until it is tapped.
    pub fn spoiler(mut self) -> Self {
        match &mut self.media {
            Some(enums::InputMedia::UploadedPhoto(media)) => media.spoiler = true,
            Some(enums::InputMedia::UploadedDocument(media)) => media.spoiler = true,
            Some(enums::InputMedia::Photo(media)) => media.spoiler = true,
            Some(enums::InputMedia::Document(media)) => media.spoiler = true,
            Some(enums::InputMedia::PhotoExternal(media)) => media.spoiler = true,
            Some(enums::InputMedia::DocumentExternal(media)) => media.spoiler = true,
            _ => {}
        }
        self
    }

    /// Deletes the photo or video this many seconds after it is opened.
    pub fn self_destruct(mut self, seconds: i32) -> Self {
        match &mut self.media {
            Some(enums::InputMedia::UploadedPhoto(media)) => media.ttl_seconds = Some(seconds),
            Some(enums::InputMedia::UploadedDocument(media)) => media.ttl_seconds = Some(seconds),
            Some(enums::InputMedia::Photo(media)) => media.ttl_seconds = Some(seconds),
            Some(enums::InputMedia::Document(media)) => media.ttl_seconds = Some(seconds),
            _ => {}
        }
        self
    }
}

impl Client {
    /// Uploads a file and sends it as music.
    pub async fn send_audio(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        info: AudioInfo,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let path = path.as_ref();
        let file = self.upload_file(path).await?;
        self.send_message(chat, caption.into().audio(file, &file_name_of(path), info))
            .await
    }

    /// Uploads an Ogg Opus file and sends it as a voice note.
    pub async fn send_voice(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        duration: i32,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let file = self.upload_file(path).await?;
        self.send_message(chat, caption.into().voice(file, duration, None))
            .await
    }

    /// Uploads a file and sends it as a video.
    pub async fn send_video(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        info: VideoInfo,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let path = path.as_ref();
        let file = self.upload_file(path).await?;
        self.send_message(chat, caption.into().video(file, &file_name_of(path), info))
            .await
    }

    /// Uploads a square MP4 and sends it as a round video.
    pub async fn send_video_note(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        duration: i32,
        length: i32,
    ) -> Result<Message, Error> {
        let file = self.upload_file(path).await?;
        self.send_message(chat, InputMessage::default().video_note(file, duration, length))
            .await
    }

    /// Uploads a GIF or silent video and sends it as an animation.
    pub async fn send_animation(
        &self,
        chat: PeerId,
        path: impl AsRef<Path>,
        info: VideoInfo,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let path = path.as_ref();
        let file = self.upload_file(path).await?;
        self.send_message(chat, caption.into().animation(file, &file_name_of(path), info))
            .await
    }

    /// Uploads a file and sends it as a sticker, standing for `emoji`.
    pub async fn send_sticker(&self, chat: PeerId, path: impl AsRef<Path>, emoji: &str) -> Result<Message, Error> {
        let path = path.as_ref();
        let file = self.upload_file(path).await?;
        self.send_message(chat, InputMessage::default().sticker(file, &file_name_of(path), emoji))
            .await
    }
}

/// One item of paid media: before it is bought, a preview; after, the media.
#[derive(Debug, Clone, PartialEq)]
pub enum PaidMediaItem {
    Preview {
        width: Option<i32>,
        height: Option<i32>,
        /// For a video, in seconds.
        video_duration: Option<i32>,
    },
    Media(Box<enums::MessageMedia>),
}

/// Photos and videos that are paid for in Stars to be seen.
#[derive(Debug, Clone, PartialEq)]
pub struct PaidMedia {
    pub stars: i64,
    pub items: Vec<PaidMediaItem>,
}

impl PaidMedia {
    /// `None` for media that are not paid media.
    pub fn from_media(media: &enums::MessageMedia) -> Option<Self> {
        let enums::MessageMedia::PaidMedia(media) = media else {
            return None;
        };
        let items = media
            .extended_media
            .iter()
            .map(|item| match item {
                enums::MessageExtendedMedia::Preview(preview) => PaidMediaItem::Preview {
                    width: preview.w,
                    height: preview.h,
                    video_duration: preview.video_duration,
                },
                enums::MessageExtendedMedia::MessageExtendedMedia(bought) => PaidMediaItem::Media(bought.media.clone()),
            })
            .collect();
        Some(Self {
            stars: media.stars_amount,
            items,
        })
    }
}

impl Message {
    /// The paid media that the message holds, if it holds them.
    pub fn paid_media(&self) -> Option<PaidMedia> {
        PaidMedia::from_media(self.media()?)
    }
}

impl Client {
    /// Sends photos and videos that are seen once paid for, at `stars`
    /// for them all, with the message's text as their caption. A bot can
    /// set a `payload` for itself, which it gets back with each purchase.
    /// The message's own media, if any, are left out.
    pub async fn send_paid_media(
        &self,
        chat: PeerId,
        stars: i64,
        media: Vec<enums::InputMedia>,
        payload: Option<&str>,
        caption: impl Into<InputMessage>,
    ) -> Result<Message, Error> {
        let peer = self.input_peer(chat).await?;
        let mut extended_media = Vec::with_capacity(media.len());
        for media in media {
            extended_media.push(self.stored_media(&peer, media).await?);
        }
        let paid = types::InputMediaPaidMedia {
            stars_amount: stars,
            extended_media,
            payload: payload.map(str::to_owned),
        };
        self.send_message(chat, caption.into().media(paid)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> enums::InputFile {
        types::InputFile {
            id: 1,
            parts: 1,
            name: "a".into(),
            md5_checksum: String::new(),
        }
        .into()
    }

    fn document(message: &InputMessage) -> &types::InputMediaUploadedDocument {
        match &message.media {
            Some(enums::InputMedia::UploadedDocument(document)) => document,
            other => panic!("not a document: {other:?}"),
        }
    }

    #[test]
    fn a_gif_is_an_animation_without_a_video_attribute() {
        let gif = InputMessage::default().animation(file(), "a.gif", VideoInfo::default());
        let gif = document(&gif);
        assert_eq!(gif.mime_type, "image/gif");
        assert_eq!(
            gif.attributes,
            [types::DocumentAttributeAnimated {}.into(), name("a.gif")]
        );
        let voice = InputMessage::default().voice(file(), 3, Some(vec![1, 2]));
        assert_eq!(
            document(&voice).attributes,
            [types::DocumentAttributeAudio {
                voice: true,
                duration: 3,
                title: None,
                performer: None,
                waveform: Some(vec![1, 2]),
            }
            .into()]
        );
        let sticker = InputMessage::default().sticker(file(), "a.tgs", "🙂");
        assert_eq!(document(&sticker).mime_type, "application/x-tgsticker");
    }

    #[test]
    fn uploads_take_a_thumb_a_spoiler_and_a_timer() {
        let thumb: enums::InputFile = types::InputFile {
            id: 2,
            parts: 1,
            name: "t.jpg".into(),
            md5_checksum: String::new(),
        }
        .into();
        let video = InputMessage::default()
            .video(file(), "v.mp4", VideoInfo::default())
            .thumb(thumb.clone())
            .spoiler()
            .self_destruct(10);
        let video = document(&video);
        assert_eq!(video.thumb, Some(thumb.clone()));
        assert!(video.spoiler);
        assert_eq!(video.ttl_seconds, Some(10));

        let photo = InputMessage::default()
            .photo(file())
            .thumb(thumb)
            .spoiler()
            .self_destruct(5);
        let Some(enums::InputMedia::UploadedPhoto(photo)) = &photo.media else {
            panic!("not a photo")
        };
        assert!(photo.spoiler);
        assert_eq!(photo.ttl_seconds, Some(5));

        let by_id = |media: enums::InputMedia| InputMessage::default().media(media).spoiler().self_destruct(3).media;
        let Some(enums::InputMedia::Photo(photo)) = by_id(
            types::InputMediaPhoto {
                spoiler: false,
                live_photo: false,
                id: enums::InputPhoto::Empty,
                ttl_seconds: None,
                video: None,
            }
            .into(),
        ) else {
            panic!("not a photo")
        };
        assert_eq!((photo.spoiler, photo.ttl_seconds), (true, Some(3)));
        let Some(enums::InputMedia::Document(document)) = by_id(
            types::InputMediaDocument {
                spoiler: false,
                id: enums::InputDocument::Empty,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
                query: None,
            }
            .into(),
        ) else {
            panic!("not a document")
        };
        assert_eq!((document.spoiler, document.ttl_seconds), (true, Some(3)));
        let Some(enums::InputMedia::PhotoExternal(web)) = InputMessage::default().photo_url("u").spoiler().media else {
            panic!("not a web photo")
        };
        assert!(web.spoiler);
        let Some(enums::InputMedia::DocumentExternal(web)) = InputMessage::default().document_url("u").spoiler().media
        else {
            panic!("not a web file")
        };
        assert!(web.spoiler);
    }
}
