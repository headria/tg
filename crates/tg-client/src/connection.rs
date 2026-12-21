//! Ways to exchange packets with a data centre.
//!
//! A `Connection` sends and receives whole MTProto packets. Over TCP it
//! frames them on a stream. Over HTTPS (the `http` feature) each packet is
//! the body of a POST, and the server's packets come back as the responses.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use tg_mtproto::fake_tls::{self, Records};
use tg_mtproto::transport::{
    Abridged, Full, Intermediate, Obfuscated, ObfuscatedFraming, PaddedIntermediate, Transport,
};
use tg_mtproto::{authentication, plain, MsgIdGenerator};

use crate::proxy::Proxy;

use crate::{dc, Error};

/// How packets travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportKind {
    /// TCP with the lightest framing: one byte per packet for most packets.
    #[default]
    Abridged,
    /// TCP with a four-byte length before each packet.
    Intermediate,
    /// The intermediate framing with random padding after each packet, so
    /// that sizes say less.
    PaddedIntermediate,
    /// TCP with a length, a sequence number and a checksum around each packet.
    Full,
    /// HTTPS, for networks that let nothing else out. Slower than TCP, and
    /// the server can only speak when asked. Needs the `http` feature.
    Http,
}

/// Opens connections to data centres.
#[derive(Clone)]
pub(crate) struct Connector {
    pub kind: TransportKind,
    /// Whether TCP framings are hidden behind obfuscation.
    pub obfuscate: bool,
    pub proxy: Option<Proxy>,
    pub test_mode: bool,
    /// Whether the built-in addresses used are IPv6 ones.
    pub ipv6: bool,
    pub connect_timeout: Duration,
    /// Addresses to use in place of the built-in ones.
    pub addresses: Arc<HashMap<i32, SocketAddr>>,
    #[cfg(feature = "http")]
    pub http: reqwest::Client,
}

impl Connector {
    pub fn new(
        kind: TransportKind,
        obfuscate: bool,
        proxy: Option<Proxy>,
        test_mode: bool,
        ipv6: bool,
        connect_timeout: Duration,
        addresses: HashMap<i32, SocketAddr>,
    ) -> Result<Self, Error> {
        #[cfg(not(feature = "http"))]
        if kind == TransportKind::Http {
            return Err(Error::TransportUnavailable("http"));
        }
        let mtproxy = matches!(proxy, Some(Proxy::MtProxy { .. }));
        if kind == TransportKind::Full && (obfuscate || mtproxy) {
            return Err(Error::TransportUnavailable("full framing, obfuscated"));
        }
        if kind == TransportKind::Http && (obfuscate || mtproxy) {
            return Err(Error::TransportUnavailable("http, obfuscated"));
        }
        #[cfg(feature = "http")]
        let http = {
            let mut builder = reqwest::Client::builder().connect_timeout(connect_timeout);
            if let Some(proxy) = proxy.as_ref().filter(|_| kind == TransportKind::Http) {
                let proxy = reqwest::Proxy::all(proxy.url()?).map_err(|error| Error::Proxy(error.to_string()))?;
                builder = builder.proxy(proxy);
            }
            builder.build().map_err(|error| Error::Http(error.to_string()))?
        };
        Ok(Self {
            kind,
            obfuscate,
            proxy,
            test_mode,
            ipv6,
            connect_timeout,
            addresses: Arc::new(addresses),
            #[cfg(feature = "http")]
            http,
        })
    }

    /// The framing, and the obfuscation around it if there is one.
    fn transport(&self, dc_id: i32) -> Box<dyn Transport + Send> {
        let framing = match self.kind {
            TransportKind::Abridged => ObfuscatedFraming::Abridged,
            TransportKind::Intermediate => ObfuscatedFraming::Intermediate,
            _ => ObfuscatedFraming::PaddedIntermediate,
        };
        let seed = || u64::from_le_bytes(tg_crypto::random_array());
        // The data centre that an MTProxy forwards to, which it reads from
        // the first bytes; test servers are 10000 on.
        let dc = (if self.test_mode { dc_id + 10_000 } else { dc_id }) as i16;
        match &self.proxy {
            Some(Proxy::MtProxy { secret, padded, .. }) => {
                let framing = if *padded {
                    ObfuscatedFraming::PaddedIntermediate
                } else {
                    framing
                };
                Box::new(Obfuscated::new(framing, dc, Some(secret), tg_crypto::random_array()))
            }
            _ if self.obfuscate => Box::new(Obfuscated::new(framing, dc, None, tg_crypto::random_array())),
            _ => match self.kind {
                TransportKind::Abridged => Box::new(Abridged::new()),
                TransportKind::Intermediate => Box::new(Intermediate::new()),
                TransportKind::PaddedIntermediate => Box::new(PaddedIntermediate::new(seed())),
                _ => Box::new(Full::new()),
            },
        }
    }

