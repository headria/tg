//! Reaching Telegram through a proxy: SOCKS5, HTTP `CONNECT`, or an MTProxy.
//!
//! ```
//! use tg_client::proxy::Proxy;
//!
//! let socks = Proxy::from_url("socks5://user:pass@127.0.0.1:1080")?;
//! let mtproxy = Proxy::from_url("tg://proxy?server=proxy.example.org&port=443&secret=dd00112233445566778899aabbccddeeff")?;
//! # Ok::<(), tg_client::Error>(())
//! ```
//!
//! An MTProxy speaks MTProto's obfuscated transport, keyed with its secret,
//! and forwards to the data centre that the first bytes name. A secret that
//! starts with `dd` asks for random padding as well. One that starts with
//! `ee` names a domain after its key, and the stream is wrapped in imitation
//! TLS to that domain (see [`tg_mtproto::fake_tls`]), so that it looks like
//! a visit to a web site.

use std::fmt;
use std::net::SocketAddr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::Error;

/// A proxy to connect through. See [the module](self).
#[derive(Clone, PartialEq, Eq)]
pub enum Proxy {
    Socks5 {
        /// `host:port`.
        address: String,
        /// A username and password, if the proxy asks for them.
        login: Option<(String, String)>,
    },
    /// A proxy that takes `CONNECT`, as most HTTP proxies do.
    Http {
        address: String,
        login: Option<(String, String)>,
    },
    MtProxy {
        address: String,
        secret: [u8; 16],
        /// The secret started with `dd` or `ee`: packets are padded.
        padded: bool,
        /// The domain that an `ee` secret names: the stream is wrapped in
        /// imitation TLS to it.
        domain: Option<String>,
    },
}

impl fmt::Debug for Proxy {
    /// Leaves passwords and secrets out.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Socks5 { address, login } => f
                .debug_struct("Socks5")
                .field("address", address)
                .field("user", &login.as_ref().map(|(user, _)| user))
                .finish_non_exhaustive(),
            Self::Http { address, login } => f
                .debug_struct("Http")
                .field("address", address)
                .field("user", &login.as_ref().map(|(user, _)| user))
                .finish_non_exhaustive(),
            Self::MtProxy {
                address,
                padded,
                domain,
                ..
            } => f
                .debug_struct("MtProxy")
                .field("address", address)
                .field("padded", padded)
                .field("fake_tls", &domain.is_some())
                .finish_non_exhaustive(),
        }
    }
}

fn invalid(why: impl Into<String>) -> Error {
    Error::Proxy(why.into())
}

impl Proxy {
    pub fn socks5(address: impl Into<String>) -> Self {
        Self::Socks5 {
            address: address.into(),
            login: None,
        }
    }

    pub fn http(address: impl Into<String>) -> Self {
        Self::Http {
            address: address.into(),
            login: None,
        }
    }

    /// An MTProxy, with its secret in hex or base64 as proxy links carry it.
    pub fn mtproxy(address: impl Into<String>, secret: &str) -> Result<Self, Error> {
        let bytes = decode_secret(secret).ok_or_else(|| invalid("the secret is neither hex nor base64"))?;
        let (secret, padded, domain) = match bytes.len() {
            16 => (&bytes[..], false, None),
            17 if bytes[0] == 0xdd => (&bytes[1..], true, None),
            n if n > 17 && bytes[0] == 0xee => {
                let domain = std::str::from_utf8(&bytes[17..])
                    .ok()
                    .filter(|domain| domain.len() <= 253)
                    .filter(|domain| domain.bytes().all(|byte| byte.is_ascii_graphic()))
                    .ok_or_else(|| invalid("the domain in an ee secret isn't a host name"))?;
                (&bytes[1..17], true, Some(domain.to_owned()))
            }
            _ => {
                return Err(invalid(
                    "the secret is not 16 bytes, dd and 16 bytes, or ee, 16 bytes and a domain",
                ))
            }
        };
        Ok(Self::MtProxy {
            address: address.into(),
            secret: secret.try_into().expect("16 bytes"),
            padded,
            domain,
        })
    }

    /// With a username and password, for SOCKS5 and HTTP proxies.
    pub fn with_login(self, user: impl Into<String>, password: impl Into<String>) -> Self {
        let login = Some((user.into(), password.into()));
        match self {
            Self::Socks5 { address, .. } => Self::Socks5 { address, login },
            Self::Http { address, .. } => Self::Http { address, login },
            other => other,
        }
    }

