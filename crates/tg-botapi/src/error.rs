use std::fmt;

/// What the Bot API answered when a request failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    /// An HTTP-like status: 400, 401, 403, 404, 409, 429 and so on.
    pub code: i32,
    /// Such as "Bad Request: chat not found".
    pub description: String,
    /// For 429: how many seconds to wait before trying again.
    pub retry_after: Option<i64>,
    /// The group became a supergroup, with this id.
    pub migrate_to_chat_id: Option<i64>,
}

impl ApiError {
    /// Whether the description has this in it, ignoring case, as in
    /// `error.is("message is not modified")`.
    pub fn is(&self, text: &str) -> bool {
        self.description.to_lowercase().contains(&text.to_lowercase())
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.description, self.code)
    }
}

#[derive(Debug)]
pub enum Error {
    /// The Bot API refused the request.
    Api(ApiError),
    /// The request didn't get an answer. The bot's token is taken out.
    Http(reqwest::Error),
    /// An answer that doesn't read as the Bot API's.
    Decode {
        method: &'static str,
        error: serde_json::Error,
        /// The start of what came, as text.
        body: String,
    },
    /// A request that couldn't be written as JSON.
    Encode(serde_json::Error),
    /// A file to upload or to save couldn't be read or written.
    Io(std::io::Error),
}

impl Error {
    /// The Bot API's answer, if it refused the request.
    pub fn api(&self) -> Option<&ApiError> {
        match self {
            Self::Api(error) => Some(error),
            _ => None,
        }
    }

    pub(crate) fn http(error: reqwest::Error) -> Self {
        // reqwest's errors carry the URL, and the URL the token.
        Self::Http(error.without_url())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api(error) => write!(f, "the Bot API refused: {error}"),
            Self::Http(error) => write!(f, "HTTP: {error}"),
            Self::Decode { method, error, body } => {
                write!(f, "an answer to {method} that doesn't read: {error}: {body}")
            }
            Self::Encode(error) => write!(f, "a request that can't be written: {error}"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Http(error) => Some(error),
            Self::Decode { error, .. } | Self::Encode(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Api(_) => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
