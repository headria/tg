//! Secret chats against a fake data centre, with the test as the other
//! side: key exchange both ways, messages, acknowledgements, files and
//! closing.

mod common;

use std::sync::{Arc, Mutex};

use common::password::{prime, G};
use common::*;
use tg_client::secret_chat::{key_fingerprint, SecretChat, LAYER};
use tg_client::{CachedPeer, Client, PeerId, PeerKind, SecretChats, SecretEvent, SecretFile};
use tg_crypto::{dh, random_array, secret_file};
use tg_tl::secret::{enums as e2e, types as e2t};
use tg_tl::{enums, functions, types, Deserializable, Identifiable, RemoteCall, Serializable};

const ME: i64 = 1000;
const ADA: i64 = 500;
const CHAT: i32 = 77;
const HASH: i64 = 7777;

fn result<T: Serializable>(value: T) -> Vec<Action> {
    vec![Action::Result(value.to_bytes())]
}

/// The server's random bytes for secret chats.
const RANDOM: [u8; 256] = [0x5a; 256];

async fn fake(download: Arc<Mutex<Vec<u8>>>) -> FakeDc {
    FakeDc::start(2, move |call| {
        if call.is::<functions::messages::GetDhConfig>() {
            result(enums::messages::DhConfig::from(types::messages::DhConfig {
                g: G,
                p: prime(),
                version: 3,
                random: RANDOM.to_vec(),
            }))
        } else if call.is::<functions::messages::RequestEncryption>() {
            result(enums::EncryptedChat::from(types::EncryptedChatWaiting {
                id: CHAT,
                access_hash: HASH,
                date: 1,
                admin_id: ME,
                participant_id: ADA,
            }))
        } else if call.is::<functions::messages::AcceptEncryption>() {
            let accept = functions::messages::AcceptEncryption::from_bytes(&call.query).unwrap();
            result(enums::EncryptedChat::from(types::EncryptedChat {
                id: CHAT,
                access_hash: HASH,
                date: 1,
                admin_id: ADA,
                participant_id: ME,
                g_a_or_b: accept.g_b,
                key_fingerprint: accept.key_fingerprint,
            }))
        } else if call.is::<functions::messages::SendEncrypted>()
            || call.is::<functions::messages::SendEncryptedService>()
        {
            result(enums::messages::SentEncryptedMessage::from(
                types::messages::SentEncryptedMessage { date: 5 },
            ))
        } else if call.is::<functions::messages::SendEncryptedFile>() {
            result(enums::messages::SentEncryptedMessage::from(
                types::messages::SentEncryptedFile {
                    date: 6,
                    file: types::EncryptedFile {
                        id: 1,
                        access_hash: 2,
                        size: 48,
                        dc_id: 2,
                        key_fingerprint: 3,
                    }
                    .into(),
                },
            ))
        } else if call.is::<functions::messages::UploadEncryptedFile>() {
            result(enums::EncryptedFile::Empty)
        } else if call.is::<functions::upload::SaveFilePart>() {
            result(true)
        } else if call.is::<functions::upload::GetFile>() {
            let request = functions::upload::GetFile::from_bytes(&call.query).unwrap();
            let data = download.lock().unwrap().clone();
            let start = (request.offset as usize).min(data.len());
            let end = (start + request.limit as usize).min(data.len());
            result(enums::upload::File::from(types::upload::File {
                r#type: enums::storage::FileType::FileUnknown,
                mtime: 0,
                bytes: data[start..end].to_vec(),
            }))
        } else if call.is::<functions::messages::ReceivedQueue>() {
            result(vec![1i64])
        } else if call.is::<functions::messages::DiscardEncryption>()
            || call.is::<functions::messages::ReadEncryptedHistory>()
            || call.is::<functions::messages::SetEncryptedTyping>()
            || call.is::<functions::messages::ReportEncryptedSpam>()
        {
            result(true)
        } else {
            panic!(
                "an unexpected request {:08x}",
                u32::from_le_bytes(call.query[..4].try_into().unwrap())
            )
        }
    })
    .await
}

async fn client(dc: &FakeDc) -> Client {
    let mut session = session(2, &[2]);
    session.user_id = Some(ME);
    session.peers = vec![CachedPeer {
        id: PeerId::User(ADA),
        kind: PeerKind::User,
        access_hash: Some(ADA * 7),
        min: false,
        username: None,
        other_usernames: Vec::new(),
        phone: None,
        name: String::new(),
    }];
    Client::connect(config(&[(2, dc)]), session).await.unwrap()
}

