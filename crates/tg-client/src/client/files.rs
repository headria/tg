//! Downloading and uploading files.
//!
//! A file is fetched in parts of up to a megabyte with `upload.getFile`,
//! from the data centre that holds it, and sent in parts of half a megabyte
//! with `upload.saveFilePart`, or `upload.saveBigFilePart` above 10 MB.
//! Several parts are in flight at once, on the same connection.
//!
//! A popular file may come from one of Telegram's CDN data centres instead,
//! when the server redirects there: encrypted with AES-256-CTR, and checked
//! part by part against SHA-256 hashes that the file's own data centre
//! gives.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinSet;

use tg_tl::{enums, functions, types};

use super::Client;
use crate::Error;

/// The size of a downloaded part. The server takes at most 1 MiB, and an
/// offset that is a multiple of it.
pub(crate) const DOWNLOAD_PART: i32 = 1024 * 1024;
/// The size of an uploaded part: the largest that the server takes.
pub(crate) const UPLOAD_PART: usize = 512 * 1024;
/// Files above this size are uploaded as "big" files.
pub(crate) const BIG_FILE: u64 = 10 * 1024 * 1024;
/// The most parts that a file may have: 2000 MiB at half a megabyte a part.
/// Premium accounts may send twice as many.
pub(crate) const MAX_PARTS: u64 = 4000;
/// How many parts are in flight at once.
const PARALLEL: usize = 4;

/// Where a file is, and what a download needs to fetch it.
#[derive(Debug, Clone, PartialEq)]
pub struct FileLocation {
    pub location: enums::InputFileLocation,
    /// The data centre that holds the file, if known. Without it the
    /// session's own is asked first, and it says where the file is.
    pub dc_id: Option<i32>,
    /// The file's size in bytes, if known.
    pub size: Option<u64>,
}

