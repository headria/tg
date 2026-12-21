//! Takeout sessions, to export the account's data, and the other
//! `invokeWith…` and `invokeAfter…` wrappers that change how one request
//! is handled.

use tg_tl::{enums, functions, types, CollectPeers, Deserializable, Identifiable, RemoteCall, Serializable};

use super::Client;
use crate::Error;

/// Any request: the wrappers' constructor ids don't depend on it.
type Any = functions::help::GetConfig;

/// What a takeout session exports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TakeoutScope {
    pub contacts: bool,
    /// Messages in private chats, in basic groups, in supergroups and in
    /// channels.
    pub user_messages: bool,
    pub chat_messages: bool,
    pub megagroup_messages: bool,
    pub channel_messages: bool,
    /// Files, no larger than this many bytes.
    pub files: Option<i64>,
}

/// A takeout session: requests through it export the account's data, at
/// the pace that Telegram allows for exports. See [`Client::start_takeout`].
pub struct Takeout {
    client: Client,
    id: i64,
}

impl Takeout {
    pub fn id(&self) -> i64 {
        self.id
    }

    /// Runs a request in the takeout session.
    pub async fn invoke<R: RemoteCall>(&self, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(12);
        functions::InvokeWithTakeout::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        self.id.serialize(&mut prefix);
        self.client.invoke_wrapped(prefix, request).await
    }

    /// A client whose every request goes through the takeout session, as
    /// with Kurigram's `takeout` option: its methods (listing dialogs,
    /// reading history, contacts and so on) export at the pace allowed for
    /// exports. Cloning is cheap; it shares the client's connections.
    pub fn client(&self) -> Client {
        Client {
            takeout: Some(self.id),
            ..self.client.clone()
        }
    }

    /// Ends the session; `success` when the export went through.
    pub async fn finish(self, success: bool) -> Result<(), Error> {
        self.invoke(&functions::account::FinishTakeoutSession { success })
            .await
            .map(drop)
    }
}

impl Client {
    /// Runs a request inside a wrapper, given as the bytes that go before it.
    async fn invoke_wrapped<R: RemoteCall>(&self, mut body: Vec<u8>, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        body.extend(request.to_bytes());
        let result = self.invoke_serialized(body).await?;
        let result = R::Return::from_bytes(&result)?;
        self.peers().extend_from(&result);
        Ok(result)
    }

    /// Starts a session to export the account's data. Telegram may ask to
    /// wait first, with a `TAKEOUT_INIT_DELAY_*` error, while the account's
    /// owner is asked to allow it.
    pub async fn start_takeout(&self, scope: TakeoutScope) -> Result<Takeout, Error> {
        let request = functions::account::InitTakeoutSession {
            contacts: scope.contacts,
            message_users: scope.user_messages,
            message_chats: scope.chat_messages,
            message_megagroups: scope.megagroup_messages,
            message_channels: scope.channel_messages,
            files: scope.files.is_some(),
            file_max_size: scope.files,
        };
        let enums::account::Takeout::Takeout(takeout) = self.invoke(&request).await?;
        Ok(Takeout {
            client: Client {
                takeout: None,
                ..self.clone()
            },
            id: takeout.id,
        })
    }

    /// Runs a request without the updates that it would cause being sent
    /// to this session.
    pub async fn invoke_without_updates<R: RemoteCall>(&self, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let prefix = functions::InvokeWithoutUpdates::<Any>::CONSTRUCTOR_ID
            .to_le_bytes()
            .to_vec();
        self.invoke_wrapped(prefix, request).await
    }

    /// Runs a request that reads messages, only on those with ids from
    /// `min_id` to `max_id`, as a takeout export does chunk by chunk.
    pub async fn invoke_in_range<R: RemoteCall>(
        &self,
        min_id: i32,
        max_id: i32,
        request: &R,
    ) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(16);
        functions::InvokeWithMessagesRange::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        enums::MessageRange::from(types::MessageRange { min_id, max_id }).serialize(&mut prefix);
        self.invoke_wrapped(prefix, request).await
    }

    /// Runs a request again with the reCAPTCHA token that a
    /// `RECAPTCHA_CHECK_*` error asked for.
    pub async fn invoke_with_recaptcha<R: RemoteCall>(&self, token: &str, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(token.len() + 8);
        functions::InvokeWithReCaptcha::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        token.to_owned().serialize(&mut prefix);
        self.invoke_wrapped(prefix, request).await
    }

    /// Runs a request only once the message with MTProto message id
    /// `msg_id`, sent earlier in this session, has been handled. The id is
    /// the one MTProto gave that message, not a chat message's id.
    pub async fn invoke_after_msg<R: RemoteCall>(&self, msg_id: i64, request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(12);
        functions::InvokeAfterMsg::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        msg_id.serialize(&mut prefix);
        self.invoke_wrapped(prefix, request).await
    }

    /// Runs a request only once all the messages with these MTProto
    /// message ids, sent earlier in this session, have been handled. The
    /// ids are the ones MTProto gave those messages, not chat message ids.
    pub async fn invoke_after_msgs<R: RemoteCall>(&self, msg_ids: &[i64], request: &R) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(12 + msg_ids.len() * 8);
        functions::InvokeAfterMsgs::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        msg_ids.to_vec().serialize(&mut prefix);
        self.invoke_wrapped(prefix, request).await
    }

    /// Runs a request again with the `secret` that Apple's push service
    /// delivered for the `nonce` of an `APNS_VERIFY_CHECK_*` error.
    pub async fn invoke_with_apns_secret<R: RemoteCall>(
        &self,
        nonce: &str,
        secret: &str,
        request: &R,
    ) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(nonce.len() + secret.len() + 12);
        functions::InvokeWithApnsSecret::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        nonce.to_owned().serialize(&mut prefix);
        secret.to_owned().serialize(&mut prefix);
        self.invoke_wrapped(prefix, request).await
    }

    /// Runs a request again with the Play Integrity `token` made for the
    /// `nonce` of an `INTEGRITY_CHECK_CLASSIC_*` error.
    pub async fn invoke_with_play_integrity<R: RemoteCall>(
        &self,
        nonce: &str,
        token: &str,
        request: &R,
    ) -> Result<R::Return, Error>
    where
        R::Return: CollectPeers,
    {
        let mut prefix = Vec::with_capacity(nonce.len() + token.len() + 12);
        functions::InvokeWithGooglePlayIntegrity::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        nonce.to_owned().serialize(&mut prefix);
        token.to_owned().serialize(&mut prefix);
        self.invoke_wrapped(prefix, request).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes that the wrappers put before a request are those of the
    /// wrapper types themselves.
    #[test]
    fn wrappers_serialize_as_their_types() {
        let query = functions::help::GetConfig {};
        let takeout = functions::InvokeWithTakeout {
            takeout_id: 7,
            query: query.clone(),
        };
        let mut prefix = Vec::new();
        functions::InvokeWithTakeout::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        7i64.serialize(&mut prefix);
        prefix.extend(query.to_bytes());
        assert_eq!(prefix, takeout.to_bytes());

        let range = functions::InvokeWithMessagesRange {
            range: types::MessageRange { min_id: 1, max_id: 9 }.into(),
            query: query.clone(),
        };
        let mut prefix = Vec::new();
        functions::InvokeWithMessagesRange::<Any>::CONSTRUCTOR_ID.serialize(&mut prefix);
        enums::MessageRange::from(types::MessageRange { min_id: 1, max_id: 9 }).serialize(&mut prefix);
        prefix.extend(query.to_bytes());
        assert_eq!(prefix, range.to_bytes());
    }
}