fn requests<R: RemoteCall + Deserializable + Identifiable>(dc: &FakeDc) -> Vec<R> {
    dc.calls()
        .iter()
        .filter(|call| call.is::<R>())
        .map(|call| R::from_bytes(&call.query).unwrap())
        .collect()
}

fn text(text: &str) -> e2e::DecryptedMessage {
    e2t::DecryptedMessage {
        silent: false,
        random_id: 42,
        ttl: 0,
        message: text.into(),
        media: None,
        entities: None,
        via_bot_name: None,
        reply_to_random_id: None,
        grouped_id: None,
    }
    .into()
}

fn incoming(data: Vec<u8>, qts: i32, file: Option<types::EncryptedFile>) -> enums::Update {
    let message: enums::EncryptedMessage = match file {
        Some(file) => types::EncryptedMessage {
            random_id: 1,
            chat_id: CHAT,
            date: 9,
            bytes: data,
            file: file.into(),
        }
        .into(),
        None => types::EncryptedMessageService {
            random_id: 1,
            chat_id: CHAT,
            date: 9,
            bytes: data,
        }
        .into(),
    };
    types::UpdateNewEncryptedMessage { message, qts }.into()
}

/// Everything that one side sent, opened by the other.
fn open_all(dc: &FakeDc, other: &mut SecretChat, from: usize) -> Vec<e2e::DecryptedMessage> {
    let mut data: Vec<Vec<u8>> = Vec::new();
    for call in dc.calls() {
        if call.is::<functions::messages::SendEncrypted>() {
            data.push(
                functions::messages::SendEncrypted::from_bytes(&call.query)
                    .unwrap()
                    .data,
            );
        } else if call.is::<functions::messages::SendEncryptedService>() {
            data.push(
                functions::messages::SendEncryptedService::from_bytes(&call.query)
                    .unwrap()
                    .data,
            );
        } else if call.is::<functions::messages::SendEncryptedFile>() {
            data.push(
                functions::messages::SendEncryptedFile::from_bytes(&call.query)
                    .unwrap()
                    .data,
            );
        }
    }
    data[from..]
        .iter()
        .flat_map(|data| other.open(data, 1).unwrap().messages)
        .collect()
}