    pub async fn connect(&self, dc_id: i32) -> Result<Connection, Error> {
        self.connect_at(dc_id, None).await
    }

    /// Connects to a data centre at an address of its own, as a CDN's,
    /// unless the configuration gives one.
    pub async fn connect_at(&self, dc_id: i32, address: Option<SocketAddr>) -> Result<Connection, Error> {
        if self.kind == TransportKind::Http {
            #[cfg(feature = "http")]
            {
                let url = match self.addresses.get(&dc_id) {
                    Some(address) => format!("http://{address}/api"),
                    None => dc::https_url(dc_id, self.test_mode).ok_or(Error::UnknownDc(dc_id))?,
                };
                return Ok(Connection::Http(http::HttpConnection::new(self.http.clone(), url)));
            }
            #[cfg(not(feature = "http"))]
            return Err(Error::TransportUnavailable("http"));
        }
        let transport = self.transport(dc_id);
        let address = match self.addresses.get(&dc_id).copied().or(address) {
            Some(address) => address,
            None => dc::tcp_address(dc_id, self.test_mode, self.ipv6).ok_or(Error::UnknownDc(dc_id))?,
        };
        let stream = match &self.proxy {
            Some(proxy) => timeout(self.connect_timeout, proxy.connect(address))
                .await
                .map_err(|_| timed_out("connecting through the proxy"))??,
            None => timeout(self.connect_timeout, TcpStream::connect(address))
                .await
                .map_err(|_| timed_out("connecting"))??,
        };
        stream.set_nodelay(true)?;
        let mut connection = TcpConnection {
            stream,
            transport,
            incoming: Vec::with_capacity(4096),
            outgoing: Vec::new(),
            tls: None,
        };
        if let Some(Proxy::MtProxy {
            secret,
            domain: Some(domain),
            ..
        }) = &self.proxy
        {
            let raw = timeout(
                self.connect_timeout,
                tls_handshake(&mut connection.stream, secret, domain),
            )
            .await
            .map_err(|_| timed_out("the imitation TLS handshake"))??;
            let mut tls = Tls {
                records: Records::new(),
                raw,
                wrapped: Vec::new(),
            };
            // Whatever came along with the answer is the stream's start.
            tls.records
                .unwrap(&mut tls.raw, &mut connection.incoming)
                .map_err(tls_error)?;
            connection.transport.receive(&mut connection.incoming[..]);
            connection.tls = Some(tls);
        }
        Ok(Connection::Tcp(connection))
    }
}

