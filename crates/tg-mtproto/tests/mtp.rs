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
    let plaintext = decrypt_from(packet, &auth_key(), Side::Client).unwrap();
    let mut cursor = Cursor::new(&plaintext);
    let salt = i64::deserialize(&mut cursor).unwrap();
    assert_eq!(i64::deserialize(&mut cursor).unwrap(), SESSION_ID);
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
            next_msg_id: 0x6000_0000_0000_0001,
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