#[tokio::test]
async fn this_side_asks() {
    let dc = fake(Arc::default()).await;
    let secrets = SecretChats::new(client(&dc).await);

    let chat_id = secrets.request(PeerId::User(ADA)).await.unwrap();
    assert_eq!(chat_id, CHAT);
    let asked = &requests::<functions::messages::RequestEncryption>(&dc)[0];
    assert!(matches!(asked.user_id, enums::InputUser::InputUser(ref user) if user.user_id == ADA));
    assert_eq!(requests::<functions::messages::GetDhConfig>(&dc)[0].random_length, 256);
    assert!(secrets.chat(CHAT).is_none());

    // The other side answers.
    let b = random_array::<256>();
    let exchange = dh::exchange(G, &prime(), &asked.g_a, &b).unwrap();
    let ready = types::UpdateEncryption {
        chat: types::EncryptedChat {
            id: CHAT,
            access_hash: HASH,
            date: 2,
            admin_id: ME,
            participant_id: ADA,
            g_a_or_b: exchange.g_b.clone(),
            key_fingerprint: key_fingerprint(&exchange.key),
        }
        .into(),
        date: 2,
    };
    let events = secrets.handle(&ready.into()).await.unwrap();
    assert_eq!(events, [SecretEvent::Ready { chat_id: CHAT }]);
    let chat = secrets.chat(CHAT).unwrap();
    assert!(chat.creator);
    assert_eq!((chat.user_id, chat.access_hash), (ADA, HASH));
    assert_eq!(chat.key_fingerprint(), key_fingerprint(&exchange.key));

    // The other side's view of the chat.
    let mut ada = SecretChat::new(CHAT, HASH, ME, false, exchange.key, G, prime(), 0);
    // The layer goes first, as a service message.
    let sent = requests::<functions::messages::SendEncryptedService>(&dc);
    assert_eq!(sent.len(), 1);
    assert!(open_all(&dc, &mut ada, 0).is_empty());
    assert_eq!(ada.his_layer(), LAYER);

    let id = secrets.send_text(CHAT, "hello").await.unwrap();
    let opened = open_all(&dc, &mut ada, 1);
    let [e2e::DecryptedMessage::DecryptedMessage(hello)] = &opened[..] else {
        panic!("not one text: {opened:?}")
    };
    assert_eq!((hello.message.as_str(), hello.random_id), ("hello", id));
    let plain = requests::<functions::messages::SendEncrypted>(&dc);
    assert_eq!((plain[0].random_id, &plain[0].peer), (id, &input_chat()));

    // An answer, acknowledged.
    let reply = ada.seal(text("hi there"));
    let events = secrets.handle(&incoming(reply.data, 31, None)).await.unwrap();
    let [SecretEvent::Message {
        chat_id,
        date,
        message,
        file,
    }] = &events[..]
    else {
        panic!("not one message: {events:?}")
    };
    assert_eq!((*chat_id, *date, file), (CHAT, 9, &None));
    assert!(matches!(&**message, e2e::DecryptedMessage::DecryptedMessage(m) if m.message == "hi there"));
    assert_eq!(requests::<functions::messages::ReceivedQueue>(&dc)[0].max_qts, 31);
    // What the other side can't read is refused, but still acknowledged.
    assert!(secrets.handle(&incoming(vec![0; 64], 32, None)).await.is_err());
    assert_eq!(requests::<functions::messages::ReceivedQueue>(&dc)[1].max_qts, 32);

    // A timer, then a text that carries it.
    secrets.set_ttl(CHAT, 10).await.unwrap();
    secrets.send_text(CHAT, "gone soon").await.unwrap();
    let opened = open_all(&dc, &mut ada, 2);
    assert!(matches!(&opened[0], e2e::DecryptedMessage::Service(m)
        if matches!(m.action, e2e::DecryptedMessageAction::SetMessageTTL(ref t) if t.ttl_seconds == 10)));
    assert!(matches!(&opened[1], e2e::DecryptedMessage::DecryptedMessage(m) if m.ttl == 10));
    assert_eq!(ada.ttl, 10);

    // Saved and loaded, it goes on.
    let saved: Vec<Vec<u8>> = secrets.chats().iter().map(SecretChat::to_bytes).collect();
    let loaded = SecretChats::with_chats(
        client(&dc).await,
        saved.iter().map(|bytes| SecretChat::from_bytes(bytes).unwrap()),
    );
    loaded.send_text(CHAT, "still here").await.unwrap();
    let opened = open_all(&dc, &mut ada, 4);
    assert!(matches!(&opened[0], e2e::DecryptedMessage::DecryptedMessage(m) if m.message == "still here"));

    let file = enums::InputEncryptedFile::from(types::InputEncryptedFile { id: 3, access_hash: 4 });
    assert_eq!(
        secrets.upload_file(CHAT, file.clone()).await.unwrap(),
        enums::EncryptedFile::Empty
    );
    let uploaded = &requests::<functions::messages::UploadEncryptedFile>(&dc)[0];
    assert_eq!((&uploaded.peer, &uploaded.file), (&input_chat(), &file));

    secrets.set_typing(CHAT, true).await.unwrap();
    secrets.read_history(CHAT, 9).await.unwrap();
    secrets.report_spam(CHAT).await.unwrap();
    assert!(requests::<functions::messages::SetEncryptedTyping>(&dc)[0].typing);
    assert_eq!(
        requests::<functions::messages::ReadEncryptedHistory>(&dc)[0].max_date,
        9
    );
    assert_eq!(
        requests::<functions::messages::ReportEncryptedSpam>(&dc)[0].peer,
        input_chat()
    );

    secrets.close(CHAT, true).await.unwrap();
    let closed = &requests::<functions::messages::DiscardEncryption>(&dc)[0];
    assert_eq!((closed.chat_id, closed.delete_history), (CHAT, true));
    assert!(secrets.chat(CHAT).is_none());
    assert!(secrets.send_text(CHAT, "x").await.is_err());
}

fn input_chat() -> enums::InputEncryptedChat {
    types::InputEncryptedChat {
        chat_id: CHAT,
        access_hash: HASH,
    }
    .into()
}

