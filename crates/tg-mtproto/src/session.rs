//! Encrypted messages under an authorization key.
//!
//! The plaintext of a message is
//! `salt (8) + session_id (8) + msg_id (8) + seq_no (4) + length (4) + body`,
//! followed by padding. This module builds and checks that envelope. What the
//! body means (containers, acknowledgements, RPC results) is the layer above.

use std::fmt;

use tg_crypto::{message, random_array, AuthKey};

use crate::MsgIdGenerator;

/// Why an incoming message was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The message could not be decrypted.
    Crypto(message::Error),
    /// The plaintext is shorter than its header.
    TooShort(usize),
    /// The message belongs to another session.
    SessionMismatch,
    /// The message id is even, as only a client's are.
    BadMsgId(i64),
    /// The body's length is not a multiple of four, or doesn't fit.
    BadLength { declared: usize, available: usize },
    /// The padding is not between 12 and 1024 bytes.
    BadPadding(usize),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Crypto(e) => write!(f, "{e}"),
            Self::TooShort(len) => write!(f, "decrypted message is only {len} bytes long"),
            Self::SessionMismatch => write!(f, "message belongs to another session"),
            Self::BadMsgId(id) => write!(f, "server message has a bad id {id}"),
            Self::BadLength { declared, available } => {
                write!(f, "message declares {declared} bytes, but has {available}")
            }
            Self::BadPadding(len) => write!(f, "message has {len} bytes of padding"),
        }
    }
}

impl std::error::Error for Error {}

impl From<message::Error> for Error {
    fn from(error: message::Error) -> Self {
        Self::Crypto(error)
    }
}

/// A decrypted message from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// The salt that the server used.
    pub salt: i64,
    pub msg_id: i64,
    pub seq_no: i32,
    pub body: Vec<u8>,
}

const HEADER: usize = 32;

/// One session under an authorization key.
#[derive(Debug, Clone)]
pub struct Session {
    auth_key: AuthKey,
    salt: i64,
    session_id: i64,
    msg_ids: MsgIdGenerator,
    /// The number of content-related messages sent so far.
    sent: i32,
}

impl Session {
    /// A new session, with a random id.
    pub fn new(auth_key: AuthKey, salt: i64, time_offset: i32) -> Self {
        Self::with_session_id(auth_key, salt, time_offset, i64::from_le_bytes(random_array()))
    }

    /// A session with a given id.
    pub fn with_session_id(auth_key: AuthKey, salt: i64, time_offset: i32, session_id: i64) -> Self {
        Self {
            auth_key,
            salt,
            session_id,
            msg_ids: MsgIdGenerator::new(time_offset),
            sent: 0,
        }
    }

    pub fn auth_key(&self) -> &AuthKey {
        &self.auth_key
    }

    pub fn salt(&self) -> i64 {
        self.salt
    }

    /// Replaces the salt, after the server said that the old one expired.
    pub fn set_salt(&mut self, salt: i64) {
        self.salt = salt;
    }

    pub fn session_id(&self) -> i64 {
        self.session_id
    }

    pub fn msg_ids(&mut self) -> &mut MsgIdGenerator {
        &mut self.msg_ids
    }

    /// The next sequence number. A content-related message (one that needs an
    /// acknowledgement) gets an odd number and advances the count.
    pub fn next_seq_no(&mut self, content_related: bool) -> i32 {
        if content_related {
            let seq_no = self.sent * 2 + 1;
            self.sent += 1;
            seq_no
        } else {
            self.sent * 2
        }
    }

    /// Encrypts `body` as a new message. Returns its id, which the response
    /// will name, and the bytes to send.
    ///
    /// # Panics
    ///
    /// If the body's length is not a multiple of four.
    pub fn encrypt(&mut self, body: &[u8], content_related: bool) -> (i64, Vec<u8>) {
        let msg_id = self.msg_ids.generate();
        let seq_no = self.next_seq_no(content_related);
        (msg_id, self.encrypt_as(msg_id, seq_no, body))
    }

    /// Encrypts `body` with a given id and sequence number.
    pub fn encrypt_as(&self, msg_id: i64, seq_no: i32, body: &[u8]) -> Vec<u8> {
        assert_eq!(body.len() % 4, 0, "a message body is a whole number of words");
        let mut plaintext = Vec::with_capacity(HEADER + body.len());
        plaintext.extend_from_slice(&self.salt.to_le_bytes());
        plaintext.extend_from_slice(&self.session_id.to_le_bytes());
        plaintext.extend_from_slice(&msg_id.to_le_bytes());
        plaintext.extend_from_slice(&seq_no.to_le_bytes());
        plaintext.extend_from_slice(&(body.len() as u32).to_le_bytes());
        plaintext.extend_from_slice(body);
        message::encrypt(&plaintext, &self.auth_key)
    }

    /// Decrypts a message from the server and checks its envelope.
    pub fn decrypt(&self, message: &[u8]) -> Result<Incoming, Error> {
        self.open(message::decrypt(message, &self.auth_key)?)
    }

