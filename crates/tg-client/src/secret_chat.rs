//! The end-to-end layer of secret chats, without any I/O: encrypting and
//! decrypting messages, their sequence numbers (and asking for the ones
//! that went missing), the layer that both sides speak, and changing the
//! key every hundred messages or every week, for forward secrecy.
//!
//! [`SecretChats`](crate::SecretChats) drives this over a [`Client`](crate::Client);
//! a [`SecretChat`] is also usable on its own, with the bytes that the
//! server carries.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use tg_crypto::message::{decrypt_from, encrypt_with, Side};
use tg_crypto::{dh, random_array, AuthKey};
use tg_tl::secret::{enums as e2e, types as e2t};
use tg_tl::{Cursor, Deserializable, Identifiable, Serializable};

/// The end-to-end layer that this library speaks.
pub const LAYER: i32 = tg_tl::secret::LAYER;
/// The oldest layer that this library speaks to: the first with MTProto 2.0.
const OLDEST_LAYER: i32 = 73;
/// The key changes after this many messages, either way...
const REKEY_AFTER_MESSAGES: u32 = 100;
/// ...or after this long, in seconds.
const REKEY_AFTER_SECONDS: i64 = 7 * 24 * 60 * 60;
/// The most messages that one resend request may ask for.
const MAX_RESEND: i32 = 1000;
/// The most sent messages kept for resending.
const KEPT_FOR_RESEND: usize = 1000;
/// Random bytes in each message, to make equal messages look different;
/// fewer than 15 from the other side make its message empty.
const RANDOM_BYTES: usize = 31;
const MIN_RANDOM_BYTES: usize = 15;

/// Why a message of a secret chat was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// It is encrypted with a key that this chat doesn't have.
    UnknownKey,
    /// It doesn't decrypt, or its message key doesn't match.
    Decrypt(tg_crypto::message::Error),
    /// Its length or padding is wrong.
    BadLength,
    /// It decrypts, but isn't an end-to-end message.
    Decode(tg_tl::Error),
    /// Its sequence numbers can't be right.
    BadSequence,
    /// The other side's half of a key exchange is unsafe.
    KeyExchange(dh::Error),
    /// The key that the other side computed isn't this side's.
    KeyMismatch,
    /// A saved chat doesn't load.
    BadSave,
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKey => write!(f, "secret chat message under an unknown key"),
            Self::Decrypt(e) => write!(f, "secret chat message: {e}"),
            Self::BadLength => write!(f, "secret chat message has a bad length or padding"),
            Self::Decode(e) => write!(f, "secret chat message: {e}"),
            Self::BadSequence => write!(f, "secret chat message has impossible sequence numbers"),
            Self::KeyExchange(e) => write!(f, "secret chat key exchange: {e}"),
            Self::KeyMismatch => write!(f, "secret chat keys don't match"),
            Self::BadSave => write!(f, "saved secret chat doesn't load"),
        }
    }
}

impl std::error::Error for SecretError {}

impl From<dh::Error> for SecretError {
    fn from(error: dh::Error) -> Self {
        Self::KeyExchange(error)
    }
}

impl From<tg_tl::Error> for SecretError {
    fn from(error: tg_tl::Error) -> Self {
        Self::Decode(error)
    }
}

/// A key of a secret chat, and the fingerprint that names it: the low
/// 64 bits of its SHA-1.
#[derive(Clone, PartialEq, Eq)]
struct Key {
    auth: AuthKey,
    fingerprint: i64,
}

impl Key {
    fn new(bytes: [u8; 256]) -> Self {
        let auth = AuthKey::from_bytes(bytes);
        let fingerprint = i64::from_le_bytes(auth.key_id());
        Self { auth, fingerprint }
    }
}

/// The fingerprint of a shared key, as `messages.acceptEncryption` and the
/// key change send it.
pub fn key_fingerprint(key: &[u8; 256]) -> i64 {
    Key::new(*key).fingerprint
}

/// Where a key change is.
#[derive(Clone, PartialEq, Eq)]
enum Rekey {
    Idle,
    /// This side asked, with this secret.
    Requested {
        exchange_id: i64,
        secret: [u8; 256],
    },
    /// The other side asked, and this side answered with this key.
    Accepted {
        exchange_id: i64,
        key: Key,
    },
}

/// A message to send: `data` goes to `messages.sendEncrypted` (or
/// `sendEncryptedService` when `service`), under `random_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub random_id: i64,
    pub data: Vec<u8>,
    pub service: bool,
}

/// What a message from the other side gave: the messages that are now
/// in order, for the user, and what this side has to send in return.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Opened {
    /// Messages and the actions that the user sees: everything but the
    /// protocol's own (resends, layers, key changes).
    pub messages: Vec<e2e::DecryptedMessage>,
    pub replies: Vec<Outgoing>,
}

/// One secret chat's end-to-end state. Save it with
/// [`to_bytes`](Self::to_bytes) after each change: it holds the key, so
/// keep it as private as the session.
#[derive(Clone, PartialEq)]
pub struct SecretChat {
    pub id: i32,
    pub access_hash: i64,
    /// The other side.
    pub user_id: i64,
    /// Whether this side started the chat.
    pub creator: bool,
    /// Seconds after reading that messages disappear; 0 for never.
    pub ttl: i32,
    his_layer: i32,
    key: Key,
    /// The key before the last change, for messages still on the way.
    old_key: Option<Key>,
    g: i32,
    prime: Vec<u8>,
    /// How many of the other side's messages arrived in order.
    received: i32,
    /// How many messages this side sent.
    sent: i32,
    /// How many of this side's messages the other side has.
    his_received: i32,
    /// Messages that came early, by the other side's count.
    early: BTreeMap<i32, e2t::DecryptedMessageLayer>,
    /// Up to which of the other side's messages a resend was asked for.
    asked_up_to: i32,
    /// This side's messages that the other side may still ask for: the
    /// count before each, its id and its plaintext.
    kept: VecDeque<(i32, i64, Vec<u8>)>,
    rekey: Rekey,
    messages_since_rekey: u32,
    /// When the key last changed, in seconds since 1970.
    rekeyed_at: i64,
}

