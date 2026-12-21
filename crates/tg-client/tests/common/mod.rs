//! A data centre that the tests play, on loopback.
#![allow(dead_code)]

pub mod password;
#[allow(unused_imports)]
pub use password::PasswordServer;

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
use tg_tl::mtproto::functions as mt_fn;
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
    /// The MTProxy that the client said it came through.
    pub proxy: Option<(String, i32)>,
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
    /// The MTProxy secret that obfuscated connections are keyed with.
    pub proxy_secret: Option<[u8; 16]>,
    /// Each connection's framing, and the data centre that an obfuscated
    /// one named.
    pub framings: Vec<(Framing, Option<i16>)>,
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
            proxy_secret: None,
            framings: Vec::new(),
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
                    framing: Framing::Abridged,
                    decrypt: None,
                    encrypt: None,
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

/// How a connection frames its packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    Abridged,
    Intermediate,
    Padded,
}

pub struct Connection {
    stream: TcpStream,
    framing: Framing,
    /// The obfuscation's ciphers, for an obfuscated connection.
    decrypt: Option<tg_crypto::aes::Ctr>,
    encrypt: Option<tg_crypto::aes::Ctr>,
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
        // The client announces its framing first, or sends the 64 bytes
        // that key an obfuscated stream and name the framing inside it.
        let mut start = [0u8; 4];
        self.stream.read_exact(&mut start[..1]).await?;
        let mut obfuscated_dc = None;
        if start[0] == 0xef {
            self.framing = Framing::Abridged;
        } else {
            self.stream.read_exact(&mut start[1..]).await?;
            match start {
                [0xee, 0xee, 0xee, 0xee] => self.framing = Framing::Intermediate,
                [0xdd, 0xdd, 0xdd, 0xdd] => self.framing = Framing::Padded,
                _ => {
                    let mut init = [0u8; 64];
                    init[..4].copy_from_slice(&start);
                    self.stream.read_exact(&mut init[4..]).await?;
                    let secret = self.state.lock().unwrap().proxy_secret;
                    let (client_send, client_receive) = tg_mtproto::transport::keys(&init, secret.as_ref());
                    let mut decrypt = tg_crypto::aes::Ctr::new(&client_send.0, &client_send.1);
                    let mut plain = init;
                    decrypt.apply(&mut plain);
                    self.framing = match plain[56..60] {
                        [0xef, 0xef, 0xef, 0xef] => Framing::Abridged,
                        [0xee, 0xee, 0xee, 0xee] => Framing::Intermediate,
                        [0xdd, 0xdd, 0xdd, 0xdd] => Framing::Padded,
                        // Wrong keys: what a proxy does with a client that
                        // doesn't know its secret.
                        _ => return Ok(()),
                    };
                    obfuscated_dc = Some(i16::from_le_bytes(plain[60..62].try_into().unwrap()));
                    self.decrypt = Some(decrypt);
                    self.encrypt = Some(tg_crypto::aes::Ctr::new(&client_receive.0, &client_receive.1));
                }
            }
        }
        self.state.lock().unwrap().framings.push((self.framing, obfuscated_dc));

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
        // MTProto's own requests need no `initConnection`.
        let service = [
            mt_fn::Ping::CONSTRUCTOR_ID,
            mt_fn::GetFutureSalts::CONSTRUCTOR_ID,
            mt_fn::DestroySession::CONSTRUCTOR_ID,
            mt_fn::RpcDropAnswer::CONSTRUCTOR_ID,
        ]
        .contains(&id);
        if !self.inited && !service {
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

    async fn read_raw(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        self.stream.read_exact(buf).await?;
        if let Some(decrypt) = &mut self.decrypt {
            decrypt.apply(buf);
        }
        Ok(())
    }

    async fn read_frame(&mut self) -> std::io::Result<Vec<u8>> {
        let len = if self.framing == Framing::Abridged {
            let mut first = [0u8; 1];
            self.read_raw(&mut first).await?;
            match first[0] {
                0x7f => {
                    let mut words = [0u8; 4];
                    self.read_raw(&mut words[..3]).await?;
                    u32::from_le_bytes(words) as usize * 4
                }
                words => words as usize * 4,
            }
        } else {
            let mut len = [0u8; 4];
            self.read_raw(&mut len).await?;
            u32::from_le_bytes(len) as usize
        };
        let mut frame = vec![0u8; len];
        self.read_raw(&mut frame).await?;
        if self.framing == Framing::Padded {
            // Everything here is encrypted: 24 bytes and whole blocks.
            frame.truncate(24 + (len - 24) / 16 * 16);
        }
        Ok(frame)
    }

    async fn write_frame(&mut self, payload: &[u8]) -> std::io::Result<()> {
        let mut frame = Vec::with_capacity(payload.len() + 4);
        match self.framing {
            Framing::Abridged => {
                let words = payload.len() / 4;
                if words < 127 {
                    frame.push(words as u8);
                } else {
                    frame.push(0x7f);
                    frame.extend_from_slice(&(words as u32).to_le_bytes()[..3]);
                }
                frame.extend_from_slice(payload);
            }
            Framing::Intermediate => {
                frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                frame.extend_from_slice(payload);
            }
            Framing::Padded => {
                // Some padding, which the client has to see past.
                let padding = 1 + payload.len() % 15;
                frame.extend_from_slice(&((payload.len() + padding) as u32).to_le_bytes());
                frame.extend_from_slice(payload);
                frame.extend(std::iter::repeat(0xa5).take(padding));
            }
        }
        if let Some(encrypt) = &mut self.encrypt {
            encrypt.apply(&mut frame);
        }
        self.stream.write_all(&frame).await
    }
}

/// A SOCKS5 proxy, or one that takes HTTP `CONNECT`, on a local port: it
/// connects where it is asked and copies bytes both ways. It wants a login
/// when given one, and records where it connected to.
pub struct FakeProxy {
    pub address: SocketAddr,
    pub targets: Arc<Mutex<Vec<SocketAddr>>>,
}

impl FakeProxy {
    pub async fn socks5(login: Option<(&'static str, &'static str)>) -> Self {
        Self::start(true, login).await
    }

