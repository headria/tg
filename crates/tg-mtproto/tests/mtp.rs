//! Drives the session's state machine with packets that a test server builds.

use std::io::Write;

use tg_crypto::message::{decrypt_from, encrypt_with, Side};
use tg_crypto::AuthKey;
use tg_mtproto::mtp::{Event, Mtp, RequestError};
use tg_mtproto::session::Session;
use tg_tl::mtproto::{functions, types};
use tg_tl::{Cursor, Deserializable, Identifiable, Serializable};

const SESSION_ID: i64 = 0x005e_5510;
const FIRST_SALT: i64 = 1000;
const MSG_CONTAINER: u32 = 0x73f1f8dc;
const RPC_RESULT: u32 = 0xf35c6d01;
const GZIP_PACKED: u32 = 0x3072cfa1;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn auth_key() -> AuthKey {
    AuthKey::from_bytes(core::array::from_fn(|i| (i * 13 + 5) as u8))
}

fn mtp() -> Mtp {
    Mtp::with_session(Session::with_session_id(auth_key(), FIRST_SALT, 0, SESSION_ID))
}

/// A message as the client sent it.
#[derive(Debug)]
struct Sent {
    salt: i64,
    msg_id: i64,
    seq_no: i32,
    body: Vec<u8>,
}

/// Decrypts a packet from the client, and splits a container into its messages.
fn open(packet: &[u8]) -> Vec<Sent> {
    open_as(packet, &auth_key(), SESSION_ID)
}

/// [`open`] for a packet under another key or session.
fn open_as(packet: &[u8], key: &AuthKey, session_id: i64) -> Vec<Sent> {
    let plaintext = decrypt_from(packet, key, Side::Client).unwrap();
    let mut cursor = Cursor::new(&plaintext);
    let salt = i64::deserialize(&mut cursor).unwrap();
    assert_eq!(i64::deserialize(&mut cursor).unwrap(), session_id);
    let msg_id = i64::deserialize(&mut cursor).unwrap();
    let seq_no = i32::deserialize(&mut cursor).unwrap();
    let len = u32::deserialize(&mut cursor).unwrap() as usize;
    let body = cursor.read(len).unwrap();

    let mut inner = Cursor::new(body);
    if u32::deserialize(&mut inner).unwrap() != MSG_CONTAINER {
        return vec![Sent {
            salt,
            msg_id,
            seq_no,
            body: body.to_vec(),
        }];
    }
    let count = i32::deserialize(&mut inner).unwrap();
    let mut out = Vec::new();
    for _ in 0..count {
        let inner_id = i64::deserialize(&mut inner).unwrap();
        assert!(inner_id < msg_id, "a container's id is above its messages'");
        let inner_seq = i32::deserialize(&mut inner).unwrap();
        let inner_len = u32::deserialize(&mut inner).unwrap() as usize;
        out.push(Sent {
            salt,
            msg_id: inner_id,
            seq_no: inner_seq,
            body: inner.read(inner_len).unwrap().to_vec(),
        });
    }
    assert_eq!(inner.remaining(), 0);
    out
}

/// Builds packets as the server would.
struct Server {
    next_msg_id: i64,
}

impl Server {
    fn new() -> Self {
        Self {
            next_msg_id: now() << 32 | 1,
        }
    }

    fn msg_id(&mut self) -> i64 {
        let id = self.next_msg_id;
        self.next_msg_id += 4;
        id
    }

    fn packet_with_id(&self, msg_id: i64, seq_no: i32, body: &[u8]) -> Vec<u8> {
        let mut plaintext = Vec::new();
        plaintext.extend_from_slice(&FIRST_SALT.to_le_bytes());
        plaintext.extend_from_slice(&SESSION_ID.to_le_bytes());
        plaintext.extend_from_slice(&msg_id.to_le_bytes());
        plaintext.extend_from_slice(&seq_no.to_le_bytes());
        plaintext.extend_from_slice(&(body.len() as u32).to_le_bytes());
        plaintext.extend_from_slice(body);
        encrypt_with(&plaintext, &auth_key(), Side::Server, &[0x5c; 32])
    }

    /// A packet with one message that wants an acknowledgement.
    fn packet(&mut self, body: &[u8]) -> (i64, Vec<u8>) {
        let msg_id = self.msg_id();
        (msg_id, self.packet_with_id(msg_id, 1, body))
    }

    fn container(&mut self, bodies: &[(i32, Vec<u8>)]) -> (Vec<i64>, Vec<u8>) {
        let mut body = Vec::new();
        MSG_CONTAINER.serialize(&mut body);
        (bodies.len() as i32).serialize(&mut body);
        let mut ids = Vec::new();
        for (seq_no, inner) in bodies {
            let id = self.msg_id();
            ids.push(id);
            id.serialize(&mut body);
            seq_no.serialize(&mut body);
            (inner.len() as i32).serialize(&mut body);
            body.extend_from_slice(inner);
        }
        let msg_id = self.msg_id();
        (ids, self.packet_with_id(msg_id, 0, &body))
    }
}

