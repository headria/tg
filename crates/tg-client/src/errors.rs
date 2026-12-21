//! What can go wrong while connecting or running a request.

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use tg_mtproto::{authentication, mtp, plain, transport};

/// An error that the server returned in place of a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    /// An HTTP-like code: 303, 400, 401, 403, 404, 406, 420 or 500.
    pub code: i32,
    /// The error's name without its number: `FLOOD_WAIT` for
    /// `FLOOD_WAIT_30`, and `FILE_PART_MISSING` for `FILE_PART_3_MISSING`.
    pub name: String,
    /// The number in the error, if it has one: seconds to wait, the data
    /// centre to move to, the part that is missing.
    pub value: Option<u32>,
    /// The error as the server sent it.
    pub message: String,
}

impl RpcError {
    pub(crate) fn new(code: i32, message: String) -> Self {
        let mut value = None;
        let mut name = String::with_capacity(message.len());
        for part in message.split('_') {
            if value.is_none() && !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(number) = part.parse() {
                    value = Some(number);
                    continue;
                }
            }
            if !name.is_empty() {
                name.push('_');
            }
            name.push_str(part);
        }
        Self {
            code,
            name,
            value,
            message,
        }
    }

    /// Whether the error has this name, as in `error.is("FLOOD_WAIT")`.
    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// How long the server asks to wait before the request is made again,
    /// for `FLOOD_WAIT_X`, `SLOWMODE_WAIT_X` and the like.
    pub fn wait(&self) -> Option<Duration> {
        match self.value {
            Some(seconds) if self.code == 420 && self.name.ends_with("_WAIT") => {
                Some(Duration::from_secs(seconds.into()))
            }
            _ => None,
        }
    }

    /// The data centre that the account or phone number lives on, when the
    /// server says that it is not this one.
    pub(crate) fn migrate_to(&self) -> Option<i32> {
        let moved =
            self.code == 303 && matches!(self.name.as_str(), "PHONE_MIGRATE" | "NETWORK_MIGRATE" | "USER_MIGRATE");
        self.value.filter(|_| moved).and_then(|dc| i32::try_from(dc).ok())
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rpc error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for RpcError {}

/// An error from the client.
#[derive(Debug)]
pub enum Error {
    /// The server answered the request with an error.
    Rpc(RpcError),
    /// The server refused the message itself, with this `bad_msg_notification` code.
    BadMessage { code: i32 },
    /// The connection was lost and could not be made again, so the request
    /// has no answer. It may or may not have run. The cause is the last
    /// failure, when there is one to name.
    Disconnected { cause: Option<Arc<Error>> },
    /// The session's keys are for the other set of servers: test keys with a
    /// production configuration, or the reverse.
    SessionModeMismatch,
    /// The answer is not of the type that the request returns.
    Deserialize(tg_tl::Error),
    /// The connection failed.
    Io(io::Error),
    /// The server sent bytes that the transport can't frame, or a transport error code.
    Transport(transport::Error),
    /// The key exchange failed.
    Authentication(authentication::Error),
    /// A message of the key exchange is malformed.
    Plain(plain::Error),
    /// A packet could not be decrypted or understood.
    Protocol(mtp::Error),
    /// An HTTPS request failed (the `http` feature).
    Http(String),
    /// There is no known address for this data centre.
    UnknownDc(i32),
    /// The transport is not compiled in, or can't be used as configured.
    TransportUnavailable(&'static str),
    /// The proxy is misconfigured, can't be reached, or refused.
    Proxy(String),
    /// The session couldn't be loaded from or saved to its storage.
    Storage(io::Error),
    /// A part of a file from a CDN doesn't match its hash.
    CdnHashMismatch { offset: i64 },
    /// The two-step verification proof could not be computed.
    Srp(tg_crypto::srp::Error),
    /// The server answered with something that this client can't handle.
    Unexpected(&'static str),
    /// The peer's access hash is not known, so no request can name it.
    PeerNotCached(crate::peers::PeerId),
    /// The file is larger than the server takes.
    FileTooLarge { size: u64, max: u64 },
    /// The request is for another kind of chat, such as members of a user.
    WrongPeer {
        peer: crate::peers::PeerId,
        need: &'static str,
    },
    /// A secret chat's message or key exchange was refused.
    Secret(crate::secret_chat::SecretError),
    /// A transfer's progress callback stopped it (as Kurigram's
    /// `stop_transmission` does).
    Stopped,
    /// A request had no answer within [`Config::request_timeout`](crate::Config::request_timeout).
    TimedOut,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rpc(e) => write!(f, "{e}"),
            Self::BadMessage { code } => write!(f, "server refused the message: code {code}"),
            Self::Disconnected { cause: Some(cause) } => write!(f, "the connection was lost: {cause}"),
            Self::Disconnected { cause: None } => write!(f, "the connection was lost"),
            Self::SessionModeMismatch => write!(
                f,
                "the session's keys are for the other set of servers (test or production)"
            ),
            Self::Deserialize(e) => write!(f, "unexpected response: {e}"),
            Self::Io(e) => write!(f, "connection failed: {e}"),
            Self::Transport(e) => write!(f, "{e}"),
            Self::Authentication(e) => write!(f, "key exchange failed: {e}"),
            Self::Plain(e) => write!(f, "key exchange failed: {e}"),
            Self::Protocol(e) => write!(f, "{e}"),
            Self::Http(e) => write!(f, "https request failed: {e}"),
            Self::UnknownDc(dc) => write!(f, "no known address for data centre {dc}"),
            Self::Srp(e) => write!(f, "{e}"),
            Self::Unexpected(what) => write!(f, "unexpected answer: {what}"),
            Self::PeerNotCached(id) => write!(f, "peer {id} is not in the peer cache"),
            Self::WrongPeer { peer, need } => write!(f, "peer {peer} is not {need}"),
            Self::FileTooLarge { size, max } => write!(f, "a file of {size} bytes is above the limit of {max}"),
            Self::TransportUnavailable(name) => write!(f, "the {name} transport is unavailable"),
            Self::Proxy(why) => write!(f, "proxy: {why}"),
            Self::Storage(e) => write!(f, "session storage: {e}"),
            Self::CdnHashMismatch { offset } => write!(f, "the CDN's part at {offset} doesn't match its hash"),
            Self::Secret(e) => write!(f, "{e}"),
            Self::Stopped => f.write_str("the transfer was stopped"),
            Self::TimedOut => f.write_str("the request had no answer in time"),
        }
    }
}

impl std::error::Error for Error {}

impl From<crate::secret_chat::SecretError> for Error {
    fn from(error: crate::secret_chat::SecretError) -> Self {
        Self::Secret(error)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<transport::Error> for Error {
    fn from(error: transport::Error) -> Self {
        Self::Transport(error)
    }
}

impl From<authentication::Error> for Error {
    fn from(error: authentication::Error) -> Self {
        Self::Authentication(error)
    }
}

impl From<plain::Error> for Error {
    fn from(error: plain::Error) -> Self {
        Self::Plain(error)
    }
}

impl From<mtp::Error> for Error {
    fn from(error: mtp::Error) -> Self {
        Self::Protocol(error)
    }
}

impl From<tg_tl::Error> for Error {
    fn from(error: tg_tl::Error) -> Self {
        Self::Deserialize(error)
    }
}

impl From<mtp::RequestError> for Error {
    fn from(error: mtp::RequestError) -> Self {
        match error {
            mtp::RequestError::Rpc(e) => Self::Rpc(RpcError::new(e.code, e.message)),
            mtp::RequestError::BadMessage { code } => Self::BadMessage { code },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_taken_out_of_names() {
        let error = RpcError::new(420, "FLOOD_WAIT_30".into());
        assert_eq!((error.name.as_str(), error.value), ("FLOOD_WAIT", Some(30)));
        assert!(error.is("FLOOD_WAIT"));

        let error = RpcError::new(400, "FILE_PART_3_MISSING".into());
        assert_eq!((error.name.as_str(), error.value), ("FILE_PART_MISSING", Some(3)));

        let error = RpcError::new(303, "PHONE_MIGRATE_4".into());
        assert_eq!((error.name.as_str(), error.value), ("PHONE_MIGRATE", Some(4)));
        assert_eq!(error.migrate_to(), Some(4));
        assert_eq!(error.wait(), None);
        // A file on another data centre doesn't move the account.
        assert_eq!(RpcError::new(303, "FILE_MIGRATE_4".into()).migrate_to(), None);

        assert_eq!(
            RpcError::new(420, "FLOOD_WAIT_30".into()).wait(),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            RpcError::new(420, "SLOWMODE_WAIT_7".into()).wait(),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            RpcError::new(420, "FLOOD_PREMIUM_WAIT_3".into()).wait(),
            Some(Duration::from_secs(3))
        );
        assert_eq!(RpcError::new(400, "FLOOD_WAIT_30".into()).wait(), None);

        let error = RpcError::new(400, "PHONE_NUMBER_INVALID".into());
        assert_eq!((error.name.as_str(), error.value), ("PHONE_NUMBER_INVALID", None));

        // Only the first number is the value.
        let error = RpcError::new(400, "A_1_B_2".into());
        assert_eq!((error.name.as_str(), error.value), ("A_B_2", Some(1)));
        assert_eq!(error.message, "A_1_B_2");
    }
}
