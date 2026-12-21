use std::fmt;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::Value;

use crate::input_file::{self, attach_name, InputFile};
use crate::throttle::{self as limits, ChatKey, Throttle};
use crate::types::ParseMode;
use crate::{defaults, ApiError, Error};

/// A Bot API method: its name, and what it returns.
pub trait Method: Serialize {
    const NAME: &'static str;
    type Output: DeserializeOwned;
}

/// A bot, by its token. Cheap to clone; clones share their connections.
#[derive(Clone)]
pub struct Bot {
    inner: Arc<Inner>,
}

struct Inner {
    token: String,
    api_url: String,
    test_environment: bool,
    http: reqwest::Client,
    timeout: Duration,
    flood_sleep_threshold: Duration,
    throttle: Option<Throttle>,
    parse_mode: Option<String>,
    retries: Retries,
    transforms: Vec<Transform>,
    observers: Vec<Observer>,
}

/// Changes a request's parameters, by its method's name, before it is sent:
/// see [`BotBuilder::transform`].
pub type Transform = Arc<dyn Fn(&str, &mut Value) + Send + Sync>;

/// Sees each request once it is answered: see [`BotBuilder::observe`].
pub type Observer = Arc<dyn Fn(&Call<'_>) + Send + Sync>;

/// A request and how it went, as an [observer](BotBuilder::observe) sees it.
#[derive(Debug)]
pub struct Call<'a> {
    pub method: &'static str,
    /// Its parameters as sent; files as `attach://` names.
    pub params: &'a Value,
    /// From when it was first sent to its answer, waits for flood limits
    /// and tries again included.
    pub elapsed: Duration,
    pub result: Result<(), &'a Error>,
}

impl fmt::Debug for Bot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bot")
            .field("id", &self.id())
            .field("api_url", &self.inner.api_url)
            .finish_non_exhaustive()
    }
}

/// Sets up a [`Bot`]: see [`Bot::builder`].
pub struct BotBuilder {
    token: String,
    api_url: String,
    test_environment: bool,
    client: Option<reqwest::Client>,
    timeout: Duration,
    flood_sleep_threshold: Duration,
    throttle: Option<Throttle>,
    parse_mode: Option<String>,
    retries: Retries,
    transforms: Vec<Transform>,
    observers: Vec<Observer>,
}

impl BotBuilder {
    /// Another Bot API server, such as one of your own
    /// (`http://localhost:8081`).
    pub fn api_url(mut self, url: impl Into<String>) -> Self {
        self.api_url = url.into().trim_end_matches('/').to_owned();
        self
    }

    /// Telegram's test environment, where bots from the test @BotFather live.
    pub fn test_environment(mut self, test: bool) -> Self {
        self.test_environment = test;
        self
    }

    /// The HTTP client to use, with its own proxy or settings.
    pub fn client(mut self, client: reqwest::Client) -> Self {
        self.client = Some(client);
        self
    }

    /// How long a request may take, long polling's wait aside. 60 seconds
    /// unless set.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Flood waits up to this long are waited out and the request sent
    /// again; longer ones come back as errors. A minute unless set.
    pub fn flood_sleep_threshold(mut self, threshold: Duration) -> Self {
        self.flood_sleep_threshold = threshold;
        self
    }

    /// Waits before sending messages past Telegram's limits: see
    /// [`throttle`](crate::throttle).
    pub fn throttle(mut self, throttle: Throttle) -> Self {
        self.throttle = Some(throttle);
        self
    }

    /// The parse mode for texts and captions sent without one, or
    /// entities, of their own: in messages, captions (an album's too),
    /// edits, polls and gifts. Give a text empty entities to send it as it
    /// is.
    pub fn parse_mode(mut self, mode: ParseMode) -> Self {
        self.parse_mode = Some(mode.into());
        self
    }

    /// Sends a request again, up to `times` times, when the Bot API
    /// answers with a server error (5xx) or couldn't be connected to,
    /// waiting `delay` first and twice as long each time after. Requests
    /// that time out aren't sent again: they may have been carried out.
    /// None are unless set.
    pub fn retry_server_errors(mut self, times: u32, delay: Duration) -> Self {
        self.retries = Retries { times, delay };
        self
    }