fn rpc_result(req_msg_id: i64, result: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    RPC_RESULT.serialize(&mut body);
    req_msg_id.serialize(&mut body);
    body.extend_from_slice(result);
    body
}

fn boxed<T: Identifiable + Serializable>(value: &T) -> Vec<u8> {
    let mut body = Vec::new();
    T::CONSTRUCTOR_ID.serialize(&mut body);
    value.serialize(&mut body);
    body
}

fn gzip_packed(data: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data).unwrap();
    let mut body = Vec::new();
    GZIP_PACKED.serialize(&mut body);
    encoder.finish().unwrap().serialize(&mut body);
    body
}

fn acked_ids(sent: &Sent) -> Vec<i64> {
    let mut cursor = Cursor::new(&sent.body);
    assert_eq!(u32::deserialize(&mut cursor).unwrap(), types::MsgsAck::CONSTRUCTOR_ID);
    types::MsgsAck::deserialize(&mut cursor).unwrap().msg_ids
}

const RESULT: [u8; 8] = [0xaa, 0xbb, 0xcc, 0xdd, 1, 2, 3, 4];

#[test]
fn nothing_to_send_at_first() {
    let mut mtp = mtp();
    assert!(!mtp.has_outgoing());
    assert_eq!(mtp.poll_outgoing(), None);
}

#[test]
fn one_request_and_its_result() {
    let mut mtp = mtp();
    let mut server = Server::new();

    let request = mtp.enqueue_request(&functions::Ping { ping_id: 7 });
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(sent.len(), 1, "one message needs no container");
    assert_eq!(sent[0].salt, FIRST_SALT);
    assert_eq!(sent[0].seq_no, 1);
    assert_eq!(sent[0].msg_id % 4, 0);
    assert_eq!(sent[0].body, functions::Ping { ping_id: 7 }.to_bytes());
    assert_eq!(mtp.poll_outgoing(), None);
    assert_eq!(mtp.pending_requests(), 1);

    let (result_id, packet) = server.packet(&rpc_result(sent[0].msg_id, &RESULT));
    let events = mtp.process(&packet).unwrap();
    assert_eq!(
        events,
        [Event::Response {
            request,
            result: Ok(RESULT.to_vec())
        }]
    );
    assert_eq!(mtp.pending_requests(), 0);

    // The result is acknowledged with the next packet.
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].seq_no % 2, 0, "an acknowledgement isn't content");
    assert_eq!(acked_ids(&sent[0]), [result_id]);
}

#[test]
fn several_requests_share_a_container() {
    let mut mtp = mtp();
    let mut server = Server::new();

    // Something to acknowledge, so that the container holds three kinds of message.
    let (update_id, packet) = server.packet(&[0x11, 0x22, 0x33, 0x44]);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Update(vec![0x11, 0x22, 0x33, 0x44])]
    );

    let first = mtp.enqueue_request(&functions::Ping { ping_id: 1 });
    let second = mtp.enqueue_request(&functions::GetFutureSalts { num: 2 });
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(sent.len(), 3);
    assert_eq!(acked_ids(&sent[0]), [update_id]);
    assert_eq!(sent[1].body, functions::Ping { ping_id: 1 }.to_bytes());
    assert_eq!(sent[2].body, functions::GetFutureSalts { num: 2 }.to_bytes());
    assert_eq!((sent[0].seq_no, sent[1].seq_no, sent[2].seq_no), (0, 1, 3));
    assert!(sent[0].msg_id < sent[1].msg_id && sent[1].msg_id < sent[2].msg_id);

    // Both answers in one container, in the other order.
    let pong = boxed(&types::Pong {
        msg_id: sent[1].msg_id,
        ping_id: 1,
    });
    let salts = boxed(&types::FutureSalts {
        req_msg_id: sent[2].msg_id,
        now: 5,
        salts: tg_tl::RawVec(vec![]),
    });
    let (_, packet) = server.container(&[(1, salts.clone()), (1, pong.clone())]);
    let events = mtp.process(&packet).unwrap();
    assert_eq!(
        events,
        [
            Event::Response {
                request: second,
                result: Ok(salts)
            },
            Event::Response {
                request: first,
                result: Ok(pong)
            },
        ]
    );
}

