//! Downloads that the server sends to a CDN, against fake data centres.

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use tg_client::{Client, Error, FileLocation};
use tg_tl::{enums, functions, types, Cursor, Deserializable, Serializable};

const ME: i64 = 1000;
const MIB: usize = 1024 * 1024;
const PIECE: usize = 128 * 1024;
const CDN: i32 = 203;
const TOKEN: &[u8] = b"cdn file token";
const KEY: [u8; 32] = [7; 32];
const IV: [u8; 16] = [9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 1, 2, 0, 0, 0, 0];

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 13 + i / 1000) as u8).collect()
}

fn location(size: usize) -> FileLocation {
    FileLocation {
        location: types::InputDocumentFileLocation {
            id: 1,
            access_hash: 2,
            file_reference: vec![3],
            thumb_size: String::new(),
        }
        .into(),
        dc_id: Some(2),
        size: Some(size as u64),
    }
}

/// The hashes of the pieces in the megabyte from `offset`.
fn hashes(file: &[u8], offset: usize) -> Vec<enums::FileHash> {
    let start = offset / MIB * MIB;
    (start..file.len().min(start + MIB))
        .step_by(PIECE)
        .map(|at| {
            let end = file.len().min(at + PIECE);
            types::FileHash {
                offset: at as i64,
                limit: PIECE as i32,
                hash: tg_crypto::sha256(&[&file[at..end]]).to_vec(),
            }
            .into()
        })
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Twists {
    /// Flips a byte of what the CDN sends.
    corrupt: bool,
    /// The CDN refuses the token once, for the part at 2 MiB.
    expire: bool,
}

#[derive(Default)]
struct Seen {
    redirects: usize,
    hash_requests: Vec<i64>,
    reuploads: usize,
    cdn_reads: Vec<(i64, i32)>,
}

struct Fakes {
    home: FakeDc,
    cdn: FakeDc,
    seen: Arc<Mutex<Seen>>,
}

/// DC 2 holds the file and sends it to CDN 203, which has to have the
/// second megabyte uploaded again before it can give it.
async fn fakes(file: Vec<u8>, twists: Twists) -> Fakes {
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let log = seen.clone();
    let master = file.clone();
    let home = FakeDc::start(2, move |call| {
        let mut fields = Cursor::new(&call.query[4..]);
        if call.is::<functions::upload::GetFile>() {
            let flags = u32::deserialize(&mut fields).unwrap();
            if flags & 2 == 0 {
                // Not offered the CDN: the file comes from here.
                let _location = enums::InputFileLocation::deserialize(&mut fields).unwrap();
                let offset = i64::deserialize(&mut fields).unwrap() as usize;
                let limit = i32::deserialize(&mut fields).unwrap() as usize;
                let end = master.len().min(offset + limit);
                let part: enums::upload::File = types::upload::File {
                    r#type: enums::storage::FileType::FilePartial,
                    mtime: 0,
                    bytes: master[offset.min(end)..end].to_vec(),
                }
                .into();
                return vec![Action::Result(part.to_bytes())];
            }
            log.lock().unwrap().redirects += 1;
            let redirect: enums::upload::File = types::upload::FileCdnRedirect {
                dc_id: CDN,
                file_token: TOKEN.to_vec(),
                encryption_key: KEY.to_vec(),
                encryption_iv: IV.to_vec(),
                file_hashes: hashes(&master, 0)[..3].to_vec(),
            }
            .into();
            vec![Action::Result(redirect.to_bytes())]
        } else if call.is::<functions::upload::GetCdnFileHashes>() {
            assert_eq!(Vec::<u8>::deserialize(&mut fields).unwrap(), TOKEN);
            let offset = i64::deserialize(&mut fields).unwrap();
            log.lock().unwrap().hash_requests.push(offset);
            vec![Action::Result(hashes(&master, offset as usize).to_bytes())]
        } else if call.is::<functions::upload::ReuploadCdnFile>() {
            assert_eq!(Vec::<u8>::deserialize(&mut fields).unwrap(), TOKEN);
            assert_eq!(Vec::<u8>::deserialize(&mut fields).unwrap(), b"reupload 1");
            log.lock().unwrap().reuploads += 1;
            vec![Action::Result(hashes(&master, MIB).to_bytes())]
        } else {
            panic!("an unexpected request on DC 2");
        }
    })
    .await;

    // The whole file is one stream, encrypted with the IV it was given.
    let mut encrypted = file;
    tg_crypto::aes::Ctr::new(&KEY, &IV).apply(&mut encrypted);
    let log = seen.clone();
    let mut reuploaded = false;
    let mut expired = !twists.expire;
    let cdn = FakeDc::start(CDN, move |call| {
        assert!(
            call.is::<functions::upload::GetCdnFile>(),
            "an unexpected request on the CDN"
        );
        let mut fields = Cursor::new(&call.query[4..]);
        assert_eq!(Vec::<u8>::deserialize(&mut fields).unwrap(), TOKEN);
        let offset = i64::deserialize(&mut fields).unwrap() as usize;
        let limit = i32::deserialize(&mut fields).unwrap();
        log.lock().unwrap().cdn_reads.push((offset as i64, limit));
        if offset == MIB && !reuploaded {
            reuploaded = true;
            let needed: enums::upload::CdnFile = types::upload::CdnFileReuploadNeeded {
                request_token: b"reupload 1".to_vec(),
            }
            .into();
            return vec![Action::Result(needed.to_bytes())];
        }
        if offset == 2 * MIB && !expired {
            expired = true;
            return vec![Action::Error(400, "FILE_TOKEN_INVALID")];
        }
        let end = encrypted.len().min(offset + limit as usize);
        let mut bytes = encrypted[offset.min(end)..end].to_vec();
        if twists.corrupt && offset == MIB {
            bytes[PIECE + 5] ^= 1;
        }
        let part: enums::upload::CdnFile = types::upload::CdnFile { bytes }.into();
        vec![Action::Result(part.to_bytes())]
    })
    .await;
    Fakes { home, cdn, seen }
}

async fn client(fakes: &Fakes) -> Client {
    let mut session = session(2, &[2, CDN]);
    session.user_id = Some(ME);
    Client::connect(config(&[(2, &fakes.home), (CDN, &fakes.cdn)]), session)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_file_on_a_cdn_is_decrypted_and_checked() {
    let file = content(2 * MIB + MIB / 2 + 11);
    let fakes = fakes(file.clone(), Twists::default()).await;
    let client = client(&fakes).await;

    let downloaded = client.download_to_vec(&location(file.len())).await.unwrap();
    assert_eq!(downloaded.len(), file.len());
    assert!(downloaded == file, "the bytes differ");

    let seen = fakes.seen.lock().unwrap();
    assert_eq!(seen.reuploads, 1);
    let mut reads: Vec<i64> = seen.cdn_reads.iter().map(|(offset, _)| *offset).collect();
    reads.sort();
    assert_eq!(reads, [0, MIB as i64, MIB as i64, 2 * MIB as i64]);
    assert!(seen.cdn_reads.iter().all(|(_, limit)| *limit == MIB as i32));
    // The redirect gave three hashes, and the reupload those of the second
    // megabyte: the rest of the first and all of the third were asked for.
    let mut asked = seen.hash_requests.clone();
    asked.sort();
    asked.dedup();
    assert_eq!(asked, [3 * PIECE as i64, 2 * MIB as i64]);
    // Each part asked the file's data centre where it is, at most.
    assert!((1..=3).contains(&seen.redirects), "{}", seen.redirects);
}

#[tokio::test]
async fn a_cdn_part_that_doesnt_match_its_hash_is_refused() {
    let file = content(2 * MIB);
    let fakes = fakes(
        file.clone(),
        Twists {
            corrupt: true,
            ..Twists::default()
        },
    )
    .await;
    let client = client(&fakes).await;

    let error = client.download_to_vec(&location(file.len())).await.unwrap_err();
    assert!(
        matches!(error, Error::CdnHashMismatch { offset } if offset == (MIB + PIECE) as i64),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_expired_cdn_token_sends_the_download_back_to_the_data_centre() {
    let file = content(3 * MIB);
    let fakes = fakes(
        file.clone(),
        Twists {
            expire: true,
            ..Twists::default()
        },
    )
    .await;
    let client = client(&fakes).await;

    let mut download = client.download(&location(file.len()));
    let mut parts = Vec::new();
    while let Some(part) = download.next().await.unwrap() {
        parts.push(part);
    }
    assert!(parts.concat() == file);
    let seen = fakes.seen.lock().unwrap();
    assert!(seen.redirects >= 2, "{}", seen.redirects);
    assert_eq!(
        seen.cdn_reads
            .iter()
            .filter(|(offset, _)| *offset == 2 * MIB as i64)
            .count(),
        2
    );
}

#[tokio::test]
async fn without_cdn_downloads_the_cdn_isnt_offered() {
    let file = content(MIB / 2);
    let fakes = fakes(file.clone(), Twists::default()).await;
    let mut session = session(2, &[2, CDN]);
    session.user_id = Some(ME);
    let mut config = config(&[(2, &fakes.home), (CDN, &fakes.cdn)]);
    config.cdn_downloads = false;
    let client = Client::connect(config, session).await.unwrap();
    assert!(client.download_to_vec(&location(file.len())).await.unwrap() == file);
    let seen = fakes.seen.lock().unwrap();
    assert_eq!((seen.redirects, seen.cdn_reads.len()), (0, 0));
}
