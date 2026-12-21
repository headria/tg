//! Downloads and uploads, against fake data centres.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use common::*;
use tg_client::{Client, Error, FileLocation};
use tg_tl::mtproto::functions as mt_fn;
use tg_tl::{enums, functions, types, Cursor, Deserializable, Serializable};

const ME: i64 = 1000;
const MIB: usize = 1024 * 1024;
const TICKET: &[u8] = b"exported authorization";

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 + i / 4096) as u8).collect()
}

fn location(dc_id: Option<i32>, size: Option<u64>) -> FileLocation {
    FileLocation {
        location: types::InputDocumentFileLocation {
            id: 1,
            access_hash: 2,
            file_reference: vec![3],
            thumb_size: String::new(),
        }
        .into(),
        dc_id,
        size,
    }
}

fn authorization() -> Vec<u8> {
    // auth.authorization with userEmpty: the client only needs the call to work.
    let mut out = Vec::new();
    0x2ea2c0d4u32.serialize(&mut out);
    0u32.serialize(&mut out);
    0xd3bc4b7au32.serialize(&mut out);
    ME.serialize(&mut out);
    out
}

/// What the fakes saw.
#[derive(Default)]
struct Seen {
    exports: Vec<i32>,
    imports: usize,
    /// `(offset, limit)` of each `upload.getFile` that DC 4 answered.
    reads: Vec<(i64, i32)>,
    /// Uploaded parts by file id and part number, and whether they were big.
    parts: BTreeMap<(i64, i32), Vec<u8>>,
    big_totals: Vec<i32>,
}

struct Fakes {
    home: FakeDc,
    files: FakeDc,
    seen: Arc<Mutex<Seen>>,
}

/// What the fakes answer when a request's caller stopped waiting, as
/// when a transfer is stopped with parts on their way.
fn dropped() -> Vec<Action> {
    vec![Action::Result(0xcd78e586u32.to_le_bytes().to_vec())]
}