#[test]
fn rpc_errors_fail_the_request() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let request = mtp.enqueue(vec![1, 2, 3, 4]);
    let sent = open(&mtp.poll_outgoing().unwrap());

    let error = boxed(&types::RpcError {
        error_code: 420,
        error_message: b"FLOOD_WAIT_30".to_vec(),
    });
    let (_, packet) = server.packet(&rpc_result(sent[0].msg_id, &error));
    let events = mtp.process(&packet).unwrap();
    match &events[..] {
        [Event::Response {
            request: id,
            result: Err(RequestError::Rpc(error)),
        }] => {
            assert_eq!(*id, request);
            assert_eq!(error.code, 420);
            assert_eq!(error.message, "FLOOD_WAIT_30");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn gzip_is_unpacked() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let big: Vec<u8> = (0..4000u32).flat_map(|i| (i % 7).to_le_bytes()).collect();

    // A packed result.
    let request = mtp.enqueue(vec![1, 2, 3, 4]);
    let sent = open(&mtp.poll_outgoing().unwrap());
    let (_, packet) = server.packet(&rpc_result(sent[0].msg_id, &gzip_packed(&big)));
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request,
            result: Ok(big.clone())
        }]
    );

    // A packed message of its own, which is acknowledged once.
    let (update_id, packet) = server.packet(&gzip_packed(&big));
    assert_eq!(mtp.process(&packet).unwrap(), [Event::Update(big)]);
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(acked_ids(&sent[0]).iter().filter(|id| **id == update_id).count(), 1);

    // Garbage in place of gzip is an error, and not a panic.
    let mut bad = Vec::new();
    GZIP_PACKED.serialize(&mut bad);
    vec![9u8; 40].serialize(&mut bad);
    let (_, packet) = server.packet(&bad);
    assert_eq!(mtp.process(&packet), Err(tg_mtproto::mtp::Error::Gzip));
}

#[test]
fn a_bad_salt_is_replaced_and_the_request_sent_again() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let request = mtp.enqueue_request(&functions::Ping { ping_id: 9 });
    let first = open(&mtp.poll_outgoing().unwrap());

    let bad = boxed(&types::BadServerSalt {
        bad_msg_id: first[0].msg_id,
        bad_msg_seqno: first[0].seq_no,
        error_code: 48,
        new_server_salt: 2000,
    });
    let msg_id = server.msg_id();
    let packet = server.packet_with_id(msg_id, 0, &bad);
    assert_eq!(mtp.process(&packet).unwrap(), []);
    assert_eq!(mtp.session().salt(), 2000);

    let second = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].salt, 2000);
    assert_eq!(second[0].body, first[0].body);
    assert!(second[0].msg_id > first[0].msg_id);

    // The answer to the second message answers the same request.
    let pong = boxed(&types::Pong {
        msg_id: second[0].msg_id,
        ping_id: 9,
    });
    let (_, packet) = server.packet(&pong);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request,
            result: Ok(pong)
        }]
    );
}

#[test]
fn a_refused_container_sends_its_requests_again_in_order() {
    let mut mtp = mtp();
    let mut server = Server::new();
    mtp.enqueue(vec![1, 0, 0, 0]);
    mtp.enqueue(vec![2, 0, 0, 0]);
    let packet = mtp.poll_outgoing().unwrap();
    let container_id = {
        let plaintext = decrypt_from(&packet, &auth_key(), Side::Client).unwrap();
        i64::from_le_bytes(plaintext[16..24].try_into().unwrap())
    };

    let bad = boxed(&types::BadServerSalt {
        bad_msg_id: container_id,
        bad_msg_seqno: 0,
        error_code: 48,
        new_server_salt: 3000,
    });
    let msg_id = server.msg_id();
    mtp.process(&server.packet_with_id(msg_id, 0, &bad)).unwrap();

    let again = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(again.len(), 2);
    assert_eq!(again[0].body, [1, 0, 0, 0]);
    assert_eq!(again[1].body, [2, 0, 0, 0]);
    assert_eq!(again[0].salt, 3000);
}

#[test]
fn bad_message_codes() {
    // A wrong sequence number is fixed by sending again.
    let mut mtp = mtp();
    let mut server = Server::new();
    let request = mtp.enqueue(vec![1, 0, 0, 0]);
    let sent = open(&mtp.poll_outgoing().unwrap());
    let bad = boxed(&types::BadMsgNotification {
        bad_msg_id: sent[0].msg_id,
        bad_msg_seqno: 1,
        error_code: 32,
    });
    let msg_id = server.msg_id();
    assert_eq!(mtp.process(&server.packet_with_id(msg_id, 0, &bad)).unwrap(), []);
    let again = open(&mtp.poll_outgoing().unwrap());
    assert!(again[0].seq_no > sent[0].seq_no);

    // An invalid container is not.
    let bad = boxed(&types::BadMsgNotification {
        bad_msg_id: again[0].msg_id,
        bad_msg_seqno: 3,
        error_code: 64,
    });
    let msg_id = server.msg_id();
    let events = mtp.process(&server.packet_with_id(msg_id, 0, &bad)).unwrap();
    assert_eq!(
        events,
        [Event::Response {
            request,
            result: Err(RequestError::BadMessage { code: 64 })
        }]
    );
    assert_eq!(mtp.pending_requests(), 0);
}

#[test]
fn a_request_isnt_sent_again_forever() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let request = mtp.enqueue(vec![1, 0, 0, 0]);
    let mut events = Vec::new();
    for _ in 0..10 {
        let Some(packet) = mtp.poll_outgoing() else { break };
        let sent = open(&packet);
        let bad = boxed(&types::BadMsgNotification {
            bad_msg_id: sent[0].msg_id,
            bad_msg_seqno: 1,
            error_code: 33,
        });
        let msg_id = server.msg_id();
        events = mtp.process(&server.packet_with_id(msg_id, 0, &bad)).unwrap();
        if !events.is_empty() {
            break;
        }
    }
    assert_eq!(
        events,
        [Event::Response {
            request,
            result: Err(RequestError::BadMessage { code: 33 })
        }]
    );
}