    /// A proxy from a link: `socks5://[user:password@]host:port`,
    /// `http://[user:password@]host:port`, or an MTProxy's
    /// `tg://proxy?server=…&port=…&secret=…` or `https://t.me/proxy?…`
    /// (and `tg://socks?server=…&port=…&user=…&pass=…`).
    pub fn from_url(url: &str) -> Result<Self, Error> {
        let (scheme, rest) = url.split_once("://").ok_or_else(|| invalid("not a link"))?;
        match scheme.to_ascii_lowercase().as_str() {
            "socks5" | "socks5h" => {
                let (login, address) = split_login(rest.trim_end_matches('/'))?;
                Ok(Self::Socks5 { address, login })
            }
            "http" if !rest.starts_with("t.me/") => {
                let (login, address) = split_login(rest.trim_end_matches('/'))?;
                Ok(Self::Http { address, login })
            }
            "tg" | "https" | "http" => {
                let (path, query) = rest
                    .split_once('?')
                    .ok_or_else(|| invalid("the link has no parameters"))?;
                let param = |name: &str| {
                    query
                        .split('&')
                        .filter_map(|pair| pair.split_once('='))
                        .find(|(key, _)| *key == name)
                        .map(|(_, value)| percent_decode(value))
                };
                let server = param("server").ok_or_else(|| invalid("the link names no server"))?;
                let port = param("port").ok_or_else(|| invalid("the link names no port"))?;
                let address = if server.contains(':') {
                    format!("[{server}]:{port}")
                } else {
                    format!("{server}:{port}")
                };
                if path.ends_with("socks") {
                    let login = param("user").zip(param("pass"));
                    return Ok(Self::Socks5 { address, login });
                }
                let secret = param("secret").ok_or_else(|| invalid("the link has no secret"))?;
                Self::mtproxy(address, &secret)
            }
            other => Err(invalid(format!("proxies of the scheme {other} aren't supported"))),
        }
    }

    pub fn address(&self) -> &str {
        match self {
            Self::Socks5 { address, .. } | Self::Http { address, .. } | Self::MtProxy { address, .. } => address,
        }
    }

    /// Opens a TCP connection to `target` through the proxy. An MTProxy is
    /// only connected to: what goes to the target is up to the transport.
    pub(crate) async fn connect(&self, target: SocketAddr) -> Result<TcpStream, Error> {
        let mut stream = TcpStream::connect(self.address())
            .await
            .map_err(|error| invalid(format!("couldn't reach the proxy: {error}")))?;
        match self {
            Self::Socks5 { login, .. } => socks5_connect(&mut stream, target, login.as_ref()).await?,
            Self::Http { login, .. } => http_connect(&mut stream, target, login.as_ref()).await?,
            Self::MtProxy { .. } => {}
        }
        Ok(stream)
    }

    /// The URL that an HTTP client takes, for MTProto over HTTPS.
    #[cfg(feature = "http")]
    pub(crate) fn url(&self) -> Result<String, Error> {
        let login = |login: &Option<(String, String)>| match login {
            Some((user, password)) => format!("{}:{}@", percent_encode(user), percent_encode(password)),
            None => String::new(),
        };
        match self {
            Self::Socks5 { address, login: l } => Ok(format!("socks5h://{}{address}", login(l))),
            Self::Http { address, login: l } => Ok(format!("http://{}{address}", login(l))),
            Self::MtProxy { .. } => Err(invalid("an MTProxy can't carry MTProto over HTTPS")),
        }
    }
}

fn split_login(rest: &str) -> Result<(Option<(String, String)>, String), Error> {
    match rest.rsplit_once('@') {
        Some((login, address)) => {
            let (user, password) = login.split_once(':').unwrap_or((login, ""));
            Ok((
                Some((percent_decode(user), percent_decode(password))),
                address.to_owned(),
            ))
        }
        None if rest.is_empty() => Err(invalid("the link names no address")),
        None => Ok((None, rest.to_owned())),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(feature = "http")]
fn percent_encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// A secret in hex, or in base64 of either alphabet.
fn decode_secret(secret: &str) -> Option<Vec<u8>> {
    let secret = secret.trim();
    if secret.len() % 2 == 0 && secret.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return (0..secret.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&secret[i..i + 2], 16).ok())
            .collect();
    }
    let mut out = Vec::new();
    let mut n = 0u32;
    let mut bits = 0;
    for byte in secret.trim_end_matches('=').bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        n = n << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    Some(out)
}