/// DC 2 is the account's, and sends files to DC 4, which holds `file`.
async fn fakes(file: Vec<u8>) -> Fakes {
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let log = seen.clone();
    let home = FakeDc::start(2, move |call| {
        let mut fields = Cursor::new(&call.query[4..]);
        if call.is::<functions::auth::ExportAuthorization>() {
            log.lock().unwrap().exports.push(i32::deserialize(&mut fields).unwrap());
            let exported: enums::auth::ExportedAuthorization = types::auth::ExportedAuthorization {
                id: 9,
                bytes: TICKET.to_vec(),
            }
            .into();
            vec![Action::Result(exported.to_bytes())]
        } else if call.is::<functions::upload::GetFile>() {
            vec![Action::Error(303, "FILE_MIGRATE_4")]
        } else if call.is::<functions::upload::SaveFilePart>() {
            let file_id = i64::deserialize(&mut fields).unwrap();
            let part = i32::deserialize(&mut fields).unwrap();
            let bytes = Vec::<u8>::deserialize(&mut fields).unwrap();
            log.lock().unwrap().parts.insert((file_id, part), bytes);
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<functions::upload::SaveBigFilePart>() {
            let file_id = i64::deserialize(&mut fields).unwrap();
            let part = i32::deserialize(&mut fields).unwrap();
            let total = i32::deserialize(&mut fields).unwrap();
            let bytes = Vec::<u8>::deserialize(&mut fields).unwrap();
            let mut seen = log.lock().unwrap();
            seen.parts.insert((file_id, part), bytes);
            seen.big_totals.push(total);
            vec![Action::Result(true.to_bytes())]
        } else if call.is::<mt_fn::RpcDropAnswer>() {
            dropped()
        } else {
            panic!("an unexpected request on DC 2");
        }
    })
    .await;

    let log = seen.clone();
    let mut authorized = false;
    let files = FakeDc::start(4, move |call| {
        let mut fields = Cursor::new(&call.query[4..]);
        if call.is::<functions::auth::ImportAuthorization>() {
            assert_eq!(i64::deserialize(&mut fields).unwrap(), 9);
            assert_eq!(Vec::<u8>::deserialize(&mut fields).unwrap(), TICKET);
            log.lock().unwrap().imports += 1;
            authorized = true;
            return vec![Action::Result(authorization())];
        }
        if call.is::<mt_fn::RpcDropAnswer>() {
            return dropped();
        }
        assert!(call.is::<functions::upload::GetFile>(), "an unexpected request on DC 4");
        if !authorized {
            return vec![Action::Error(401, "AUTH_KEY_UNREGISTERED")];
        }
        let _flags = u32::deserialize(&mut fields).unwrap();
        let _location = enums::InputFileLocation::deserialize(&mut fields).unwrap();
        let offset = i64::deserialize(&mut fields).unwrap();
        let limit = i32::deserialize(&mut fields).unwrap();
        assert_eq!(
            offset % i64::from(limit),
            0,
            "a part that doesn't start on its boundary"
        );
        log.lock().unwrap().reads.push((offset, limit));
        let offset = offset as usize;
        if offset > file.len() {
            return vec![Action::Error(400, "OFFSET_INVALID")];
        }
        let end = (offset + limit as usize).min(file.len());
        let answer: enums::upload::File = types::upload::File {
            r#type: enums::storage::FileType::FilePartial,
            mtime: 0,
            bytes: file[offset..end].to_vec(),
        }
        .into();
        vec![Action::Result(answer.to_bytes())]
    })
    .await;
    Fakes { home, files, seen }
}

async fn client(fakes: &Fakes) -> Client {
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(ME);
    Client::connect(config(&[(2, &fakes.home), (4, &fakes.files)]), session)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_file_on_another_data_centre_is_fetched_there() {
    let file = content(2 * MIB + MIB / 2 + 7);
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;

    let downloaded = client.download_to_vec(&location(Some(4), None)).await.unwrap();
    assert_eq!(downloaded.len(), file.len());
    assert!(downloaded == file, "the bytes differ");

    let seen = fakes.seen.lock().unwrap();
    // The sign-in was copied over once, after the first refusal.
    assert_eq!((seen.exports.as_slice(), seen.imports), (&[4][..], 1));
    let mut offsets: Vec<i64> = seen.reads.iter().map(|(offset, _)| *offset).collect();
    offsets.sort();
    offsets.dedup();
    assert!(offsets.starts_with(&[0, MIB as i64, 2 * MIB as i64]), "{offsets:?}");
    assert!(seen.reads.iter().all(|(_, limit)| *limit == MIB as i32));
}

#[tokio::test]
async fn the_home_data_centre_says_where_a_file_is() {
    let file = content(MIB / 3);
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;
    assert!(client.download_to_vec(&location(None, None)).await.unwrap() == file);
    assert_eq!(
        fakes
            .home
            .calls()
            .iter()
            .filter(|call| call.is::<functions::upload::GetFile>())
            .count(),
        1
    );
}

#[tokio::test]
async fn parts_come_in_order_and_the_end_is_found() {
    // Exactly two parts, and the size isn't given: the end is an empty
    // part, and asking past it fails. Neither may break the download.
    let file = content(2 * MIB);
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;

    let mut download = client.download(&location(Some(4), None));
    let mut parts = Vec::new();
    while let Some(part) = download.next().await.unwrap() {
        parts.push(part);
    }
    assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), [MIB, MIB]);
    assert!(parts.concat() == file);
    assert_eq!(download.next().await.unwrap(), None);
}

#[tokio::test]
async fn with_the_size_known_nothing_past_it_is_asked_for() {
    let file = content(2 * MIB);
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;
    let path = std::env::temp_dir().join(format!("tg-download-test-{}", std::process::id()));
    let written = client
        .download_to_file(&location(Some(4), Some(file.len() as u64)), &path)
        .await
        .unwrap();
    assert_eq!(written, file.len() as u64);
    assert!(std::fs::read(&path).unwrap() == file);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(fakes.seen.lock().unwrap().reads.len(), 2);
}

