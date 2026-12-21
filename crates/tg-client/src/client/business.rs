//! Business connections: a bot that a Telegram Business account connected
//! answers that account's chats for it.

use std::sync::Arc;

use tg_tl::{enums, functions, Identifiable, Serializable};

use super::Client;
use crate::events::{BusinessConnection, BusinessMessage};
use crate::Error;

/// The business connection that a client's requests go through.
pub(crate) struct Target {
    pub(crate) id: String,
    pub(crate) dc_id: i32,
}

/// A request wrapped in `invokeWithBusinessConnection`.
fn wrapped(connection_id: &str, body: Vec<u8>) -> Vec<u8> {
    type Wrapper = functions::InvokeWithBusinessConnection<functions::help::GetConfig>;
    let mut out = Vec::with_capacity(body.len() + connection_id.len() + 8);
    Wrapper::CONSTRUCTOR_ID.serialize(&mut out);
    connection_id.to_owned().serialize(&mut out);
    out.extend(body);
    out
}

impl Client {
    /// A client whose requests act for the business account of a
    /// connection: messages sent, edited, deleted or read with it are the
    /// account's. Cloning is cheap; it shares this client's connections.
    ///
    /// ```no_run
    /// # async fn example(client: tg_client::Client, connection: tg_client::dispatcher::BusinessConnection, chat: tg_client::PeerId) -> Result<(), tg_client::Error> {
    /// let business = client.business(&connection);
    /// business.send_message(chat, "We're open until six").await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn business(&self, connection: &BusinessConnection) -> Client {
        self.remember_business_dc(&connection.id, connection.dc_id);
        Client {
            inner: self.inner.clone(),
            business: Some(Arc::new(Target {
                id: connection.id.clone(),
                dc_id: connection.dc_id,
            })),
            takeout: self.takeout,
        }
    }

    /// The business connection that this client acts through, if any.
    pub fn business_connection_id(&self) -> Option<&str> {
        self.business.as_ref().map(|target| target.id.as_str())
    }

    /// A business connection, by its id.
    pub async fn business_connection(&self, id: &str) -> Result<BusinessConnection, Error> {
        let request = functions::account::GetBotBusinessConnection {
            connection_id: id.to_owned(),
        };
        let updates = self.without_business().invoke(&request).await?;
        let connection = super::messages::updates_of(&updates)
            .iter()
            .find_map(|update| match update {
                enums::Update::BotBusinessConnect(update) => Some(BusinessConnection::from_raw(&update.connection)),
                _ => None,
            })
            .ok_or(Error::Unexpected("the answer holds no business connection"))?;
        self.remember_business_dc(&connection.id, connection.dc_id);
        Ok(connection)
    }

    /// A client for the business connection that a message came through,
    /// to answer it.
    pub async fn business_for(&self, message: &BusinessMessage) -> Result<Client, Error> {
        let known = self
            .inner
            .business_dcs
            .lock()
            .unwrap()
            .get(&message.connection_id)
            .copied();
        let connection = match known {
            Some(dc_id) => BusinessConnection {
                id: message.connection_id.clone(),
                user: crate::PeerId::User(0),
                dc_id,
                date: 0,
                disabled: false,
                rights: None,
            },
            None => self.business_connection(&message.connection_id).await?,
        };
        Ok(self.business(&connection))
    }

    fn without_business(&self) -> Client {
        Client {
            inner: self.inner.clone(),
            business: None,
            takeout: self.takeout,
        }
    }

    fn remember_business_dc(&self, id: &str, dc_id: i32) {
        self.inner.business_dcs.lock().unwrap().insert(id.to_owned(), dc_id);
    }

    /// Runs a request through a business connection, on its data centre.
    /// The updates in its answer are the business account's, and are not
    /// handled as this client's.
    pub(super) async fn invoke_for_business(&self, target: &Target, body: Vec<u8>) -> Result<Vec<u8>, Error> {
        let body = wrapped(&target.id, body);
        // Signing in on another data centre is the bot's own business.
        let plain = self.without_business();
        if target.dc_id == plain.dc_id().await {
            plain.invoke_serialized_here(body, false).await
        } else {
            plain.invoke_serialized_in_dc(target.dc_id, body).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_wrapped_with_the_connection() {
        let body = functions::help::GetConfig {}.to_bytes();
        let out = wrapped("abc", body.clone());
        assert_eq!(out[..4], 0xdd289f8eu32.to_le_bytes());
        // A short string: its length, the bytes, and padding to four.
        assert_eq!(out[4..8], [3, b'a', b'b', b'c']);
        assert_eq!(out[8..], body[..]);
    }
}