/// Standard base64, with padding, for `Proxy-Authorization`.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | u32::from(*byte) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// RFC 1928, with RFC 1929's username and password when given.
async fn socks5_connect(
    stream: &mut TcpStream,
    target: SocketAddr,
    login: Option<&(String, String)>,
) -> Result<(), Error> {
    const VERSION: u8 = 5;
    const NO_AUTH: u8 = 0;
    const PASSWORD: u8 = 2;
    let methods: &[u8] = if login.is_some() {
        &[NO_AUTH, PASSWORD]
    } else {
        &[NO_AUTH]
    };
    let mut hello = vec![VERSION, methods.len() as u8];
    hello.extend_from_slice(methods);
    stream.write_all(&hello).await?;
    let mut choice = [0u8; 2];
    stream.read_exact(&mut choice).await?;
    match (choice, login) {
        ([VERSION, NO_AUTH], _) => {}
        ([VERSION, PASSWORD], Some((user, password))) => {
            if user.len() > 255 || password.len() > 255 {
                return Err(invalid("the SOCKS5 username or password is too long"));
            }
            let mut auth = vec![1, user.len() as u8];
            auth.extend_from_slice(user.as_bytes());
            auth.push(password.len() as u8);
            auth.extend_from_slice(password.as_bytes());
            stream.write_all(&auth).await?;
            let mut status = [0u8; 2];
            stream.read_exact(&mut status).await?;
            if status[1] != 0 {
                return Err(invalid("the SOCKS5 proxy refused the username and password"));
            }
        }
        _ => return Err(invalid("the SOCKS5 proxy takes no login method that was offered")),
    }

    let mut request = vec![VERSION, 1, 0];
    match target {
        SocketAddr::V4(address) => {
            request.push(1);
            request.extend_from_slice(&address.ip().octets());
        }
        SocketAddr::V6(address) => {
            request.push(4);
            request.extend_from_slice(&address.ip().octets());
        }
    }
    request.extend_from_slice(&target.port().to_be_bytes());
    stream.write_all(&request).await?;

    let mut reply = [0u8; 4];
    stream.read_exact(&mut reply).await?;
    if reply[1] != 0 {
        let why = match reply[1] {
            2 => "not allowed by its rules",
            3 => "network unreachable",
            4 => "host unreachable",
            5 => "connection refused",
            _ => "failure",
        };
        return Err(invalid(format!("the SOCKS5 proxy couldn't connect: {why}")));
    }
    // The address that the proxy connected from, which isn't needed.
    let rest = match reply[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            len[0] as usize + 2
        }
        _ => return Err(invalid("the SOCKS5 proxy's reply is malformed")),
    };
    let mut skipped = vec![0u8; rest];
    stream.read_exact(&mut skipped).await?;
    Ok(())
}

async fn http_connect(
    stream: &mut TcpStream,
    target: SocketAddr,
    login: Option<&(String, String)>,
) -> Result<(), Error> {
    let mut request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if let Some((user, password)) = login {
        request.push_str(&format!(
            "Proxy-Authorization: Basic {}\r\n",
            base64(format!("{user}:{password}").as_bytes())
        ));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await?;

    // Byte by byte, so that nothing after the headers is read.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 8192 {
            return Err(invalid("the HTTP proxy's answer is too long"));
        }
        let mut byte = [0u8; 1];
        if stream.read(&mut byte).await? == 0 {
            return Err(invalid("the HTTP proxy closed the connection"));
        }
        head.push(byte[0]);
    }
    let status = String::from_utf8_lossy(&head);
    let status = status.lines().next().unwrap_or_default();
    match status.split_whitespace().nth(1) {
        Some(code) if code.starts_with('2') => Ok(()),
        _ => Err(invalid(format!("the HTTP proxy refused: {status}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read() {
        assert_eq!(
            Proxy::from_url("socks5://us%40er:p%3Ass@10.0.0.1:1080").unwrap(),
            Proxy::socks5("10.0.0.1:1080").with_login("us@er", "p:ss")
        );
        assert_eq!(Proxy::from_url("http://proxy:3128").unwrap(), Proxy::http("proxy:3128"));
        let hex = "dd00112233445566778899aabbccddeeff";
        let Proxy::MtProxy {
            address,
            secret,
            padded,
            domain: None,
        } = Proxy::from_url(&format!("https://t.me/proxy?server=1.2.3.4&port=443&secret={hex}")).unwrap()
        else {
            panic!("not an MTProxy")
        };
        assert_eq!((address.as_str(), padded), ("1.2.3.4:443", true));
        assert_eq!(secret[0], 0x00);
        assert_eq!(secret[15], 0xff);
        // The same secret in base64.
        assert_eq!(
            Proxy::mtproxy("1.2.3.4:443", "3QARIjNEVWZ3iJmqu8zd7v8").unwrap(),
            Proxy::mtproxy("1.2.3.4:443", hex).unwrap()
        );
        assert_eq!(
            Proxy::from_url("tg://socks?server=::1&port=9050&user=a&pass=b").unwrap(),
            Proxy::socks5("[::1]:9050").with_login("a", "b")
        );
        // ee, the key, then the domain: example.com.
        let Proxy::MtProxy {
            secret,
            padded: true,
            domain: Some(domain),
            ..
        } = Proxy::mtproxy("x:1", "ee00112233445566778899aabbccddeeff6578616d706c652e636f6d").unwrap()
        else {
            panic!("not an ee secret")
        };
        assert_eq!((secret[1], domain.as_str()), (0x11, "example.com"));
        assert!(!format!(
            "{:?}",
            Proxy::mtproxy("x:1", "ee00112233445566778899aabbccddeeff6578616d706c652e636f6d").unwrap()
        )
        .contains("example"));
        // Not a host name after the key.
        assert!(Proxy::mtproxy("x:1", "ee00112233445566778899aabbccddeeff20ff").is_err());
        assert!(Proxy::mtproxy("x:1", "0011").is_err());
        assert!(Proxy::from_url("ftp://x").is_err());
        let printed = format!("{:?}", Proxy::socks5("h:1").with_login("me", "hunter2"));
        assert!(!printed.contains("hunter2"));
    }

    #[test]
    fn basic_auth_is_standard_base64() {
        assert_eq!(base64(b"Aladdin:open sesame"), "QWxhZGRpbjpvcGVuIHNlc2FtZQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }
}