#[test]
fn new_sessions_and_repeats() {
    let mut mtp = mtp();
    let mut server = Server::new();

    let new = boxed(&types::NewSessionCreated {
        first_msg_id: 1,
        unique_id: 2,
        server_salt: 4000,
    });
    let (_, packet) = server.container(&[(1, new), (1, vec![5, 5, 5, 5])]);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::NewSession, Event::Update(vec![5, 5, 5, 5])]
    );
    assert_eq!(mtp.session().salt(), 4000);

    // The same packet again holds nothing new.
    assert_eq!(mtp.process(&packet).unwrap(), []);

    // An answer that comes twice answers once.
    let request = mtp.enqueue(vec![1, 0, 0, 0]);
    let sent = open(&mtp.poll_outgoing().unwrap());
    let request_msg_id = sent.last().unwrap().msg_id;
    let (_, first) = server.packet(&rpc_result(request_msg_id, &RESULT));
    let (_, second) = server.packet(&rpc_result(request_msg_id, &RESULT));
    assert_eq!(
        mtp.process(&first).unwrap(),
        [Event::Response {
            request,
            result: Ok(RESULT.to_vec())
        }]
    );
    assert_eq!(mtp.process(&second).unwrap(), []);
}

#[test]
fn malformed_packets_are_errors() {
    let mut mtp = mtp();
    let mut server = Server::new();

    // A container that says it holds more than it does.
    let mut body = Vec::new();
    MSG_CONTAINER.serialize(&mut body);
    3i32.serialize(&mut body);
    let (_, packet) = server.packet(&body);
    assert!(matches!(
        mtp.process(&packet),
        Err(tg_mtproto::mtp::Error::Malformed(_))
    ));

    // A packet for another session.
    let other = Session::with_session_id(auth_key(), FIRST_SALT, 0, 999);
    let mut other = Mtp::with_session(other);
    let (_, packet) = server.packet(&[1, 2, 3, 4]);
    assert!(matches!(
        other.process(&packet),
        Err(tg_mtproto::mtp::Error::Session(_))
    ));
}

#[test]
fn a_new_connection_sends_unanswered_requests_again_as_the_same_messages() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let first = mtp.enqueue(vec![1, 0, 0, 0]);
    let second = mtp.enqueue(vec![2, 0, 0, 0]);
    let sent = open(&mtp.poll_outgoing().unwrap());

    // The first is answered, and then the connection is lost.
    let (_, packet) = server.packet(&rpc_result(sent[0].msg_id, &RESULT));
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: first,
            result: Ok(RESULT.to_vec())
        }]
    );
    mtp.reset_connection();
    let third = mtp.enqueue(vec![3, 0, 0, 0]);

    let again = open(&mtp.poll_outgoing().unwrap());
    let requests: Vec<&Sent> = again.iter().filter(|m| m.seq_no % 2 == 1).collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body, [2, 0, 0, 0]);
    assert_eq!(
        (requests[0].msg_id, requests[0].seq_no),
        (sent[1].msg_id, sent[1].seq_no),
        "the same message"
    );
    assert_eq!(requests[1].body, [3, 0, 0, 0]);
    assert!(requests[1].msg_id > sent[1].msg_id);

    let (_, packet) = server.packet(&rpc_result(sent[1].msg_id, &RESULT));
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: second,
            result: Ok(RESULT.to_vec())
        }]
    );
    assert_eq!(mtp.pending_requests(), 1);
    let _ = third;
}

fn unpack(body: &[u8]) -> Vec<u8> {
    let mut cursor = Cursor::new(body);
    assert_eq!(u32::deserialize(&mut cursor).unwrap(), GZIP_PACKED);
    let packed = Vec::<u8>::deserialize(&mut cursor).unwrap();
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&packed[..]), &mut out).unwrap();
    out
}

#[test]
fn long_requests_go_packed_when_that_is_shorter() {
    let mut mtp = mtp();
    let short = [7u8; 512].to_vec();
    let long = [7u8; 4096].to_vec();
    let mut noise = vec![0u8; 4096];
    let mut x = 1u32;
    for byte in noise.iter_mut() {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        *byte = (x >> 24) as u8;
    }
    // A file part's contents are sent as they are, however long.
    let mut part = tg_tl::functions::upload::SaveFilePart {
        file_id: 1,
        file_part: 0,
        bytes: vec![0; 4096],
    }
    .to_bytes();
    part.truncate(part.len() / 4 * 4);
    for body in [short.clone(), long.clone(), noise.clone(), part.clone()] {
        mtp.enqueue(body);
    }
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(sent[0].body, short);
    assert!(sent[1].body.len() < 100);
    assert_eq!(unpack(&sent[1].body), long);
    assert_eq!(sent[2].body, noise, "what doesn't shrink is sent as it is");
    assert_eq!(sent[3].body, part);
}

