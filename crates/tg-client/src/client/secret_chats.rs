//! Secret chats over a [`Client`]: starting and accepting them, sending
//! and receiving end-to-end encrypted messages and files, and closing
//! them. [`crate::secret_chat`] holds the end-to-end layer itself.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tg_crypto::{dh, random_array, secret_file};
use tg_tl::secret::{enums as e2e, types as e2t};
use tg_tl::{enums, functions, types};

use super::{Client, FileLocation};
use crate::peers::PeerId;
use crate::secret_chat::{key_fingerprint, Outgoing, SecretChat, SecretError};
use crate::Error;

/// Something that happened in secret chats, from [`SecretChats::handle`].
#[derive(Debug, Clone, PartialEq)]
pub enum SecretEvent {
    /// Someone asks for a secret chat: [`SecretChats::accept`] it, or
    /// [`SecretChats::close`] it to decline.
    Requested {
        chat_id: i32,
        user_id: i64,
        date: i32,
    },
    /// The key exchange is done, on either side, and messages can go.
    Ready {
        chat_id: i32,
    },
    /// A message, or an action that the user sees (a timer, deletions,
    /// a screenshot, typing...), with the encrypted file that it names.
    Message {
        chat_id: i32,
        date: i32,
        message: Box<e2e::DecryptedMessage>,
        file: Option<types::EncryptedFile>,
    },
    /// The other side read the messages up to this date.
    Read {
        chat_id: i32,
        max_date: i32,
    },
    Typing {
        chat_id: i32,
    },
    /// The chat was closed, by either side, or declined.
    Closed {
        chat_id: i32,
        history_deleted: bool,
    },
}

/// A file to send in a secret chat.
#[derive(Debug, Clone, PartialEq)]
pub struct SecretFile {
    pub name: String,
    pub data: Vec<u8>,
    pub mime_type: String,
    pub caption: String,
    /// What else the file is: an image's size, a video, a voice message...
    /// The name is added.
    pub attributes: Vec<e2e::DocumentAttribute>,
}

impl SecretFile {
    pub fn new(name: impl Into<String>, data: Vec<u8>, mime_type: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            data,
            mime_type: mime_type.into(),
            caption: String::new(),
            attributes: Vec::new(),
        }
    }

    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = caption.into();
        self
    }

    pub fn attribute(mut self, attribute: e2e::DocumentAttribute) -> Self {
        self.attributes.push(attribute);
        self
    }
}

/// The key, IV and size of a file that a message carries, if it carries one.
pub fn file_key_of(media: &e2e::DecryptedMessageMedia) -> Option<([u8; 32], [u8; 32], u64)> {
    use e2e::DecryptedMessageMedia as M;
    let (key, iv, size) = match media {
        M::Photo(m) => (&m.key, &m.iv, m.size as u64),
        M::Photo8(m) => (&m.key, &m.iv, m.size as u64),
        M::Video(m) => (&m.key, &m.iv, m.size as u64),
        M::Video8(m) => (&m.key, &m.iv, m.size as u64),
        M::Video23(m) => (&m.key, &m.iv, m.size as u64),
        M::Document(m) => (&m.key, &m.iv, m.size as u64),
        M::Document8(m) => (&m.key, &m.iv, m.size as u64),
        M::Document46(m) => (&m.key, &m.iv, m.size as u64),
        M::Audio(m) => (&m.key, &m.iv, m.size as u64),
        M::Audio8(m) => (&m.key, &m.iv, m.size as u64),
        _ => return None,
    };
    Some((key.as_slice().try_into().ok()?, iv.as_slice().try_into().ok()?, size))
}

