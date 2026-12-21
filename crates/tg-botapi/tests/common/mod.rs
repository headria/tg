//! A fake Bot API server on loopback: it reads HTTP/1.1 requests, keeps
//! them, and answers each with what the test's handler returns.

#![allow(dead_code)]

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

pub const TOKEN: &str = "123456:secret-token-xyz";

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

/// One part of a multipart form.
#[derive(Debug, Clone)]
pub struct Part {
    pub name: String,
    pub file_name: Option<String>,
    pub data: Vec<u8>,
}

impl Request {
    /// The Bot API method, from `/bot<token>/<method>`.
    pub fn api_method(&self) -> &str {
        self.path.rsplit('/').next().unwrap()
    }

    pub fn json(&self) -> Value {
        assert!(
            self.headers["content-type"].starts_with("application/json"),
            "{:?}",
            self.headers
        );
        serde_json::from_slice(&self.body).unwrap()
    }

    pub fn parts(&self) -> Vec<Part> {
        let content_type = &self.headers["content-type"];
        let boundary = content_type.split("boundary=").nth(1).expect("multipart");
        let delimiter = format!("--{boundary}");
        let body = &self.body[..];
        let mut parts = Vec::new();
        let mut rest = body;
        loop {
            let start = find(rest, delimiter.as_bytes()).unwrap() + delimiter.len();
            rest = &rest[start..];
            if rest.starts_with(b"--") {
                break;
            }
            let rest_of_part = &rest[2..];
            let end = find(rest_of_part, delimiter.as_bytes()).unwrap();
            let part = &rest_of_part[..end - 2];
            let split = find(part, b"\r\n\r\n").unwrap();
            let head = String::from_utf8_lossy(&part[..split]).into_owned();
            let data = part[split + 4..].to_vec();
            let disposition = head
                .lines()
                .find(|line| line.to_lowercase().starts_with("content-disposition"))
                .unwrap()
                .to_owned();
            let attribute = |key: &str| {
                disposition
                    .split(';')
                    .map(str::trim)
                    .find_map(|item| item.strip_prefix(&format!("{key}=\"")))
                    .map(|value| value.trim_end_matches('"').to_owned())
            };
            parts.push(Part {
                name: attribute("name").unwrap(),
                file_name: attribute("filename"),
                data,
            });
            rest = rest_of_part;
        }
        parts
    }

    /// The text of a multipart field.
    pub fn field(&self, name: &str) -> Option<String> {
        self.parts()
            .into_iter()
            .find(|part| part.name == name)
            .map(|part| String::from_utf8(part.data).unwrap())
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// The status that leaves a request unanswered, as a long poll that
/// finds nothing would until it times out.
pub const HANG: u16 = 0;

pub type Handler = Box<dyn FnMut(&Request) -> (u16, Value) + Send>;

pub struct FakeApi {
    pub address: SocketAddr,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeApi {
    pub async fn start(handler: impl FnMut(&Request) -> (u16, Value) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
        let handler: Arc<Mutex<Handler>> = Arc::new(Mutex::new(Box::new(handler)));
        let log = requests.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (log, handler) = (log.clone(), handler.clone());
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut read = BufReader::new(read);
                    while let Some(request) = read_request(&mut read).await {
                        let (status, body) = (handler.lock().unwrap())(&request);
                        log.lock().unwrap().push(request);
                        if status == HANG {
                            std::future::pending::<()>().await;
                        }
                        let body = body.to_string();
                        let response = format!(
                            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                            body.len()
                        );
                        if write.write_all(response.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        Self { address, requests }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn bot(&self) -> tg_botapi::Bot {
        tg_botapi::Bot::builder(TOKEN).api_url(self.url()).build()
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    pub fn last(&self) -> Request {
        self.requests().pop().expect("a request")
    }
}

async fn read_request(read: &mut BufReader<tokio::net::tcp::OwnedReadHalf>) -> Option<Request> {
    let mut line = String::new();
    if read.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut words = line.split_whitespace();
    let method = words.next()?.to_owned();
    let path = words.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut header = String::new();
        read.read_line(&mut header).await.ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':')?;
        headers.insert(name.trim().to_lowercase(), value.trim().to_owned());
    }
    let mut body = Vec::new();
    if let Some(length) = headers.get("content-length") {
        body.resize(length.parse().ok()?, 0);
        read.read_exact(&mut body).await.ok()?;
    } else if headers.get("transfer-encoding").map(String::as_str) == Some("chunked") {
        loop {
            let mut size = String::new();
            read.read_line(&mut size).await.ok()?;
            let size = usize::from_str_radix(size.trim(), 16).ok()?;
            let mut chunk = vec![0; size + 2];
            read.read_exact(&mut chunk).await.ok()?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..size]);
        }
    }
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

pub fn ok(result: Value) -> (u16, Value) {
    (200, serde_json::json!({"ok": true, "result": result}))
}

pub fn error(code: u16, description: &str) -> (u16, Value) {
    (
        code,
        serde_json::json!({"ok": false, "error_code": code, "description": description}),
    )
}

pub fn user(id: i64, name: &str) -> Value {
    serde_json::json!({"id": id, "is_bot": false, "first_name": name})
}

/// A message as the Bot API writes one.
pub fn message(id: i64, chat: i64, text: &str) -> Value {
    serde_json::json!({
        "message_id": id,
        "from": {"id": 42, "is_bot": true, "first_name": "Bot", "username": "test_bot"},
        "chat": {"id": chat, "type": "private", "first_name": "Ada"},
        "date": 1_700_000_000,
        "text": text,
    })
}
