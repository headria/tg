//! Temporary keys, for perfect forward secrecy (see [`Config::pfs`](crate::Config::pfs)).

use tg_tl::functions;

use crate::{Client, Error};

impl Client {
    /// The id of the temporary key that requests go under, when
    /// [`Config::pfs`](crate::Config::pfs) is on. Connects first if the
    /// client is not connected.
    pub async fn temp_key_id(&self) -> Result<Option<i64>, Error> {
        Ok(self.sender().await?.0.temp_key_id())
    }

    /// Makes the server forget every temporary key bound to this session's
    /// permanent key, except those in `except` (`auth.dropTempAuthKeys`).
    /// The one in use is dropped too unless it is listed (see
    /// [`temp_key_id`](Self::temp_key_id)); the client then makes a new one.
    pub async fn drop_temp_keys(&self, except: &[i64]) -> Result<(), Error> {
        self.invoke(&functions::auth::DropTempAuthKeys {
            except_auth_keys: except.to_vec(),
        })
        .await
        .map(drop)
    }
}