#[tokio::test]
async fn a_small_file_is_sent_in_parts() {
    let fakes = fakes(Vec::new()).await;
    let client = client(&fakes).await;
    let file = content(MIB + MIB / 5);

    let enums::InputFile::InputFile(sent) = client.upload_bytes("notes.txt", file.clone()).await.unwrap() else {
        panic!("not a small file");
    };
    assert_eq!((sent.parts, sent.name.as_str()), (3, "notes.txt"));
    let seen = fakes.seen.lock().unwrap();
    let parts: Vec<(i32, usize)> = seen
        .parts
        .iter()
        .map(|((_, part), bytes)| (*part, bytes.len()))
        .collect();
    assert_eq!(parts, [(0, 512 * 1024), (1, 512 * 1024), (2, file.len() - MIB)]);
    assert!(seen.parts.keys().all(|(id, _)| *id == sent.id));
    let joined: Vec<u8> = seen.parts.values().flatten().copied().collect();
    assert!(joined == file);
}

#[tokio::test]
async fn a_big_file_is_sent_as_one() {
    let fakes = fakes(Vec::new()).await;
    let client = client(&fakes).await;
    let file = content(10 * MIB + 1);
    let path = std::env::temp_dir().join(format!("tg-upload-test-{}.bin", std::process::id()));
    std::fs::write(&path, &file).unwrap();

    let sent = client.upload_file(&path).await.unwrap();
    std::fs::remove_file(&path).unwrap();
    let enums::InputFile::Big(sent) = sent else {
        panic!("not a big file");
    };
    assert_eq!(sent.parts, 21);
    assert!(sent.name.starts_with("tg-upload-test-"));
    let seen = fakes.seen.lock().unwrap();
    assert_eq!(seen.parts.len(), 21);
    assert!(seen.big_totals.iter().all(|total| *total == 21));
    let joined: Vec<u8> = seen.parts.values().flatten().copied().collect();
    assert!(joined == file);
}

#[tokio::test]
async fn a_file_above_the_limit_is_refused_before_sending() {
    let fakes = fakes(Vec::new()).await;
    let client = client(&fakes).await;
    let error = client
        .upload_stream("huge.bin", 3 << 30, tokio::io::empty())
        .await
        .unwrap_err();
    assert!(matches!(error, Error::FileTooLarge { .. }), "{error:?}");
    assert!(fakes.seen.lock().unwrap().parts.is_empty());
}

#[tokio::test]
async fn some_parts_from_anywhere_in_the_file() {
    // Three and a half parts, each unlike the others (`content` repeats
    // every part).
    let file: Vec<u8> = (0..3 * MIB + MIB / 2)
        .map(|i| (i * 7 + i / 4096 + i / MIB * 31) as u8)
        .collect();
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;
    let sized = location(Some(4), Some(file.len() as u64));
    async fn all(mut download: tg_client::Download) -> Vec<Vec<u8>> {
        let mut parts = Vec::new();
        while let Some(part) = download.next().await.unwrap() {
            parts.push(part);
        }
        parts
    }

    // Skip one, take two.
    let parts = all(client.download_parts(&sized, 1, Some(2)).unwrap()).await;
    assert!(parts.concat() == file[MIB..3 * MIB]);
    let reads = || fakes.seen.lock().unwrap().reads.len();
    assert_eq!(reads(), 2);
    // From the second to the end, without the size: it reads ahead, not
    // knowing where the end is.
    let parts = all(client.download_parts(&location(Some(4), None), 2, None).unwrap()).await;
    assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), [MIB, MIB / 2]);
    assert!(parts.concat() == file[2 * MIB..]);
    let before = reads();
    // The last two, counted from the end.
    let parts = all(client.download_parts(&sized, -2, None).unwrap()).await;
    assert!(parts.concat() == file[2 * MIB..]);
    // More from the end than there are is all of it.
    let parts = all(client.download_parts(&sized, -9, Some(1)).unwrap()).await;
    assert!(parts.concat() == file[..MIB]);
    // None at all, and none past the end.
    assert!(all(client.download_parts(&sized, 0, Some(0)).unwrap()).await.is_empty());
    assert!(all(client.download_parts(&sized, 4, None).unwrap()).await.is_empty());
    // Counting from the end needs the size.
    assert!(client.download_parts(&location(Some(4), None), -1, None).is_err());

    // With the size, only the parts asked for were read: 2, then 1.
    assert_eq!(reads() - before, 3);
}

