//! Runs the client against a data centre that the test plays, on loopback.
//!
//! The fake speaks real MTProto under a key that the session is given, so
//! everything after the key exchange is the code that runs against Telegram.
//! The key exchange itself needs one of Telegram's private keys to answer,
//! and is covered by `tg-mtproto`'s own tests and by the live example.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use tg_client::{Client, Config, Error, SessionData, TransportKind, Update};
use tg_crypto::message::{decrypt_from, encrypt_with, Side};
use tg_crypto::AuthKey;
use tg_mtproto::transport;
use tg_tl::mtproto::types as mt;
use tg_tl::{enums, functions, types, Cursor, Deserializable, Identifiable, Serializable};

const MSG_CONTAINER: u32 = 0x73f1f8dc;
const RPC_RESULT: u32 = 0xf35c6d01;
const INVOKE_WITH_LAYER: u32 = 0xda9b0d0d;
const INIT_CONNECTION: u32 = 0xc1cd5ea9;
const PING_DELAY_DISCONNECT: u32 = 0xf3427b8c;
/// The salt that the fake insists on. A client that connects with a saved
/// key doesn't know it, so every connection starts with a refusal.
const SALT: i64 = 0x5a17_5a17;
const API_ID: i32 = 4242;

fn key(dc_id: i32) -> [u8; 256] {
    core::array::from_fn(|i| (i as i32 * 13 + dc_id) as u8)
}

/// What `initConnection` said.
#[derive(Debug, Clone, PartialEq)]
struct Init {
    layer: i32,
    api_id: i32,
    device_model: String,
    lang_code: String,
}

/// An API call that reached the fake.
#[derive(Debug, Clone)]
struct Call {
    /// Which of the fake's connections it came on, from zero.
    connection: usize,
    msg_id: i64,
    init: Option<Init>,
    /// The request itself, out of its wrappers.
    query: Vec<u8>,
}

impl Call {
    fn is<T: Identifiable>(&self) -> bool {
        self.query[..4] == T::CONSTRUCTOR_ID.to_le_bytes()
    }
}

/// What the fake does about a call.
enum Action {
    Result(Vec<u8>),
    Error(i32, &'static str),
    /// Sends a message that answers nothing.
    Push(Vec<u8>),
    /// Closes the connection without another word.
    Close,
}

type Handler = Box<dyn FnMut(&Call) -> Vec<Action> + Send>;

struct State {
    connections: usize,
    calls: Vec<Call>,
    refused_salts: usize,
    pings: usize,
    answer_pings: bool,
    /// Answer everything with the transport's "no such key" error.
    forget_key: bool,
    handler: Handler,
}

struct FakeDc {
    address: SocketAddr,
    state: Arc<Mutex<State>>,
}

impl FakeDc {
    async fn start(dc_id: i32, handler: impl FnMut(&Call) -> Vec<Action> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State {
            connections: 0,
            calls: Vec::new(),
            refused_salts: 0,
            pings: 0,
            answer_pings: true,
            forget_key: false,
            handler: Box::new(handler),
        }));
        let shared = state.clone();
        let msg_ids = Arc::new(AtomicI64::new(0x6000_0000_0000_0001));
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

    fn connections(&self) -> usize {
        self.state.lock().unwrap().connections
    }

    fn calls(&self) -> Vec<Call> {
        self.state.lock().unwrap().calls.clone()
    }
}

