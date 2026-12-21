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
//! messages into containers, packs large requests with gzip, acknowledges
//! what it received, unpacks gzip, adopts a new salt, sends a request again
//! when the server refused the message for a reason that sending again
//! fixes, drops repeated and stale messages, answers the server's questions
//! about which messages arrived, and asks again for answers that were lost.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::io::{Read, Write};
use std::time::{SystemTime, UNIX_EPOCH};

use tg_crypto::AuthKey;
use tg_tl::mtproto::{functions, types};
use tg_tl::{Cursor, Deserializable, Identifiable, RemoteCall, Serializable};

use crate::bind;
use crate::session::{self, Session};

const MSG_CONTAINER: u32 = 0x73f1f8dc;
const DESTROY_AUTH_KEY_OK: u32 = 0xf660e1d4;
const DESTROY_AUTH_KEY_NONE: u32 = 0x0a9f2259;
const DESTROY_AUTH_KEY_FAIL: u32 = 0xea109b13;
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
/// Requests longer than this are sent gzip-packed, when that is shorter.
const GZIP_THRESHOLD: usize = 512;
/// A message from the server older than this, in seconds, is a replay.
const MAX_MESSAGE_AGE: i64 = 300;
/// A message from the server further ahead than this, in seconds, means
/// that the local clock is behind.
const MAX_MESSAGE_LEAD: i64 = 30;
/// Requests that carry file contents, which rarely shrink: not worth packing.
const UNPACKED_REQUESTS: [u32; 2] = [
    <tg_tl::functions::upload::SaveFilePart as Identifiable>::CONSTRUCTOR_ID,
    <tg_tl::functions::upload::SaveBigFilePart as Identifiable>::CONSTRUCTOR_ID,
];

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
    /// For `auth.bindTempAuthKey`, what the body is built from, since it
    /// holds its own message id.
    bind: Option<Box<Bind>>,
}