#[test]
fn stale_messages_are_dropped_and_a_slow_clock_is_corrected() {
    let mut mtp = mtp();
    let server = Server::new();
    let request = mtp.enqueue_request(&functions::Ping { ping_id: 7 });
    let sent = open(&mtp.poll_outgoing().unwrap());

    // A replay from ten minutes ago.
    let old = (now() - 600) << 32 | 1;
    let packet = server.packet_with_id(old, 1, &rpc_result(sent[0].msg_id, &RESULT));
    assert_eq!(mtp.process(&packet).unwrap(), []);
    assert!(!mtp.has_outgoing(), "a dropped message isn't acknowledged");

    // An old notice about a message that isn't waiting doesn't move the clock.
    let bad = boxed(&types::BadMsgNotification {
        bad_msg_id: 12345 << 2,
        bad_msg_seqno: 1,
        error_code: 16,
    });
    assert_eq!(mtp.process(&server.packet_with_id(old + 4, 0, &bad)).unwrap(), []);
    assert_eq!(mtp.session().clone().msg_ids().time_offset(), 0);
    // Nor does a fresh one, from 20 seconds ahead.
    let soon = (now() + 20) << 32 | 1;
    assert_eq!(mtp.process(&server.packet_with_id(soon, 0, &bad)).unwrap(), []);
    assert_eq!(mtp.session().clone().msg_ids().time_offset(), 0);

    // A message from a minute ahead: the local clock is behind.
    let ahead = (now() + 60) << 32 | 1;
    let packet = server.packet_with_id(ahead, 1, &rpc_result(sent[0].msg_id, &RESULT));
    let events = mtp.process(&packet).unwrap();
    assert_eq!(
        events,
        [Event::Response {
            request,
            result: Ok(RESULT.to_vec())
        }]
    );
    let offset = mtp.session().clone().msg_ids().time_offset();
    assert!((59..=61).contains(&offset), "{offset}");

    // With the clock corrected, the server's real time is current.
    let packet = server.packet_with_id(ahead + 8, 0, &boxed(&types::MsgsAck { msg_ids: vec![] }));
    assert!(mtp.process_at(&packet, now()).is_ok());
    let later = server.packet_with_id(
        (now() + 60 - 400) << 32 | 5,
        0,
        &boxed(&types::MsgsAck { msg_ids: vec![] }),
    );
    assert_eq!(mtp.process_at(&later, now()).unwrap(), []);
}

#[test]
fn the_servers_state_requests_are_answered() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let (received, packet) = server.packet(&boxed(&types::MsgsAck { msg_ids: vec![] }));
    mtp.process(&packet).unwrap();
    let skipped = server.msg_id();
    let (acked, packet) = server.packet(&boxed(&types::MsgsAck { msg_ids: vec![] }));
    mtp.process(&packet).unwrap();
    mtp.poll_outgoing().unwrap();
    let ahead = server.msg_id() + 400;

    let msg_ids = vec![received - 400, received, skipped, acked, ahead];
    let (request_id, packet) = server.packet(&boxed(&types::MsgsStateReq {
        msg_ids: msg_ids.clone(),
    }));
    mtp.process(&packet).unwrap();
    let sent = open(&mtp.poll_outgoing().unwrap());
    let answer = sent
        .iter()
        .find(|sent| sent.body[..4] == types::MsgsStateInfo::CONSTRUCTOR_ID.to_le_bytes())
        .expect("an answer");
    assert_eq!(answer.seq_no % 2, 0, "an answer about state isn't content");
    let info = types::MsgsStateInfo::deserialize(&mut Cursor::new(&answer.body[4..])).unwrap();
    assert_eq!(info.req_msg_id, request_id);
    // Nothing known, received and acknowledged, not received, received and
    // acknowledged, not received yet.
    assert_eq!(info.info, [1, 12, 2, 12, 3]);
}

