//! MTProto's own service requests: pings, the server's future salts, and
//! dropping the data of other sessions on the same key.

use std::time::{Duration, Instant};

use tg_tl::mtproto::{enums, functions};
use tg_tl::{Deserializable, RemoteCall};

use super::Client;
use crate::Error;

/// A salt that the server will take in messages for a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerSalt {
    pub salt: i64,
    /// From when to when, in seconds since 1970 by the server's clock.
    pub valid_since: i32,
    pub valid_until: i32,
}

impl Client {
    /// Runs one of MTProto's service requests, bare: with no layer and no
    /// `initConnection` around it, so that its answer can find it.
    async fn invoke_service<R: RemoteCall>(&self, request: &R) -> Result<R::Return, Error> {
        let (sender, _) = self.sender().await?;
        let result = sender.invoke(request.to_bytes(), false).await?;
        Ok(R::Return::from_bytes(&result)?)
    }

    /// Pings the server and returns the round trip.
    pub async fn ping(&self) -> Result<Duration, Error> {
        let ping_id = i64::from_le_bytes(tg_crypto::random_array());
        let start = Instant::now();
        let enums::Pong::Pong(pong) = self.invoke_service(&functions::Ping { ping_id }).await?;
        if pong.ping_id != ping_id {
            return Err(Error::Unexpected("a pong for another ping"));
        }
        Ok(start.elapsed())
    }

    /// The salts that the server will take next, up to `count` of them (it
    /// gives at most 64), each with when it is good; and the server's time.
    pub async fn future_salts(&self, count: i32) -> Result<(Vec<ServerSalt>, i32), Error> {
        let enums::FutureSalts::FutureSalts(salts) =
            self.invoke_service(&functions::GetFutureSalts { num: count }).await?;
        let list = salts
            .salts
            .0
            .into_iter()
            .map(|salt| ServerSalt {
                salt: salt.salt,
                valid_since: salt.valid_since,
                valid_until: salt.valid_until,
            })
            .collect();
        Ok((list, salts.now))
    }

    /// Lets the server forget another session on this key: what it keeps
    /// for it, such as the answers that it never delivered. Returns whether
    /// there was such a session.
    pub async fn destroy_session(&self, session_id: i64) -> Result<bool, Error> {
        let result = self.invoke_service(&functions::DestroySession { session_id }).await?;
        Ok(matches!(result, enums::DestroySessionRes::DestroySessionOk(_)))
    }
}
