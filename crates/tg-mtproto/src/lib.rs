//! The MTProto 2.0 protocol, without IO.
//!
//! Everything here turns bytes into bytes, so the same code serves a blocking
//! socket, an async runtime or a test:
//!
//! - [`transport`] frames packets on a stream.
//! - [`plain`] wraps the unencrypted messages of the key exchange.
//! - [`authentication`] is the key exchange itself, as four steps.
//! - [`bind`] ties a temporary key to the permanent one, for perfect
//!   forward secrecy.
//! - [`session`] encrypts and decrypts messages under the resulting key.
//! - [`mtp`] decides what to send and what an incoming message means.

pub mod authentication;
pub mod bind;
pub mod fake_tls;
pub mod msg_id;
pub mod mtp;
pub mod plain;
pub mod session;
pub mod transport;

pub use msg_id::MsgIdGenerator;