/// What a request that binds the session's key is made of.
#[derive(Debug)]
struct Bind {
    perm_key: AuthKey,
    expires_at: i32,
    randomness: bind::BindRandomness,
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
    /// Service messages to send with the next packet, such as answers to
    /// the server's state requests. They expect no answer.
    service: Vec<Vec<u8>>,
    /// The server's most recent message ids, to drop repeats.
    seen: VecDeque<i64>,
    seen_set: HashSet<i64>,
    /// The local time of the packet being processed, in seconds since 1970.
    now: i64,
    /// The `rpc_drop_answer`s that were sent for cancelled requests, whose
    /// own answers nobody waits for.
    dropping: HashSet<RequestId>,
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
            service: Vec::new(),
            seen: VecDeque::new(),
            seen_set: HashSet::new(),
            now: 0,
            dropping: HashSet::new(),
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
        !self.queue.is_empty() || !self.pending_acks.is_empty() || !self.service.is_empty()
    }

    /// Queues a serialized request. One longer than 512 bytes goes
    /// gzip-packed if that makes it shorter.
    ///
    /// # Panics
    ///
    /// If the body's length is not a multiple of four.
    pub fn enqueue(&mut self, body: Vec<u8>) -> RequestId {
        assert_eq!(body.len() % 4, 0, "a request is a whole number of words");
        let body = gzip_if_shorter(body);
        let request = RequestId(self.next_request);
        self.next_request += 1;
        self.queue.push_back(Pending {
            request,
            body,
            resends: 0,
            sent_as: None,
            bind: None,
        });
        request
    }

    /// Queues `auth.bindTempAuthKey`, which binds the session's key, a
    /// temporary one, to `perm_key` until `expires_at` in the server's Unix
    /// time. Its result is a `Bool`.
    ///
    /// The request names its own message id, so it is built each time that
    /// it is sent as a new message.
    pub fn enqueue_bind(&mut self, perm_key: AuthKey, expires_at: i32) -> RequestId {
        let request = RequestId(self.next_request);
        self.next_request += 1;
        self.queue.push_back(Pending {
            request,
            body: Vec::new(),
            resends: 0,
            sent_as: None,
            bind: Some(Box::new(Bind {
                perm_key,
                expires_at,
                randomness: bind::BindRandomness::random(),
            })),
        });
        request
    }

    /// Queues a request. Its result deserializes as `R::Return`.
    pub fn enqueue_request<R: RemoteCall>(&mut self, request: &R) -> RequestId {
        self.enqueue(request.to_bytes())
    }

    /// Gives up on a request. One that wasn't sent yet never will be; for
    /// one that was, the server is told to drop its answer, which then
    /// brings no event. Returns whether the request was still waiting.
    pub fn cancel(&mut self, request: RequestId) -> bool {
        if let Some(index) = self.queue.iter().position(|pending| pending.request == request) {
            self.queue.remove(index);
            return true;
        }
        let Some(msg_id) = self
            .sent
            .iter()
            .find(|(_, pending)| pending.request == request)
            .map(|(msg_id, _)| *msg_id)
        else {
            return false;
        };
        self.sent.remove(&msg_id);
        let drop = self.enqueue_request(&functions::RpcDropAnswer { req_msg_id: msg_id });
        self.dropping.insert(drop);
        true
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
            let msg_ids: Vec<i64> = std::mem::take(&mut self.pending_acks);
            let mut body = Vec::with_capacity(12 + msg_ids.len() * 8);
            types::MsgsAck::CONSTRUCTOR_ID.serialize(&mut body);
            types::MsgsAck { msg_ids }.serialize(&mut body);
            size += body.len();
            let msg_id = self.session.msg_ids().generate();
            let seq_no = self.session.next_seq_no(false);
            messages.push((msg_id, seq_no, body));
        }

        for body in std::mem::take(&mut self.service) {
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
                None => {
                    let msg_id = self.session.msg_ids().generate();
                    if let Some(bind) = &pending.bind {
                        pending.body = bind::bind_request_with(
                            &bind.perm_key,
                            self.session.auth_key(),
                            self.session.session_id(),
                            msg_id,
                            bind.expires_at,
                            &bind.randomness,
                        )
                        .to_bytes();
                    }
                    (msg_id, self.session.next_seq_no(true))
                }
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

    /// Moves to the session of `other`, such as one under a new temporary
    /// key that was just bound, and takes what it still has to send. Every
    /// request here that has no answer is sent again in the new session, as
    /// a new message, so a request that the old session ran may run twice.
    ///
    /// `other` should have no requests waiting: they are dropped.
    pub fn switch_to(&mut self, other: Mtp) {
        debug_assert_eq!(other.pending_requests(), 0, "the new session has requests waiting");
        self.session = other.session;
        self.pending_acks = other.pending_acks;
        self.service = other.service;
        self.seen = other.seen;
        self.seen_set = other.seen_set;
        self.containers.clear();
        self.reset_connection();
        for pending in &mut self.queue {
            pending.sent_as = None;
        }
    }

    /// Decrypts a packet from the server and returns what it held.
    pub fn process(&mut self, packet: &[u8]) -> Result<Vec<Event>, Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_secs() as i64)
            .unwrap_or_default();
        self.process_at(packet, now)
    }

    /// [`process`](Self::process) at a given time, in seconds since 1970.
    ///
    /// A message is checked against the clock as corrected by the server:
    /// one more than five minutes old is a replay, and is dropped, unless it
    /// says that the client's own clock is wrong. One more than 30 seconds
    /// ahead can only be the server's, since it decrypted, so the local
    /// clock is behind and is corrected.
    pub fn process_at(&mut self, packet: &[u8], now: i64) -> Result<Vec<Event>, Error> {
        let incoming = self.session.decrypt(packet)?;
        self.now = now;
        let mut events = Vec::new();
        let server_time = incoming.msg_id >> 32;
        let local_time = now + i64::from(self.session.msg_ids().time_offset());
        if server_time > local_time + MAX_MESSAGE_LEAD {
            self.session.msg_ids().set_time_offset((server_time - now) as i32);
        } else if server_time < local_time - MAX_MESSAGE_AGE && !self.corrects_clock(&incoming.body) {
            return Ok(events);
        }
        if self.is_new(incoming.msg_id) {
            self.handle(incoming.msg_id, incoming.seq_no, &incoming.body, &mut events, 0)?;
        }
        Ok(events)
    }

    /// Whether a message says that one of the client's messages that is still
    /// waiting was refused for its time, which a client with a wrong clock
    /// must hear however old the message looks.
    fn corrects_clock(&self, body: &[u8]) -> bool {
        let mut cursor = Cursor::new(body);
        if u32::deserialize(&mut cursor).ok() != Some(types::BadMsgNotification::CONSTRUCTOR_ID) {
            return false;
        }
        types::BadMsgNotification::deserialize(&mut cursor)
            .is_ok_and(|bad| matches!(bad.error_code, 16 | 17) && self.is_waiting(bad.bad_msg_id))
    }

    /// Whether a message that the client sent has no answer yet.
    fn is_waiting(&self, msg_id: i64) -> bool {
        self.sent.contains_key(&msg_id) || self.containers.contains_key(&msg_id)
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
            // These carry no message id, so they go to the request that
            // they answer by what it asked.
            types::DestroySessionOk::CONSTRUCTOR_ID | types::DestroySessionNone::CONSTRUCTOR_ID => {
                let session_id = i64::deserialize(&mut cursor)?;
                self.respond_to(&functions::DestroySession { session_id }.to_bytes(), body, events);
            }
            DESTROY_AUTH_KEY_OK | DESTROY_AUTH_KEY_NONE | DESTROY_AUTH_KEY_FAIL => {
                self.respond_to(&functions::DestroyAuthKey {}.to_bytes(), body, events);
            }
            types::BadServerSalt::CONSTRUCTOR_ID => {
                let bad = types::BadServerSalt::deserialize(&mut cursor)?;
                self.session.set_salt(bad.new_server_salt);
                self.resend(bad.bad_msg_id, bad.error_code, events);
            }
            types::BadMsgNotification::CONSTRUCTOR_ID => {
                let bad = types::BadMsgNotification::deserialize(&mut cursor)?;
                match bad.error_code {
                    // The message id was too low or too high: the clocks
                    // disagree. Only for a message that is waiting, so that an
                    // old notice can't move the clock.
                    16 | 17 if self.is_waiting(bad.bad_msg_id) => {
                        self.session
                            .msg_ids()
                            .set_time_offset(((msg_id >> 32) - self.now) as i32);
                        self.resend(bad.bad_msg_id, bad.error_code, events);
                    }
                    16 | 17 => {}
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
                // The answer to a request was sent before. If it arrived, or
                // the request has its answer some other way, acknowledging it
                // stops the server from telling again; if not, it was lost.
                let info = types::MsgDetailedInfo::deserialize(&mut cursor)?;
                if self.seen_set.contains(&info.answer_msg_id) || !self.sent.contains_key(&info.msg_id) {
                    self.pending_acks.push(info.answer_msg_id);
                } else {
                    self.ask_resend(info.answer_msg_id);
                }
            }
            types::MsgNewDetailedInfo::CONSTRUCTOR_ID => {
                let info = types::MsgNewDetailedInfo::deserialize(&mut cursor)?;
                if self.seen_set.contains(&info.answer_msg_id) {
                    self.pending_acks.push(info.answer_msg_id);
                } else {
                    self.ask_resend(info.answer_msg_id);
                }
            }
            types::MsgsStateReq::CONSTRUCTOR_ID => {
                let request = types::MsgsStateReq::deserialize(&mut cursor)?;
                let info = request.msg_ids.iter().map(|id| self.state_of(*id)).collect();
                let mut answer = Vec::new();
                types::MsgsStateInfo::CONSTRUCTOR_ID.serialize(&mut answer);
                types::MsgsStateInfo {
                    req_msg_id: msg_id,
                    info,
                }
                .serialize(&mut answer);
                self.service.push(answer);
            }
            types::MsgResendReq::CONSTRUCTOR_ID => {
                // The server lost some of the client's messages: the ones
                // still waiting go again, as the same messages.
                let request = types::MsgResendReq::deserialize(&mut cursor)?;
                let mut lost: Vec<i64> = request
                    .msg_ids
                    .iter()
                    .flat_map(|id| self.containers.get(id).cloned().unwrap_or_else(|| vec![*id]))
                    .collect();
                lost.sort_unstable();
                for id in lost.into_iter().rev() {
                    if let Some(pending) = self.sent.remove(&id) {
                        self.queue.push_front(pending);
                    }
                }
            }
            // Acknowledgements and the server's reports need no action.
            types::MsgsAck::CONSTRUCTOR_ID
            | types::MsgsStateInfo::CONSTRUCTOR_ID
            | types::MsgsAllInfo::CONSTRUCTOR_ID => {}
            _ => events.push(Event::Update(body.to_vec())),
        }
        Ok(())
    }

    /// Asks the server to send one of its messages again.
    fn ask_resend(&mut self, msg_id: i64) {
        let mut body = Vec::new();
        types::MsgResendReq::CONSTRUCTOR_ID.serialize(&mut body);
        types::MsgResendReq { msg_ids: vec![msg_id] }.serialize(&mut body);
        self.service.push(body);
    }

    /// What the client knows of one of the server's messages, as
    /// `msgs_state_info` reports it.
    fn state_of(&self, msg_id: i64) -> u8 {
        const NOTHING_KNOWN: u8 = 1;
        const NOT_RECEIVED: u8 = 2;
        const NOT_RECEIVED_YET: u8 = 3;
        const RECEIVED: u8 = 4;
        const ACKNOWLEDGED: u8 = 8;
        if self.seen_set.contains(&msg_id) {
            return if self.pending_acks.contains(&msg_id) {
                RECEIVED
            } else {
                RECEIVED | ACKNOWLEDGED
            };
        }
        match (self.seen.iter().min(), self.seen.iter().max()) {
            (Some(lowest), _) if msg_id < *lowest => NOTHING_KNOWN,
            (_, Some(highest)) if msg_id < *highest => NOT_RECEIVED,
            (None, None) => NOTHING_KNOWN,
            _ => NOT_RECEIVED_YET,
        }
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

    /// Answers the oldest sent request whose body is `asked`.
    fn respond_to(&mut self, asked: &[u8], body: &[u8], events: &mut Vec<Event>) {
        let msg_id = self
            .sent
            .iter()
            .filter(|(_, pending)| pending.body == asked)
            .map(|(msg_id, _)| *msg_id)
            .min();
        if let Some(msg_id) = msg_id {
            self.respond(msg_id, Ok(body.to_vec()), events);
        }
    }

    /// Answers the request that was sent as `msg_id`, if there is one. An
    /// answer can come twice, when its acknowledgement was lost.
    fn respond(&mut self, msg_id: i64, result: Result<Vec<u8>, RequestError>, events: &mut Vec<Event>) {
        if let Some(pending) = self.sent.remove(&msg_id) {
            if self.dropping.remove(&pending.request) {
                return;
            }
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

/// A request gzip-packed, if it is long and packing makes it shorter.
fn gzip_if_shorter(body: Vec<u8>) -> Vec<u8> {
    let id = body
        .get(..4)
        .map(|id| u32::from_le_bytes(id.try_into().expect("four bytes")));
    if body.len() <= GZIP_THRESHOLD || id.is_some_and(|id| UNPACKED_REQUESTS.contains(&id)) {
        return body;
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let Ok(packed) = encoder.write_all(&body).and_then(|()| encoder.finish()) else {
        return body;
    };
    let mut wrapped = Vec::with_capacity(packed.len() + 8);
    GZIP_PACKED.serialize(&mut wrapped);
    packed.as_slice().serialize(&mut wrapped);
    if wrapped.len() < body.len() {
        wrapped
    } else {
        body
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
