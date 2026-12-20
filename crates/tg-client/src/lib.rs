//! An async Telegram client.
//!
//! [`Client`] owns a connection to one data centre and runs requests on it:
//!
//! ```no_run
//! # async fn example() -> Result<(), tg_client::Error> {
//! use tg_client::{Client, Config, SessionData};
//! use tg_tl::functions;
//!
//! let config = Config::new(12345, "api hash");
//! let client = Client::connect(config, SessionData::default()).await?;
//! let config = client.invoke(&functions::help::GetConfig {}).await?;
//! # Ok(())
//! # }
//! ```
//!
//! It creates an authorization key when the session has none, tells the
//! server which application it is, waits out short flood waits, and follows
//! the server to another data centre when told to.
//!
//! It signs in as a bot or as a user, with a two-step verification password
//! when the account has one, and delivers updates in order, fetching the ones
//! that were missed. It downloads and uploads files, and sends, edits,
//! forwards, deletes, lists and searches messages, lists chats and their
//! members and runs groups and channels, with formatting written as
//! HTML or Markdown (see [`text`]).

mod client;
pub mod connection;
pub mod dc;
mod errors;
pub mod peers;
mod sender;
mod session;
pub mod text;
mod updates;

pub use client::{
    AdminRights, ChatInfo, Client, Config, Dialog, DialogIter, Download, FileLocation, FullChat, InputMessage,
    LoginToken, Member, MemberFilter, MemberIter, MemberStatus, Message, MessageIter, PasswordToken, Permissions,
    SignInError, TransportKind,
};
pub use errors::{Error, RpcError};
pub use peers::{CachedPeer, PeerCache, PeerId, PeerKind};
pub use session::SessionData;
pub use updates::{Update, UpdateState};