/// Runs the key exchange on a connection. `dc` is the number that the
/// exchange names, `keys` replace Telegram's public keys, and `expires_in`
/// makes a temporary key that lives that many seconds.
pub(crate) async fn create_auth_key(
    conn: &mut Connection,
    dc: i32,
    keys: Option<Vec<tg_crypto::rsa::PublicKey>>,
    step_timeout: Duration,
    expires_in: Option<i32>,
) -> Result<authentication::Finished, Error> {
    async fn exchange(
        conn: &mut Connection,
        msg_ids: &mut MsgIdGenerator,
        request: &[u8],
        step_timeout: Duration,
    ) -> Result<Vec<u8>, Error> {
        conn.send(&plain::pack(msg_ids.generate(), request)).await?;
        let response = timeout(step_timeout, conn.recv()).await.map_err(|_| {
            Error::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the key exchange timed out",
            ))
        })??;
        Ok(plain::unpack(&response)?.to_vec())
    }
    /// The steps factorize a number and raise large numbers to large powers,
    /// which takes long enough to keep off the tasks that serve connections.
    async fn compute<T: Send + 'static>(
        work: impl FnOnce() -> Result<T, authentication::Error> + Send + 'static,
    ) -> Result<T, Error> {
        match tokio::task::spawn_blocking(work).await {
            Ok(result) => Ok(result?),
            Err(panic) => std::panic::resume_unwind(panic.into_panic()),
        }
    }

    let mut msg_ids = MsgIdGenerator::new(0);
    let (request, state) = authentication::step1();
    let response = exchange(conn, &mut msg_ids, &request, step_timeout).await?;
    let (request, state) = compute(move || {
        let keys = keys.as_deref().unwrap_or(tg_crypto::rsa::telegram_keys());
        match expires_in {
            Some(expires_in) => authentication::step2_temp_using(state, &response, dc, keys, expires_in),
            None => authentication::step2_using(state, &response, dc, keys),
        }
    })
    .await?;
    let response = exchange(conn, &mut msg_ids, &request, step_timeout).await?;
    let (request, state) = compute(move || authentication::step3(state, &response)).await?;
    let response = exchange(conn, &mut msg_ids, &request, step_timeout).await?;
    Ok(authentication::finish(state, &response)?)
}

fn tls_error(error: fake_tls::Error) -> Error {
    Error::Proxy(error.to_string())
}

/// Opens imitation TLS to an MTProxy, and returns what came after its answer.
async fn tls_handshake(stream: &mut TcpStream, key: &[u8; 16], domain: &str) -> Result<Vec<u8>, Error> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as u32);
    let hello = fake_tls::client_hello(key, domain, now, &tg_crypto::random_array());
    stream.write_all(&hello.bytes).await?;
    let mut response = Vec::with_capacity(4096);
    loop {
        if let Some(end) = fake_tls::check_server_hello(key, &hello.random, &response).map_err(tls_error)? {
            return Ok(response.split_off(end));
        }
        if stream.read_buf(&mut response).await? == 0 {
            return Err(Error::Proxy(
                "the proxy hung up during the imitation TLS handshake".into(),
            ));
        }
    }
}

pub(crate) fn timed_out(what: &str) -> Error {
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        format!("{what} timed out"),
    ))
}

/// How long one packet may take to leave. A write only takes this long when
/// the connection is dead.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

/// An open way to a data centre.
pub(crate) enum Connection {
    Tcp(TcpConnection),
    #[cfg(feature = "http")]
    Http(http::HttpConnection),
}

impl Connection {
    /// Sends one packet.
    pub async fn send(&mut self, packet: &[u8]) -> Result<(), Error> {
        match self {
            Self::Tcp(tcp) => tcp.send(packet).await,
            #[cfg(feature = "http")]
            Self::Http(http) => {
                http.send(packet);
                Ok(())
            }
        }
    }

    /// Waits for the next packet. Dropping the future loses nothing, so this
    /// can be one arm of a `select!`.
    ///
    /// An empty packet is an HTTP response without a body: the server had
    /// nothing to say.
    pub async fn recv(&mut self) -> Result<Vec<u8>, Error> {
        match self {
            Self::Tcp(tcp) => tcp.recv().await,
            #[cfg(feature = "http")]
            Self::Http(http) => http.recv().await,
        }
    }

    /// Whether the server is unable to send anything right now: over HTTP,
    /// when no request is waiting for its response. The caller then has to
    /// send an `http_wait` to hear from the server.
    pub fn needs_poll(&self) -> bool {
        match self {
            Self::Tcp(_) => false,
            #[cfg(feature = "http")]
            Self::Http(http) => http.in_flight() == 0,
        }
    }

    /// Whether the server speaks only when asked.
    pub fn is_polled(&self) -> bool {
        match self {
            Self::Tcp(_) => false,
            #[cfg(feature = "http")]
            Self::Http(_) => true,
        }
    }
}

pub(crate) struct TcpConnection {
    stream: TcpStream,
    transport: Box<dyn Transport + Send>,
    /// Bytes that arrived and aren't a whole packet yet.
    incoming: Vec<u8>,
    outgoing: Vec<u8>,
    /// The imitation TLS around the stream, through an `ee` MTProxy.
    tls: Option<Tls>,
}