/// The largest version of a photo that is stored as a file of its own.
fn largest_size(sizes: &[enums::PhotoSize]) -> Option<(String, u64)> {
    sizes
        .iter()
        .filter_map(|size| match size {
            enums::PhotoSize::PhotoSize(size) => Some((size.r#type.clone(), size.size as u64)),
            enums::PhotoSize::Progressive(size) => Some((size.r#type.clone(), *size.sizes.iter().max()? as u64)),
            // The rest are in the message itself, or empty.
            _ => None,
        })
        .max_by_key(|(_, size)| *size)
}

impl FileLocation {
    /// A file by its Bot API `file_id`.
    pub fn file_id(file_id: &str) -> Result<Self, crate::file_id::FileIdError> {
        crate::file_id::FileId::parse(file_id)?
            .to_location()
            .ok_or(crate::file_id::FileIdError::Unsupported(
                "a file that can't be downloaded by id",
            ))
    }

    /// A photo, in its largest size, or in the size named by its type
    /// letter (`"s"`, `"m"`, `"x"`, `"y"`, `"w"` and so on).
    pub fn photo(photo: &types::Photo, size: Option<&str>) -> Option<Self> {
        let (thumb_size, bytes) = match size {
            Some(wanted) => photo.sizes.iter().find_map(|size| match size {
                enums::PhotoSize::PhotoSize(size) if size.r#type == wanted => {
                    Some((size.r#type.clone(), Some(size.size as u64)))
                }
                enums::PhotoSize::Progressive(size) if size.r#type == wanted => {
                    Some((size.r#type.clone(), size.sizes.iter().max().map(|max| *max as u64)))
                }
                _ => None,
            })?,
            None => {
                let (thumb_size, bytes) = largest_size(&photo.sizes)?;
                (thumb_size, Some(bytes))
            }
        };
        Some(Self {
            location: types::InputPhotoFileLocation {
                id: photo.id,
                access_hash: photo.access_hash,
                file_reference: photo.file_reference.clone(),
                thumb_size,
            }
            .into(),
            dc_id: Some(photo.dc_id),
            size: bytes,
        })
    }

    /// A document: a video, a voice message, a sticker, any file sent as one.
    pub fn document(document: &types::Document) -> Self {
        Self {
            location: types::InputDocumentFileLocation {
                id: document.id,
                access_hash: document.access_hash,
                file_reference: document.file_reference.clone(),
                thumb_size: String::new(),
            }
            .into(),
            dc_id: Some(document.dc_id),
            size: u64::try_from(document.size).ok(),
        }
    }

    /// A thumbnail of a document, by its type letter, or the largest.
    pub fn document_thumbnail(document: &types::Document, size: Option<&str>) -> Option<Self> {
        let thumbs = document.thumbs.as_deref().unwrap_or_default();
        let (thumb_size, bytes) = match size {
            Some(wanted) => thumbs.iter().find_map(|thumb| match thumb {
                enums::PhotoSize::PhotoSize(thumb) if thumb.r#type == wanted => {
                    Some((thumb.r#type.clone(), thumb.size as u64))
                }
                _ => None,
            })?,
            None => largest_size(thumbs)?,
        };
        Some(Self {
            location: types::InputDocumentFileLocation {
                id: document.id,
                access_hash: document.access_hash,
                file_reference: document.file_reference.clone(),
                thumb_size,
            }
            .into(),
            dc_id: Some(document.dc_id),
            size: Some(bytes),
        })
    }

    /// The photo or document of a message's media, if it has one.
    pub fn media(media: &enums::MessageMedia) -> Option<Self> {
        match media {
            enums::MessageMedia::Photo(media) => match media.photo.as_ref()? {
                enums::Photo::Photo(photo) => Self::photo(photo, None),
                enums::Photo::Empty(_) => None,
            },
            enums::MessageMedia::Document(media) => match media.document.as_ref()? {
                enums::Document::Document(document) => Some(Self::document(document)),
                enums::Document::Empty(_) => None,
            },
            _ => None,
        }
    }

    /// The photo or document of a message, if it has one.
    pub fn message(message: &enums::Message) -> Option<Self> {
        match message {
            enums::Message::Message(message) => Self::media(message.media.as_ref()?),
            _ => None,
        }
    }

    /// A user's, group's or channel's profile photo, from its `photo_id`.
    pub fn profile_photo(peer: enums::InputPeer, photo_id: i64, big: bool, dc_id: i32) -> Self {
        Self {
            location: types::InputPeerPhotoFileLocation { big, peer, photo_id }.into(),
            dc_id: Some(dc_id),
            size: None,
        }
    }
}

/// A file being downloaded, part by part, in order. See [`Client::download`].
///
/// A few parts ahead are fetched at once. Dropping it stops the download.
pub struct Download {
    client: Client,
    location: enums::InputFileLocation,
    dc_id: Option<i32>,
    /// Where the file comes from once the server sends it to a CDN.
    cdn: CdnSlot,
    started: bool,
    /// The download's turn among file transfers, from its first part to
    /// its last.
    turn: Option<tokio::sync::OwnedSemaphorePermit>,
    done: bool,
    tasks: JoinSet<(i64, Result<Vec<u8>, Error>)>,
    /// Where the next part to ask for starts.
    next_offset: i64,
    /// Where the next part to hand out starts.
    read_offset: i64,
    /// Where the first part handed out started.
    start: i64,
    /// Parts that arrived before those in front of them. A failure counts
    /// only when its part is next, since parts past the end may fail.
    waiting: BTreeMap<i64, Result<Vec<u8>, Error>>,
    /// The file's size, once known.
    end: Option<i64>,
}

impl Download {
    /// The next part, or `None` at the end. Each part is a megabyte, but the last.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let part_size = DOWNLOAD_PART as i64;
        if self.done {
            return Ok(None);
        }
        if !self.started {
            self.turn = self.client.transfer_turn().await;
            // The first part says where the file is, if that wasn't known,
            // so it comes alone.
            self.started = true;
            let part = self
                .client
                .fetch_part(&self.location, &mut self.dc_id, &self.cdn, self.read_offset)
                .await?;
            return Ok(self.hand_out(part));
        }
        loop {
            if let Some(part) = self.waiting.remove(&self.read_offset) {
                return Ok(self.hand_out(part?));
            }
            while self.tasks.len() < PARALLEL && self.end.map_or(true, |end| self.next_offset < end) {
                let client = self.client.clone();
                let location = self.location.clone();
                let mut dc_id = self.dc_id;
                let cdn = self.cdn.clone();
                let offset = self.next_offset;
                self.tasks
                    .spawn(async move { (offset, client.fetch_part(&location, &mut dc_id, &cdn, offset).await) });
                self.next_offset += part_size;
            }
            let Some(joined) = self.tasks.join_next().await else {
                self.done = true;
                self.turn = None;
                return Ok(None);
            };
            let (offset, part) = match joined {
                Ok(joined) => joined,
                Err(panic) => std::panic::resume_unwind(panic.into_panic()),
            };
            if let Ok(part) = &part {
                if (part.len() as i64) < part_size {
                    let this_end = offset + part.len() as i64;
                    self.end = Some(self.end.map_or(this_end, |end| end.min(this_end)));
                }
            }
            self.waiting.insert(offset, part);
        }
    }

    /// How many bytes were handed out so far.
    pub fn downloaded(&self) -> u64 {
        (self.read_offset - self.start) as u64
    }

    /// The file's size, once known.
    pub fn size(&self) -> Option<u64> {
        self.end.map(|end| (end - self.start).max(0) as u64)
    }

    fn hand_out(&mut self, part: Vec<u8>) -> Option<Vec<u8>> {
        self.read_offset += part.len() as i64;
        let last = (part.len() as i64) < DOWNLOAD_PART as i64 || self.end.is_some_and(|end| self.read_offset >= end);
        if last {
            self.done = true;
            self.turn = None;
            self.tasks.abort_all();
        } else if self.next_offset < self.read_offset {
            self.next_offset = self.read_offset;
        }
        (!part.is_empty()).then_some(part)
    }
}

/// A file that is too large to upload.
fn too_large(size: u64) -> Error {
    Error::FileTooLarge {
        size,
        max: MAX_PARTS * UPLOAD_PART as u64,
    }
}

impl Client {
    /// Downloads a file part by part, for streaming it.
    pub fn download(&self, location: &FileLocation) -> Download {
        Download {
            client: self.clone(),
            location: location.location.clone(),
            dc_id: location.dc_id,
            cdn: CdnSlot::default(),
            started: false,
            turn: None,
            done: false,
            tasks: JoinSet::new(),
            next_offset: 0,
            read_offset: 0,
            start: 0,
            waiting: BTreeMap::new(),
            end: location.size.and_then(|size| i64::try_from(size).ok()),
        }
    }

    /// [`download`](Self::download) of some of a file's megabyte parts:
    /// from part `first` (counted from the end when negative, which needs
    /// the file's size), and at most `limit` of them.
    pub fn download_parts(&self, location: &FileLocation, first: i64, limit: Option<u64>) -> Result<Download, Error> {
        let part_size = DOWNLOAD_PART as i64;
        let size = location.size.and_then(|size| i64::try_from(size).ok());
        let first = if first < 0 {
            let size = size.ok_or(Error::Unexpected("counting parts from the end needs the file's size"))?;
            let parts = (size + part_size - 1) / part_size;
            (parts + first).max(0)
        } else {
            first
        };
        let mut download = self.download(location);
        let start = first.saturating_mul(part_size);
        // The first part comes from here, and the rest follow it.
        download.read_offset = start;
        download.start = start;
        if let Some(limit) = limit {
            let stop = start.saturating_add(i64::try_from(limit).unwrap_or(i64::MAX).saturating_mul(part_size));
            download.end = Some(download.end.map_or(stop, |end| end.min(stop)));
        }
        if download.end.is_some_and(|end| start >= end) {
            download.done = true;
        }
        Ok(download)
    }

    /// Downloads a whole file into memory.
    pub async fn download_to_vec(&self, location: &FileLocation) -> Result<Vec<u8>, Error> {
        self.download_to_vec_with_progress(location, |_, _| true).await
    }

    /// [`download_to_vec`](Self::download_to_vec), calling `progress` with
    /// the bytes downloaded and the file's size (when known) after each
    /// part. It returns `false` to stop the download, which then ends
    /// with [`Error::Stopped`].
    pub async fn download_to_vec_with_progress(
        &self,
        location: &FileLocation,
        mut progress: impl FnMut(u64, Option<u64>) -> bool,
    ) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(location.size.unwrap_or(0).min(64 << 20) as usize);
        let mut download = self.download(location);
        while let Some(part) = download.next().await? {
            out.extend_from_slice(&part);
            if !progress(download.downloaded(), download.size().or(location.size)) {
                return Err(Error::Stopped);
            }
        }
        Ok(out)
    }

    /// Downloads a file to a path. Returns its size.
    pub async fn download_to_file(&self, location: &FileLocation, path: impl AsRef<Path>) -> Result<u64, Error> {
        self.download_to_file_with_progress(location, path, |_, _| true).await
    }

    /// [`download_to_file`](Self::download_to_file), with `progress` as for
    /// [`download_to_vec_with_progress`](Self::download_to_vec_with_progress).
    /// A download that is stopped, or fails, leaves no file behind.
    pub async fn download_to_file_with_progress(
        &self,
        location: &FileLocation,
        path: impl AsRef<Path>,
        mut progress: impl FnMut(u64, Option<u64>) -> bool,
    ) -> Result<u64, Error> {
        let path = path.as_ref();
        let mut file = tokio::fs::File::create(path).await?;
        let mut download = self.download(location);
        let result: Result<u64, Error> = async {
            while let Some(part) = download.next().await? {
                file.write_all(&part).await?;
                if !progress(download.downloaded(), download.size().or(location.size)) {
                    return Err(Error::Stopped);
                }
            }
            file.flush().await?;
            Ok(download.downloaded())
        }
        .await;
        if result.is_err() {
            drop(file);
            let _ = tokio::fs::remove_file(path).await;
        }
        result
    }

    /// One part of a file, following the file to its data centre, or to
    /// the CDN that it was sent to.
    async fn fetch_part(
        &self,
        location: &enums::InputFileLocation,
        dc_id: &mut Option<i32>,
        cdn: &CdnSlot,
        offset: i64,
    ) -> Result<Vec<u8>, Error> {
        for _ in 0..4 {
            let redirected = cdn.lock().unwrap().clone();
            if let Some(file) = redirected {
                match self.fetch_cdn_part(&file, offset).await {
                    // The CDN's token ran out: ask the file's data centre again.
                    Err(Error::Rpc(error)) if error.is("FILE_TOKEN_INVALID") => {
                        cdn.lock().unwrap().take();
                        continue;
                    }
                    other => return other,
                }
            }
            let request = functions::upload::GetFile {
                precise: false,
                cdn_supported: self.cdn_supported(),
                location: location.clone(),
                offset,
                limit: DOWNLOAD_PART,
            };
            let dc = match *dc_id {
                Some(dc) => dc,
                None => self.dc_id().await,
            };
            match self.invoke_in_dc(dc, &request).await {
                Ok(enums::upload::File::File(file)) => {
                    *dc_id = Some(dc);
                    return Ok(file.bytes);
                }
                Ok(enums::upload::File::CdnRedirect(redirect)) => {
                    let file = CdnFile::new(redirect, dc)?;
                    *cdn.lock().unwrap() = Some(Arc::new(file));
                }
                Err(Error::Rpc(error)) if error.is("FILE_MIGRATE") && error.value.is_some() => {
                    *dc_id = error.value.and_then(|dc| i32::try_from(dc).ok());
                }
                Err(error) => return Err(error),
            }
        }
        Err(Error::Unexpected("a file that keeps moving between data centres"))
    }

    /// A part from a CDN, decrypted and checked.
    async fn fetch_cdn_part(&self, file: &CdnFile, offset: i64) -> Result<Vec<u8>, Error> {
        for _ in 0..3 {
            let request = functions::upload::GetCdnFile {
                file_token: file.token.clone(),
                offset,
                limit: DOWNLOAD_PART,
            };
            match self.invoke_in_cdn(file.dc_id, &request).await? {
                enums::upload::CdnFile::CdnFile(part) => {
                    let mut bytes = part.bytes;
                    file.decrypt(offset, &mut bytes);
                    self.check_cdn_part(file, offset, &bytes).await?;
                    return Ok(bytes);
                }
                // The CDN doesn't have this part yet: the file's own data
                // centre sends it there, and says what its hashes are.
                enums::upload::CdnFile::ReuploadNeeded(needed) => {
                    let request = functions::upload::ReuploadCdnFile {
                        file_token: file.token.clone(),
                        request_token: needed.request_token,
                    };
                    let hashes = self.invoke_in_dc(file.master_dc, &request).await?;
                    file.add_hashes(hashes);
                }
            }
        }
        Err(Error::Unexpected("a CDN that keeps asking for the file again"))
    }

    /// Checks a CDN part against the file's hashes, asking the file's data
    /// centre for those it hasn't given yet.
    async fn check_cdn_part(&self, file: &CdnFile, offset: i64, bytes: &[u8]) -> Result<(), Error> {
        let end = offset + bytes.len() as i64;
        let mut at = offset;
        while at < end {
            let known = file.hashes.lock().unwrap().get(&at).cloned();
            let (limit, hash) = match known {
                Some(known) => known,
                None => {
                    let request = functions::upload::GetCdnFileHashes {
                        file_token: file.token.clone(),
                        offset: at,
                    };
                    let hashes = self.invoke_in_dc(file.master_dc, &request).await?;
                    file.add_hashes(hashes);
                    file.hashes
                        .lock()
                        .unwrap()
                        .get(&at)
                        .cloned()
                        .ok_or(Error::Unexpected("no hash for a part from the CDN"))?
                }
            };
            if limit <= 0 {
                return Err(Error::Unexpected("a CDN hash for nothing"));
            }
            let stop = end.min(at + limit as i64);
            let piece = &bytes[(at - offset) as usize..(stop - offset) as usize];
            if tg_crypto::sha256(&[piece])[..] != hash[..] {
                return Err(Error::CdnHashMismatch { offset: at });
            }
            at = stop;
        }
        Ok(())
    }

    /// Uploads bytes as a file, to attach to a message or set as a photo.
    pub async fn upload_bytes(&self, name: &str, data: Vec<u8>) -> Result<enums::InputFile, Error> {
        self.upload_bytes_with_progress(name, data, |_, _| true).await
    }

    /// [`upload_bytes`](Self::upload_bytes), calling `progress` with the
    /// bytes sent and the file's size as each part is saved. It returns
    /// `false` to stop the upload, which then ends with [`Error::Stopped`].
    pub async fn upload_bytes_with_progress(
        &self,
        name: &str,
        data: Vec<u8>,
        progress: impl FnMut(u64, u64) -> bool,
    ) -> Result<enums::InputFile, Error> {
        let size = data.len() as u64;
        self.upload_stream_with_progress(name, size, std::io::Cursor::new(data), progress)
            .await
    }

    /// Uploads a file from a path. The name sent is the path's file name.
    pub async fn upload_file(&self, path: impl AsRef<Path>) -> Result<enums::InputFile, Error> {
        self.upload_file_with_progress(path, |_, _| true).await
    }

    /// [`upload_file`](Self::upload_file), with `progress` as for
    /// [`upload_bytes_with_progress`](Self::upload_bytes_with_progress).
    pub async fn upload_file_with_progress(
        &self,
        path: impl AsRef<Path>,
        progress: impl FnMut(u64, u64) -> bool,
    ) -> Result<enums::InputFile, Error> {
        let path = path.as_ref();
        let file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.upload_stream_with_progress(&name, size, file, progress).await
    }

    /// Uploads `size` bytes from a reader, several parts at a time.
    pub async fn upload_stream(
        &self,
        name: &str,
        size: u64,
        reader: impl AsyncRead + Unpin,
    ) -> Result<enums::InputFile, Error> {
        self.upload_stream_with_progress(name, size, reader, |_, _| true).await
    }

    /// [`upload_stream`](Self::upload_stream), with `progress` as for
    /// [`upload_bytes_with_progress`](Self::upload_bytes_with_progress).
    /// Parts on their way when it stops are let go.
    pub async fn upload_stream_with_progress(
        &self,
        name: &str,
        size: u64,
        mut reader: impl AsyncRead + Unpin,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> Result<enums::InputFile, Error> {
        let parts = size.div_ceil(UPLOAD_PART as u64).max(1);
        if parts > MAX_PARTS {
            return Err(too_large(size));
        }
        let _turn = self.transfer_turn().await;
        let big = size > BIG_FILE;
        let file_id = i64::from_le_bytes(tg_crypto::random_array());

        let mut tasks: JoinSet<Result<u64, Error>> = JoinSet::new();
        let mut sent = 0u64;
        let mut saved = |sent_now: u64, sent: &mut u64| {
            *sent += sent_now;
            if progress(*sent, size) {
                Ok(())
            } else {
                Err(Error::Stopped)
            }
        };
        for part in 0..parts {
            let len = if part + 1 == parts {
                (size - part * UPLOAD_PART as u64) as usize
            } else {
                UPLOAD_PART
            };
            let mut bytes = vec![0u8; len];
            reader.read_exact(&mut bytes).await?;

            while tasks.len() >= PARALLEL {
                saved(join_one(&mut tasks).await?, &mut sent)?;
            }
            let client = self.clone();
            let part = part as i32;
            let total = parts as i32;
            tasks.spawn(async move {
                let saved = if big {
                    let request = functions::upload::SaveBigFilePart {
                        file_id,
                        file_part: part,
                        file_total_parts: total,
                        bytes,
                    };
                    client.invoke(&request).await?
                } else {
                    let request = functions::upload::SaveFilePart {
                        file_id,
                        file_part: part,
                        bytes,
                    };
                    client.invoke(&request).await?
                };
                if saved {
                    Ok(len as u64)
                } else {
                    Err(Error::Unexpected("a part that the server didn't save"))
                }
            });
        }
        while !tasks.is_empty() {
            saved(join_one(&mut tasks).await?, &mut sent)?;
        }

        let name = name.to_owned();
        let parts = parts as i32;
        Ok(if big {
            types::InputFileBig {
                id: file_id,
                parts,
                name,
            }
            .into()
        } else {
            types::InputFile {
                id: file_id,
                parts,
                name,
                // Optional, and the server checks the parts itself.
                md5_checksum: String::new(),
            }
            .into()
        })
    }
}

/// The bytes of the next part to be saved.
async fn join_one(tasks: &mut JoinSet<Result<u64, Error>>) -> Result<u64, Error> {
    match tasks.join_next().await {
        Some(Ok(result)) => result,
        Some(Err(panic)) => std::panic::resume_unwind(panic.into_panic()),
        None => Ok(0),
    }
}

/// Where a download's file is once the server sent it to a CDN, shared by
/// the tasks that fetch its parts.
type CdnSlot = Arc<Mutex<Option<Arc<CdnFile>>>>;

/// A file on a CDN data centre.
struct CdnFile {
    dc_id: i32,
    /// The file's own data centre, which keeps the hashes.
    master_dc: i32,
    token: Vec<u8>,
    key: [u8; 32],
    iv: [u8; 16],
    /// Each hashed piece by its offset: its length and SHA-256.
    hashes: Mutex<BTreeMap<i64, (i32, Vec<u8>)>>,
}

impl CdnFile {
    fn new(redirect: types::upload::FileCdnRedirect, master_dc: i32) -> Result<Self, Error> {
        let key = redirect
            .encryption_key
            .as_slice()
            .try_into()
            .map_err(|_| Error::Unexpected("a CDN key that isn't 32 bytes"))?;
        let iv = redirect
            .encryption_iv
            .as_slice()
            .try_into()
            .map_err(|_| Error::Unexpected("a CDN IV that isn't 16 bytes"))?;
        let file = Self {
            dc_id: redirect.dc_id,
            master_dc,
            token: redirect.file_token,
            key,
            iv,
            hashes: Mutex::new(BTreeMap::new()),
        };
        file.add_hashes(redirect.file_hashes);
        Ok(file)
    }

    fn add_hashes(&self, hashes: Vec<enums::FileHash>) {
        let mut known = self.hashes.lock().unwrap();
        for enums::FileHash::FileHash(hash) in hashes {
            known.insert(hash.offset, (hash.limit, hash.hash));
        }
    }

    /// The file is one AES-256-CTR stream: a part at `offset` starts with
    /// the counter moved on by its number of blocks.
    fn decrypt(&self, offset: i64, bytes: &mut [u8]) {
        let mut iv = self.iv;
        iv[12..].copy_from_slice(&((offset / 16) as u32).to_be_bytes());
        tg_crypto::aes::Ctr::new(&self.key, &iv).apply(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> types::Photo {
        let size = |kind: &str, size: i32| -> enums::PhotoSize {
            types::PhotoSize {
                r#type: kind.into(),
                w: 1,
                h: 1,
                size,
            }
            .into()
        };
        types::Photo {
            has_stickers: false,
            id: 10,
            access_hash: 20,
            file_reference: vec![30],
            date: 0,
            sizes: vec![
                types::PhotoStrippedSize {
                    r#type: "i".into(),
                    bytes: vec![1, 2, 3],
                }
                .into(),
                size("m", 9_000),
                types::PhotoSizeProgressive {
                    r#type: "y".into(),
                    w: 1280,
                    h: 1280,
                    sizes: vec![10_000, 40_000, 90_000],
                }
                .into(),
                size("x", 50_000),
            ],
            video_sizes: None,
            dc_id: 4,
        }
    }

    fn thumb(location: &FileLocation) -> &str {
        match &location.location {
            enums::InputFileLocation::InputPhotoFileLocation(photo) => &photo.thumb_size,
            enums::InputFileLocation::InputDocumentFileLocation(document) => &document.thumb_size,
            other => panic!("not a photo or document: {other:?}"),
        }
    }

    #[test]
    fn a_photo_comes_in_its_largest_size() {
        let location = FileLocation::photo(&photo(), None).unwrap();
        assert_eq!(
            (thumb(&location), location.size, location.dc_id),
            ("y", Some(90_000), Some(4))
        );
        let small = FileLocation::photo(&photo(), Some("m")).unwrap();
        assert_eq!((thumb(&small), small.size), ("m", Some(9_000)));
        // The stripped size is in the message, not a file.
        assert_eq!(FileLocation::photo(&photo(), Some("i")), None);
    }

    #[test]
    fn media_gives_its_file() {
        let document = types::Document {
            id: 1,
            access_hash: 2,
            file_reference: vec![3],
            date: 0,
            mime_type: "video/mp4".into(),
            size: 12_345_678,
            thumbs: None,
            video_thumbs: None,
            dc_id: 5,
            attributes: Vec::new(),
        };
        let media: enums::MessageMedia = types::MessageMediaDocument {
            nopremium: false,
            spoiler: false,
            video: true,
            round: false,
            voice: false,
            document: Some(document.into()),
            alt_documents: None,
            video_cover: None,
            video_timestamp: None,
            ttl_seconds: None,
        }
        .into();
        let location = FileLocation::media(&media).unwrap();
        assert_eq!(
            (thumb(&location), location.size, location.dc_id),
            ("", Some(12_345_678), Some(5))
        );

        let media: enums::MessageMedia = types::MessageMediaPhoto {
            spoiler: false,
            live_photo: false,
            photo: Some(photo().into()),
            ttl_seconds: None,
            video: None,
        }
        .into();
        assert_eq!(thumb(&FileLocation::media(&media).unwrap()), "y");
        assert_eq!(FileLocation::media(&enums::MessageMedia::Empty), None);
    }
}