impl fmt::Debug for SecretChat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Without the keys.
        f.debug_struct("SecretChat")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("creator", &self.creator)
            .field("layer", &self.layer())
            .field("key_fingerprint", &self.key.fingerprint)
            .field("received", &self.received)
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

fn random_i64() -> i64 {
    i64::from_le_bytes(random_array())
}

fn random_id_of(message: &e2e::DecryptedMessage) -> i64 {
    match message {
        e2e::DecryptedMessage::DecryptedMessage8(m) => m.random_id,
        e2e::DecryptedMessage::Service8(m) => m.random_id,
        e2e::DecryptedMessage::DecryptedMessage23(m) => m.random_id,
        e2e::DecryptedMessage::Service(m) => m.random_id,
        e2e::DecryptedMessage::DecryptedMessage46(m) => m.random_id,
        e2e::DecryptedMessage::DecryptedMessage(m) => m.random_id,
    }
}

fn action_of(message: &e2e::DecryptedMessage) -> Option<&e2e::DecryptedMessageAction> {
    match message {
        e2e::DecryptedMessage::Service8(m) => Some(&m.action),
        e2e::DecryptedMessage::Service(m) => Some(&m.action),
        _ => None,
    }
}

fn service(action: e2e::DecryptedMessageAction) -> e2e::DecryptedMessage {
    e2t::DecryptedMessageService {
        random_id: random_i64(),
        action,
    }
    .into()
}