    pub async fn http(login: Option<(&'static str, &'static str)>) -> Self {
        Self::start(false, login).await
    }

    async fn start(socks: bool, login: Option<(&'static str, &'static str)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let targets: Arc<Mutex<Vec<SocketAddr>>> = Arc::default();
        let log = targets.clone();
        tokio::spawn(async move {
            loop {
                let (mut client, _) = listener.accept().await.unwrap();
                let log = log.clone();
                tokio::spawn(async move {
                    let target = if socks {
                        socks5_handshake(&mut client, login).await
                    } else {
                        http_handshake(&mut client, login).await
                    };
                    let Some(target) = target else {
                        return;
                    };
                    log.lock().unwrap().push(target);
                    let mut server = TcpStream::connect(target).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                });
            }
        });
        Self { address, targets }
    }
}

async fn socks5_handshake(client: &mut TcpStream, login: Option<(&str, &str)>) -> Option<SocketAddr> {
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await.ok()?;
    assert_eq!(head[0], 5, "SOCKS version 5");
    let mut methods = vec![0u8; head[1] as usize];
    client.read_exact(&mut methods).await.ok()?;
    match login {
        None => client.write_all(&[5, 0]).await.ok()?,
        Some((user, password)) => {
            assert!(methods.contains(&2), "a login is offered");
            client.write_all(&[5, 2]).await.ok()?;
            let mut version_and_len = [0u8; 2];
            client.read_exact(&mut version_and_len).await.ok()?;
            let mut got_user = vec![0u8; version_and_len[1] as usize];
            client.read_exact(&mut got_user).await.ok()?;
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await.ok()?;
            let mut got_password = vec![0u8; len[0] as usize];
            client.read_exact(&mut got_password).await.ok()?;
            let ok = got_user == user.as_bytes() && got_password == password.as_bytes();
            client.write_all(&[1, if ok { 0 } else { 1 }]).await.ok()?;
            if !ok {
                return None;
            }
        }
    }
    let mut request = [0u8; 4];
    client.read_exact(&mut request).await.ok()?;
    assert_eq!((request[1], request[3]), (1, 1), "CONNECT to an IPv4 address");
    let mut ip = [0u8; 4];
    client.read_exact(&mut ip).await.ok()?;
    let mut port = [0u8; 2];
    client.read_exact(&mut port).await.ok()?;
    // Bound to a domain name, which the client has to skip.
    client
        .write_all(&[5, 0, 0, 3, 4, b'p', b'r', b'o', b'x', 0, 80])
        .await
        .ok()?;
    Some(SocketAddr::from((ip, u16::from_be_bytes(port))))
}

async fn http_handshake(client: &mut TcpStream, login: Option<(&str, &str)>) -> Option<SocketAddr> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8; 1];
        client.read_exact(&mut byte).await.ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let target = head.strip_prefix("CONNECT ")?.split_whitespace().next()?.parse().ok()?;
    if let Some((user, password)) = login {
        let expected = format!("{user}:{password}");
        let authorized = head.lines().any(|line| {
            line.strip_prefix("Proxy-Authorization: Basic ")
                .is_some_and(|encoded| decode_base64(encoded) == expected.as_bytes())
        });
        if !authorized {
            client
                .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                .await
                .ok()?;
            return None;
        }
    }
    client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await
        .ok()?;
    Some(target)
}

fn decode_base64(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut n, mut bits) = (0u32, 0);
    for byte in text.trim().trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        n = n << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    out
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
    let flags = i32::deserialize(&mut cursor).unwrap();
    assert_eq!(flags & !1, 0, "no optional fields but the proxy");
    let api_id = i32::deserialize(&mut cursor).unwrap();
    let device_model = String::deserialize(&mut cursor).unwrap();
    let _system_version = String::deserialize(&mut cursor).unwrap();
    let _app_version = String::deserialize(&mut cursor).unwrap();
    let _system_lang_code = String::deserialize(&mut cursor).unwrap();
    let _lang_pack = String::deserialize(&mut cursor).unwrap();
    let lang_code = String::deserialize(&mut cursor).unwrap();
    let proxy = (flags & 1 != 0).then(|| {
        let enums::InputClientProxy::InputClientProxy(proxy) =
            enums::InputClientProxy::deserialize(&mut cursor).unwrap();
        (proxy.address, proxy.port)
    });
    let init = Init {
        layer,
        api_id,
        device_model,
        lang_code,
        proxy,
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
