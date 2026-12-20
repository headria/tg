//! The session's state machine: what to send next, and what an incoming
//! message means.
//!
//! [`Mtp`] sits between a connection and the code that makes requests. It
//! does no IO. A caller:
//!
//! 1. queues requests with [`Mtp::enqueue`], and gets a [`RequestId`] for each;
//! 2. sends what [`Mtp::poll_outgoing`] returns, until it returns `None`;
//! 3. passes every packet that arrives to [`Mtp::process`], which returns the
//!    responses and updates in it as [`Event`]s.
//!
//! Along the way it does what the protocol asks of a client: it packs
//! messages into containers, acknowledges what it received, unpacks gzip,
//! adopts a new salt, and sends a request again when the server refused the
//! message for a reason that sending again fixes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::io::Read;

use tg_crypto::AuthKey;
use tg_tl::mtproto::types;
use tg_tl::{Cursor, Deserializable, Identifiable, RemoteCall, Serializable};

use crate::session::{self, Session};
use crate::MsgIdGenerator;

const MSG_CONTAINER: u32 = 0x73f1f8dc;
const RPC_RESULT: u32 = 0xf35c6d01;
const GZIP_PACKED: u32 = 0x3072cfa1;

/// The most messages that one container may hold.
const MAX_CONTAINER_MESSAGES: usize = 1020;
/// A container stops growing once it is this large, to stay well below the
/// largest packet that the server takes.
const MAX_CONTAINER_BYTES: usize = 512 * 1024;
/// The most that a gzip-packed message may unpack to.
const MAX_UNPACKED_BYTES: u64 = 64 * 1024 * 1024;
/// How many of the server's message ids are remembered, to drop repeats.
const SEEN_MSG_IDS: usize = 512;
/// How many times one request is sent again before it fails.
const MAX_RESENDS: u8 = 5;

/// Names a request from [`Mtp::enqueue`] in the [`Event`] that answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(u64);

/// An error that the server returned in place of a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    /// An HTTP-like code: 303, 400, 401, 403, 404, 406, 420 or 500.
    pub code: i32,
    /// The error's name, such as `FLOOD_WAIT_30` or `PHONE_NUMBER_INVALID`.
    pub message: String,
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rpc error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

/// Why a request has no result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestError {
    /// The server answered with an error.
    Rpc(RpcError),
    /// The server refused the message itself, with this `bad_msg_notification`
    /// code, and sending it again didn't help or wouldn't.
    BadMessage { code: i32 },
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rpc(e) => write!(f, "{e}"),
            Self::BadMessage { code } => write!(f, "server refused the message: code {code}"),
        }
    }
}

impl std::error::Error for RequestError {}

/// Something that an incoming packet held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The answer to a request. An `Ok` holds the serialized result, which is
    /// the request's [`RemoteCall::Return`].
    Response {
        request: RequestId,
        result: Result<Vec<u8>, RequestError>,
    },
    /// A serialized `Updates`, or anything else that answers no request.
    Update(Vec<u8>),
    /// The server made a new session, so it may have dropped updates that it
    /// had queued for the old one. The caller should fetch the difference.
    NewSession,
}

/// Why an incoming packet was refused as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The packet could not be decrypted, or its envelope is wrong.
    Session(session::Error),
    /// A message in the packet is cut short or malformed.
    Malformed(tg_tl::Error),
    /// A gzip-packed message could not be unpacked, or is too large.
    Gzip,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session(e) => write!(f, "{e}"),
            Self::Malformed(e) => write!(f, "malformed message: {e}"),
            Self::Gzip => write!(f, "gzip-packed message could not be unpacked"),
        }
    }
}

impl std::error::Error for Error {}

impl From<session::Error> for Error {
    fn from(error: session::Error) -> Self {
        Self::Session(error)
    }
}

impl From<tg_tl::Error> for Error {
    fn from(error: tg_tl::Error) -> Self {
        Self::Malformed(error)
    }
}

/// A request that has no answer yet.
#[derive(Debug)]
struct Pending {
    request: RequestId,
    body: Vec<u8>,
    resends: u8,
    /// The message id and sequence number that it was last sent with. A
    /// message that is sent again over a new connection keeps them, so that
    /// the server can tell that it is the same message.
    sent_as: Option<(i64, i32)>,
}

