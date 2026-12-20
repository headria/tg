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

use std::fmt;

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
