//! A data centre that the tests play, on loopback.
#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use tg_client::{Config, SessionData, TransportKind};
use tg_crypto::message::{decrypt_from, encrypt_with, Side};
use tg_crypto::AuthKey;
use tg_tl::mtproto::types as mt;
use tg_tl::{enums, types, Cursor, Deserializable, Identifiable, Serializable};

pub const MSG_CONTAINER: u32 = 0x73f1f8dc;
pub const RPC_RESULT: u32 = 0xf35c6d01;
pub const INVOKE_WITH_LAYER: u32 = 0xda9b0d0d;
pub const INIT_CONNECTION: u32 = 0xc1cd5ea9;
pub const PING_DELAY_DISCONNECT: u32 = 0xf3427b8c;
const GZIP_PACKED: u32 = 0x3072cfa1;
/// The salt that the fake insists on. A client that connects with a saved
/// key doesn't know it, so every connection starts with a refusal.
pub const SALT: i64 = 0x5a17_5a17;
pub const API_ID: i32 = 4242;

pub fn key(dc_id: i32) -> [u8; 256] {
    core::array::from_fn(|i| (i as i32 * 13 + dc_id) as u8)
}

/// What `initConnection` said.
#[derive(Debug, Clone, PartialEq)]
pub struct Init {
    pub layer: i32,
    pub api_id: i32,
    pub device_model: String,
    pub lang_code: String,
}

/// An API call that reached the fake.
#[derive(Debug, Clone)]
pub struct Call {
    /// Which of the fake's connections it came on, from zero.
    pub connection: usize,
    pub msg_id: i64,
    pub init: Option<Init>,
    /// The request itself, out of its wrappers.
    pub query: Vec<u8>,
}

impl Call {
    pub fn is<T: Identifiable>(&self) -> bool {
        self.query[..4] == T::CONSTRUCTOR_ID.to_le_bytes()
    }
}

/// What the fake does about a call.
pub enum Action {
    Result(Vec<u8>),
    Error(i32, &'static str),
    /// Sends a message that answers nothing.
    Push(Vec<u8>),
    /// Closes the connection without another word.
    Close,
}

pub type Handler = Box<dyn FnMut(&Call) -> Vec<Action> + Send>;

pub struct State {
    pub connections: usize,
    pub calls: Vec<Call>,
    pub refused_salts: usize,
    pub pings: usize,
    pub answer_pings: bool,
    /// Answer everything with the transport's "no such key" error.
    pub forget_key: bool,
    /// How many requests came gzip-packed.
    pub packed: usize,
    pub handler: Handler,
}

pub struct FakeDc {
    pub address: SocketAddr,
    pub state: Arc<Mutex<State>>,
}

impl FakeDc {
    pub async fn start(dc_id: i32, handler: impl FnMut(&Call) -> Vec<Action> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State {
            connections: 0,
            calls: Vec::new(),
            refused_salts: 0,
            pings: 0,
            answer_pings: true,
            forget_key: false,
            packed: 0,
            handler: Box::new(handler),
        }));
        let shared = state.clone();
        // From the real clock: the client drops messages that look stale.
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let msg_ids = Arc::new(AtomicI64::new(now << 32 | 1));
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let index = {
                    let mut state = shared.lock().unwrap();
                    state.connections += 1;
                    state.connections - 1
                };
                let connection = Connection {
                    stream,
                    abridged: false,
                    index,
                    key: AuthKey::from_bytes(key(dc_id)),
                    state: shared.clone(),
                    msg_ids: msg_ids.clone(),
                    inited: false,
                };
                tokio::spawn(connection.serve());
            }
        });
        Self { address, state }
    }

    /// How many requests came gzip-packed.
    pub fn packed(&self) -> usize {
        self.state.lock().unwrap().packed
    }

    pub fn connections(&self) -> usize {
        self.state.lock().unwrap().connections
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.lock().unwrap().calls.clone()
    }
}