    /// Changes every request's parameters before it is sent, after the
    /// [parse mode](Self::parse_mode) is filled in, as grammY's API
    /// transformers: to set an option everywhere, or to log. Called with
    /// the method's name, such as `"sendMessage"`, in the order added.
    pub fn transform(mut self, transform: impl Fn(&str, &mut Value) + Send + Sync + 'static) -> Self {
        self.transforms.push(Arc::new(transform));
        self
    }

    /// Sees every request once it is answered, or failed: its method,
    /// parameters, how long it took and whether it worked, for logs and
    /// metrics.
    pub fn observe(mut self, observer: impl Fn(&Call<'_>) + Send + Sync + 'static) -> Self {
        self.observers.push(Arc::new(observer));
        self
    }

    pub fn build(self) -> Bot {
        let http = self.client.unwrap_or_else(|| {
            reqwest::Client::builder()
                .pool_idle_timeout(Duration::from_secs(90))
                .build()
                .expect("an HTTP client")
        });
        Bot {
            inner: Arc::new(Inner {
                token: self.token,
                api_url: self.api_url,
                test_environment: self.test_environment,
                http,
                timeout: self.timeout,
                flood_sleep_threshold: self.flood_sleep_threshold,
                throttle: self.throttle,
                parse_mode: self.parse_mode,
                retries: self.retries,
                transforms: self.transforms,
                observers: self.observers,
            }),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Retries {
    times: u32,
    delay: Duration,
}

#[derive(Deserialize)]
struct Response<'a> {
    ok: bool,
    #[serde(borrow)]
    result: Option<&'a RawValue>,
    error_code: Option<i32>,
    description: Option<String>,
    parameters: Option<Parameters>,
}

#[derive(Deserialize)]
struct Parameters {
    migrate_to_chat_id: Option<i64>,
    retry_after: Option<i64>,
}

impl Bot {
    /// A bot with the token from @BotFather, on Telegram's Bot API server.
    pub fn new(token: impl Into<String>) -> Self {
        Self::builder(token).build()
    }

    pub fn builder(token: impl Into<String>) -> BotBuilder {
        BotBuilder {
            token: token.into(),
            api_url: "https://api.telegram.org".into(),
            test_environment: false,
            client: None,
            timeout: Duration::from_secs(60),
            flood_sleep_threshold: Duration::from_secs(60),
            throttle: None,
            parse_mode: None,
            retries: Retries {
                times: 0,
                delay: Duration::from_secs(1),
            },
            transforms: Vec::new(),
            observers: Vec::new(),
        }
    }

    /// The bot's user id: the part of the token before the colon.
    pub fn id(&self) -> Option<i64> {
        self.inner.token.split(':').next()?.parse().ok()
    }

    fn url(&self, kind: &str, rest: &str) -> String {
        let test = if self.inner.test_environment { "/test" } else { "" };
        format!("{}/{kind}{}{test}/{rest}", self.inner.api_url, self.inner.token)
    }

    /// Sends a request and reads its answer.
    pub async fn call<M: Method>(&self, method: &M) -> Result<M::Output, Error> {
        let (value, uploads) = input_file::collect(|| serde_json::to_value(method));
        let mut value = value.map_err(Error::Encode)?;
        if let Some(mode) = &self.inner.parse_mode {
            if defaults::takes_parse_mode(M::NAME) {
                defaults::parse_mode(&mut value, mode);
            } else if matches!(M::NAME, "sendGift" | "giftPremiumSubscription") {
                defaults::gift_parse_mode(&mut value, mode);
            }
        }
        for transform in &self.inner.transforms {
            transform(M::NAME, &mut value);
        }
        if self.inner.observers.is_empty() {
            return self.exchange::<M>(&value, uploads).await;
        }
        let started = std::time::Instant::now();
        let result = self.exchange::<M>(&value, uploads).await;
        let call = Call {
            method: M::NAME,
            params: &value,
            elapsed: started.elapsed(),
            result: result.as_ref().map(drop),
        };
        for observer in &self.inner.observers {
            observer(&call);
        }
        result
    }

    /// Sends a request's parameters and files, and reads its answer.
    async fn exchange<M: Method>(&self, value: &Value, uploads: Vec<InputFile>) -> Result<M::Output, Error> {
        let mut files = Vec::with_capacity(uploads.len());
        for upload in uploads {
            files.push(read(upload).await?);
        }
        // Long polling waits up to its timeout before it answers.
        let wait = value
            .get("timeout")
            .and_then(Value::as_u64)
            .filter(|_| M::NAME == "getUpdates");
        let timeout = self.inner.timeout + Duration::from_secs(wait.unwrap_or(0));
        let url = self.url("bot", M::NAME);
        if let Some(throttle) = self.inner.throttle.as_ref().filter(|_| limits::counts(M::NAME)) {
            let chat = value.get("chat_id").and_then(ChatKey::of);
            throttle.wait(chat.as_ref()).await;
        }
        let (mut retried, mut delay) = (0, self.inner.retries.delay);
        loop {
            let request = self.inner.http.post(&url).timeout(timeout);
            let request = if files.is_empty() {
                request.json(value)
            } else {
                request.multipart(form(value, &files))
            };
            let retry = retried < self.inner.retries.times;
            let response = match request.send().await {
                Err(error) if retry && error.is_connect() => None,
                response => Some(response.map_err(Error::http)?),
            };
            if response
                .as_ref()
                .map_or(true, |response| retry && response.status().is_server_error())
            {
                retried += 1;
                tokio::time::sleep(delay).await;
                delay *= 2;
                continue;
            }
            let response = response.expect("not retried");
            let body = response.bytes().await.map_err(Error::http)?;
            let decode_error = |error| Error::Decode {
                method: M::NAME,
                error,
                body: String::from_utf8_lossy(&body[..body.len().min(200)]).into_owned(),
            };
            let response: Response = serde_json::from_slice(&body).map_err(decode_error)?;
            if response.ok {
                let result = response.result.map_or("true", RawValue::get);
                return serde_json::from_str(result).map_err(decode_error);
            }
            let parameters = response.parameters.unwrap_or(Parameters {
                migrate_to_chat_id: None,
                retry_after: None,
            });
            let error = ApiError {
                code: response.error_code.unwrap_or(0),
                description: response.description.unwrap_or_default(),
                retry_after: parameters.retry_after,
                migrate_to_chat_id: parameters.migrate_to_chat_id,
            };
            match error.retry_after {
                Some(seconds) if error.code == 429 && seconds >= 0 => {
                    let wait = Duration::from_secs(seconds as u64);
                    if wait > self.inner.flood_sleep_threshold {
                        return Err(Error::Api(error));
                    }
                    tokio::time::sleep(wait).await;
                }
                _ => return Err(Error::Api(error)),
            }
        }
    }

    /// Downloads a file by the `file_path` that [`get_file`](Self::get_file)
    /// gave. From a Bot API server of your own that runs with `--local`, the
    /// path is on its disk, and the file is read from there.
    pub async fn download(&self, file_path: &str) -> Result<Bytes, Error> {
        if std::path::Path::new(file_path).is_absolute() {
            return Ok(tokio::fs::read(file_path).await?.into());
        }
        let url = self.url("file/bot", file_path);
        let response = self
            .inner
            .http
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(Error::http)?;
        response.bytes().await.map_err(Error::http)
    }

    /// Downloads a file by its `file_id`, up to 20 MB on Telegram's server.
    pub async fn download_file(&self, file_id: &str) -> Result<Bytes, Error> {
        let path = self.file_path(file_id).await?;
        self.download(&path).await
    }

    /// [`download`](Self::download)s to a file on disk, a part at a time,
    /// as grammY's files plugin does. Returns how many bytes it wrote. A
    /// download that fails part of the way leaves no file behind; one that
    /// the server refuses leaves the destination as it was.
    pub async fn download_to(&self, file_path: &str, destination: impl AsRef<std::path::Path>) -> Result<u64, Error> {
        let destination = destination.as_ref();
        if std::path::Path::new(file_path).is_absolute() {
            return Ok(tokio::fs::copy(file_path, destination).await?);
        }
        let url = self.url("file/bot", file_path);
        let mut response = self
            .inner
            .http
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(Error::http)?;
        let mut file = tokio::fs::File::create(destination).await?;
        let result = write_out(&mut response, &mut file).await;
        drop(file);
        if result.is_err() {
            let _ = tokio::fs::remove_file(destination).await;
        }
        result
    }

    /// [`download_file`](Self::download_file)s to a file on disk, as
    /// [`download_to`](Self::download_to) does.
    pub async fn download_file_to(
        &self,
        file_id: &str,
        destination: impl AsRef<std::path::Path>,
    ) -> Result<u64, Error> {
        let path = self.file_path(file_id).await?;
        self.download_to(&path, destination).await
    }

    async fn file_path(&self, file_id: &str) -> Result<String, Error> {
        let file = self.get_file(file_id).await?;
        file.file_path.ok_or_else(|| {
            Error::Api(ApiError {
                code: 400,
                description: "the file has no path to download it from".into(),
                retry_after: None,
                migrate_to_chat_id: None,
            })
        })
    }
}

/// Writes a response's body to a file as it comes.
async fn write_out(response: &mut reqwest::Response, file: &mut tokio::fs::File) -> Result<u64, Error> {
    use tokio::io::AsyncWriteExt;

    let mut written = 0;
    while let Some(chunk) = response.chunk().await.map_err(Error::http)? {
        file.write_all(&chunk).await?;
        written += chunk.len() as u64;
    }
    file.flush().await?;
    Ok(written)
}

/// An upload, with its bytes at hand.
struct File {
    name: String,
    data: Bytes,
}

async fn read(upload: InputFile) -> Result<File, Error> {
    match upload {
        InputFile::Memory { name, data } => Ok(File { name, data }),
        InputFile::Path(path) => {
            let data = tokio::fs::read(&path).await?;
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".into());
            Ok(File {
                name,
                data: data.into(),
            })
        }
        InputFile::Id(_) => unreachable!("only uploads are collected"),
    }
}

/// A multipart form: each parameter as text, and the files. A parameter
/// that is a file by itself is sent under its own name.
fn form(value: &Value, files: &[File]) -> reqwest::multipart::Form {
    let mut form = reqwest::multipart::Form::new();
    let mut names: Vec<String> = (0..files.len()).map(attach_name).collect();
    if let Value::Object(fields) = value {
        for (key, field) in fields {
            let text = match field {
                Value::Null => continue,
                Value::String(text) => {
                    let attached = text
                        .strip_prefix("attach://")
                        .and_then(|name| names.iter().position(|n| n == name));
                    if let Some(index) = attached {
                        names[index] = key.clone();
                        continue;
                    }
                    text.clone()
                }
                other => other.to_string(),
            };
            form = form.text(key.clone(), text);
        }
    }
    for (file, name) in files.iter().zip(names) {
        let part =
            reqwest::multipart::Part::stream(reqwest::Body::from(file.data.clone())).file_name(file.name.clone());
        form = form.part(name, part);
    }
    form
}

/// A request that is sent when awaited. Optional parameters are set on it
/// first, by the methods named after them.
#[must_use = "a request does nothing until it is awaited"]
pub struct Request<M> {
    pub(crate) bot: Bot,
    pub(crate) method: M,
}

impl<M> Request<M> {
    pub(crate) fn new(bot: Bot, method: M) -> Self {
        Self { bot, method }
    }

    /// The method with its parameters, as it would be sent.
    pub fn method(&self) -> &M {
        &self.method
    }

    pub fn into_method(self) -> M {
        self.method
    }

    /// Changes the parameters directly.
    pub fn map(mut self, change: impl FnOnce(&mut M)) -> Self {
        change(&mut self.method);
        self
    }
}

impl<M: Method> Request<M> {
    pub async fn send(self) -> Result<M::Output, Error> {
        self.bot.call(&self.method).await
    }
}

impl<M> IntoFuture for Request<M>
where
    M: Method + Send + Sync + 'static,
    M::Output: Send,
{
    type Output = Result<M::Output, Error>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.send())
    }
}
