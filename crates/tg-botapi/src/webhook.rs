//! Updates that the Bot API posts to a webhook.
//!
//! Set the webhook with a secret, then check each post's
//! `X-Telegram-Bot-Api-Secret-Token` header before reading its body:
//!
//! ```no_run
//! # async fn example(bot: tg_botapi::Bot, header: Option<&str>, body: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
//! bot.set_webhook("https://example.com/bot").secret_token("a-long-random-secret").await?;
//! // For each POST to https://example.com/bot:
//! let update = tg_botapi::webhook::parse(body, header, "a-long-random-secret")?;
//! # Ok(())
//! # }
//! ```
//!
//! Answer each post with 200 quickly; the Bot API posts an update again
//! until it is answered.
//!
//! Or let a [`Dispatcher`](crate::dispatcher::Dispatcher) take the posts
//! on a server of its own, with
//! [`run_webhook`](crate::dispatcher::Dispatcher::run_webhook).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::watch;

use crate::dispatcher::Intake;

use crate::types::Update;

/// The header that carries the webhook's secret.
pub const SECRET_HEADER: &str = "X-Telegram-Bot-Api-Secret-Token";

#[derive(Debug)]
pub enum WebhookError {
    /// The secret is missing or wrong: the post isn't from Telegram.
    Secret,
    Body(serde_json::Error),
}

impl fmt::Display for WebhookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Secret => f.write_str("the webhook's secret is missing or wrong"),
            Self::Body(error) => write!(f, "an update that doesn't read: {error}"),
        }
    }
}

impl std::error::Error for WebhookError {}

/// Whether the header holds the secret, compared in constant time.
pub fn check_secret(header: Option<&str>, secret: &str) -> bool {
    let Some(header) = header else { return false };
    let (a, b) = (header.as_bytes(), secret.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Checks a post's secret and reads its update.
pub fn parse(body: &[u8], header: Option<&str>, secret: &str) -> Result<Update, WebhookError> {
    if !check_secret(header, secret) {
        return Err(WebhookError::Secret);
    }
    serde_json::from_slice(body).map_err(WebhookError::Body)
}

/// Where a [webhook server](crate::dispatcher::Dispatcher::run_webhook)
/// takes the Bot API's posts, and what it checks.
#[derive(Debug, Clone)]
pub struct WebhookConfig {
    /// The path that the posts come to, such as `/bot`: the path of the
    /// URL given to `setWebhook`.
    pub path: String,
    /// The secret given to `setWebhook` as `secret_token`.
    pub secret: String,
    /// The largest body taken, in bytes.
    pub max_body: usize,
    /// How long a connection may stay idle between posts.
    pub idle_timeout: Duration,
}

impl WebhookConfig {
    pub fn new(path: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            secret: secret.into(),
            max_body: 16 << 20,
            idle_timeout: Duration::from_secs(60),
        }
    }
}

/// A request, as far as a webhook reads one.
pub(crate) struct Post {
    pub method: String,
    pub path: String,
    pub secret: Option<String>,
    pub length: Option<usize>,
    pub chunked: bool,
    pub close: bool,
}

/// The longest request line or header line taken.
const MAX_LINE: usize = 8 << 10;
/// The most headers taken.
const MAX_HEADERS: usize = 100;

/// Reads a request's line and headers. `None` when the connection closed
/// before one began, or sent something that isn't HTTP.
pub(crate) async fn read_head<R: AsyncBufRead + Unpin>(read: &mut R) -> Option<Post> {
    let line = read_line(read).await?;
    let mut words = line.split(' ');
    let (method, target) = (words.next()?.to_owned(), words.next()?);
    let path = target.split('?').next().unwrap_or_default().to_owned();
    let mut post = Post {
        method,
        path,
        secret: None,
        length: None,
        chunked: false,
        close: false,
    };
    for _ in 0..MAX_HEADERS {
        let line = read_line(read).await?;
        if line.is_empty() {
            return Some(post);
        }
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => post.length = Some(value.parse().ok()?),
            "transfer-encoding" => post.chunked = !value.eq_ignore_ascii_case("identity"),
            "connection" => post.close = value.eq_ignore_ascii_case("close"),
            name if name.eq_ignore_ascii_case(SECRET_HEADER) => post.secret = Some(value.to_owned()),
            _ => {}
        }
    }
    None
}