pub struct Connection {
    stream: TcpStream,
    abridged: bool,
    index: usize,
    key: AuthKey,
    state: Arc<Mutex<State>>,
    /// Shared by the fake's connections, since a client drops a message
    /// whose id it has seen.
    msg_ids: Arc<AtomicI64>,
    inited: bool,
}

impl Connection {
    async fn serve(mut self) {
        // Ends when the client hangs up, or when a handler says to.
        let _ = self.serve_inner().await;
    }

    async fn serve_inner(&mut self) -> std::io::Result<()> {
        // The client announces its framing first.
        let first = self.stream.read_u8().await?;
        self.abridged = first == 0xef;
        if !self.abridged {
            let mut rest = [0u8; 3];
            self.stream.read_exact(&mut rest).await?;
            assert_eq!(
                (first, rest),
                (0xee, [0xee; 3]),
                "the fake speaks abridged and intermediate"
            );
        }

        loop {
            let packet = self.read_frame().await?;
            if self.state.lock().unwrap().forget_key {
                self.write_frame(&(-404i32).to_le_bytes()).await?;
                continue;
            }

            let plaintext = decrypt_from(&packet, &self.key, Side::Client).expect("the client uses the session's key");
            let mut cursor = Cursor::new(&plaintext);
            let salt = i64::deserialize(&mut cursor).unwrap();
            let session_id = i64::deserialize(&mut cursor).unwrap();
            let msg_id = i64::deserialize(&mut cursor).unwrap();
            let seq_no = i32::deserialize(&mut cursor).unwrap();
            let len = u32::deserialize(&mut cursor).unwrap() as usize;
            let body = cursor.read(len).unwrap();

            if salt != SALT {
                self.state.lock().unwrap().refused_salts += 1;
                let refusal = boxed(&mt::BadServerSalt {
                    bad_msg_id: msg_id,
                    bad_msg_seqno: seq_no,
                    error_code: 48,
                    new_server_salt: SALT,
                });
                self.send(session_id, &refusal).await?;
                continue;
            }

            for (msg_id, body) in split_container(msg_id, body) {
                let Some(replies) = self.handle(msg_id, &body) else {
                    return Ok(());
                };
                for reply in replies {
                    self.send(session_id, &reply).await?;
                }
            }
        }
    }

    /// Returns what to send back, or `None` to hang up.
    fn handle(&mut self, msg_id: i64, body: &[u8]) -> Option<Vec<Vec<u8>>> {
        let unpacked;
        let body = if body[..4] == GZIP_PACKED.to_le_bytes() {
            // A long request comes packed, and the server unpacks it.
            let packed = Vec::<u8>::deserialize(&mut Cursor::new(&body[4..])).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&packed[..]), &mut out).unwrap();
            self.state.lock().unwrap().packed += 1;
            unpacked = out;
            &unpacked[..]
        } else {
            body
        };
        let id = u32::from_le_bytes(body[..4].try_into().unwrap());
        let mut state = self.state.lock().unwrap();
        if id == mt::MsgsAck::CONSTRUCTOR_ID {
            return Some(Vec::new());
        }
        if id == PING_DELAY_DISCONNECT {
            state.pings += 1;
            if !state.answer_pings {
                return Some(Vec::new());
            }
            let ping_id = i64::from_le_bytes(body[4..12].try_into().unwrap());
            return Some(vec![boxed(&mt::Pong { msg_id, ping_id })]);
        }

        let (init, query) = unwrap_init(body);
        self.inited |= init.is_some();
        if !self.inited {
            return Some(vec![rpc_error(msg_id, 400, "CONNECTION_NOT_INITED")]);
        }
        let call = Call {
            connection: self.index,
            msg_id,
            init,
            query,
        };
        state.calls.push(call.clone());
        let mut replies = Vec::new();
        for action in (state.handler)(&call) {
            match action {
                Action::Result(result) => replies.push(rpc_result(msg_id, &result)),
                Action::Error(code, message) => replies.push(rpc_error(msg_id, code, message)),
                Action::Push(body) => replies.push(body),
                Action::Close => return None,
            }
        }
        Some(replies)
    }

    async fn send(&mut self, session_id: i64, body: &[u8]) -> std::io::Result<()> {
        let mut plaintext = Vec::new();
        SALT.serialize(&mut plaintext);
        session_id.serialize(&mut plaintext);
        self.msg_ids.fetch_add(4, Ordering::Relaxed).serialize(&mut plaintext);
        1i32.serialize(&mut plaintext);
        (body.len() as i32).serialize(&mut plaintext);
        plaintext.extend_from_slice(body);
        let packet = encrypt_with(&plaintext, &self.key, Side::Server, &tg_crypto::random_array());
        self.write_frame(&packet).await
    }

    async fn read_frame(&mut self) -> std::io::Result<Vec<u8>> {
        let len = if self.abridged {
            match self.stream.read_u8().await? {
                0x7f => {
                    let mut words = [0u8; 4];
                    self.stream.read_exact(&mut words[..3]).await?;
                    u32::from_le_bytes(words) as usize * 4
                }
                words => words as usize * 4,
            }
        } else {
            self.stream.read_u32_le().await? as usize
        };
        let mut frame = vec![0u8; len];
        self.stream.read_exact(&mut frame).await?;
        Ok(frame)
    }

    async fn write_frame(&mut self, payload: &[u8]) -> std::io::Result<()> {
        let mut frame = Vec::with_capacity(payload.len() + 4);
        if self.abridged {
            let words = payload.len() / 4;
            if words < 127 {
                frame.push(words as u8);
            } else {
                frame.push(0x7f);
                frame.extend_from_slice(&(words as u32).to_le_bytes()[..3]);
            }
        } else {
            frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        }
        frame.extend_from_slice(payload);
        self.stream.write_all(&frame).await
    }
}