#[tokio::test]
async fn downloads_say_how_far_they_are_and_can_be_stopped() {
    let file = content(2 * MIB + MIB / 2);
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;

    let mut seen = Vec::new();
    let got = client
        .download_to_vec_with_progress(&location(Some(4), Some(file.len() as u64)), |done, total| {
            seen.push((done, total));
            true
        })
        .await
        .unwrap();
    assert!(got == file);
    let size = Some(file.len() as u64);
    assert_eq!(
        seen,
        [(MIB as u64, size), (2 * MIB as u64, size), (file.len() as u64, size)]
    );

    // The size not known: found by the end.
    let mut last = None;
    client
        .download_to_vec_with_progress(&location(Some(4), None), |done, total| {
            last = Some((done, total));
            true
        })
        .await
        .unwrap();
    assert_eq!(last, Some((file.len() as u64, size)));

    // Into memory, stopped after the first part.
    let mut calls = 0;
    let stopped = client
        .download_to_vec_with_progress(&location(Some(4), None), |_, _| {
            calls += 1;
            false
        })
        .await;
    assert!(matches!(stopped, Err(Error::Stopped)), "{stopped:?}");
    assert_eq!(calls, 1);

    // Stopped after the first part: an error, and no file left.
    let path = std::env::temp_dir().join(format!("tg-stopped-{}.bin", std::process::id()));
    let mut calls = 0;
    let stopped = client
        .download_to_file_with_progress(&location(Some(4), None), &path, |_, _| {
            calls += 1;
            false
        })
        .await;
    assert!(matches!(stopped, Err(Error::Stopped)), "{stopped:?}");
    assert_eq!(calls, 1);
    assert!(!path.exists());
    assert_eq!(Error::Stopped.to_string(), "the transfer was stopped");

    // Carried on: the whole file, and its size.
    let written = client
        .download_to_file_with_progress(&location(Some(4), None), &path, |_, _| true)
        .await
        .unwrap();
    assert_eq!(written, file.len() as u64);
    assert!(std::fs::read(&path).unwrap() == file);
    std::fs::remove_file(&path).unwrap();

    // A stream says the same.
    let mut download = client
        .download_parts(&location(Some(4), Some(file.len() as u64)), 1, None)
        .unwrap();
    assert_eq!(
        (download.downloaded(), download.size()),
        (0, Some(file.len() as u64 - MIB as u64))
    );
    download.next().await.unwrap().unwrap();
    assert_eq!(download.downloaded(), MIB as u64);
}

#[tokio::test]
async fn uploads_say_how_far_they_are_and_can_be_stopped() {
    let fakes = fakes(Vec::new()).await;
    let client = client(&fakes).await;
    let file = content(MIB + MIB / 5);
    let size = file.len() as u64;

    let mut seen = Vec::new();
    client
        .upload_bytes_with_progress("a.bin", file.clone(), |sent, total| {
            seen.push((sent, total));
            true
        })
        .await
        .unwrap();
    // Parts are saved in whatever order they finish: the counts grow by a
    // part each time, to the whole.
    assert_eq!(seen.len(), 3);
    assert!(seen.windows(2).all(|pair| pair[0].0 < pair[1].0));
    assert!(seen.iter().all(|(_, total)| *total == size));
    assert_eq!(seen.last(), Some(&(size, size)));

    let path = std::env::temp_dir().join(format!("tg-upload-progress-{}.bin", std::process::id()));
    std::fs::write(&path, &file).unwrap();
    let mut calls = 0;
    let stopped = client
        .upload_file_with_progress(&path, |_, _| {
            calls += 1;
            false
        })
        .await;
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(stopped, Err(Error::Stopped)), "{stopped:?}");
    assert_eq!(calls, 1);

    // Stopped at once, a long upload sends no more than the parts on
    // their way at the time. Those of the upload stopped before may still
    // be coming: only the new file's parts count.
    let files_before: std::collections::BTreeSet<i64> =
        fakes.seen.lock().unwrap().parts.keys().map(|(id, _)| *id).collect();
    let stopped = client
        .upload_bytes_with_progress("long.bin", content(4 * MIB), |_, _| false)
        .await;
    assert!(matches!(stopped, Err(Error::Stopped)), "{stopped:?}");
    let sent = fakes
        .seen
        .lock()
        .unwrap()
        .parts
        .keys()
        .filter(|(id, _)| !files_before.contains(id))
        .count();
    assert!(sent <= 4, "{sent} of 8 parts sent");

    // An empty file is one part of nothing.
    let mut seen = Vec::new();
    client
        .upload_bytes_with_progress("empty", Vec::new(), |sent, total| {
            seen.push((sent, total));
            true
        })
        .await
        .unwrap();
    assert_eq!(seen, [(0, 0)]);
}