#[test]
fn lost_messages_are_sent_again_both_ways() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let first = mtp.enqueue_request(&functions::Ping { ping_id: 1 });
    mtp.enqueue_request(&functions::Ping { ping_id: 2 });
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(sent.len(), 2);

    // The server lost the client's messages: the same messages go again.
    let (_, packet) = server.packet(&boxed(&types::MsgResendReq {
        msg_ids: vec![sent[1].msg_id, sent[0].msg_id],
    }));
    mtp.process(&packet).unwrap();
    let again = open(&mtp.poll_outgoing().unwrap());
    let ids: Vec<i64> = again
        .iter()
        .filter(|sent| sent.body[..4] == functions::Ping::CONSTRUCTOR_ID.to_le_bytes())
        .map(|sent| sent.msg_id)
        .collect();
    assert_eq!(ids, [sent[0].msg_id, sent[1].msg_id]);

    // The client lost the answer to the first: it asks for it again.
    let lost_answer = server.msg_id();
    let (_, packet) = server.packet(&boxed(&types::MsgDetailedInfo {
        msg_id: sent[0].msg_id,
        answer_msg_id: lost_answer,
        bytes: 16,
        status: 0,
    }));
    mtp.process(&packet).unwrap();
    let asked = open(&mtp.poll_outgoing().unwrap());
    let resend = asked
        .iter()
        .find(|sent| sent.body[..4] == types::MsgResendReq::CONSTRUCTOR_ID.to_le_bytes())
        .expect("a request to send again");
    let request = types::MsgResendReq::deserialize(&mut Cursor::new(&resend.body[4..])).unwrap();
    assert_eq!(request.msg_ids, [lost_answer]);

    // Once it comes, a later notice about it is only acknowledged.
    let packet = server.packet_with_id(lost_answer, 1, &rpc_result(sent[0].msg_id, &RESULT));
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: first,
            result: Ok(RESULT.to_vec())
        }]
    );
    mtp.poll_outgoing().unwrap();
    let (_, packet) = server.packet(&boxed(&types::MsgNewDetailedInfo {
        answer_msg_id: lost_answer,
        bytes: 16,
        status: 0,
    }));
    mtp.process(&packet).unwrap();
    let after = open(&mtp.poll_outgoing().unwrap());
    assert!(after
        .iter()
        .all(|sent| sent.body[..4] == types::MsgsAck::CONSTRUCTOR_ID.to_le_bytes()));
    assert!(after.iter().any(|sent| acked_ids(sent).contains(&lost_answer)));
}

#[test]
fn a_fast_clock_hears_that_it_is_wrong() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let request = mtp.enqueue_request(&functions::Ping { ping_id: 7 });
    let sent = open(&mtp.poll_outgoing().unwrap());
    // The local clock is ten minutes fast, so the server's messages look old.
    let fast = now() + 600;
    let (_, packet) = server.packet(&rpc_result(sent[0].msg_id, &RESULT));
    assert_eq!(mtp.process_at(&packet, fast).unwrap(), []);

    // But not the one that says that the request's id was too high.
    let bad = boxed(&types::BadMsgNotification {
        bad_msg_id: sent[0].msg_id,
        bad_msg_seqno: sent[0].seq_no,
        error_code: 17,
    });
    let msg_id = server.msg_id();
    assert_eq!(
        mtp.process_at(&server.packet_with_id(msg_id, 0, &bad), fast).unwrap(),
        []
    );
    assert_ne!(mtp.session().clone().msg_ids().time_offset(), 0);
    let again = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(again[0].body, functions::Ping { ping_id: 7 }.to_bytes());
    assert_ne!(again[0].msg_id, sent[0].msg_id);
    let _ = request;
}

#[test]
fn destroy_answers_find_their_requests() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let first = mtp.enqueue_request(&functions::DestroySession { session_id: 7 });
    let second = mtp.enqueue_request(&functions::DestroySession { session_id: 8 });
    let key = mtp.enqueue_request(&functions::DestroyAuthKey {});
    assert_eq!(open(&mtp.poll_outgoing().unwrap()).len(), 3);
    // The same question twice: the older one hears first.
    let twice = mtp.enqueue_request(&functions::DestroySession { session_id: 6 });
    mtp.poll_outgoing().unwrap();
    let again = mtp.enqueue_request(&functions::DestroySession { session_id: 6 });
    mtp.poll_outgoing().unwrap();
    let six = boxed(&types::DestroySessionOk { session_id: 6 });
    let (_, packet) = server.packet(&six);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: twice,
            result: Ok(six.clone())
        }]
    );
    let (_, packet) = server.packet(&six);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: again,
            result: Ok(six)
        }]
    );

    // Out of order, and with one for a session that nobody asked about.
    let stray = boxed(&types::DestroySessionOk { session_id: 9 });
    let none = boxed(&types::DestroySessionNone { session_id: 8 });
    let ok = boxed(&types::DestroySessionOk { session_id: 7 });
    let (_, packet) = server.container(&[(1, stray), (1, none.clone()), (1, ok.clone())]);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [
            Event::Response {
                request: second,
                result: Ok(none)
            },
            Event::Response {
                request: first,
                result: Ok(ok)
            },
        ]
    );
    assert_eq!(mtp.pending_requests(), 1);

    for answer in [0xf660e1d4u32, 0x0a9f2259, 0xea109b13] {
        let mut mtp_again = self::mtp();
        let again = mtp_again.enqueue_request(&functions::DestroyAuthKey {});
        mtp_again.poll_outgoing().unwrap();
        let (_, packet) = server.packet(&answer.to_le_bytes());
        assert_eq!(
            mtp_again.process(&packet).unwrap(),
            [Event::Response {
                request: again,
                result: Ok(answer.to_le_bytes().to_vec())
            }]
        );
    }
    let (_, packet) = server.packet(&0xf660e1d4u32.to_le_bytes());
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: key,
            result: Ok(0xf660e1d4u32.to_le_bytes().to_vec())
        }]
    );
    // A second answer finds nothing to answer.
    let (_, packet) = server.packet(&0xf660e1d4u32.to_le_bytes());
    assert_eq!(mtp.process(&packet).unwrap(), []);
}