struct Connection {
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

fn split_container(msg_id: i64, body: &[u8]) -> Vec<(i64, Vec<u8>)> {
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
fn unwrap_init(body: &[u8]) -> (Option<Init>, Vec<u8>) {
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

fn boxed<T: Identifiable + Serializable>(value: &T) -> Vec<u8> {
    let mut body = Vec::new();
    T::CONSTRUCTOR_ID.serialize(&mut body);
    value.serialize(&mut body);
    body
}

fn rpc_result(req_msg_id: i64, result: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    RPC_RESULT.serialize(&mut body);
    req_msg_id.serialize(&mut body);
    body.extend_from_slice(result);
    body
}

fn rpc_error(req_msg_id: i64, code: i32, message: &str) -> Vec<u8> {
    let error = mt::RpcError {
        error_code: code,
        error_message: message.as_bytes().to_vec(),
    };
    rpc_result(req_msg_id, &boxed(&error))
}

fn nearest_dc(this_dc: i32) -> Vec<u8> {
    let nearest: enums::NearestDc = types::NearestDc {
        country: "NL".into(),
        this_dc,
        nearest_dc: 4,
    }
    .into();
    nearest.to_bytes()
}

/// A configuration that sends each data centre's traffic to its fake.
fn config(dcs: &[(i32, &FakeDc)]) -> Config {
    let mut config = Config::new(API_ID, "hash");
    config.transport = TransportKind::Intermediate;
    config.device_model = "test rig".into();
    config.dc_addresses = dcs.iter().map(|(id, dc)| (*id, dc.address)).collect::<HashMap<_, _>>();
    config
}

/// A session that already has its keys, as after an earlier run.
fn session(dc_id: i32, keys: &[i32]) -> SessionData {
    SessionData {
        dc_id: Some(dc_id),
        test_mode: false,
        auth_keys: keys.iter().map(|id| (*id, key(*id))).collect(),
    }
}

async fn eventually(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_request_returns_its_typed_result() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(
        (nearest.country.as_str(), nearest.this_dc, nearest.nearest_dc),
        ("NL", 2, 4)
    );

    // The first request says which application this is. The client didn't
    // know the salt, so it took two tries, and the fake only counts the second.
    let calls = dc.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(dc.state.lock().unwrap().refused_salts, 1);
    assert!(calls[0].is::<functions::help::GetNearestDc>());
    assert_eq!(
        calls[0].init,
        Some(Init {
            layer: tg_tl::LAYER,
            api_id: API_ID,
            device_model: "test rig".into(),
            lang_code: "en".into(),
        })
    );

    // Once that worked, requests go as they are.
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    let calls = dc.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].init, None);
    assert_eq!(calls[1].query, functions::help::GetNearestDc {}.to_bytes());
    assert_eq!(dc.connections(), 1);
}

#[tokio::test]
async fn the_abridged_framing_works_too() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut config = config(&[(2, &dc)]);
    config.transport = TransportKind::Abridged;
    let client = Client::connect(config, session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(dc.calls().len(), 1);
}

#[tokio::test]
async fn an_error_from_the_server_is_typed() {
    let dc = FakeDc::start(2, |_| vec![Action::Error(400, "PHONE_NUMBER_INVALID")]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    let Error::Rpc(error) = error else {
        panic!("not an rpc error: {error:?}");
    };
    assert_eq!(error.code, 400);
    assert!(error.is("PHONE_NUMBER_INVALID"));
    assert_eq!(error.to_string(), "rpc error 400: PHONE_NUMBER_INVALID");
    // Nothing about that error is worth another try.
    assert_eq!(dc.calls().len(), 1);
}

#[tokio::test]
async fn a_short_flood_wait_is_waited_out() {
    let mut seen = 0;
    let dc = FakeDc::start(2, move |_| {
        seen += 1;
        match seen {
            1 => vec![Action::Error(420, "FLOOD_WAIT_1")],
            _ => vec![Action::Result(nearest_dc(2))],
        }
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let started = Instant::now();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "waited only {:?}",
        started.elapsed()
    );
    assert_eq!(dc.calls().len(), 2);
}

#[tokio::test]
async fn a_long_flood_wait_is_an_error() {
    let dc = FakeDc::start(2, |_| vec![Action::Error(420, "FLOOD_WAIT_3600")]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let started = Instant::now();
    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(1));
    let Error::Rpc(error) = error else {
        panic!("not an rpc error: {error:?}");
    };
    assert_eq!(error.wait(), Some(Duration::from_secs(3600)));
    assert_eq!(dc.calls().len(), 1);
}

#[tokio::test]
async fn a_lost_connection_is_opened_again_and_the_request_sent_again() {
    let dc = FakeDc::start(2, |call| match call.connection {
        0 => vec![Action::Close],
        _ => vec![Action::Result(nearest_dc(2))],
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    let calls = dc.calls();
    assert_eq!(dc.connections(), 2);
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].connection, calls[1].connection), (0, 1));
    // The same message, so that a server that already ran it doesn't run it again.
    assert_eq!(calls[0].msg_id, calls[1].msg_id);
    assert_eq!(calls[0].query, calls[1].query);
    assert!(calls[1].init.is_some());
}

#[tokio::test]
async fn the_session_moves_when_the_server_says_where_the_account_is() {
    let dc2 = FakeDc::start(2, |_| vec![Action::Error(303, "PHONE_MIGRATE_4")]).await;
    let dc4 = FakeDc::start(4, |_| vec![Action::Result(nearest_dc(4))]).await;
    let client = Client::connect(config(&[(2, &dc2), (4, &dc4)]), session(2, &[2, 4]))
        .await
        .unwrap();
    assert_eq!(client.dc_id().await, 2);

    let enums::NearestDc::NearestDc(nearest) = client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(nearest.this_dc, 4);

    assert_eq!(client.dc_id().await, 4);
    assert_eq!(client.session().await.dc_id, Some(4));
    assert_eq!(dc2.calls().len(), 1);
    // The new connection has to say which application this is, again.
    let calls = dc4.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].init.as_ref().map(|init| init.api_id), Some(API_ID));

