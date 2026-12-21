//! Checking what a Web App, or the Login Widget, says about its user.
//!
//! A Web App gets `Telegram.WebApp.initData` and sends it to the bot's
//! server, which can't take its word for who the user is. [`check`] tells
//! whether Telegram signed it for this bot, by the bot's token, and reads
//! it. With the `ed25519` feature, [`check_signature`] does the same by
//! the bot's id alone, for a server that doesn't hold the token.
//!
//! ```
//! use std::time::Duration;
//! use tg_botapi::web_app;
//!
//! # let init_data = "auth_date=1&hash=00";
//! # let token = "123:ABC";
//! match web_app::check(init_data, token, Some(Duration::from_secs(86_400))) {
//!     Ok(data) => println!("user {:?}", data.user().map(|user| user.id)),
//!     Err(why) => println!("not from Telegram: {why}"),
//! }
//! ```
//!
//! [`check_login`] does the same for the data of the Login Widget.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Why init data or login data isn't taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// It doesn't read as a query string, or a field is missing or malformed.
    Malformed(&'static str),
    /// Its hash or signature isn't Telegram's for this bot.
    Forged,
    /// It was signed longer ago than allowed, this many seconds ago.
    TooOld(u64),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(what) => write!(f, "malformed data: {what}"),
            Self::Forged => write!(f, "not signed by Telegram for this bot"),
            Self::TooOld(age) => write!(f, "signed {age} seconds ago, longer than allowed"),
        }
    }
}

impl std::error::Error for Invalid {}

/// Init data that Telegram signed: its fields, with the ones that the
/// Web App documents read for you.
#[derive(Debug, Clone, PartialEq)]
pub struct InitData {
    fields: BTreeMap<String, String>,
}

/// The user, as a Web App or the Login Widget gives them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebAppUser {
    pub id: i64,
    #[serde(default)]
    pub is_bot: Option<bool>,
    pub first_name: String,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub language_code: Option<String>,
    #[serde(default)]
    pub is_premium: Option<bool>,
    #[serde(default)]
    pub added_to_attachment_menu: Option<bool>,
    #[serde(default)]
    pub allows_write_to_pm: Option<bool>,
    #[serde(default)]
    pub photo_url: Option<String>,
}

/// The chat a Web App was opened from, through an attachment menu.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebAppChat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub photo_url: Option<String>,
}

impl InitData {
    /// A field, decoded, by its name.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }

    /// Every field, decoded, `hash` and `signature` too.
    pub fn fields(&self) -> &BTreeMap<String, String> {
        &self.fields
    }

    /// When Telegram signed it, in Unix time.
    pub fn auth_date(&self) -> i64 {
        self.get("auth_date").and_then(|date| date.parse().ok()).unwrap_or(0)
    }

    /// For `answerWebAppQuery`, to send a message for the user.
    pub fn query_id(&self) -> Option<&str> {
        self.get("query_id")
    }

    /// The user who opened the Web App.
    pub fn user(&self) -> Option<WebAppUser> {
        self.json("user")
    }

    /// The other side of the private chat it was opened in, through an
    /// attachment menu.
    pub fn receiver(&self) -> Option<WebAppUser> {
        self.json("receiver")
    }

    /// The group or channel it was opened in, through an attachment menu.
    pub fn chat(&self) -> Option<WebAppChat> {
        self.json("chat")
    }

    /// The kind of chat it was opened from: "sender", "private", "group",
    /// "supergroup" or "channel".
    pub fn chat_type(&self) -> Option<&str> {
        self.get("chat_type")
    }

    /// Names the chat it was opened from, for keeping state per chat.
    pub fn chat_instance(&self) -> Option<&str> {
        self.get("chat_instance")
    }

    /// The `startapp` parameter of the link that opened it.
    pub fn start_param(&self) -> Option<&str> {
        self.get("start_param")
    }