impl SecretChat {
    /// A chat whose key exchange is done: `key` is the shared key, and
    /// `g` and `prime` the parameters that it used, for later key changes.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: i32,
        access_hash: i64,
        user_id: i64,
        creator: bool,
        key: [u8; 256],
        g: i32,
        prime: Vec<u8>,
        now: i64,
    ) -> Self {
        Self {
            id,
            access_hash,
            user_id,
            creator,
            ttl: 0,
            his_layer: OLDEST_LAYER,
            key: Key::new(key),
            old_key: None,
            g,
            prime,
            received: 0,
            sent: 0,
            his_received: 0,
            early: BTreeMap::new(),
            asked_up_to: 0,
            kept: VecDeque::new(),
            rekey: Rekey::Idle,
            messages_since_rekey: 0,
            rekeyed_at: now,
        }
    }

    /// The layer that messages use: the newer of the two sides' that both
    /// speak.
    pub fn layer(&self) -> i32 {
        self.his_layer.clamp(OLDEST_LAYER, LAYER)
    }

    /// The other side's layer, as it last said.
    pub fn his_layer(&self) -> i32 {
        self.his_layer
    }

    pub fn key_fingerprint(&self) -> i64 {
        self.key.fingerprint
    }

    /// The parity of this side's sequence numbers.
    fn x(&self) -> i32 {
        i32::from(!self.creator)
    }

    fn my_side(&self) -> Side {
        if self.creator {
            Side::Client
        } else {
            Side::Server
        }
    }

    fn his_side(&self) -> Side {
        if self.creator {
            Side::Server
        } else {
            Side::Client
        }
    }

    fn encrypt(&self, plaintext: &[u8]) -> Vec<u8> {
        let mut data = Vec::with_capacity(4 + plaintext.len());
        data.extend_from_slice(&(plaintext.len() as u32).to_le_bytes());
        data.extend_from_slice(plaintext);
        encrypt_with(&data, &self.key.auth, self.my_side(), &random_array())
    }

    /// Encrypts a message for the other side, with the next sequence number.
    pub fn seal(&mut self, message: e2e::DecryptedMessage) -> Outgoing {
        let random_id = random_id_of(&message);
        let service = action_of(&message).is_some();
        let index = self.sent;
        self.sent += 1;
        let layer = e2e::DecryptedMessageLayer::from(e2t::DecryptedMessageLayer {
            random_bytes: random_array::<RANDOM_BYTES>().to_vec(),
            layer: self.layer(),
            in_seq_no: self.received * 2 + self.x(),
            out_seq_no: self.sent * 2 - 1 - self.x(),
            message,
        });
        let plaintext = layer.to_bytes();
        let data = self.encrypt(&plaintext);
        self.kept.push_back((index, random_id, plaintext));
        if self.kept.len() > KEPT_FOR_RESEND {
            self.kept.pop_front();
        }
        self.messages_since_rekey += 1;
        Outgoing {
            random_id,
            data,
            service,
        }
    }

    /// Says which layer this side speaks: to send once the chat is ready.
    pub fn notify_layer(&mut self) -> Outgoing {
        self.seal(service(e2t::DecryptedMessageActionNotifyLayer { layer: LAYER }.into()))
    }

    /// Starts a key change when it is due: after a hundred messages, or
    /// a week, under one key.
    pub fn maybe_rekey(&mut self, now: i64) -> Result<Option<Outgoing>, SecretError> {
        let due = self.messages_since_rekey >= REKEY_AFTER_MESSAGES || now - self.rekeyed_at >= REKEY_AFTER_SECONDS;
        if self.rekey != Rekey::Idle || !due {
            return Ok(None);
        }
        self.start_rekey().map(Some)
    }

    /// Asks the other side to change the key.
    pub fn start_rekey(&mut self) -> Result<Outgoing, SecretError> {
        let exchange_id = random_i64();
        let (secret, g_a) = loop {
            let secret = random_array::<256>();
            match dh::public_value(self.g, &self.prime, &secret) {
                Ok(g_a) => break (secret, g_a),
                Err(dh::Error::PublicValueRange) => continue,
                Err(e) => return Err(e.into()),
            }
        };
        self.rekey = Rekey::Requested { exchange_id, secret };
        Ok(self.seal(service(
            e2t::DecryptedMessageActionRequestKey { exchange_id, g_a }.into(),
        )))
    }

    /// Decrypts a message from the other side, and takes in what it says.
    /// `now` is the time, in seconds since 1970, for key changes.
    pub fn open(&mut self, data: &[u8], now: i64) -> Result<Opened, SecretError> {
        let fingerprint = i64::from_le_bytes(data.get(..8).ok_or(SecretError::BadLength)?.try_into().unwrap());
        let key = if fingerprint == self.key.fingerprint {
            &self.key
        } else if let Some(old) = self.old_key.as_ref().filter(|old| old.fingerprint == fingerprint) {
            old
        } else if let Rekey::Accepted { key, .. } = &self.rekey {
            // The other side may switch before its commit arrives.
            if key.fingerprint != fingerprint {
                return Err(SecretError::UnknownKey);
            }
            key
        } else {
            return Err(SecretError::UnknownKey);
        };
        let plaintext = decrypt_from(data, &key.auth, self.his_side()).map_err(SecretError::Decrypt)?;
        let len = u32::from_le_bytes(plaintext[..4].try_into().unwrap()) as usize;
        let padding = plaintext.len().checked_sub(4 + len).ok_or(SecretError::BadLength)?;
        if len % 4 != 0 || !(12..=1024).contains(&padding) {
            return Err(SecretError::BadLength);
        }
        let body = &plaintext[4..4 + len];

        let mut opened = Opened::default();
        let id = u32::from_le_bytes(body.get(..4).ok_or(SecretError::BadLength)?.try_into().unwrap());
        if id == e2t::DecryptedMessageLayer::CONSTRUCTOR_ID {
            let e2e::DecryptedMessageLayer::DecryptedMessageLayer(layer) =
                e2e::DecryptedMessageLayer::from_bytes(body)?;
            self.take_layer(layer, now, &mut opened)?;
        } else {
            // From before layers and sequence numbers.
            let message = e2e::DecryptedMessage::from_bytes(body)?;
            self.take(message, now, &mut opened)?;
        }
        if let Some(rekey) = self.maybe_rekey(now)? {
            opened.replies.push(rekey);
        }
        Ok(opened)
    }

    fn take_layer(
        &mut self,
        mut layer: e2t::DecryptedMessageLayer,
        now: i64,
        opened: &mut Opened,
    ) -> Result<(), SecretError> {
        if layer.layer > self.his_layer {
            self.his_layer = layer.layer;
        }
        if layer.random_bytes.len() < MIN_RANDOM_BYTES {
            // Kept for its sequence numbers, but not to be trusted.
            layer.message = e2t::DecryptedMessageService {
                random_id: random_id_of(&layer.message),
                action: e2e::DecryptedMessageAction::Noop,
            }
            .into();
        }
        let (his_in, his_out) = (layer.in_seq_no, layer.out_seq_no);
        if his_in < 0 || his_out < 0 || his_in % 2 != 1 - self.x() || his_out % 2 != self.x() {
            return Err(SecretError::BadSequence);
        }
        let (his_in, index) = (his_in / 2, his_out / 2);
        if index < self.received {
            // Seen already.
            return Ok(());
        }
        if his_in < self.his_received || his_in > self.sent {
            return Err(SecretError::BadSequence);
        }
        if index > self.received {
            self.early.insert(index, layer);
            let missing_to = *self.early.keys().next().unwrap() - 1;
            if self.asked_up_to < missing_to + 1 {
                self.asked_up_to = missing_to + 1;
                let resend = e2t::DecryptedMessageActionResend {
                    start_seq_no: self.received * 2 + self.x(),
                    end_seq_no: missing_to * 2 + self.x(),
                };
                opened.replies.push(self.seal(service(resend.into())));
            }
            return Ok(());
        }

        self.accept(his_in, layer.message, now, opened)?;
        while let Some(next) = self.early.remove(&self.received) {
            let his_in = next.in_seq_no / 2;
            if his_in < self.his_received || his_in > self.sent {
                return Err(SecretError::BadSequence);
            }
            self.accept(his_in, next.message, now, opened)?;
        }
        Ok(())
    }

    fn accept(
        &mut self,
        his_in: i32,
        message: e2e::DecryptedMessage,
        now: i64,
        opened: &mut Opened,
    ) -> Result<(), SecretError> {
        self.received += 1;
        self.his_received = his_in;
        while self
            .kept
            .front()
            .is_some_and(|(index, _, _)| *index < self.his_received)
        {
            self.kept.pop_front();
        }
        self.messages_since_rekey += 1;
        self.take(message, now, opened)
    }

    fn take(&mut self, message: e2e::DecryptedMessage, now: i64, opened: &mut Opened) -> Result<(), SecretError> {
        let Some(action) = action_of(&message) else {
            opened.messages.push(message);
            return Ok(());
        };
        use e2e::DecryptedMessageAction as A;
        match action.clone() {
            A::NotifyLayer(notify) => {
                self.his_layer = notify.layer;
            }
            A::Resend(resend) => {
                let (from, to) = (resend.start_seq_no / 2, resend.end_seq_no / 2);
                if from <= to && to - from <= MAX_RESEND {
                    for (_, _, plaintext) in self.kept.iter().filter(|(index, ..)| (from..=to).contains(index)) {
                        opened.replies.push(Outgoing {
                            // A new id for the server; the message keeps its own.
                            random_id: random_i64(),
                            data: self.encrypt(plaintext),
                            service: true,
                        });
                    }
                }
            }
            A::RequestKey(request) => self.on_request_key(request, opened)?,
            A::AcceptKey(accept) => self.on_accept_key(accept, now, opened)?,
            A::CommitKey(commit) => self.on_commit_key(commit, now, opened),
            A::AbortKey(abort) => {
                if matches!(self.rekey, Rekey::Requested { exchange_id, .. } | Rekey::Accepted { exchange_id, .. } if exchange_id == abort.exchange_id)
                {
                    self.rekey = Rekey::Idle;
                    self.rekeyed(now);
                }
            }
            A::Noop => {}
            A::SetMessageTTL(set) => {
                self.ttl = set.ttl_seconds.max(0);
                opened.messages.push(message);
            }
            _ => opened.messages.push(message),
        }
        Ok(())
    }

    fn rekeyed(&mut self, now: i64) {
        self.messages_since_rekey = 0;
        self.rekeyed_at = now;
    }

    fn on_request_key(
        &mut self,
        request: e2t::DecryptedMessageActionRequestKey,
        opened: &mut Opened,
    ) -> Result<(), SecretError> {
        match self.rekey {
            Rekey::Requested { exchange_id, .. } if exchange_id > request.exchange_id => return Ok(()),
            Rekey::Requested { exchange_id, .. } if exchange_id == request.exchange_id => {
                self.rekey = Rekey::Idle;
                return Ok(());
            }
            // Theirs wins: this side's request is dropped.
            Rekey::Requested { .. } | Rekey::Idle => {}
            Rekey::Accepted { .. } => return Ok(()),
        }
        if dh::check_public_bytes(&request.g_a, &self.prime).is_err() {
            // Unsafe: refused, and the key stays.
            let abort = e2t::DecryptedMessageActionAbortKey {
                exchange_id: request.exchange_id,
            };
            opened.replies.push(self.seal(service(abort.into())));
            return Ok(());
        }
        let exchange = loop {
            match dh::exchange(self.g, &self.prime, &request.g_a, &random_array()) {
                // This side's public value is out of range: pick again.
                Err(dh::Error::PublicValueRange) => continue,
                other => break other?,
            }
        };
        let key = Key::new(exchange.key);
        let accept = e2t::DecryptedMessageActionAcceptKey {
            exchange_id: request.exchange_id,
            g_b: exchange.g_b,
            key_fingerprint: key.fingerprint,
        };
        self.rekey = Rekey::Accepted {
            exchange_id: request.exchange_id,
            key,
        };
        opened.replies.push(self.seal(service(accept.into())));
        Ok(())
    }

    fn on_accept_key(
        &mut self,
        accept: e2t::DecryptedMessageActionAcceptKey,
        now: i64,
        opened: &mut Opened,
    ) -> Result<(), SecretError> {
        let Rekey::Requested { exchange_id, secret } = self.rekey.clone() else {
            return Ok(());
        };
        if exchange_id != accept.exchange_id {
            return Ok(());
        }
        // An unsafe answer, or one for another key, ends the change; the
        // key stays.
        let key = match dh::exchange(self.g, &self.prime, &accept.g_b, &secret) {
            Ok(exchange) => Key::new(exchange.key),
            Err(_) => {
                self.abort(exchange_id, now, opened);
                return Ok(());
            }
        };
        if key.fingerprint != accept.key_fingerprint {
            self.abort(exchange_id, now, opened);
            return Ok(());
        }
        // The commit goes under the old key; what follows, under the new.
        let commit = e2t::DecryptedMessageActionCommitKey {
            exchange_id,
            key_fingerprint: key.fingerprint,
        };
        opened.replies.push(self.seal(service(commit.into())));
        self.old_key = Some(std::mem::replace(&mut self.key, key));
        self.rekey = Rekey::Idle;
        self.rekeyed(now);
        Ok(())
    }

    fn on_commit_key(&mut self, commit: e2t::DecryptedMessageActionCommitKey, now: i64, opened: &mut Opened) {
        let Rekey::Accepted { exchange_id, key } = self.rekey.clone() else {
            return;
        };
        if exchange_id != commit.exchange_id {
            return;
        }
        if key.fingerprint != commit.key_fingerprint {
            self.abort(exchange_id, now, opened);
            return;
        }
        self.old_key = Some(std::mem::replace(&mut self.key, key));
        self.rekey = Rekey::Idle;
        self.rekeyed(now);
        // So that the other side sees the new key in use.
        opened
            .replies
            .push(self.seal(service(e2e::DecryptedMessageAction::Noop)));
    }

    fn abort(&mut self, exchange_id: i64, now: i64, opened: &mut Opened) {
        self.rekey = Rekey::Idle;
        self.rekeyed(now);
        opened
            .replies
            .push(self.seal(service(e2t::DecryptedMessageActionAbortKey { exchange_id }.into())));
    }

    /// The chat as bytes, to save and load again with
    /// [`from_bytes`](Self::from_bytes).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        // The format's version.
        out.push(1);
        self.id.serialize(&mut out);
        self.access_hash.serialize(&mut out);
        self.user_id.serialize(&mut out);
        self.creator.serialize(&mut out);
        self.ttl.serialize(&mut out);
        self.his_layer.serialize(&mut out);
        self.key.auth.to_bytes().to_vec().serialize(&mut out);
        match &self.old_key {
            Some(old) => old.auth.to_bytes().to_vec().serialize(&mut out),
            None => Vec::<u8>::new().serialize(&mut out),
        }
        self.g.serialize(&mut out);
        self.prime.serialize(&mut out);
        self.received.serialize(&mut out);
        self.sent.serialize(&mut out);
        self.his_received.serialize(&mut out);
        self.asked_up_to.serialize(&mut out);
        (self.messages_since_rekey as i32).serialize(&mut out);
        self.rekeyed_at.serialize(&mut out);
        match &self.rekey {
            Rekey::Idle => 0i32.serialize(&mut out),
            Rekey::Requested { exchange_id, secret } => {
                1i32.serialize(&mut out);
                exchange_id.serialize(&mut out);
                secret.to_vec().serialize(&mut out);
            }
            Rekey::Accepted { exchange_id, key } => {
                2i32.serialize(&mut out);
                exchange_id.serialize(&mut out);
                key.auth.to_bytes().to_vec().serialize(&mut out);
            }
        }
        (self.kept.len() as i32).serialize(&mut out);
        for (index, random_id, plaintext) in &self.kept {
            index.serialize(&mut out);
            random_id.serialize(&mut out);
            plaintext.serialize(&mut out);
        }
        (self.early.len() as i32).serialize(&mut out);
        for layer in self.early.values() {
            e2e::DecryptedMessageLayer::from(layer.clone())
                .to_bytes()
                .serialize(&mut out);
        }
        out
    }

    /// Loads a chat that [`to_bytes`](Self::to_bytes) saved.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SecretError> {
        Self::read(&mut Cursor::new(bytes)).map_err(|_| SecretError::BadSave)
    }

    fn read(cur: &mut Cursor<'_>) -> Result<Self, SecretError> {
        let key = |cur: &mut Cursor<'_>| -> Result<Option<Key>, SecretError> {
            let bytes = Vec::<u8>::deserialize(cur)?;
            match bytes.len() {
                0 => Ok(None),
                256 => Ok(Some(Key::new(bytes.try_into().unwrap()))),
                _ => Err(SecretError::BadSave),
            }
        };
        if cur.read(1)? != [1] {
            return Err(SecretError::BadSave);
        }
        let mut chat = Self::new(
            i32::deserialize(cur)?,
            i64::deserialize(cur)?,
            i64::deserialize(cur)?,
            bool::deserialize(cur)?,
            [0; 256],
            0,
            Vec::new(),
            0,
        );
        chat.ttl = i32::deserialize(cur)?;
        chat.his_layer = i32::deserialize(cur)?;
        chat.key = key(cur)?.ok_or(SecretError::BadSave)?;
        chat.old_key = key(cur)?;
        chat.g = i32::deserialize(cur)?;
        chat.prime = Vec::<u8>::deserialize(cur)?;
        chat.received = i32::deserialize(cur)?;
        chat.sent = i32::deserialize(cur)?;
        chat.his_received = i32::deserialize(cur)?;
        chat.asked_up_to = i32::deserialize(cur)?;
        chat.messages_since_rekey = i32::deserialize(cur)? as u32;
        chat.rekeyed_at = i64::deserialize(cur)?;
        chat.rekey = match i32::deserialize(cur)? {
            0 => Rekey::Idle,
            1 => Rekey::Requested {
                exchange_id: i64::deserialize(cur)?,
                secret: Vec::<u8>::deserialize(cur)?
                    .try_into()
                    .map_err(|_| SecretError::BadSave)?,
            },
            2 => Rekey::Accepted {
                exchange_id: i64::deserialize(cur)?,
                key: key(cur)?.ok_or(SecretError::BadSave)?,
            },
            _ => return Err(SecretError::BadSave),
        };
        for _ in 0..i32::deserialize(cur)? {
            chat.kept.push_back((
                i32::deserialize(cur)?,
                i64::deserialize(cur)?,
                Vec::<u8>::deserialize(cur)?,
            ));
        }
        for _ in 0..i32::deserialize(cur)? {
            let e2e::DecryptedMessageLayer::DecryptedMessageLayer(layer) =
                e2e::DecryptedMessageLayer::from_bytes(&Vec::<u8>::deserialize(cur)?)?;
            chat.early.insert(layer.out_seq_no / 2, layer);
        }
        Ok(chat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEEK: i64 = 7 * 24 * 60 * 60;

    fn prime() -> Vec<u8> {
        let text = include_str!("../../tg-crypto/testdata/dh_test_prime.hex").trim();
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    /// The creator and the other side, with one key.
    fn pair() -> (SecretChat, SecretChat) {
        let key = random_array::<256>();
        (
            SecretChat::new(1, 2, 20, true, key, 3, prime(), 0),
            SecretChat::new(1, 2, 10, false, key, 3, prime(), 0),
        )
    }

    fn text(text: &str) -> e2e::DecryptedMessage {
        e2t::DecryptedMessage {
            silent: false,
            random_id: random_i64(),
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

    fn texts(opened: &Opened) -> Vec<&str> {
        opened
            .messages
            .iter()
            .map(|message| match message {
                e2e::DecryptedMessage::DecryptedMessage(m) => m.message.as_str(),
                other => panic!("not a text: {other:?}"),
            })
            .collect()
    }

    fn action(outgoing: &Outgoing, to: &SecretChat) -> e2e::DecryptedMessageAction {
        // Decrypt a copy, so that `to` doesn't move on.
        let mut copy = to.clone();
        let key = &copy.key.auth;
        let plaintext = decrypt_from(&outgoing.data, key, copy.his_side()).unwrap();
        let len = u32::from_le_bytes(plaintext[..4].try_into().unwrap()) as usize;
        let e2e::DecryptedMessageLayer::DecryptedMessageLayer(layer) =
            e2e::DecryptedMessageLayer::from_bytes(&plaintext[4..4 + len]).unwrap();
        copy.received = 0;
        action_of(&layer.message).unwrap().clone()
    }

    #[test]
    fn messages_go_both_ways() {
        let (mut a, mut b) = pair();
        let hi = a.seal(text("hi"));
        assert!(!hi.service);
        assert_eq!(&hi.data[..8], &a.key_fingerprint().to_le_bytes());
        let opened = b.open(&hi.data, 1).unwrap();
        assert_eq!(texts(&opened), ["hi"]);
        assert!(opened.replies.is_empty());
        // Seen already: dropped.
        assert!(b.open(&hi.data, 1).unwrap().messages.is_empty());

        let back = b.seal(text("hello"));
        assert_eq!(texts(&a.open(&back.data, 1).unwrap()), ["hello"]);
        // The creator's own message doesn't decrypt as the other side's.
        assert_eq!(
            a.clone().open(&a.clone().seal(text("x")).data, 1),
            Err(SecretError::Decrypt(tg_crypto::message::Error::MessageKeyMismatch))
        );

        let mut tampered = a.seal(text("x")).data;
        *tampered.last_mut().unwrap() ^= 1;
        assert!(matches!(b.open(&tampered, 1), Err(SecretError::Decrypt(_))));
        let mut other_key = a.seal(text("x")).data;
        other_key[0] ^= 1;
        assert_eq!(b.open(&other_key, 1), Err(SecretError::UnknownKey));
        assert_eq!(b.open(&[1, 2, 3], 1), Err(SecretError::BadLength));
    }

    #[test]
    fn sequence_numbers_have_each_side_parity() {
        let (mut a, mut b) = pair();
        for (chat, x) in [(&mut a, 0), (&mut b, 1)] {
            let sealed = chat.seal(text("x"));
            let plaintext = decrypt_from(&sealed.data, &chat.key.auth, chat.my_side()).unwrap();
            let e2e::DecryptedMessageLayer::DecryptedMessageLayer(layer) =
                e2e::DecryptedMessageLayer::from_bytes(&plaintext[4..]).unwrap();
            assert_eq!((layer.in_seq_no, layer.out_seq_no), (x, 1 - x));
            assert_eq!((layer.layer, layer.random_bytes.len()), (OLDEST_LAYER, RANDOM_BYTES));
        }
    }

    #[test]
    fn missing_messages_are_asked_for_again() {
        let (mut a, mut b) = pair();
        let first = a.seal(text("one"));
        let _lost = a.seal(text("two"));
        let third = a.seal(text("three"));

        let opened = b.open(&third.data, 1).unwrap();
        assert!(opened.messages.is_empty());
        let [resend] = &opened.replies[..] else {
            panic!("no resend request")
        };
        let e2e::DecryptedMessageAction::Resend(asked) = action(resend, &a) else {
            panic!("not a resend")
        };
        assert_eq!((asked.start_seq_no, asked.end_seq_no), (1, 3));
        // Asked once, not again for the same gap.
        assert!(b.open(&third.data, 1).unwrap().replies.is_empty());

        let resent = a.open(&resend.data, 1).unwrap().replies;
        assert_eq!(resent.len(), 2);
        assert_eq!(texts(&b.open(&resent[0].data, 1).unwrap()), ["one"]);
        assert_eq!(texts(&b.open(&resent[1].data, 1).unwrap()), ["two", "three"]);
        assert!(b.open(&first.data, 1).unwrap().messages.is_empty());
        assert!(b.early.is_empty());

        // What the other side has is no longer kept.
        let ack = b.seal(text("got them"));
        a.open(&ack.data, 1).unwrap();
        assert!(a.kept.is_empty());
    }

    #[test]
    fn layers_are_agreed() {
        let (mut a, mut b) = pair();
        assert_eq!(a.layer(), OLDEST_LAYER);
        let notify = b.notify_layer();
        assert!(notify.service);
        let opened = a.open(&notify.data, 1).unwrap();
        assert!(opened.messages.is_empty());
        assert_eq!((a.his_layer(), a.layer()), (LAYER, LAYER));
        a.his_layer = LAYER + 5;
        assert_eq!(a.layer(), LAYER);
    }

    #[test]
    fn keys_change() {
        let (mut a, mut b) = pair();
        let old = a.key_fingerprint();
        let request = a.start_rekey().unwrap();
        let accept = b.open(&request.data, 10).unwrap().replies;
        assert_eq!(accept.len(), 1);
        assert!(matches!(
            action(&accept[0], &a),
            e2e::DecryptedMessageAction::AcceptKey(_)
        ));
        // The other side's key changes only with the commit.
        assert_eq!(b.key_fingerprint(), old);

        let commit = a.open(&accept[0].data, 10).unwrap().replies;
        assert_eq!(commit.len(), 1);
        assert_ne!(a.key_fingerprint(), old);
        // Sent under the old key before the commit arrived: still read.
        let late = b.seal(text("late"));
        assert_eq!(&late.data[..8], &old.to_le_bytes());
        assert_eq!(texts(&a.open(&late.data, 10).unwrap()), ["late"]);
        // The commit is still under the old key.
        assert_eq!(&commit[0].data[..8], &old.to_le_bytes());
        let noop = b.open(&commit[0].data, 10).unwrap().replies;
        assert_eq!(b.key_fingerprint(), a.key_fingerprint());
        assert_eq!(&noop[0].data[..8], &b.key_fingerprint().to_le_bytes());
        assert!(a.open(&noop[0].data, 10).unwrap().messages.is_empty());

        let after = a.seal(text("after"));
        assert_eq!(texts(&b.open(&after.data, 10).unwrap()), ["after"]);
        assert_eq!((a.rekeyed_at, b.rekeyed_at), (10, 10));
    }

    #[test]
    fn requests_that_cross_keep_the_larger_id() {
        let (mut a, mut b) = pair();
        let from_a = a.start_rekey().unwrap();
        let from_b = b.start_rekey().unwrap();
        let (Rekey::Requested { exchange_id: id_a, .. }, Rekey::Requested { exchange_id: id_b, .. }) =
            (a.rekey.clone(), b.rekey.clone())
        else {
            unreachable!()
        };
        let to_b = b.open(&from_a.data, 1).unwrap().replies;
        let to_a = a.open(&from_b.data, 1).unwrap().replies;
        // Only the side with the smaller id answers the other's.
        assert_eq!(
            (to_b.len(), to_a.len()),
            (usize::from(id_b < id_a), usize::from(id_a < id_b))
        );
    }

    #[test]
    fn keys_change_when_due() {
        let (mut a, _) = pair();
        assert_eq!(a.maybe_rekey(WEEK - 1).unwrap(), None);
        assert!(a.maybe_rekey(WEEK).unwrap().is_some());
        // Not twice.
        assert_eq!(a.maybe_rekey(WEEK).unwrap(), None);

        let (mut a, _) = pair();
        for _ in 0..REKEY_AFTER_MESSAGES - 1 {
            a.seal(text("x"));
        }
        assert_eq!(a.maybe_rekey(1).unwrap(), None);
        a.seal(text("x"));
        assert!(a.maybe_rekey(1).unwrap().is_some());
    }

    #[test]
    fn a_bad_accept_aborts() {
        let (mut a, mut b) = pair();
        let request = a.start_rekey().unwrap();
        let accept = b.open(&request.data, 1).unwrap().replies.remove(0);
        // Another side's answer, with a fingerprint that isn't of the key.
        let (_, mut c) = pair();
        c.key = a.key.clone();
        let e2e::DecryptedMessageAction::AcceptKey(mut forged) = action(&accept, &a) else {
            unreachable!()
        };
        forged.key_fingerprint ^= 1;
        let forged_id = forged.exchange_id;
        let forged = c.seal(service(forged.into()));
        let mut copy = a.clone();
        let replies = copy.open(&forged.data, 1).unwrap().replies;
        assert!(
            matches!(action(&replies[0], &b), e2e::DecryptedMessageAction::AbortKey(abort) if abort.exchange_id == forged_id)
        );
        assert!(copy.rekey == Rekey::Idle);
        assert_eq!(copy.key_fingerprint(), a.key_fingerprint());
    }

    #[test]
    fn an_unsafe_request_is_refused() {
        let (mut a, mut b) = pair();
        let request = e2t::DecryptedMessageActionRequestKey {
            exchange_id: 5,
            g_a: vec![1],
        };
        let sealed = a.seal(service(request.into()));
        let replies = b.open(&sealed.data, 1).unwrap().replies;
        assert!(
            matches!(action(&replies[0], &a), e2e::DecryptedMessageAction::AbortKey(abort) if abort.exchange_id == 5)
        );
        assert!(b.rekey == Rekey::Idle);
        a.open(&replies[0].data, 1).unwrap();
        // An abort ends this side's own request.
        a.start_rekey().unwrap();
        let Rekey::Requested { exchange_id, .. } = a.rekey else {
            unreachable!()
        };
        let abort = b.seal(service(e2t::DecryptedMessageActionAbortKey { exchange_id }.into()));
        a.open(&abort.data, 3).unwrap();
        assert!(a.rekey == Rekey::Idle);
        assert_eq!(a.rekeyed_at, 3);
    }

    #[test]
    fn ttl_and_other_actions_reach_the_user() {
        let (mut a, mut b) = pair();
        let ttl = a.seal(service(
            e2t::DecryptedMessageActionSetMessageTTL { ttl_seconds: 15 }.into(),
        ));
        let typing = a.seal(service(
            e2t::DecryptedMessageActionTyping {
                action: e2e::SendMessageAction::SendMessageTypingAction,
            }
            .into(),
        ));
        assert_eq!(b.open(&ttl.data, 1).unwrap().messages.len(), 1);
        assert_eq!(b.ttl, 15);
        assert_eq!(b.open(&typing.data, 1).unwrap().messages.len(), 1);
    }

    #[test]
    fn a_newer_layer_counts_without_a_notice() {
        let (mut a, mut b) = pair();
        b.his_layer = LAYER;
        let sealed = b.seal(text("new"));
        a.open(&sealed.data, 1).unwrap();
        assert_eq!(a.his_layer(), LAYER);
    }

    #[test]
    fn too_few_random_bytes_empty_a_message() {
        let (mut a, mut b) = pair();
        a.sent += 1;
        let layer = e2e::DecryptedMessageLayer::from(e2t::DecryptedMessageLayer {
            random_bytes: vec![0; MIN_RANDOM_BYTES - 1],
            layer: LAYER,
            in_seq_no: 0,
            out_seq_no: 1,
            message: text("not trusted"),
        });
        let data = a.encrypt(&layer.to_bytes());
        let opened = b.open(&data, 1).unwrap();
        assert!(opened.messages.is_empty());
        // Its number still counts.
        assert_eq!(b.received, 1);
        assert_eq!(texts(&b.open(&a.seal(text("next")).data, 1).unwrap()), ["next"]);
    }

    #[test]
    fn resend_requests_out_of_bounds_are_ignored() {
        let (mut a, mut b) = pair();
        a.seal(text("one"));
        for (start, end) in [(2, 0), (0, (MAX_RESEND + 1) * 2)] {
            let resend = e2t::DecryptedMessageActionResend {
                start_seq_no: start,
                end_seq_no: end,
            };
            let asked = b.seal(service(resend.into()));
            assert!(a.open(&asked.data, 1).unwrap().replies.is_empty(), "{start}..{end}");
        }
        let resend = e2t::DecryptedMessageActionResend {
            start_seq_no: 0,
            end_seq_no: MAX_RESEND * 2,
        };
        let asked = b.seal(service(resend.into()));
        assert_eq!(a.open(&asked.data, 1).unwrap().replies.len(), 1);
    }

    #[test]
    fn a_bad_commit_aborts() {
        let (mut a, mut b) = pair();
        let request = a.start_rekey().unwrap();
        b.open(&request.data, 1).unwrap();
        let Rekey::Accepted { exchange_id, .. } = b.rekey.clone() else {
            unreachable!()
        };
        let forged = e2t::DecryptedMessageActionCommitKey {
            exchange_id,
            key_fingerprint: 5,
        };
        let forged = a.seal(service(forged.into()));
        let old = b.key_fingerprint();
        let replies = b.open(&forged.data, 1).unwrap().replies;
        assert!(matches!(
            action(&replies[0], &a),
            e2e::DecryptedMessageAction::AbortKey(_)
        ));
        assert_eq!(b.key_fingerprint(), old);
        assert!(b.rekey == Rekey::Idle);
    }

    /// A message from `from` with these sequence numbers and padding.
    fn crafted(from: &SecretChat, in_seq_no: i32, out_seq_no: i32, extra_padding: usize, len_off: u32) -> Vec<u8> {
        let layer = e2e::DecryptedMessageLayer::from(e2t::DecryptedMessageLayer {
            random_bytes: vec![0; RANDOM_BYTES],
            layer: LAYER,
            in_seq_no,
            out_seq_no,
            message: text("crafted"),
        });
        let body = layer.to_bytes();
        let mut plaintext = ((body.len() as u32) + len_off).to_le_bytes().to_vec();
        plaintext.extend_from_slice(&body);
        plaintext.extend(std::iter::repeat(0).take(extra_padding));
        encrypt_with(&plaintext, &from.key.auth, from.my_side(), &random_array())
    }

    #[test]
    fn impossible_sequence_numbers_are_refused() {
        let (mut a, b) = pair();
        // b says it has five of a's messages, but a sent none.
        assert_eq!(a.open(&crafted(&b, 11, 0, 0, 0), 1), Err(SecretError::BadSequence));
        // The wrong parity.
        assert_eq!(a.open(&crafted(&b, 0, 0, 0, 0), 1), Err(SecretError::BadSequence));
        assert_eq!(a.open(&crafted(&b, 1, 1, 0, 0), 1), Err(SecretError::BadSequence));
        assert_eq!(texts(&a.open(&crafted(&b, 1, 0, 0, 0), 1).unwrap()), ["crafted"]);

        // Fewer of a's messages than before.
        let (mut a, b) = pair();
        a.seal(text("one"));
        a.open(&crafted(&b, 3, 0, 0, 0), 1).unwrap();
        assert_eq!(a.open(&crafted(&b, 1, 2, 0, 0), 1), Err(SecretError::BadSequence));
    }

    #[test]
    fn bad_lengths_and_padding_are_refused() {
        let (mut a, b) = pair();
        // More than 1024 bytes of padding.
        assert_eq!(a.open(&crafted(&b, 1, 0, 1024, 0), 1), Err(SecretError::BadLength));
        // A length that isn't of whole words, or is past the end.
        assert_eq!(a.open(&crafted(&b, 1, 0, 0, 2), 1), Err(SecretError::BadLength));
        assert_eq!(a.open(&crafted(&b, 1, 0, 0, 4096), 1), Err(SecretError::BadLength));
        assert_eq!(texts(&a.open(&crafted(&b, 1, 0, 990, 0), 1).unwrap()), ["crafted"]);
    }

    #[test]
    fn received_messages_count_toward_a_key_change() {
        let (mut a, mut b) = pair();
        for i in 1..=REKEY_AFTER_MESSAGES {
            let replies = a.open(&b.seal(text("x")).data, 1).unwrap().replies;
            assert_eq!(replies.len(), usize::from(i == REKEY_AFTER_MESSAGES), "{i}");
        }
    }

    #[test]
    fn saves_and_loads() {
        let (mut a, mut b) = pair();
        a.seal(text("one"));
        let two = a.seal(text("two"));
        b.open(&two.data, 1).unwrap();
        b.start_rekey().unwrap();
        b.ttl = 30;
        for chat in [&a, &b] {
            let loaded = SecretChat::from_bytes(&chat.to_bytes()).unwrap();
            assert_eq!(&loaded, chat);
        }
        assert_eq!(SecretChat::from_bytes(&b.to_bytes()[..40]), Err(SecretError::BadSave));
        assert_eq!(SecretChat::from_bytes(&[2]), Err(SecretError::BadSave));
        // No key in the debug output.
        assert!(!format!("{a:?}").contains("auth"));
    }
}