#[test]
fn cancelled_requests_are_dropped() {
    let mut mtp = mtp();
    let mut server = Server::new();

    // One that wasn't sent yet just goes.
    let unsent = mtp.enqueue_request(&functions::Ping { ping_id: 1 });
    assert!(mtp.cancel(unsent));
    assert!(!mtp.cancel(unsent));
    assert_eq!(mtp.pending_requests(), 0);
    assert!(mtp.poll_outgoing().is_none());

    // One that was sent has its answer dropped, by a message of its own.
    let sent_request = mtp.enqueue_request(&functions::Ping { ping_id: 2 });
    let kept = mtp.enqueue_request(&functions::Ping { ping_id: 3 });
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert!(mtp.cancel(sent_request));
    let drop = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(drop.len(), 1);
    assert_eq!(
        drop[0].body,
        functions::RpcDropAnswer {
            req_msg_id: sent[0].msg_id
        }
        .to_bytes()
    );
    assert_eq!(drop[0].seq_no % 2, 1, "it wants an answer");

    // Neither the late answer nor the drop's own answer brings an event.
    let late = boxed(&types::Pong {
        msg_id: sent[0].msg_id,
        ping_id: 2,
    });
    let dropped = rpc_result(drop[0].msg_id, &0x5e2ad36eu32.to_le_bytes());
    let pong = boxed(&types::Pong {
        msg_id: sent[1].msg_id,
        ping_id: 3,
    });
    let (_, packet) = server.container(&[(1, late), (1, dropped), (1, pong.clone())]);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: kept,
            result: Ok(pong)
        }]
    );
    assert_eq!(mtp.pending_requests(), 0);
    assert!(!mtp.cancel(kept));
}

fn perm_key() -> AuthKey {
    AuthKey::from_bytes(core::array::from_fn(|i| (i * 3 + 11) as u8))
}

/// What `auth.bindTempAuthKey` said, with its inner message opened by the
/// permanent key: the request's fields, then the inner message's id and
/// its `bind_auth_key_inner`.
fn open_bind(body: &[u8]) -> (i64, i64, i32, i64, types::BindAuthKeyInner) {
    let mut cursor = Cursor::new(body);
    assert_eq!(
        u32::deserialize(&mut cursor).unwrap(),
        0xcdd42a05,
        "auth.bindTempAuthKey"
    );
    let perm_auth_key_id = i64::deserialize(&mut cursor).unwrap();
    let nonce = i64::deserialize(&mut cursor).unwrap();
    let expires_at = i32::deserialize(&mut cursor).unwrap();
    let encrypted = cursor.read_bytes().unwrap();
    assert_eq!(cursor.remaining(), 0);

    let plaintext = tg_crypto::message_v1::decrypt_from(encrypted, &perm_key(), Side::Client).unwrap();
    let mut cursor = Cursor::new(&plaintext);
    let _salt = i64::deserialize(&mut cursor).unwrap();
    let _session_id = i64::deserialize(&mut cursor).unwrap();
    let msg_id = i64::deserialize(&mut cursor).unwrap();
    assert_eq!(i32::deserialize(&mut cursor).unwrap(), 0);
    let _len = i32::deserialize(&mut cursor).unwrap();
    assert_eq!(
        u32::deserialize(&mut cursor).unwrap(),
        0x75a3f765,
        "bind_auth_key_inner"
    );
    let inner = types::BindAuthKeyInner::deserialize(&mut cursor).unwrap();
    (perm_auth_key_id, nonce, expires_at, msg_id, inner)
}

#[test]
fn a_bind_request_names_the_message_that_carries_it() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let request = mtp.enqueue_bind(perm_key(), 1_900_000_000);
    let sent = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].seq_no, 1, "the bind is content");

    let (perm_id, nonce, expires_at, msg_id, inner) = open_bind(&sent[0].body);
    assert_eq!(perm_id, i64::from_le_bytes(perm_key().key_id()));
    assert_eq!(expires_at, 1_900_000_000);
    assert_eq!(msg_id, sent[0].msg_id);
    assert_eq!(inner.nonce, nonce);
    assert_eq!(inner.perm_auth_key_id, perm_id);
    assert_eq!(inner.temp_auth_key_id, i64::from_le_bytes(auth_key().key_id()));
    assert_eq!(inner.temp_session_id, SESSION_ID);
    assert_eq!(inner.expires_at, 1_900_000_000);

    // Over a new connection it goes again as the same message.
    mtp.reset_connection();
    let again = open(&mtp.poll_outgoing().unwrap());
    assert_eq!(again[0].msg_id, sent[0].msg_id);
    assert_eq!(again[0].body, sent[0].body);

    // A refused salt makes it a new message, which names its new id.
    let (_, packet) = server.packet(&boxed(&types::BadServerSalt {
        bad_msg_id: sent[0].msg_id,
        bad_msg_seqno: 1,
        error_code: 48,
        new_server_salt: 77,
    }));
    assert_eq!(mtp.process(&packet).unwrap(), []);
    let resent: Vec<Sent> = open(&mtp.poll_outgoing().unwrap())
        .into_iter()
        .filter(|m| m.seq_no % 2 == 1)
        .collect();
    assert_eq!(resent.len(), 1);
    assert!(resent[0].msg_id > sent[0].msg_id);
    let (_, again_nonce, _, again_msg_id, again_inner) = open_bind(&resent[0].body);
    assert_eq!(again_msg_id, resent[0].msg_id);
    assert_eq!((again_nonce, again_inner.nonce), (nonce, nonce));

    let (_, packet) = server.packet(&rpc_result(resent[0].msg_id, &0x997275b5u32.to_le_bytes()));
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request,
            result: Ok(0x997275b5u32.to_le_bytes().to_vec())
        }]
    );
}