    /// Seconds after which a message may be sent with `answerWebAppQuery`.
    pub fn can_send_after(&self) -> Option<i64> {
        self.get("can_send_after").and_then(|after| after.parse().ok())
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Option<T> {
        serde_json::from_str(self.get(name)?).ok()
    }
}

/// Checks init data against the bot's token, and reads it. With `max_age`,
/// data signed longer ago than that is refused too.
pub fn check(init_data: &str, token: &str, max_age: Option<Duration>) -> Result<InitData, Invalid> {
    let fields = parse(init_data)?;
    let hash = fields.get("hash").ok_or(Invalid::Malformed("no hash"))?;
    let secret = hmac_sha256(b"WebAppData", token.as_bytes());
    let expected = hmac_sha256(&secret, data_check_string(&fields, &["hash"]).as_bytes());
    if !same(&hex(&expected), &hash.to_ascii_lowercase()) {
        return Err(Invalid::Forged);
    }
    fresh(InitData { fields }, max_age)
}

/// The key that Telegram signs init data with, for [`check_signature`].
#[cfg(feature = "ed25519")]
pub const PUBLIC_KEY: [u8; 32] = hex32("e7bf03a2fa4602af4580703d88dda5bb59f32ed8b02a56c187fe7d34caed242d");

/// The key for Web Apps of bots on Telegram's test servers.
#[cfg(feature = "ed25519")]
pub const TEST_PUBLIC_KEY: [u8; 32] = hex32("40055058a4ee38156a06562e52eece92a771bcd8346a8c4615cb7376eddf72ec");

/// Checks init data by its Ed25519 `signature`, knowing only the bot's id
/// (the number before the colon in its token), and reads it. Pass
/// [`PUBLIC_KEY`], or [`TEST_PUBLIC_KEY`] for a bot on the test servers.
#[cfg(feature = "ed25519")]
pub fn check_signature(
    init_data: &str,
    bot_id: i64,
    public_key: &[u8; 32],
    max_age: Option<Duration>,
) -> Result<InitData, Invalid> {
    use ed25519_dalek::{Signature, VerifyingKey};

    let fields = parse(init_data)?;
    let signature = fields.get("signature").ok_or(Invalid::Malformed("no signature"))?;
    let signature = base64url(signature).ok_or(Invalid::Malformed("signature"))?;
    let signature = Signature::from_slice(&signature).map_err(|_| Invalid::Malformed("signature"))?;
    let key = VerifyingKey::from_bytes(public_key).map_err(|_| Invalid::Malformed("public key"))?;
    let signed = format!(
        "{bot_id}:WebAppData\n{}",
        data_check_string(&fields, &["hash", "signature"])
    );
    key.verify_strict(signed.as_bytes(), &signature)
        .map_err(|_| Invalid::Forged)?;
    fresh(InitData { fields }, max_age)
}

/// What the Login Widget gives, once checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Login {
    pub id: i64,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
    pub photo_url: Option<String>,
    pub auth_date: i64,
}

/// Checks the Login Widget's data, as fields by name (from the query
/// string or the JSON object that the widget gives), against the bot's token.
pub fn check_login<'a>(
    fields: impl IntoIterator<Item = (&'a str, &'a str)>,
    token: &str,
    max_age: Option<Duration>,
) -> Result<Login, Invalid> {
    let fields: BTreeMap<String, String> = fields
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let hash = fields.get("hash").ok_or(Invalid::Malformed("no hash"))?;
    let secret: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let expected = hmac_sha256(&secret, data_check_string(&fields, &["hash"]).as_bytes());
    if !same(&hex(&expected), &hash.to_ascii_lowercase()) {
        return Err(Invalid::Forged);
    }
    let data = fresh(InitData { fields }, max_age)?;
    let text = |name: &str| data.get(name).map(str::to_owned);
    Ok(Login {
        id: data
            .get("id")
            .and_then(|id| id.parse().ok())
            .ok_or(Invalid::Malformed("id"))?,
        first_name: text("first_name").unwrap_or_default(),
        last_name: text("last_name"),
        username: text("username"),
        photo_url: text("photo_url"),
        auth_date: data.auth_date(),
    })
}

/// Checks the Login Widget's data as the query string it redirects with.
pub fn check_login_query(query: &str, token: &str, max_age: Option<Duration>) -> Result<Login, Invalid> {
    let fields = parse(query)?;
    check_login(fields.iter().map(|(k, v)| (k.as_str(), v.as_str())), token, max_age)
}

fn fresh(data: InitData, max_age: Option<Duration>) -> Result<InitData, Invalid> {
    if let Some(max_age) = max_age {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |now| now.as_secs());
        let signed: u64 = data
            .get("auth_date")
            .ok_or(Invalid::Malformed("no auth_date"))?
            .parse()
            .map_err(|_| Invalid::Malformed("auth_date"))?;
        let age = now.saturating_sub(signed);
        if age > max_age.as_secs() {
            return Err(Invalid::TooOld(age));
        }
    }
    Ok(data)
}