    // And that is where requests go from now on.
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!((dc2.calls().len(), dc4.calls().len()), (1, 2));
}

#[tokio::test]
async fn requests_from_many_tasks_share_one_connection() {
    let dc = FakeDc::start(2, |call| {
        // Answers with the version that was asked about, so that an answer
        // can be told from the others.
        let request_version = call.query[4..8].to_vec();
        let answer: enums::messages::DhConfig = types::messages::DhConfigNotModified {
            random: request_version,
        }
        .into();
        vec![Action::Result(answer.to_bytes())]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let tasks: Vec<_> = (0..50)
        .map(|version| {
            let client = client.clone();
            tokio::spawn(async move {
                let request = functions::messages::GetDhConfig {
                    version,
                    random_length: 0,
                };
                (version, client.invoke(&request).await.unwrap())
            })
        })
        .collect();
    for task in tasks {
        let (version, answer) = task.await.unwrap();
        let enums::messages::DhConfig::NotModified(answer) = answer else {
            panic!("not the answer that the fake gives");
        };
        assert_eq!(answer.random, version.to_le_bytes());
    }
    assert_eq!(dc.connections(), 1);
    assert_eq!(dc.calls().len(), 50);
}

#[tokio::test]
async fn updates_reach_whoever_asks_for_them() {
    let update: enums::Updates = types::UpdateShort {
        update: enums::Update::Config,
        date: 1_700_000_000,
    }
    .into();
    let pushed = update.clone();
    let dc = FakeDc::start(2, move |_| {
        vec![Action::Push(pushed.to_bytes()), Action::Result(nearest_dc(2))]
    })
    .await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    let received = tokio::time::timeout(Duration::from_secs(5), client.next_update())
        .await
        .unwrap();
    assert_eq!(received, Some(Update::Updates(Box::new(update))));
}

#[tokio::test]
async fn a_key_that_the_server_forgot_fails_requests_until_it_is_back() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    dc.state.lock().unwrap().forget_key = true;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();

    let error = client.invoke(&functions::help::GetNearestDc {}).await.unwrap_err();
    let Error::Disconnected { cause: Some(cause) } = &error else {
        panic!("not a lost connection: {error:?}");
    };
    assert!(
        matches!(**cause, Error::Transport(transport::Error::Status(-404))),
        "the cause is {cause:?}"
    );
    // A new connection would hear the same, so there was only one.
    assert_eq!(dc.connections(), 1);

    // The next request starts over.
    dc.state.lock().unwrap().forget_key = false;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(dc.connections(), 2);
}

#[tokio::test]
async fn pings_keep_the_connection_checked() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let mut config = config(&[(2, &dc)]);
    config.ping_interval = Duration::from_millis(100);
    let client = Client::connect(config, session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    eventually("three pings were sent", || dc.state.lock().unwrap().pings >= 3).await;
    // They were answered, so the connection stayed.
    assert_eq!(dc.connections(), 1);

    // A server that stops answering is taken for gone.
    dc.state.lock().unwrap().answer_pings = false;
    eventually("the client connected again", || dc.connections() >= 2).await;
    dc.state.lock().unwrap().answer_pings = true;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
}

#[tokio::test]
async fn a_closed_client_connects_again_for_the_next_request() {
    let dc = FakeDc::start(2, |_| vec![Action::Result(nearest_dc(2))]).await;
    let client = Client::connect(config(&[(2, &dc)]), session(2, &[2])).await.unwrap();
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();

    client.disconnect().await;
    client.invoke(&functions::help::GetNearestDc {}).await.unwrap();
    assert_eq!(dc.connections(), 2);
}

#[tokio::test]
async fn keys_for_the_other_servers_are_refused() {
    let dc = FakeDc::start(2, |_| vec![]).await;
    let mut config = config(&[(2, &dc)]);
    config.test_mode = true;
    let error = Client::connect(config, session(2, &[2])).await.err().unwrap();
    assert!(matches!(error, Error::SessionModeMismatch), "{error:?}");
    assert_eq!(dc.connections(), 0);
}

#[tokio::test]
async fn a_server_that_is_not_there_is_an_error() {
    // Bind and drop, to get a port that nothing listens on.
    let address = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
    let mut config = Config::new(API_ID, "hash");
    config.dc_addresses.insert(2, address);
    let error = Client::connect(config, session(2, &[2])).await.err().unwrap();
    assert!(matches!(error, Error::Io(_)), "{error:?}");
}