#[tokio::test]
async fn the_other_side_asks() {
    let download = Arc::new(Mutex::new(Vec::new()));
    let dc = fake(download.clone()).await;
    let secrets = SecretChats::new(client(&dc).await);

    let a = random_array::<256>();
    let g_a = dh::public_value(G, &prime(), &a).unwrap();
    let requested = types::UpdateEncryption {
        chat: types::EncryptedChatRequested {
            folder_id: None,
            id: CHAT,
            access_hash: HASH,
            date: 3,
            admin_id: ADA,
            participant_id: ME,
            g_a: g_a.clone(),
        }
        .into(),
        date: 3,
    };
    let events = secrets.handle(&requested.into()).await.unwrap();
    assert_eq!(
        events,
        [SecretEvent::Requested {
            chat_id: CHAT,
            user_id: ADA,
            date: 3
        }]
    );

    secrets.accept(CHAT).await.unwrap();
    let accept = &requests::<functions::messages::AcceptEncryption>(&dc)[0];
    assert_eq!(accept.peer, input_chat());
    // The same key, from the other side's secret.
    let exchange = dh::exchange(G, &prime(), &accept.g_b, &a).unwrap();
    assert_eq!(accept.key_fingerprint, key_fingerprint(&exchange.key));
    let chat = secrets.chat(CHAT).unwrap();
    assert!(!chat.creator);
    assert_eq!(chat.user_id, ADA);

    let mut ada = SecretChat::new(CHAT, HASH, ME, true, exchange.key, G, prime(), 0);
    assert!(open_all(&dc, &mut ada, 0).is_empty());

    // A file, encrypted with a key of its own.
    let data = b"the secret plans, in 33 bytes...".to_vec();
    let file = SecretFile::new("plans.txt", data.clone(), "text/plain").caption("read me");
    secrets.send_file(CHAT, file).await.unwrap();
    let sent = &requests::<functions::messages::SendEncryptedFile>(&dc)[0];
    let enums::InputEncryptedFile::Uploaded(uploaded) = &sent.file else {
        panic!("not an upload")
    };
    let opened = open_all(&dc, &mut ada, 1);
    let media = tg_client::media_of(&opened[0]).unwrap().clone();
    let e2e::DecryptedMessageMedia::Document(document) = &media else {
        panic!("not a document")
    };
    assert_eq!(
        (document.mime_type.as_str(), document.size, document.caption.as_str()),
        ("text/plain", data.len() as i64, "read me")
    );
    assert!(matches!(&document.attributes[..],
        [e2e::DocumentAttribute::Filename(name)] if name.file_name == "plans.txt"));
    let (key, iv, _) = tg_client::file_key_of(&media).unwrap();
    assert_eq!(uploaded.key_fingerprint, secret_file::fingerprint(&key, &iv));
    let parts = requests::<functions::upload::SaveFilePart>(&dc);
    let encrypted: Vec<u8> = parts.iter().flat_map(|part| part.bytes.clone()).collect();
    assert_ne!(encrypted[..data.len()], data[..]);
    assert_eq!(secret_file::decrypt(&encrypted, &key, &iv, data.len()).unwrap(), data);

    // The same file, as the other side sends it.
    *download.lock().unwrap() = encrypted.clone();
    let server_file = types::EncryptedFile {
        id: 11,
        access_hash: 12,
        size: encrypted.len() as i64,
        dc_id: 2,
        key_fingerprint: uploaded.key_fingerprint,
    };
    let mut copy = e2t::DecryptedMessage {
        silent: false,
        random_id: 43,
        ttl: 0,
        message: String::new(),
        media: Some(media.clone()),
        entities: None,
        via_bot_name: None,
        reply_to_random_id: None,
        grouped_id: None,
    };
    let sealed = ada.seal(copy.clone().into());
    let events = secrets
        .handle(&incoming(sealed.data, 40, Some(server_file.clone())))
        .await
        .unwrap();
    let [SecretEvent::Message {
        file: Some(file),
        message,
        ..
    }] = &events[..]
    else {
        panic!("not a message with a file: {events:?}")
    };
    assert_eq!(file, &server_file);
    let media = tg_client::media_of(message).unwrap();
    assert_eq!(secrets.download(file, media).await.unwrap(), data);
    let location = &requests::<functions::upload::GetFile>(&dc)[0].location;
    assert!(
        matches!(location, enums::InputFileLocation::InputEncryptedFileLocation(l) if l.id == 11 && l.access_hash == 12)
    );
    // A file whose key isn't the message's.
    let wrong = types::EncryptedFile {
        key_fingerprint: uploaded.key_fingerprint ^ 1,
        ..server_file.clone()
    };
    assert!(secrets.download(&wrong, media).await.is_err());

    // A message without media doesn't take the file.
    copy.media = None;
    copy.random_id = 44;
    let sealed = ada.seal(copy.into());
    let events = secrets
        .handle(&incoming(sealed.data, 41, Some(server_file)))
        .await
        .unwrap();
    assert!(matches!(&events[..], [SecretEvent::Message { file: None, .. }]));

    // Deletions and the rest reach the other side.
    secrets.delete_messages(CHAT, &[43]).await.unwrap();
    secrets.read_messages(CHAT, &[44]).await.unwrap();
    secrets.notify_screenshot(CHAT, &[44]).await.unwrap();
    secrets.clear_history(CHAT).await.unwrap();
    let actions: Vec<_> = open_all(&dc, &mut ada, 2)
        .into_iter()
        .map(|message| match message {
            e2e::DecryptedMessage::Service(m) => m.action,
            other => panic!("not an action: {other:?}"),
        })
        .collect();
    assert!(matches!(&actions[..], [
        e2e::DecryptedMessageAction::DeleteMessages(d),
        e2e::DecryptedMessageAction::ReadMessages(r),
        e2e::DecryptedMessageAction::ScreenshotMessages(s),
        e2e::DecryptedMessageAction::FlushHistory,
    ] if d.random_ids == [43] && r.random_ids == [44] && s.random_ids == [44]));

    // Read receipts, typing, and the other side closing.
    let read = types::UpdateEncryptedMessagesRead {
        chat_id: CHAT,
        max_date: 8,
        date: 9,
    };
    assert_eq!(
        secrets.handle(&read.into()).await.unwrap(),
        [SecretEvent::Read {
            chat_id: CHAT,
            max_date: 8
        }]
    );
    let typing = types::UpdateEncryptedChatTyping { chat_id: CHAT };
    assert_eq!(
        secrets.handle(&typing.into()).await.unwrap(),
        [SecretEvent::Typing { chat_id: CHAT }]
    );
    let closed = types::UpdateEncryption {
        chat: types::EncryptedChatDiscarded {
            history_deleted: true,
            id: CHAT,
        }
        .into(),
        date: 10,
    };
    assert_eq!(
        secrets.handle(&closed.into()).await.unwrap(),
        [SecretEvent::Closed {
            chat_id: CHAT,
            history_deleted: true
        }]
    );
    assert!(secrets.chats().is_empty());
    // Other updates aren't about secret chats.
    let other = types::UpdateConfig {};
    assert!(secrets.handle(&other.into()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_wrong_key_is_refused() {
    let dc = fake(Arc::default()).await;
    let secrets = SecretChats::new(client(&dc).await);
    secrets.request(PeerId::User(ADA)).await.unwrap();
    let asked = &requests::<functions::messages::RequestEncryption>(&dc)[0];
    let exchange = dh::exchange(G, &prime(), &asked.g_a, &random_array()).unwrap();
    let ready = types::UpdateEncryption {
        chat: types::EncryptedChat {
            id: CHAT,
            access_hash: HASH,
            date: 2,
            admin_id: ME,
            participant_id: ADA,
            g_a_or_b: exchange.g_b,
            key_fingerprint: key_fingerprint(&exchange.key) ^ 1,
        }
        .into(),
        date: 2,
    };
    assert!(secrets.handle(&ready.into()).await.is_err());
    assert!(secrets.chat(CHAT).is_none());
    // A chat that this side never asked for is not its own.
    assert!(secrets
        .handle(
            &types::UpdateEncryption {
                chat: types::EncryptedChat {
                    id: CHAT + 1,
                    access_hash: HASH,
                    date: 2,
                    admin_id: ADA,
                    participant_id: ME,
                    g_a_or_b: vec![1],
                    key_fingerprint: 1,
                }
                .into(),
                date: 2,
            }
            .into()
        )
        .await
        .unwrap()
        .is_empty());
}