struct Tls {
    records: Records,
    /// Bytes that arrived and aren't a whole record yet.
    raw: Vec<u8>,
    wrapped: Vec<u8>,
}

impl TcpConnection {
    async fn send(&mut self, packet: &[u8]) -> Result<(), Error> {
        self.outgoing.clear();
        self.transport.pack(packet, &mut self.outgoing);
        let bytes = match &mut self.tls {
            Some(tls) => {
                tls.wrapped.clear();
                tls.records.wrap(&self.outgoing, &mut tls.wrapped);
                &tls.wrapped
            }
            None => &self.outgoing,
        };
        timeout(SEND_TIMEOUT, self.stream.write_all(bytes))
            .await
            .map_err(|_| timed_out("sending"))??;
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>, Error> {
        loop {
            if let Some(unpacked) = self.transport.unpack(&self.incoming)? {
                let packet = self.incoming[unpacked.payload].to_vec();
                self.incoming.drain(..unpacked.consumed);
                return Ok(packet);
            }
            // A read that is dropped before it completes has read nothing.
            let start = self.incoming.len();
            let buffer = match &mut self.tls {
                Some(tls) => &mut tls.raw,
                None => &mut self.incoming,
            };
            if self.stream.read_buf(buffer).await? == 0 {
                return Err(Error::Io(std::io::ErrorKind::UnexpectedEof.into()));
            }
            if let Some(tls) = &mut self.tls {
                tls.records
                    .unwrap(&mut tls.raw, &mut self.incoming)
                    .map_err(tls_error)?;
            }
            self.transport.receive(&mut self.incoming[start..]);
        }
    }
}

#[cfg(feature = "http")]
pub(crate) mod http {
    use tokio::sync::mpsc;

    use tg_mtproto::transport;

    use crate::Error;

    /// The longest that a POST may take. A long poll holds one open for up
    /// to [`crate::sender::HTTP_MAX_WAIT_MS`], so this has to be above that.
    const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

    pub(crate) struct HttpConnection {
        client: reqwest::Client,
        url: String,
        in_flight: usize,
        responses_tx: mpsc::UnboundedSender<Result<Vec<u8>, Error>>,
        responses_rx: mpsc::UnboundedReceiver<Result<Vec<u8>, Error>>,
    }

    impl HttpConnection {
        pub fn new(client: reqwest::Client, url: String) -> Self {
            let (responses_tx, responses_rx) = mpsc::unbounded_channel();
            Self {
                client,
                url,
                in_flight: 0,
                responses_tx,
                responses_rx,
            }
        }

        pub fn in_flight(&self) -> usize {
            self.in_flight
        }

        /// Posts a packet. The response's body arrives through [`recv`](Self::recv).
        pub fn send(&mut self, packet: &[u8]) {
            self.in_flight += 1;
            let request = self
                .client
                .post(&self.url)
                .header("Content-Type", "application/octet-stream")
                .timeout(REQUEST_TIMEOUT)
                .body(packet.to_vec());
            let responses = self.responses_tx.clone();
            tokio::spawn(async move {
                let result = async {
                    let response = request.send().await?.error_for_status()?;
                    response.bytes().await
                }
                .await;
                // The receiver is gone when the connection was dropped.
                let _ = responses.send(match result {
                    Ok(body) => Ok(body.to_vec()),
                    Err(error) => Err(Error::Http(error.without_url().to_string())),
                });
            });
        }

        pub async fn recv(&mut self) -> Result<Vec<u8>, Error> {
            if self.in_flight == 0 {
                // Nothing can arrive until something is sent.
                return std::future::pending().await;
            }
            let response = self.responses_rx.recv().await.expect("this connection holds a sender");
            self.in_flight -= 1;
            let body = response?;
            if let Ok(code) = <[u8; 4]>::try_from(body.as_slice()) {
                return Err(Error::Transport(transport::Error::Status(i32::from_le_bytes(code))));
            }
            // A response with no body answers a request that left the server
            // nothing to say. The caller gets it all the same, to see that
            // nothing is in flight and ask again.
            Ok(body)
        }
    }
}