async fn read_line<R: AsyncBufRead + Unpin>(read: &mut R) -> Option<String> {
    let mut line = Vec::new();
    let read_bytes = (&mut *read)
        .take(MAX_LINE as u64 + 2)
        .read_until(b'\n', &mut line)
        .await
        .ok()?;
    if read_bytes == 0 || !line.ends_with(b"\n") {
        return None;
    }
    line.pop();
    if line.ends_with(b"\r") {
        line.pop();
    }
    String::from_utf8(line).ok()
}

/// Answers one connection's posts until it closes, goes idle for too
/// long, or the server stops between two posts.
pub(crate) async fn serve(
    stream: TcpStream,
    intake: Intake,
    config: Arc<WebhookConfig>,
    mut stopping: watch::Receiver<bool>,
) {
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    loop {
        let head = tokio::select! {
            biased;
            _ = stopping.wait_for(|stop| *stop) => return,
            head = tokio::time::timeout(config.idle_timeout, read_head(&mut read)) => head,
        };
        let Ok(Some(head)) = head else { return };
        let (status, close) = match answer(&mut read, &head, &config).await {
            Ok(update) => {
                intake.take(update).await;
                ("200 OK", head.close)
            }
            Err(Refusal::Status(status)) => (status, true),
            Err(Refusal::BadBody) => ("400 Bad Request", head.close),
            Err(Refusal::Gone) => return,
        };
        let close_header = if close { "connection: close\r\n" } else { "" };
        let response = format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\n{close_header}\r\n");
        if write.write_all(response.as_bytes()).await.is_err() || close {
            return;
        }
    }
}

enum Refusal {
    /// Answered with this, and the connection closed: its body is unread.
    Status(&'static str),
    /// The body was read and isn't an update.
    BadBody,
    /// The connection broke, or stalled.
    Gone,
}

/// Checks a post and reads its update.
async fn answer<R: AsyncBufRead + Unpin>(read: &mut R, head: &Post, config: &WebhookConfig) -> Result<Update, Refusal> {
    if head.path != config.path {
        return Err(Refusal::Status("404 Not Found"));
    }
    if head.method != "POST" {
        return Err(Refusal::Status("405 Method Not Allowed"));
    }
    if !check_secret(head.secret.as_deref(), &config.secret) {
        return Err(Refusal::Status("401 Unauthorized"));
    }
    let length = match head.length {
        Some(_) if head.chunked => return Err(Refusal::Status("400 Bad Request")),
        Some(length) => length,
        None => return Err(Refusal::Status("411 Length Required")),
    };
    if length > config.max_body {
        return Err(Refusal::Status("413 Content Too Large"));
    }
    let mut body = vec![0; length];
    match tokio::time::timeout(config.idle_timeout, read.read_exact(&mut body)).await {
        Ok(Ok(_)) => {}
        _ => return Err(Refusal::Gone),
    }
    serde_json::from_slice(&body).map_err(|_| Refusal::BadBody)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_checked() {
        assert!(check_secret(Some("abc"), "abc"));
        assert!(!check_secret(Some("abd"), "abc"));
        assert!(!check_secret(Some("ab"), "abc"));
        assert!(!check_secret(None, "abc"));
        let body = br#"{"update_id": 5, "message": {"message_id": 1, "date": 0, "chat": {"id": 7, "type": "private"}, "text": "hi"}}"#;
        let update = parse(body, Some("abc"), "abc").unwrap();
        assert_eq!(update.update_id, 5);
        assert_eq!(update.message.unwrap().text.as_deref(), Some("hi"));
        assert!(matches!(parse(body, Some("x"), "abc"), Err(WebhookError::Secret)));
    }
}