/// The state of one session. See [the module](self).
#[derive(Debug)]
pub struct Mtp {
    session: Session,
    next_request: u64,
    /// Requests that are waiting to be sent, in order.
    queue: VecDeque<Pending>,
    /// Requests that were sent, by the id of their message.
    sent: HashMap<i64, Pending>,
    /// The messages in each container that was sent, since the server may
    /// refuse a container as a whole.
    containers: HashMap<i64, Vec<i64>>,
    /// Ids of the server's messages that still need an acknowledgement.
    pending_acks: Vec<i64>,
    /// The server's most recent message ids, to drop repeats.
    seen: VecDeque<i64>,
    seen_set: HashSet<i64>,
}

impl Mtp {
    /// A new session under `auth_key`.
    pub fn new(auth_key: AuthKey, salt: i64, time_offset: i32) -> Self {
        Self::with_session(Session::new(auth_key, salt, time_offset))
    }

    /// Takes over an existing session envelope.
    pub fn with_session(session: Session) -> Self {
        Self {
            session,
            next_request: 0,
            queue: VecDeque::new(),
            sent: HashMap::new(),
            containers: HashMap::new(),
            pending_acks: Vec::new(),
            seen: VecDeque::new(),
            seen_set: HashSet::new(),
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The number of requests that have no answer yet, sent or not.
    pub fn pending_requests(&self) -> usize {
        self.queue.len() + self.sent.len()
    }

    /// Whether [`poll_outgoing`](Self::poll_outgoing) has something to send.
    pub fn has_outgoing(&self) -> bool {
        !self.queue.is_empty() || !self.pending_acks.is_empty()
    }

    /// Queues a serialized request.
    ///
    /// # Panics
    ///
    /// If the body's length is not a multiple of four.
    pub fn enqueue(&mut self, body: Vec<u8>) -> RequestId {
        assert_eq!(body.len() % 4, 0, "a request is a whole number of words");
        let request = RequestId(self.next_request);
        self.next_request += 1;
        self.queue.push_back(Pending {
            request,
            body,
            resends: 0,
            sent_as: None,
        });
        request
    }

    /// Queues a request. Its result deserializes as `R::Return`.
    pub fn enqueue_request<R: RemoteCall>(&mut self, request: &R) -> RequestId {
        self.enqueue(request.to_bytes())
    }

    /// Encrypts a message that expects no answer and needs no
    /// acknowledgement, such as `http_wait`, as a packet of its own.
    pub fn encrypt_service(&mut self, body: &[u8]) -> Vec<u8> {
        self.session.encrypt(body, false).1
    }

    /// Builds the next packet to send: the acknowledgements that are due and
    /// as many queued requests as fit, in a container if there are several.
    pub fn poll_outgoing(&mut self) -> Option<Vec<u8>> {
        if !self.has_outgoing() {
            return None;
        }

        // Each entry is a message id, its sequence number and its body.
        let mut messages: Vec<(i64, i32, Vec<u8>)> = Vec::new();
        let mut size = 0;

        if !self.pending_acks.is_empty() {
            let msg_ids: Vec<i64> = self.pending_acks.drain(..).collect();
            let mut body = Vec::with_capacity(12 + msg_ids.len() * 8);
            types::MsgsAck::CONSTRUCTOR_ID.serialize(&mut body);
            types::MsgsAck { msg_ids }.serialize(&mut body);
            size += body.len();
            let msg_id = self.session.msg_ids().generate();
            let seq_no = self.session.next_seq_no(false);
            messages.push((msg_id, seq_no, body));
        }

        let mut request_ids = Vec::new();
        while let Some(next) = self.queue.front() {
            let fits = messages.is_empty()
                || (messages.len() < MAX_CONTAINER_MESSAGES && size + next.body.len() <= MAX_CONTAINER_BYTES);
            if !fits {
                break;
            }
            let mut pending = self.queue.pop_front().expect("the queue has a front");
            size += pending.body.len();
            let (msg_id, seq_no) = match pending.sent_as {
                Some(sent_as) => sent_as,
                None => (self.session.msg_ids().generate(), self.session.next_seq_no(true)),
            };
            pending.sent_as = Some((msg_id, seq_no));
            messages.push((msg_id, seq_no, pending.body.clone()));
            request_ids.push(msg_id);
            self.sent.insert(msg_id, pending);
        }

        if messages.len() == 1 {
            let (msg_id, seq_no, body) = &messages[0];
            return Some(self.session.encrypt_as(*msg_id, *seq_no, body));
        }

        let mut container = Vec::with_capacity(8 + size + messages.len() * 16);
        MSG_CONTAINER.serialize(&mut container);
        (messages.len() as i32).serialize(&mut container);
        for (msg_id, seq_no, body) in &messages {
            msg_id.serialize(&mut container);
            seq_no.serialize(&mut container);
            (body.len() as i32).serialize(&mut container);
            container.extend_from_slice(body);
        }
        // The container's own id has to be above those of its messages.
        let container_id = self.session.msg_ids().generate();
        let seq_no = self.session.next_seq_no(false);
        self.containers.insert(container_id, request_ids);
        Some(self.session.encrypt_as(container_id, seq_no, &container))
    }

    /// Prepares for a new connection: every request that was sent and has no
    /// answer goes back to the front of the queue, to be sent again as the
    /// same message. The server answers a message that it already ran with
    /// the same answer, and doesn't run it twice.
    pub fn reset_connection(&mut self) {
        self.containers.clear();
        let mut unanswered: Vec<(i64, Pending)> = self.sent.drain().collect();
        unanswered.sort_by_key(|(msg_id, _)| *msg_id);
        for (_, pending) in unanswered.into_iter().rev() {
            self.queue.push_front(pending);
        }
    }

    /// Decrypts a packet from the server and returns what it held.
    pub fn process(&mut self, packet: &[u8]) -> Result<Vec<Event>, Error> {
        let incoming = self.session.decrypt(packet)?;
        let mut events = Vec::new();
        if self.is_new(incoming.msg_id) {
            self.handle(incoming.msg_id, incoming.seq_no, &incoming.body, &mut events, 0)?;
        }
        Ok(events)
    }

    /// Records a message id from the server. Returns `false` for one that was
    /// already handled, or that is older than everything remembered.
    fn is_new(&mut self, msg_id: i64) -> bool {
        if self.seen_set.contains(&msg_id) {
            return false;
        }
        if self.seen.len() == SEEN_MSG_IDS {
            if self.seen.iter().all(|seen| msg_id < *seen) {
                return false;
            }
            if let Some(oldest) = self.seen.pop_front() {
                self.seen_set.remove(&oldest);
            }
        }
        self.seen.push_back(msg_id);
        self.seen_set.insert(msg_id);
        true
    }

    fn handle(
        &mut self,
        msg_id: i64,
        seq_no: i32,
        body: &[u8],
        events: &mut Vec<Event>,
        depth: u8,
    ) -> Result<(), Error> {
        // An odd sequence number marks a message that wants an acknowledgement.
        if seq_no & 1 == 1 {
            self.pending_acks.push(msg_id);
        }

        let mut cursor = Cursor::new(body);
        let id = u32::deserialize(&mut cursor)?;
        match id {
            MSG_CONTAINER => {
                if depth > 0 {
                    // A container can't hold another, so this isn't one.
                    return Err(Error::Malformed(tg_tl::Error::UnexpectedConstructor { id }));
                }
                let count = i32::deserialize(&mut cursor)?;
                for _ in 0..count {
                    let inner_id = i64::deserialize(&mut cursor)?;
                    let inner_seq = i32::deserialize(&mut cursor)?;
                    let len = u32::deserialize(&mut cursor)? as usize;
                    let inner = cursor.read(len)?;
                    if self.is_new(inner_id) {
                        self.handle(inner_id, inner_seq, inner, events, 1)?;
                    }
                }
            }
            GZIP_PACKED => {
                let unpacked = gunzip(cursor.read_bytes()?)?;
                // The same message, so it is acknowledged once: pass an even number.
                self.handle(msg_id, 0, &unpacked, events, depth.max(1))?;
            }
            RPC_RESULT => {
                let req_msg_id = i64::deserialize(&mut cursor)?;
                let result = cursor.read_to_end();
                self.handle_result(req_msg_id, result, events)?;
            }
            types::Pong::CONSTRUCTOR_ID => {
                let pong = types::Pong::deserialize(&mut cursor)?;
                self.respond(pong.msg_id, Ok(body.to_vec()), events);
            }
            types::FutureSalts::CONSTRUCTOR_ID => {
                let req_msg_id = i64::deserialize(&mut cursor)?;
                self.respond(req_msg_id, Ok(body.to_vec()), events);
            }
            types::BadServerSalt::CONSTRUCTOR_ID => {
                let bad = types::BadServerSalt::deserialize(&mut cursor)?;
                self.session.set_salt(bad.new_server_salt);
                self.resend(bad.bad_msg_id, bad.error_code, events);
            }
            types::BadMsgNotification::CONSTRUCTOR_ID => {
                let bad = types::BadMsgNotification::deserialize(&mut cursor)?;
                match bad.error_code {
                    // The message id was too low or too high: the clocks disagree.
                    16 | 17 => {
                        let offset = MsgIdGenerator::offset_from_server_msg_id(msg_id);
                        self.session.msg_ids().set_time_offset(offset);
                        self.resend(bad.bad_msg_id, bad.error_code, events);
                    }
                    // The sequence number was too low or too high. A new
                    // message gets the next number, which is above both.
                    32 | 33 => self.resend(bad.bad_msg_id, bad.error_code, events),
                    code => self.fail(bad.bad_msg_id, code, events),
                }
            }
            types::NewSessionCreated::CONSTRUCTOR_ID => {
                let new = types::NewSessionCreated::deserialize(&mut cursor)?;
                self.session.set_salt(new.server_salt);
                events.push(Event::NewSession);
            }
            types::MsgDetailedInfo::CONSTRUCTOR_ID => {
                // The answer to a request was sent before and may have been
                // lost. Acknowledging it stops the server from telling again.
                let info = types::MsgDetailedInfo::deserialize(&mut cursor)?;
                self.pending_acks.push(info.answer_msg_id);
            }
            types::MsgNewDetailedInfo::CONSTRUCTOR_ID => {
                let info = types::MsgNewDetailedInfo::deserialize(&mut cursor)?;
                self.pending_acks.push(info.answer_msg_id);
            }
            // Acknowledgements and state reports need no action yet.
            types::MsgsAck::CONSTRUCTOR_ID
            | types::MsgsStateReq::CONSTRUCTOR_ID
            | types::MsgsStateInfo::CONSTRUCTOR_ID
            | types::MsgsAllInfo::CONSTRUCTOR_ID
            | types::MsgResendReq::CONSTRUCTOR_ID => {}
            _ => events.push(Event::Update(body.to_vec())),
        }
        Ok(())
    }

    fn handle_result(&mut self, req_msg_id: i64, result: &[u8], events: &mut Vec<Event>) -> Result<(), Error> {
        let mut cursor = Cursor::new(result);
        let id = u32::deserialize(&mut cursor)?;
        let outcome = match id {
            types::RpcError::CONSTRUCTOR_ID => {
                let error = types::RpcError::deserialize(&mut cursor)?;
                Err(RequestError::Rpc(RpcError {
                    code: error.error_code,
                    message: String::from_utf8_lossy(&error.error_message).into_owned(),
                }))
            }
            GZIP_PACKED => Ok(gunzip(cursor.read_bytes()?)?),
            _ => Ok(result.to_vec()),
        };
        self.respond(req_msg_id, outcome, events);
        Ok(())
    }

    /// Answers the request that was sent as `msg_id`, if there is one. An
    /// answer can come twice, when its acknowledgement was lost.
    fn respond(&mut self, msg_id: i64, result: Result<Vec<u8>, RequestError>, events: &mut Vec<Event>) {
        if let Some(pending) = self.sent.remove(&msg_id) {
            events.push(Event::Response {
                request: pending.request,
                result,
            });
        }
    }

    /// The ids of the requests that a refused message carried: itself, or
    /// what was in it if it was a container.
    fn requests_in(&mut self, msg_id: i64) -> Vec<i64> {
        match self.containers.remove(&msg_id) {
            Some(inner) => inner,
            None => vec![msg_id],
        }
    }

    fn resend(&mut self, bad_msg_id: i64, code: i32, events: &mut Vec<Event>) {
        // Back at the front, and in their first order.
        for msg_id in self.requests_in(bad_msg_id).into_iter().rev() {
            if let Some(mut pending) = self.sent.remove(&msg_id) {
                if pending.resends >= MAX_RESENDS {
                    events.push(Event::Response {
                        request: pending.request,
                        result: Err(RequestError::BadMessage { code }),
                    });
                    continue;
                }
                pending.resends += 1;
                // The server refused that message, so the next try is a new one.
                pending.sent_as = None;
                self.queue.push_front(pending);
            }
        }
    }

    fn fail(&mut self, bad_msg_id: i64, code: i32, events: &mut Vec<Event>) {
        for msg_id in self.requests_in(bad_msg_id) {
            self.respond(msg_id, Err(RequestError::BadMessage { code }), events);
        }
    }
}

fn gunzip(packed: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut decoder = flate2::read::GzDecoder::new(packed).take(MAX_UNPACKED_BYTES + 1);
    decoder.read_to_end(&mut out).map_err(|_| Error::Gzip)?;
    if out.len() as u64 > MAX_UNPACKED_BYTES {
        return Err(Error::Gzip);
    }
    Ok(out)
}