#[test]
fn a_new_session_takes_over_the_unanswered_requests() {
    let mut mtp = mtp();
    let mut server = Server::new();
    let answered = mtp.enqueue(vec![1, 0, 0, 0]);
    let waiting = mtp.enqueue(vec![2, 0, 0, 0]);
    let old = open(&mtp.poll_outgoing().unwrap());
    let (_, packet) = server.packet(&rpc_result(old[0].msg_id, &RESULT));
    assert_eq!(mtp.process(&packet).unwrap().len(), 1);
    let queued = mtp.enqueue(vec![3, 0, 0, 0]);

    // The new session under its own key, which has heard from the server.
    let new_key = AuthKey::from_bytes([0x42; 256]);
    let new_session = 0x0005_e551;
    let mut other = Mtp::with_session(Session::with_session_id(new_key.clone(), 555, 0, new_session));
    let mut plaintext = Vec::new();
    555i64.serialize(&mut plaintext);
    new_session.serialize(&mut plaintext);
    let server_msg = server.msg_id();
    server_msg.serialize(&mut plaintext);
    1i32.serialize(&mut plaintext);
    let pong = boxed(&types::Pong { msg_id: 0, ping_id: 0 });
    (pong.len() as i32).serialize(&mut plaintext);
    plaintext.extend_from_slice(&pong);
    let pong_packet = encrypt_with(&plaintext, &new_key, Side::Server, &[0; 32]);
    assert_eq!(other.process(&pong_packet).unwrap(), []);
    // And asked about a message, which wants an answer.
    let mut plaintext = Vec::new();
    555i64.serialize(&mut plaintext);
    new_session.serialize(&mut plaintext);
    server.msg_id().serialize(&mut plaintext);
    0i32.serialize(&mut plaintext);
    let question = boxed(&types::MsgsStateReq { msg_ids: vec![1] });
    (question.len() as i32).serialize(&mut plaintext);
    plaintext.extend_from_slice(&question);
    let packet = encrypt_with(&plaintext, &new_key, Side::Server, &[0; 32]);
    assert_eq!(other.process(&packet).unwrap(), []);

    mtp.switch_to(other);
    assert_eq!(mtp.session().session_id(), new_session);
    let sent = open_as(&mtp.poll_outgoing().unwrap(), &new_key, new_session);
    assert!(sent.iter().all(|m| m.salt == 555));
    let service: Vec<&Sent> = sent.iter().filter(|m| m.seq_no % 2 == 0).collect();
    assert_eq!(service.len(), 2);
    assert_eq!(acked_ids(service[0]), [server_msg], "only the new session's messages");
    assert_eq!(
        service[1].body[..4],
        types::MsgsStateInfo::CONSTRUCTOR_ID.to_le_bytes(),
        "the new session's answer"
    );
    // A message that the new session already had is a repeat.
    assert_eq!(mtp.process(&pong_packet).unwrap(), []);
    let requests: Vec<&Sent> = sent.iter().filter(|m| m.seq_no % 2 == 1).collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body, [2, 0, 0, 0]);
    assert_eq!(requests[1].body, [3, 0, 0, 0]);
    assert_eq!(requests[0].seq_no, 1, "numbered afresh in the new session");
    assert!(requests[0].msg_id > old[1].msg_id);

    let mut plaintext = Vec::new();
    555i64.serialize(&mut plaintext);
    new_session.serialize(&mut plaintext);
    server.msg_id().serialize(&mut plaintext);
    1i32.serialize(&mut plaintext);
    let result = rpc_result(requests[0].msg_id, &RESULT);
    (result.len() as i32).serialize(&mut plaintext);
    plaintext.extend_from_slice(&result);
    let packet = encrypt_with(&plaintext, &new_key, Side::Server, &[0; 32]);
    assert_eq!(
        mtp.process(&packet).unwrap(),
        [Event::Response {
            request: waiting,
            result: Ok(RESULT.to_vec())
        }]
    );
    assert_eq!(mtp.pending_requests(), 1);
    // The repeat was not acknowledged again.
    let acks = open_as(&mtp.poll_outgoing().unwrap(), &new_key, new_session);
    assert_eq!(acks.len(), 1);
    assert_eq!(acked_ids(&acks[0]).len(), 1);
    let _ = (answered, queued);
}