/// The media of a message, if it has some.
pub fn media_of(message: &e2e::DecryptedMessage) -> Option<&e2e::DecryptedMessageMedia> {
    match message {
        e2e::DecryptedMessage::DecryptedMessage(m) => m.media.as_ref(),
        e2e::DecryptedMessage::DecryptedMessage46(m) => m.media.as_ref(),
        e2e::DecryptedMessage::DecryptedMessage23(m) => Some(&m.media),
        e2e::DecryptedMessage::DecryptedMessage8(m) => Some(&m.media),
        _ => None,
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}

fn xor(mut secret: [u8; 256], random: &[u8]) -> [u8; 256] {
    for (byte, r) in secret.iter_mut().zip(random) {
        *byte ^= r;
    }
    secret
}

/// The Diffie-Hellman parameters that the server gives for secret chats.
#[derive(Clone)]
struct DhParams {
    g: i32,
    prime: Vec<u8>,
    version: i32,
}

/// A chat that this side asked for, until the other side accepts.
struct Asked {
    secret: [u8; 256],
    g: i32,
    prime: Vec<u8>,
}

#[derive(Default)]
struct State {
    chats: HashMap<i32, SecretChat>,
    asked: HashMap<i32, Asked>,
    requested: HashMap<i32, types::EncryptedChatRequested>,
    dh: Option<DhParams>,
}

/// The secret chats of an account. It keeps their keys in memory: save
/// [`SecretChats::chats`] after each change, as privately as the session,
/// and load them with [`SecretChats::with_chats`].
pub struct SecretChats {
    client: Client,
    state: Mutex<State>,
}

impl SecretChats {
    pub fn new(client: Client) -> Self {
        Self::with_chats(client, Vec::new())
    }

    /// With chats saved before.
    pub fn with_chats(client: Client, chats: impl IntoIterator<Item = SecretChat>) -> Self {
        let state = State {
            chats: chats.into_iter().map(|chat| (chat.id, chat)).collect(),
            ..State::default()
        };
        Self {
            client,
            state: Mutex::new(state),
        }
    }

    /// The chats whose keys are agreed, to save.
    pub fn chats(&self) -> Vec<SecretChat> {
        self.state.lock().unwrap().chats.values().cloned().collect()
    }

    pub fn chat(&self, chat_id: i32) -> Option<SecretChat> {
        self.state.lock().unwrap().chats.get(&chat_id).cloned()
    }

    /// The parameters, checked, and the server's random bytes to mix in.
    async fn dh_config(&self) -> Result<(DhParams, Vec<u8>), Error> {
        let cached = self.state.lock().unwrap().dh.clone();
        let request = functions::messages::GetDhConfig {
            version: cached.as_ref().map_or(0, |dh| dh.version),
            random_length: 256,
        };
        match self.client.invoke(&request).await? {
            enums::messages::DhConfig::DhConfig(config) => {
                dh::check_params(config.g, &config.p).map_err(SecretError::KeyExchange)?;
                let params = DhParams {
                    g: config.g,
                    prime: config.p,
                    version: config.version,
                };
                self.state.lock().unwrap().dh = Some(params.clone());
                Ok((params, config.random))
            }
            enums::messages::DhConfig::NotModified(config) => {
                let params = cached.ok_or(Error::Unexpected("unchanged parameters that were never sent"))?;
                Ok((params, config.random))
            }
        }
    }

    fn input_chat(&self, chat_id: i32) -> Result<enums::InputEncryptedChat, Error> {
        let state = self.state.lock().unwrap();
        let access_hash = match (state.chats.get(&chat_id), state.requested.get(&chat_id)) {
            (Some(chat), _) => chat.access_hash,
            (None, Some(requested)) => requested.access_hash,
            (None, None) => return Err(Error::Unexpected("no such secret chat")),
        };
        Ok(types::InputEncryptedChat { chat_id, access_hash }.into())
    }

    /// Asks a user for a secret chat. Gives its id; it is ready once
    /// [`SecretEvent::Ready`] comes for it.
    pub async fn request(&self, user: PeerId) -> Result<i32, Error> {
        let user_id = self.client.input_user(user).await?;
        let (params, random) = self.dh_config().await?;
        let (secret, g_a) = loop {
            let secret = xor(random_array(), &random);
            match dh::public_value(params.g, &params.prime, &secret) {
                Ok(g_a) => break (secret, g_a),
                Err(dh::Error::PublicValueRange) => continue,
                Err(e) => return Err(SecretError::KeyExchange(e).into()),
            }
        };
        let request = functions::messages::RequestEncryption {
            user_id,
            random_id: i32::from_le_bytes(random_array()),
            g_a,
        };
        let id = match self.client.invoke(&request).await? {
            enums::EncryptedChat::Waiting(chat) => chat.id,
            enums::EncryptedChat::Discarded(_) => return Err(Error::Unexpected("the user declined the secret chat")),
            _ => return Err(Error::Unexpected("a secret chat that is not waiting")),
        };
        self.state.lock().unwrap().asked.insert(
            id,
            Asked {
                secret,
                g: params.g,
                prime: params.prime,
            },
        );
        Ok(id)
    }

    /// Accepts a secret chat that someone asked for.
    pub async fn accept(&self, chat_id: i32) -> Result<(), Error> {
        let requested = self
            .state
            .lock()
            .unwrap()
            .requested
            .get(&chat_id)
            .cloned()
            .ok_or(Error::Unexpected("no such secret chat request"))?;
        let (params, random) = self.dh_config().await?;
        let exchange = loop {
            match dh::exchange(params.g, &params.prime, &requested.g_a, &xor(random_array(), &random)) {
                Err(dh::Error::PublicValueRange) if dh::check_public_bytes(&requested.g_a, &params.prime).is_ok() => {
                    continue
                }
                other => break other.map_err(SecretError::KeyExchange)?,
            }
        };
        let fingerprint = key_fingerprint(&exchange.key);
        let request = functions::messages::AcceptEncryption {
            peer: types::InputEncryptedChat {
                chat_id,
                access_hash: requested.access_hash,
            }
            .into(),
            g_b: exchange.g_b,
            key_fingerprint: fingerprint,
        };
        match self.client.invoke(&request).await? {
            enums::EncryptedChat::EncryptedChat(chat) if chat.key_fingerprint == fingerprint => {}
            enums::EncryptedChat::EncryptedChat(_) => return Err(SecretError::KeyMismatch.into()),
            _ => return Err(Error::Unexpected("a secret chat that is not ready")),
        }
        let chat = SecretChat::new(
            chat_id,
            requested.access_hash,
            requested.admin_id,
            false,
            exchange.key,
            params.g,
            params.prime,
            now(),
        );
        {
            let mut state = self.state.lock().unwrap();
            state.requested.remove(&chat_id);
            state.chats.insert(chat_id, chat);
        }
        self.send_layer(chat_id).await
    }

    async fn send_layer(&self, chat_id: i32) -> Result<(), Error> {
        let outgoing = self.with_chat(chat_id, SecretChat::notify_layer)?;
        self.deliver(chat_id, outgoing, None).await?;
        Ok(())
    }

    fn with_chat<T>(&self, chat_id: i32, f: impl FnOnce(&mut SecretChat) -> T) -> Result<T, Error> {
        let mut state = self.state.lock().unwrap();
        let chat = state
            .chats
            .get_mut(&chat_id)
            .ok_or(Error::Unexpected("no such secret chat"))?;
        Ok(f(chat))
    }

    /// Sends what a chat sealed. Gives the date that the server gave it.
    async fn deliver(
        &self,
        chat_id: i32,
        outgoing: Outgoing,
        file: Option<(enums::InputEncryptedFile, bool)>,
    ) -> Result<i32, Error> {
        let peer = self.input_chat(chat_id)?;
        let sent = match file {
            Some((file, silent)) => {
                let request = functions::messages::SendEncryptedFile {
                    silent,
                    peer,
                    random_id: outgoing.random_id,
                    data: outgoing.data,
                    file,
                };
                self.client.invoke(&request).await?
            }
            None if outgoing.service => {
                let request = functions::messages::SendEncryptedService {
                    peer,
                    random_id: outgoing.random_id,
                    data: outgoing.data,
                };
                self.client.invoke(&request).await?
            }
            None => {
                let request = functions::messages::SendEncrypted {
                    silent: false,
                    peer,
                    random_id: outgoing.random_id,
                    data: outgoing.data,
                };
                self.client.invoke(&request).await?
            }
        };
        Ok(match sent {
            enums::messages::SentEncryptedMessage::SentEncryptedMessage(sent) => sent.date,
            enums::messages::SentEncryptedMessage::SentEncryptedFile(sent) => sent.date,
        })
    }

    /// Seals a message, sends it, and then a key change if one is due.
    async fn send_sealed(
        &self,
        chat_id: i32,
        message: e2e::DecryptedMessage,
        file: Option<(enums::InputEncryptedFile, bool)>,
    ) -> Result<i32, Error> {
        let outgoing = self.with_chat(chat_id, |chat| chat.seal(message))?;
        let date = self.deliver(chat_id, outgoing, file).await?;
        if let Some(rekey) = self.with_chat(chat_id, |chat| chat.maybe_rekey(now()))?? {
            self.deliver(chat_id, rekey, None).await?;
        }
        Ok(date)
    }

    /// Sends a message, as is: one that [`send_text`](Self::send_text)
    /// and the rest don't cover. Gives the date that the server gave it.
    pub async fn send(&self, chat_id: i32, message: e2e::DecryptedMessage) -> Result<i32, Error> {
        self.send_sealed(chat_id, message, None).await
    }

    fn message(
        &self,
        chat_id: i32,
        text: &str,
        media: Option<e2e::DecryptedMessageMedia>,
    ) -> Result<(i64, e2e::DecryptedMessage), Error> {
        let ttl = self.with_chat(chat_id, |chat| chat.ttl)?;
        let random_id = i64::from_le_bytes(random_array());
        let message = e2t::DecryptedMessage {
            silent: false,
            random_id,
            ttl,
            message: text.to_owned(),
            media,
            entities: None,
            via_bot_name: None,
            reply_to_random_id: None,
            grouped_id: None,
        };
        Ok((random_id, message.into()))
    }

    /// Sends a text, which disappears after the chat's timer. Gives the
    /// message's id.
    pub async fn send_text(&self, chat_id: i32, text: &str) -> Result<i64, Error> {
        let (random_id, message) = self.message(chat_id, text, None)?;
        self.send(chat_id, message).await?;
        Ok(random_id)
    }

    /// Encrypts a file with a key of its own, uploads it and sends it.
    /// Gives the message's id.
    pub async fn send_file(&self, chat_id: i32, file: SecretFile) -> Result<i64, Error> {
        let (key, iv) = (random_array::<32>(), random_array::<32>());
        let encrypted = secret_file::encrypt(&file.data, &key, &iv);
        let fingerprint = secret_file::fingerprint(&key, &iv);
        let input = match self.client.upload_bytes(&file.name, encrypted).await? {
            enums::InputFile::InputFile(uploaded) => types::InputEncryptedFileUploaded {
                id: uploaded.id,
                parts: uploaded.parts,
                md5_checksum: uploaded.md5_checksum,
                key_fingerprint: fingerprint,
            }
            .into(),
            enums::InputFile::Big(uploaded) => types::InputEncryptedFileBigUploaded {
                id: uploaded.id,
                parts: uploaded.parts,
                key_fingerprint: fingerprint,
            }
            .into(),
            _ => return Err(Error::Unexpected("an upload that is not a file")),
        };
        let mut attributes = file.attributes;
        attributes.push(e2t::DocumentAttributeFilename { file_name: file.name }.into());
        let media = e2t::DecryptedMessageMediaDocument {
            thumb: Vec::new(),
            thumb_w: 0,
            thumb_h: 0,
            mime_type: file.mime_type,
            size: file.data.len() as i64,
            key: key.to_vec(),
            iv: iv.to_vec(),
            attributes,
            caption: file.caption,
        };
        let (random_id, message) = self.message(chat_id, "", Some(media.into()))?;
        self.send_sealed(chat_id, message, Some((input, false))).await?;
        Ok(random_id)
    }

    /// Uploads an encrypted file to a chat without sending it, to send
    /// later by its id.
    pub async fn upload_file(
        &self,
        chat_id: i32,
        file: enums::InputEncryptedFile,
    ) -> Result<enums::EncryptedFile, Error> {
        let request = functions::messages::UploadEncryptedFile {
            peer: self.input_chat(chat_id)?,
            file,
        };
        self.client.invoke(&request).await
    }

    /// Downloads and decrypts the file that a message names, with the key
    /// in its media.
    pub async fn download(
        &self,
        file: &types::EncryptedFile,
        media: &e2e::DecryptedMessageMedia,
    ) -> Result<Vec<u8>, Error> {
        let (key, iv, size) = file_key_of(media).ok_or(Error::Unexpected("media without a file"))?;
        if secret_file::fingerprint(&key, &iv) != file.key_fingerprint {
            return Err(SecretError::KeyMismatch.into());
        }
        let location = FileLocation {
            location: types::InputEncryptedFileLocation {
                id: file.id,
                access_hash: file.access_hash,
            }
            .into(),
            dc_id: Some(file.dc_id),
            size: Some(file.size as u64),
        };
        let encrypted = self.client.download_to_vec(&location).await?;
        secret_file::decrypt(&encrypted, &key, &iv, size as usize).ok_or_else(|| SecretError::BadLength.into())
    }

    async fn action(&self, chat_id: i32, action: e2e::DecryptedMessageAction) -> Result<(), Error> {
        let message = e2t::DecryptedMessageService {
            random_id: i64::from_le_bytes(random_array()),
            action,
        };
        self.send(chat_id, message.into()).await?;
        Ok(())
    }

    /// Sets how long after reading messages disappear, in seconds; 0 for never.
    pub async fn set_ttl(&self, chat_id: i32, seconds: i32) -> Result<(), Error> {
        self.with_chat(chat_id, |chat| chat.ttl = seconds)?;
        self.action(
            chat_id,
            e2t::DecryptedMessageActionSetMessageTTL { ttl_seconds: seconds }.into(),
        )
        .await
    }

    /// Deletes messages, by id, on both sides.
    pub async fn delete_messages(&self, chat_id: i32, random_ids: &[i64]) -> Result<(), Error> {
        let action = e2t::DecryptedMessageActionDeleteMessages {
            random_ids: random_ids.to_vec(),
        };
        self.action(chat_id, action.into()).await
    }

    /// Deletes the whole history, on both sides.
    pub async fn clear_history(&self, chat_id: i32) -> Result<(), Error> {
        self.action(chat_id, e2e::DecryptedMessageAction::FlushHistory).await
    }

    /// Says that messages with a timer were opened, so that it starts.
    pub async fn read_messages(&self, chat_id: i32, random_ids: &[i64]) -> Result<(), Error> {
        let action = e2t::DecryptedMessageActionReadMessages {
            random_ids: random_ids.to_vec(),
        };
        self.action(chat_id, action.into()).await
    }

    /// Says that a screenshot was taken of these messages.
    pub async fn notify_screenshot(&self, chat_id: i32, random_ids: &[i64]) -> Result<(), Error> {
        let action = e2t::DecryptedMessageActionScreenshotMessages {
            random_ids: random_ids.to_vec(),
        };
        self.action(chat_id, action.into()).await
    }

    /// Shows the other side that this one is typing, or stopped.
    pub async fn set_typing(&self, chat_id: i32, typing: bool) -> Result<(), Error> {
        let request = functions::messages::SetEncryptedTyping {
            peer: self.input_chat(chat_id)?,
            typing,
        };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Marks the messages up to this date as read.
    pub async fn read_history(&self, chat_id: i32, max_date: i32) -> Result<(), Error> {
        let request = functions::messages::ReadEncryptedHistory {
            peer: self.input_chat(chat_id)?,
            max_date,
        };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Reports a chat as spam.
    pub async fn report_spam(&self, chat_id: i32) -> Result<(), Error> {
        let request = functions::messages::ReportEncryptedSpam {
            peer: self.input_chat(chat_id)?,
        };
        self.client.invoke(&request).await?;
        Ok(())
    }

    /// Closes a chat, or declines one that someone asked for, deleting the
    /// history on both sides with `delete_history`.
    pub async fn close(&self, chat_id: i32, delete_history: bool) -> Result<(), Error> {
        let request = functions::messages::DiscardEncryption {
            delete_history,
            chat_id,
        };
        match self.client.invoke(&request).await {
            Ok(_) => {}
            // Closed already.
            Err(Error::Rpc(e)) if e.name == "ENCRYPTION_ALREADY_DECLINED" => {}
            Err(e) => return Err(e),
        }
        let mut state = self.state.lock().unwrap();
        state.chats.remove(&chat_id);
        state.requested.remove(&chat_id);
        state.asked.remove(&chat_id);
        Ok(())
    }

    /// Takes in an update: anything about secret chats gives events, and
    /// the rest none. Answers that the protocol needs (resends, key
    /// changes) are sent, and new messages acknowledged.
    pub async fn handle(&self, update: &enums::Update) -> Result<Vec<SecretEvent>, Error> {
        match update {
            enums::Update::Encryption(update) => self.on_chat(&update.chat).await,
            enums::Update::NewEncryptedMessage(update) => {
                let events = self.on_message(&update.message).await;
                let ack = functions::messages::ReceivedQueue { max_qts: update.qts };
                self.client.invoke(&ack).await?;
                events
            }
            enums::Update::EncryptedMessagesRead(update) => Ok(vec![SecretEvent::Read {
                chat_id: update.chat_id,
                max_date: update.max_date,
            }]),
            enums::Update::EncryptedChatTyping(update) => Ok(vec![SecretEvent::Typing {
                chat_id: update.chat_id,
            }]),
            _ => Ok(Vec::new()),
        }
    }

    async fn on_chat(&self, chat: &enums::EncryptedChat) -> Result<Vec<SecretEvent>, Error> {
        match chat {
            enums::EncryptedChat::Requested(chat) => {
                self.state.lock().unwrap().requested.insert(chat.id, chat.clone());
                Ok(vec![SecretEvent::Requested {
                    chat_id: chat.id,
                    user_id: chat.admin_id,
                    date: chat.date,
                }])
            }
            enums::EncryptedChat::EncryptedChat(chat) => {
                let Some(asked) = self.state.lock().unwrap().asked.remove(&chat.id) else {
                    // Accepted by this side, or not this device's.
                    return Ok(Vec::new());
                };
                let exchange = dh::exchange(asked.g, &asked.prime, &chat.g_a_or_b, &asked.secret)
                    .map_err(SecretError::KeyExchange)?;
                if key_fingerprint(&exchange.key) != chat.key_fingerprint {
                    return Err(SecretError::KeyMismatch.into());
                }
                let secret = SecretChat::new(
                    chat.id,
                    chat.access_hash,
                    chat.participant_id,
                    true,
                    exchange.key,
                    asked.g,
                    asked.prime,
                    now(),
                );
                self.state.lock().unwrap().chats.insert(chat.id, secret);
                self.send_layer(chat.id).await?;
                Ok(vec![SecretEvent::Ready { chat_id: chat.id }])
            }
            enums::EncryptedChat::Discarded(chat) => {
                let mut state = self.state.lock().unwrap();
                state.chats.remove(&chat.id);
                state.requested.remove(&chat.id);
                state.asked.remove(&chat.id);
                Ok(vec![SecretEvent::Closed {
                    chat_id: chat.id,
                    history_deleted: chat.history_deleted,
                }])
            }
            enums::EncryptedChat::Waiting(_) | enums::EncryptedChat::Empty(_) => Ok(Vec::new()),
        }
    }

    async fn on_message(&self, message: &enums::EncryptedMessage) -> Result<Vec<SecretEvent>, Error> {
        let (chat_id, date, bytes, file) = match message {
            enums::EncryptedMessage::EncryptedMessage(m) => (
                m.chat_id,
                m.date,
                &m.bytes,
                match &m.file {
                    enums::EncryptedFile::EncryptedFile(file) => Some(file.clone()),
                    enums::EncryptedFile::Empty => None,
                },
            ),
            enums::EncryptedMessage::Service(m) => (m.chat_id, m.date, &m.bytes, None),
        };
        let opened = self.with_chat(chat_id, |chat| chat.open(bytes, now()))??;
        for reply in opened.replies {
            self.deliver(chat_id, reply, None).await?;
        }
        Ok(opened
            .messages
            .into_iter()
            .map(|message| SecretEvent::Message {
                chat_id,
                date,
                file: media_of(&message).and(file.clone()),
                message: Box::new(message),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::xor;

    #[test]
    fn secrets_mix_in_the_servers_random_bytes() {
        let mixed = xor([0b0110; 256], &[0b0011; 256]);
        assert_eq!(mixed, [0b0101; 256]);
        // Fewer random bytes leave the rest as they are.
        let mixed = xor([1; 256], &[1; 2]);
        assert_eq!((mixed[0], mixed[1], mixed[2]), (0, 0, 1));
    }
}