pub fn split_container(msg_id: i64, body: &[u8]) -> Vec<(i64, Vec<u8>)> {
    let mut cursor = Cursor::new(body);
    if u32::deserialize(&mut cursor).unwrap() != MSG_CONTAINER {
        return vec![(msg_id, body.to_vec())];
    }
    let count = i32::deserialize(&mut cursor).unwrap();
    (0..count)
        .map(|_| {
            let msg_id = i64::deserialize(&mut cursor).unwrap();
            let _seq_no = i32::deserialize(&mut cursor).unwrap();
            let len = u32::deserialize(&mut cursor).unwrap() as usize;
            (msg_id, cursor.read(len).unwrap().to_vec())
        })
        .collect()
}

/// Takes `invokeWithLayer(initConnection(query))` apart, if that is what the body is.
pub fn unwrap_init(body: &[u8]) -> (Option<Init>, Vec<u8>) {
    let mut cursor = Cursor::new(body);
    if u32::deserialize(&mut cursor).unwrap() != INVOKE_WITH_LAYER {
        return (None, body.to_vec());
    }
    let layer = i32::deserialize(&mut cursor).unwrap();
    assert_eq!(u32::deserialize(&mut cursor).unwrap(), INIT_CONNECTION);
    assert_eq!(i32::deserialize(&mut cursor).unwrap(), 0, "no optional fields");
    let api_id = i32::deserialize(&mut cursor).unwrap();
    let device_model = String::deserialize(&mut cursor).unwrap();
    let _system_version = String::deserialize(&mut cursor).unwrap();
    let _app_version = String::deserialize(&mut cursor).unwrap();
    let _system_lang_code = String::deserialize(&mut cursor).unwrap();
    let _lang_pack = String::deserialize(&mut cursor).unwrap();
    let lang_code = String::deserialize(&mut cursor).unwrap();
    let init = Init {
        layer,
        api_id,
        device_model,
        lang_code,
    };
    (Some(init), cursor.read_to_end().to_vec())
}

pub fn boxed<T: Identifiable + Serializable>(value: &T) -> Vec<u8> {
    let mut body = Vec::new();
    T::CONSTRUCTOR_ID.serialize(&mut body);
    value.serialize(&mut body);
    body
}

pub fn rpc_result(req_msg_id: i64, result: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    RPC_RESULT.serialize(&mut body);
    req_msg_id.serialize(&mut body);
    body.extend_from_slice(result);
    body
}