#[tokio::test]
async fn a_message_downloads_its_own_file() {
    let file = content(MIB + 10);
    let fakes = fakes(file.clone()).await;
    let client = client(&fakes).await;
    let document = types::Document {
        id: 1,
        access_hash: 2,
        file_reference: vec![3],
        date: 1_700_000_000,
        mime_type: "application/octet-stream".into(),
        size: file.len() as i64,
        thumbs: None,
        video_thumbs: None,
        dc_id: 4,
        attributes: Vec::new(),
    };
    let mut message = tg_client::Message::from(fake_message(
        1,
        types::PeerUser { user_id: ME }.into(),
        1_700_000_000,
        "a file",
    ));
    if let enums::Message::Message(raw) = &mut message.raw {
        raw.media = Some(
            types::MessageMediaDocument {
                nopremium: false,
                spoiler: false,
                video: false,
                round: false,
                voice: false,
                document: Some(document.into()),
                alt_documents: None,
                video_cover: None,
                video_timestamp: None,
                ttl_seconds: None,
            }
            .into(),
        );
    }
    assert!(message.download(&client).await.unwrap().unwrap() == file);
    let path = std::env::temp_dir().join(format!("tg-message-file-{}.bin", std::process::id()));
    assert_eq!(
        message.download_to(&client, &path).await.unwrap(),
        Some(file.len() as u64)
    );
    assert!(std::fs::read(&path).unwrap() == file);
    std::fs::remove_file(&path).unwrap();
}

#[tokio::test]
async fn transfers_over_the_limit_wait_their_turn() {
    let file = content(2 * MIB + 5);
    let fakes = fakes(file.clone()).await;
    let mut session = session(2, &[2, 4]);
    session.user_id = Some(ME);
    let mut config = config(&[(2, &fakes.home), (4, &fakes.files)]);
    config.max_concurrent_transmissions = Some(1);
    let client = Client::connect(config, session).await.unwrap();
    let whole = location(Some(4), Some(file.len() as u64));

    // A download under way holds the only turn.
    let mut first = client.download(&whole);
    first.next().await.unwrap().unwrap();
    let second = tokio::spawn({
        let (client, whole) = (client.clone(), whole.clone());
        async move { client.download_to_vec(&whole).await }
    });
    let upload = tokio::spawn({
        let client = client.clone();
        async move { client.upload_bytes("a.bin", vec![1; 10]).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(!second.is_finished() && !upload.is_finished());

    // Finished, it gives the turn on.
    while first.next().await.unwrap().is_some() {}
    assert!(second.await.unwrap().unwrap() == file);
    upload.await.unwrap().unwrap();

    // So does one dropped half way.
    let mut dropped = client.download(&whole);
    dropped.next().await.unwrap().unwrap();
    drop(dropped);
    assert!(client.download_to_vec(&whole).await.unwrap() == file);

    // Without a limit, transfers don't wait for each other.
    let client = self::client(&fakes).await;
    let mut held = client.download(&whole);
    held.next().await.unwrap().unwrap();
    let free = tokio::time::timeout(std::time::Duration::from_secs(5), client.download_to_vec(&whole));
    assert!(free.await.unwrap().unwrap() == file);
}
