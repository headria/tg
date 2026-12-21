//! MTProto over HTTP in front of the fake data centre: each POST's packet
//! goes to the fake over a TCP connection of the packet's key, and the
//! response carries the next packet that comes back on it, or nothing.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

/// How long a POST waits for something to answer with.
const HOLD: Duration = Duration::from_millis(100);
/// `req_pq_multi`, which starts a key exchange.
const REQ_PQ_MULTI: u32 = 0xbe7e8ef1;

pub struct HttpFront {
    pub address: SocketAddr,
    /// How many POSTs came.
    pub posts: Arc<Mutex<usize>>,
}

struct Backend {
    write: tokio::sync::Mutex<OwnedWriteHalf>,
    frames: Mutex<VecDeque<Vec<u8>>>,
    arrived: Notify,
}

impl Backend {
    async fn open(fake: SocketAddr) -> Arc<Self> {
        let stream = TcpStream::connect(fake).await.unwrap();
        let (mut read, mut write) = stream.into_split();
        write.write_all(&[0xee; 4]).await.unwrap();
        let backend = Arc::new(Self {
            write: tokio::sync::Mutex::new(write),
            frames: Mutex::default(),
            arrived: Notify::new(),
        });
        let reading = backend.clone();
        tokio::spawn(async move {
            loop {
                let mut len = [0u8; 4];
                if read.read_exact(&mut len).await.is_err() {
                    return;
                }
                let mut frame = vec![0; u32::from_le_bytes(len) as usize];
                if read.read_exact(&mut frame).await.is_err() {
                    return;
                }
                reading.frames.lock().unwrap().push_back(frame);
                reading.arrived.notify_one();
            }
        });
        backend
    }

    async fn exchange(&self, packet: &[u8]) -> Vec<u8> {
        let mut framed = (packet.len() as u32).to_le_bytes().to_vec();
        framed.extend_from_slice(packet);
        self.write.lock().await.write_all(&framed).await.unwrap();
        let deadline = tokio::time::Instant::now() + HOLD;
        loop {
            if let Some(frame) = self.frames.lock().unwrap().pop_front() {
                return frame;
            }
            if tokio::time::timeout_at(deadline, self.arrived.notified())
                .await
                .is_err()
            {
                return Vec::new();
            }
        }
    }
}

impl HttpFront {
    pub async fn start(fake: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let backends: Arc<tokio::sync::Mutex<HashMap<i64, Arc<Backend>>>> = Arc::default();
        let posts: Arc<Mutex<usize>> = Arc::default();
        let counted = posts.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (backends, posts) = (backends.clone(), counted.clone());
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = BufReader::new(read);
                    while let Some(packet) = read_post(&mut read).await {
                        *posts.lock().unwrap() += 1;
                        let key_id = i64::from_le_bytes(packet[..8].try_into().unwrap());
                        let backend = {
                            let mut backends = backends.lock().await;
                            // Each key exchange on a connection of its own.
                            let fresh = key_id == 0 && packet.get(20..24) == Some(&REQ_PQ_MULTI.to_le_bytes()[..]);
                            match backends.get(&key_id) {
                                Some(backend) if !fresh => backend.clone(),
                                _ => {
                                    let backend = Backend::open(fake).await;
                                    backends.insert(key_id, backend.clone());
                                    backend
                                }
                            }
                        };
                        let body = backend.exchange(&packet).await;
                        let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len());
                        if write.write_all(head.as_bytes()).await.is_err() || write.write_all(&body).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        Self { address, posts }
    }
}

/// The body of the next POST on a connection.
async fn read_post(read: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Option<Vec<u8>> {
    let mut line = String::new();
    if read.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    assert!(line.starts_with("POST /api "), "{line}");
    let mut length = 0;
    loop {
        let mut header = String::new();
        read.read_line(&mut header).await.ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok()?;
            }
        }
    }
    let mut body = vec![0; length];
    read.read_exact(&mut body).await.ok()?;
    Some(body)
}