pub fn rpc_error(req_msg_id: i64, code: i32, message: &str) -> Vec<u8> {
    let error = mt::RpcError {
        error_code: code,
        error_message: message.as_bytes().to_vec(),
    };
    rpc_result(req_msg_id, &boxed(&error))
}

pub fn nearest_dc(this_dc: i32) -> Vec<u8> {
    let nearest: enums::NearestDc = types::NearestDc {
        country: "NL".into(),
        this_dc,
        nearest_dc: 4,
    }
    .into();
    nearest.to_bytes()
}

/// A configuration that sends each data centre's traffic to its fake.
pub fn config(dcs: &[(i32, &FakeDc)]) -> Config {
    let mut config = Config::new(API_ID, "hash");
    config.transport = TransportKind::Intermediate;
    config.device_model = "test rig".into();
    config.dc_addresses = dcs.iter().map(|(id, dc)| (*id, dc.address)).collect::<HashMap<_, _>>();
    config
}

/// A session that already has its keys, as after an earlier run.
pub fn session(dc_id: i32, keys: &[i32]) -> SessionData {
    SessionData {
        dc_id: Some(dc_id),
        test_mode: false,
        auth_keys: keys.iter().map(|id| (*id, key(*id))).collect(),
        ..Default::default()
    }
}

pub async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A user with an access hash, a first name and a username.
pub fn fake_user(id: i64, hash: i64, name: &str, username: &str) -> enums::User {
    const ACCESS_HASH: u32 = 1 << 0;
    const FIRST_NAME: u32 = 1 << 1;
    const USERNAME: u32 = 1 << 3;
    let mut bytes = Vec::new();
    0xb1b8cc83u32.serialize(&mut bytes);
    (ACCESS_HASH | FIRST_NAME | USERNAME).serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    hash.serialize(&mut bytes);
    name.serialize(&mut bytes);
    username.serialize(&mut bytes);
    enums::User::from_bytes(&bytes).unwrap()
}

/// A channel, or with `megagroup` a supergroup, with a username.
pub fn fake_channel(id: i64, hash: i64, title: &str, username: &str, megagroup: bool) -> enums::Chat {
    const BROADCAST: u32 = 1 << 5;
    const USERNAME: u32 = 1 << 6;
    const MEGAGROUP: u32 = 1 << 8;
    const ACCESS_HASH: u32 = 1 << 13;
    let kind = if megagroup { MEGAGROUP } else { BROADCAST };
    let mut bytes = Vec::new();
    0x7ad15240u32.serialize(&mut bytes);
    (kind | USERNAME | ACCESS_HASH).serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    hash.serialize(&mut bytes);
    title.serialize(&mut bytes);
    username.serialize(&mut bytes);
    0x37c1011cu32.serialize(&mut bytes);
    1_600_000_000i32.serialize(&mut bytes);
    enums::Chat::from_bytes(&bytes).unwrap()
}

/// A basic group.
pub fn fake_group(id: i64, title: &str, members: i32) -> enums::Chat {
    let mut bytes = Vec::new();
    0x41cbf256u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    title.serialize(&mut bytes);
    0x37c1011cu32.serialize(&mut bytes);
    members.serialize(&mut bytes);
    1_600_000_000i32.serialize(&mut bytes);
    1i32.serialize(&mut bytes);
    enums::Chat::from_bytes(&bytes).unwrap()
}

/// An incoming message with text.
pub fn fake_message(id: i32, peer: enums::Peer, date: i32, text: &str) -> enums::Message {
    let mut bytes = Vec::new();
    0x7600b9d3u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    0u32.serialize(&mut bytes);
    id.serialize(&mut bytes);
    peer.serialize(&mut bytes);
    date.serialize(&mut bytes);
    text.serialize(&mut bytes);
    enums::Message::from_bytes(&bytes).unwrap()
}

/// `peerNotifySettings` with nothing set.
pub fn no_notify_settings(bytes: &mut Vec<u8>) {
    0x99622c0cu32.serialize(bytes);
    0u32.serialize(bytes);
}