    fn open(&self, plaintext: Vec<u8>) -> Result<Incoming, Error> {
        if plaintext.len() < HEADER {
            return Err(Error::TooShort(plaintext.len()));
        }
        let salt = i64::from_le_bytes(plaintext[..8].try_into().unwrap());
        let session_id = i64::from_le_bytes(plaintext[8..16].try_into().unwrap());
        let msg_id = i64::from_le_bytes(plaintext[16..24].try_into().unwrap());
        let seq_no = i32::from_le_bytes(plaintext[24..28].try_into().unwrap());
        let declared = u32::from_le_bytes(plaintext[28..32].try_into().unwrap()) as usize;

        if session_id != self.session_id {
            return Err(Error::SessionMismatch);
        }
        if msg_id % 2 == 0 {
            return Err(Error::BadMsgId(msg_id));
        }
        let available = plaintext.len() - HEADER;
        if declared % 4 != 0 || declared > available {
            return Err(Error::BadLength { declared, available });
        }
        // The length is inside the encryption, so the padding has to be
        // checked, or an attacker could cut a message short.
        let padding = available - declared;
        if !(12..=1024).contains(&padding) {
            return Err(Error::BadPadding(padding));
        }

        let mut body = plaintext;
        body.truncate(HEADER + declared);
        body.drain(..HEADER);
        Ok(Incoming {
            salt,
            msg_id,
            seq_no,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_crypto::message::{encrypt_with, Side};

    fn session() -> Session {
        // The key's bytes differ, since the two directions use different parts of it.
        Session::with_session_id(
            AuthKey::from_bytes(core::array::from_fn(|i| (i * 13 + 5) as u8)),
            111,
            0,
            222,
        )
    }

    fn server_message(session: &Session, session_id: i64, msg_id: i64, body: &[u8], declared: u32) -> Vec<u8> {
        let mut plaintext = Vec::new();
        plaintext.extend_from_slice(&333i64.to_le_bytes());
        plaintext.extend_from_slice(&session_id.to_le_bytes());
        plaintext.extend_from_slice(&msg_id.to_le_bytes());
        plaintext.extend_from_slice(&5i32.to_le_bytes());
        plaintext.extend_from_slice(&declared.to_le_bytes());
        plaintext.extend_from_slice(body);
        encrypt_with(&plaintext, session.auth_key(), Side::Server, &[0; 32])
    }

    #[test]
    fn sequence_numbers() {
        let mut session = session();
        assert_eq!(session.next_seq_no(false), 0);
        assert_eq!(session.next_seq_no(true), 1);
        assert_eq!(session.next_seq_no(true), 3);
        assert_eq!(session.next_seq_no(false), 4);
        assert_eq!(session.next_seq_no(true), 5);
    }

    #[test]
    fn outgoing_messages_have_the_envelope() {
        let mut session = session();
        let (msg_id, wire) = session.encrypt(&[1, 2, 3, 4], true);
        assert_eq!(msg_id % 4, 0);

        let plaintext = tg_crypto::message::decrypt_from(&wire, session.auth_key(), Side::Client).unwrap();
        assert_eq!(&plaintext[..8], 111i64.to_le_bytes());
        assert_eq!(&plaintext[8..16], 222i64.to_le_bytes());
        assert_eq!(&plaintext[16..24], msg_id.to_le_bytes());
        assert_eq!(&plaintext[24..28], 1i32.to_le_bytes());
        assert_eq!(&plaintext[28..32], 4u32.to_le_bytes());
        assert_eq!(&plaintext[32..36], [1, 2, 3, 4]);
    }

    #[test]
    fn incoming_messages_are_opened() {
        let session = session();
        let wire = server_message(&session, 222, 0x6000_0000_0000_0001, &[9, 8, 7, 6], 4);
        let incoming = session.decrypt(&wire).unwrap();
        assert_eq!(incoming.salt, 333);
        assert_eq!(incoming.msg_id, 0x6000_0000_0000_0001);
        assert_eq!(incoming.seq_no, 5);
        assert_eq!(incoming.body, [9, 8, 7, 6]);
    }

    #[test]
    fn bad_envelopes_are_refused() {
        let session = session();
        let odd = 0x6000_0000_0000_0001;

        let wire = server_message(&session, 999, odd, &[0; 4], 4);
        assert_eq!(session.decrypt(&wire), Err(Error::SessionMismatch));

        let wire = server_message(&session, 222, odd + 1, &[0; 4], 4);
        assert_eq!(session.decrypt(&wire), Err(Error::BadMsgId(odd + 1)));

        let wire = server_message(&session, 222, odd, &[0; 4], 400);
        assert!(matches!(
            session.decrypt(&wire),
            Err(Error::BadLength { declared: 400, .. })
        ));

        let wire = server_message(&session, 222, odd, &[0; 4], 3);
        assert!(matches!(
            session.decrypt(&wire),
            Err(Error::BadLength { declared: 3, .. })
        ));

        // A length that leaves more than the padding that a sender adds.
        let wire = server_message(&session, 222, odd, &[0; 2048], 4);
        assert!(matches!(session.decrypt(&wire), Err(Error::BadPadding(_))));

        // A client's own message, replayed back at it.
        let mut own = self::session();
        let (_, wire) = own.encrypt(&[0; 4], true);
        assert_eq!(
            session.decrypt(&wire),
            Err(Error::Crypto(message::Error::MessageKeyMismatch))
        );
    }
}