/// The fields but those left out, as `name=value` lines in name order.
fn data_check_string(fields: &BTreeMap<String, String>, without: &[&str]) -> String {
    fields
        .iter()
        .filter(|(name, _)| !without.contains(&name.as_str()))
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse(query: &str) -> Result<BTreeMap<String, String>, Invalid> {
    let query = query.strip_prefix('?').unwrap_or(query);
    let mut fields = BTreeMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name = decode(name).ok_or(Invalid::Malformed("percent-encoding"))?;
        let value = decode(value).ok_or(Invalid::Malformed("percent-encoding"))?;
        if fields.insert(name, value).is_some() {
            return Err(Invalid::Malformed("a field given twice"));
        }
    }
    Ok(fields)
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = text.get(i + 1..i + 3)?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Compares without telling by its time where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

#[cfg(feature = "ed25519")]
const fn hex32(text: &str) -> [u8; 32] {
    const fn digit(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("not hex"),
        }
    }
    let text = text.as_bytes();
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = digit(text[2 * i]) << 4 | digit(text[2 * i + 1]);
        i += 1;
    }
    out
}

/// Base64url, with or without padding.
#[cfg(feature = "ed25519")]
fn base64url(text: &str) -> Option<Vec<u8>> {
    let mut bits = 0u32;
    let mut count = 0;
    let mut out = Vec::new();
    for c in text.trim_end_matches('=').bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than a block.
        let mac = hmac_sha256(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First");
        assert_eq!(
            hex(&mac),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn query_strings_are_decoded() {
        let fields = parse("a=1%202&b=x+y&c=%7B%22id%22%3A1%7D&d").unwrap();
        assert_eq!(fields["a"], "1 2");
        assert_eq!(fields["b"], "x y");
        assert_eq!(fields["c"], r#"{"id":1}"#);
        assert_eq!(fields["d"], "");
        assert_eq!(parse("a=%zz"), Err(Invalid::Malformed("percent-encoding")));
        assert_eq!(parse("a=1&a=2"), Err(Invalid::Malformed("a field given twice")));
    }

    const TOKEN: &str = "123456:AAH-test-token";

    fn encode(text: &str) -> String {
        text.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    }

    /// Init data as Telegram writes it, signed with this secret.
    fn signed(pairs: &[(&str, &str)], secret: &[u8]) -> String {
        let fields: BTreeMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let hash = hex(&hmac_sha256(secret, data_check_string(&fields, &["hash"]).as_bytes()));
        let mut query: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect();
        query.push(format!("hash={hash}"));
        query.join("&")
    }

    fn now() -> String {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .to_string()
    }

    #[test]
    fn init_data_signed_with_the_token_is_taken_and_read() {
        let now = now();
        let user = r#"{"id":7,"first_name":"Ada","username":"ada","language_code":"en","allows_write_to_pm":true}"#;
        let chat = r#"{"id":-100,"type":"group","title":"Club"}"#;
        let pairs = [
            ("query_id", "AAE"),
            ("user", user),
            ("chat", chat),
            ("chat_type", "group"),
            ("chat_instance", "-42"),
            ("start_param", "ref 1"),
            ("auth_date", now.as_str()),
        ];
        let secret = hmac_sha256(b"WebAppData", TOKEN.as_bytes());
        let init_data = signed(&pairs, &secret);
        let data = check(&init_data, TOKEN, Some(Duration::from_secs(60))).unwrap();
        let read = data.user().unwrap();
        assert_eq!(
            (read.id, read.first_name.as_str(), read.username.as_deref()),
            (7, "Ada", Some("ada"))
        );
        assert_eq!(read.allows_write_to_pm, Some(true));
        let read = data.chat().unwrap();
        assert_eq!(
            (read.id, read.kind.as_str(), read.title.as_str()),
            (-100, "group", "Club")
        );
        assert_eq!(data.query_id(), Some("AAE"));
        assert_eq!(data.chat_type(), Some("group"));
        assert_eq!(data.chat_instance(), Some("-42"));
        assert_eq!(data.start_param(), Some("ref 1"));
        assert_eq!(data.auth_date().to_string(), now);
        assert_eq!(data.receiver(), None);

        // Another bot's token, a changed field, no hash.
        assert_eq!(check(&init_data, "123456:other", None), Err(Invalid::Forged));
        let changed = init_data.replace("ref%201", "ref%202");
        assert_eq!(check(&changed, TOKEN, None), Err(Invalid::Forged));
        let unhashed = init_data.split("&hash=").next().unwrap();
        assert_eq!(check(unhashed, TOKEN, None), Err(Invalid::Malformed("no hash")));
        // A hash in capitals is the same hash.
        let (data_part, hash) = init_data.split_once("&hash=").unwrap();
        assert!(check(&format!("{data_part}&hash={}", hash.to_uppercase()), TOKEN, None).is_ok());

        // Signed long ago: taken unless an age is asked.
        let old = signed(&[("auth_date", "1000")], &secret);
        assert!(check(&old, TOKEN, None).is_ok());
        assert!(matches!(
            check(&old, TOKEN, Some(Duration::from_secs(60))),
            Err(Invalid::TooOld(_))
        ));
        let undated = signed(&[("query_id", "x")], &secret);
        assert_eq!(
            check(&undated, TOKEN, Some(Duration::from_secs(60))),
            Err(Invalid::Malformed("no auth_date"))
        );
    }

    #[test]
    fn login_widget_data_is_checked_with_the_tokens_hash() {
        let now = now();
        let pairs = [
            ("id", "7"),
            ("first_name", "Ada"),
            ("username", "ada"),
            ("photo_url", "https://t.me/i/userpic/320/ada.jpg"),
            ("auth_date", now.as_str()),
        ];
        let secret: [u8; 32] = Sha256::digest(TOKEN.as_bytes()).into();
        let query = signed(&pairs, &secret);
        let login = check_login_query(&query, TOKEN, Some(Duration::from_secs(60))).unwrap();
        assert_eq!(login.id, 7);
        assert_eq!(login.first_name, "Ada");
        assert_eq!(login.username.as_deref(), Some("ada"));
        assert_eq!(login.last_name, None);
        assert_eq!(login.photo_url.as_deref(), Some("https://t.me/i/userpic/320/ada.jpg"));

        // As the widget's JSON object would be read.
        let hash = query.rsplit_once("hash=").unwrap().1.to_owned();
        let mut fields: Vec<(&str, &str)> = pairs.to_vec();
        fields.push(("hash", &hash));
        assert!(check_login(fields.iter().copied(), TOKEN, None).is_ok());
        fields[1].1 = "Eve";
        assert_eq!(check_login(fields.iter().copied(), TOKEN, None), Err(Invalid::Forged));

        // A Web App's secret is not the widget's.
        let web_app = signed(&pairs, &hmac_sha256(b"WebAppData", TOKEN.as_bytes()));
        assert_eq!(check_login_query(&web_app, TOKEN, None), Err(Invalid::Forged));
    }

    #[cfg(feature = "ed25519")]
    #[test]
    fn init_data_is_checked_by_its_signature_with_the_bot_id_alone() {
        use ed25519_dalek::{Signer, SigningKey};

        let key = SigningKey::from_bytes(&[9; 32]);
        let public = key.verifying_key().to_bytes();
        let now = now();
        let user = r#"{"id":7,"first_name":"Ada"}"#;
        let fields: BTreeMap<String, String> = [("auth_date", now.as_str()), ("user", user), ("hash", "ab")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let signed = format!(
            "123456:WebAppData\n{}",
            data_check_string(&fields, &["hash", "signature"])
        );
        let signature = key.sign(signed.as_bytes()).to_bytes();
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut encoded = String::new();
        for chunk in signature.chunks(3) {
            let n = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                encoded.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
        }
        let init_data = format!("auth_date={now}&user={}&signature={encoded}&hash=ab", encode(user));
        let data = check_signature(&init_data, 123456, &public, Some(Duration::from_secs(60))).unwrap();
        assert_eq!(data.user().unwrap().id, 7);
        // For another bot, or under Telegram's own key, it isn't valid.
        assert_eq!(check_signature(&init_data, 654321, &public, None), Err(Invalid::Forged));
        assert_eq!(
            check_signature(&init_data, 123456, &PUBLIC_KEY, None),
            Err(Invalid::Forged)
        );
        let changed = init_data.replace("Ada", "Eve");
        assert_eq!(check_signature(&changed, 123456, &public, None), Err(Invalid::Forged));
        assert_eq!(
            check_signature("auth_date=1&hash=ab", 123456, &public, None),
            Err(Invalid::Malformed("no signature"))
        );
        // The keys Telegram documents are valid points.
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&PUBLIC_KEY).is_ok());
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&TEST_PUBLIC_KEY).is_ok());
    }

    #[cfg(feature = "ed25519")]
    #[test]
    fn base64url_decodes() {
        assert_eq!(base64url("aGVsbG8").unwrap(), b"hello");
        assert_eq!(base64url("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64url("_-8").unwrap(), [0xff, 0xef]);
    }
}
