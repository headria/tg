//! The imitation of TLS that MTProxies with `ee` secrets speak.
//!
//! Such a secret is `ee`, sixteen bytes of key, and a domain name. The
//! connection opens like a TLS 1.3 connection to that domain: the client
//! sends a ClientHello whose random is an HMAC of the hello under the key,
//! with the time mixed into its last four bytes, and the proxy answers with
//! a ServerHello, a ChangeCipherSpec and one application data record, its
//! own random an HMAC of the client's random and the answer. After that the
//! obfuscated transport, keyed with the same sixteen bytes, runs inside
//! application data records, so the stream looks like TLS throughout.
//!
//! Nothing here does IO: [`client_hello`] builds the first bytes,
//! [`check_server_hello`] reads the answer, and [`Records`] wraps and
//! unwraps what follows.

use std::fmt;

use tg_crypto::{constant_time_eq, hmac_sha256};

/// Where the random sits in the hello and in the answer: after the record
/// header (5 bytes), the handshake header (4) and the version (2).
const RANDOM: std::ops::Range<usize> = 11..43;

/// What a record of application data starts with.
const APPLICATION_DATA: [u8; 3] = [0x17, 0x03, 0x03];

/// A ChangeCipherSpec record, which comes before the client's first data.
const CHANGE_CIPHER_SPEC: [u8; 6] = [0x14, 0x03, 0x03, 0x00, 0x01, 0x01];

/// The most that one record carries, as TLS allows.
pub const MAX_PAYLOAD: usize = 1 << 14;

/// The most that one record from the server may carry: TLS allows a
/// ciphertext some way past its plaintext limit.
const MAX_INCOMING: usize = MAX_PAYLOAD + 2048;

/// How long a hello is made, with a padding extension, as browsers do.
const HELLO_LEN: usize = 517;

/// The other side isn't the proxy that the secret is for, or isn't
/// speaking TLS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(&'static str);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "imitation TLS: {}", self.0)
    }
}

impl std::error::Error for Error {}

/// A ClientHello, ready to send, and the random that the answer is signed
/// with.
#[derive(Debug, Clone)]
pub struct ClientHello {
    pub bytes: Vec<u8>,
    pub random: [u8; 32],
}

fn extension(out: &mut Vec<u8>, kind: [u8; 2], body: &[u8]) {
    out.extend_from_slice(&kind);
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
}

/// A GREASE value (RFC 8701): both bytes `?a`.
fn grease(entropy: u8) -> [u8; 2] {
    let byte = (entropy & 0xf0) | 0x0a;
    [byte, byte]
}

/// A hello to `domain` like a browser's, signed with `key` at `unix_time`.
/// `entropy` fills the session id, the key share and the GREASE values.
pub fn client_hello(key: &[u8; 16], domain: &str, unix_time: u32, entropy: &[u8; 68]) -> ClientHello {
    let (session_id, rest) = entropy.split_at(32);
    let (key_share, grease_entropy) = rest.split_at(32);
    let mut greases = grease_entropy.iter().map(|byte| grease(*byte)).collect::<Vec<_>>();
    // The two GREASE extensions must differ.
    if greases[2] == greases[3] {
        greases[3] = [greases[3][0] ^ 0x10; 2];
    }

    let mut ciphers = greases[0].to_vec();
    for suite in [
        0x1301u16, 0x1302, 0x1303, 0xc02b, 0xc02f, 0xc02c, 0xc030, 0xcca9, 0xcca8, 0xc013, 0xc014, 0x009c, 0x009d,
        0x002f, 0x0035,
    ] {
        ciphers.extend_from_slice(&suite.to_be_bytes());
    }

    let mut extensions = Vec::new();
    extension(&mut extensions, greases[2], &[]);
    let name = domain.as_bytes();
    let mut server_name = Vec::with_capacity(name.len() + 5);
    server_name.extend_from_slice(&(name.len() as u16 + 3).to_be_bytes());
    server_name.push(0);
    server_name.extend_from_slice(&(name.len() as u16).to_be_bytes());
    server_name.extend_from_slice(name);
    extension(&mut extensions, [0x00, 0x00], &server_name);
    extension(&mut extensions, [0x00, 0x17], &[]);
    extension(&mut extensions, [0xff, 0x01], &[0x00]);
    let mut groups = vec![0x00, 0x08];
    groups.extend_from_slice(&greases[1]);
    groups.extend_from_slice(&[0x00, 0x1d, 0x00, 0x17, 0x00, 0x18]);
    extension(&mut extensions, [0x00, 0x0a], &groups);
    extension(&mut extensions, [0x00, 0x0b], &[0x01, 0x00]);
    extension(&mut extensions, [0x00, 0x23], &[]);
    extension(&mut extensions, [0x00, 0x10], b"\x00\x0c\x02h2\x08http/1.1");
    extension(&mut extensions, [0x00, 0x05], &[0x01, 0x00, 0x00, 0x00, 0x00]);
    let mut signatures = vec![0x00, 0x10];
    for scheme in [0x0403u16, 0x0804, 0x0401, 0x0503, 0x0805, 0x0501, 0x0806, 0x0601] {
        signatures.extend_from_slice(&scheme.to_be_bytes());
    }
    extension(&mut extensions, [0x00, 0x0d], &signatures);
    extension(&mut extensions, [0x00, 0x12], &[]);
    let mut shares = vec![0x00, 0x29];
    shares.extend_from_slice(&greases[1]);
    shares.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x1d, 0x00, 0x20]);
    shares.extend_from_slice(key_share);
    extension(&mut extensions, [0x00, 0x33], &shares);
    extension(&mut extensions, [0x00, 0x2d], &[0x01, 0x01]);
    let mut versions = vec![0x06];
    versions.extend_from_slice(&greases[1]);
    versions.extend_from_slice(&[0x03, 0x04, 0x03, 0x03]);
    extension(&mut extensions, [0x00, 0x2b], &versions);
    extension(&mut extensions, [0x00, 0x1b], &[0x02, 0x00, 0x02]);
    extension(&mut extensions, greases[3], &[0x00]);

    // Record and handshake headers, version, random, session id, ciphers,
    // compression and the extensions' length come before the extensions.
    let fixed = 5 + 4 + 2 + 32 + 1 + 32 + 2 + ciphers.len() + 2 + 2;
    if let Some(padding) = HELLO_LEN.checked_sub(fixed + extensions.len() + 4) {
        extension(&mut extensions, [0x00, 0x15], &vec![0; padding]);
    }

    let mut body = vec![0x03, 0x03];
    body.extend_from_slice(&[0; 32]);
    body.push(32);
    body.extend_from_slice(session_id);
    body.extend_from_slice(&(ciphers.len() as u16).to_be_bytes());
    body.extend_from_slice(&ciphers);
    body.extend_from_slice(&[0x01, 0x00]);
    body.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
    body.extend_from_slice(&extensions);

    let mut bytes = vec![0x16, 0x03, 0x01];
    bytes.extend_from_slice(&(body.len() as u16 + 4).to_be_bytes());
    bytes.push(0x01);
    bytes.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    bytes.extend_from_slice(&body);

    let mut random = hmac_sha256(key, &[&bytes]);
    for (byte, time) in random[28..].iter_mut().zip(unix_time.to_le_bytes()) {
        *byte ^= time;
    }
    bytes[RANDOM].copy_from_slice(&random);
    ClientHello { bytes, random }
}

/// Reads the proxy's answer to a hello. `None` while more is needed;
/// otherwise how many bytes it took, once its signature checks out.
pub fn check_server_hello(key: &[u8; 16], client_random: &[u8; 32], response: &[u8]) -> Result<Option<usize>, Error> {
    let not_tls = Error("the answer isn't a TLS ServerHello");
    let header = |at: usize| -> Option<usize> {
        let bytes = response.get(at + 3..at + 5)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]) as usize)
    };
    if !response.starts_with(&[0x16, 0x03, 0x03][..response.len().min(3)]) {
        return Err(not_tls);
    }
    let Some(hello_len) = header(0) else {
        return Ok(None);
    };
    let hello_end = 5 + hello_len;
    if hello_end < RANDOM.end {
        return Err(not_tls);
    }
    let after = response.get(hello_end..).unwrap_or_default();
    let expected: Vec<u8> = CHANGE_CIPHER_SPEC.iter().chain(&APPLICATION_DATA).copied().collect();
    if !after.starts_with(&expected[..after.len().min(expected.len())]) {
        return Err(not_tls);
    }
    let Some(data_len) = header(hello_end + CHANGE_CIPHER_SPEC.len()) else {
        return Ok(None);
    };
    let end = hello_end + CHANGE_CIPHER_SPEC.len() + 5 + data_len;
    if response.len() < end {
        return Ok(None);
    }
    let mut unsigned = response[..end].to_vec();
    unsigned[RANDOM].fill(0);
    let signature = hmac_sha256(key, &[client_random, &unsigned]);
    if !constant_time_eq(&signature, &response[RANDOM]) {
        return Err(Error("the answer isn't signed with the secret"));
    }
    Ok(Some(end))
}

/// Wraps outgoing bytes in records, and takes incoming bytes out of them.
#[derive(Debug, Default)]
pub struct Records {
    sent_any: bool,
}

impl Records {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends `data` to `out` in application data records, after a
    /// ChangeCipherSpec the first time.
    pub fn wrap(&mut self, data: &[u8], out: &mut Vec<u8>) {
        if !self.sent_any {
            out.extend_from_slice(&CHANGE_CIPHER_SPEC);
            self.sent_any = true;
        }
        for chunk in data.chunks(MAX_PAYLOAD) {
            out.extend_from_slice(&APPLICATION_DATA);
            out.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
            out.extend_from_slice(chunk);
        }
    }

    /// Moves the contents of every whole record at the start of `raw` to
    /// `out`, leaving a record that is only in part.
    pub fn unwrap(&mut self, raw: &mut Vec<u8>, out: &mut Vec<u8>) -> Result<(), Error> {
        let mut at = 0;
        while let Some(header) = raw.get(at..at + 5) {
            let len = u16::from_be_bytes([header[3], header[4]]) as usize;
            let data = header[..3] == APPLICATION_DATA;
            if !data && header[..] != CHANGE_CIPHER_SPEC[..5] {
                return Err(Error("a record that isn't application data"));
            }
            if len > MAX_INCOMING {
                return Err(Error("a record that is too long"));
            }
            let Some(contents) = raw.get(at + 5..at + 5 + len) else {
                break;
            };
            if data {
                out.extend_from_slice(contents);
            }
            at += 5 + len;
        }
        raw.drain(..at);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 16] = [0x42; 16];
    const TIME: u32 = 1_700_000_000;

    fn entropy() -> [u8; 68] {
        let mut entropy = [0u8; 68];
        for (i, byte) in entropy.iter_mut().enumerate() {
            *byte = (i * 37) as u8;
        }
        entropy
    }

    /// What a proxy does with a hello: checks the HMAC and reads the time.
    fn proxy_reads(key: &[u8; 16], hello: &[u8]) -> Option<u32> {
        let mut unsigned = hello.to_vec();
        unsigned[RANDOM].fill(0);
        let signature = hmac_sha256(key, &[&unsigned]);
        let random = &hello[RANDOM];
        if signature[..28] != random[..28] {
            return None;
        }
        let mut time = [0; 4];
        for (i, byte) in time.iter_mut().enumerate() {
            *byte = signature[28 + i] ^ random[28 + i];
        }
        Some(u32::from_le_bytes(time))
    }

    /// A proxy's answer: hello, ChangeCipherSpec and data, signed.
    fn answer(key: &[u8; 16], client_random: &[u8; 32]) -> Vec<u8> {
        let mut hello = vec![0x02, 0x00, 0x00, 0x46, 0x03, 0x03];
        hello.extend_from_slice(&[0; 32]);
        hello.extend_from_slice(&[0x20; 33]);
        hello.extend_from_slice(&[0x13, 0x01, 0x00]);
        let mut out = vec![0x16, 0x03, 0x03];
        out.extend_from_slice(&(hello.len() as u16).to_be_bytes());
        out.extend_from_slice(&hello);
        out.extend_from_slice(&CHANGE_CIPHER_SPEC);
        out.extend_from_slice(&[0x17, 0x03, 0x03, 0x00, 0x09]);
        out.extend_from_slice(b"encrypted");
        let signature = hmac_sha256(key, &[client_random, &out]);
        out[RANDOM].copy_from_slice(&signature);
        out
    }

    /// The kind of each extension, checking that each is where the lengths
    /// before it say, up to the end.
    fn extension_kinds(hello: &[u8]) -> Vec<[u8; 2]> {
        let extensions_at = 5 + 4 + 2 + 32 + 1 + 32 + 2 + 32 + 2;
        let len = u16::from_be_bytes([hello[extensions_at], hello[extensions_at + 1]]) as usize;
        assert_eq!(extensions_at + 2 + len, hello.len());
        let mut at = extensions_at + 2;
        let mut kinds = Vec::new();
        while at < hello.len() {
            kinds.push([hello[at], hello[at + 1]]);
            at += 4 + u16::from_be_bytes([hello[at + 2], hello[at + 3]]) as usize;
        }
        assert_eq!(at, hello.len());
        kinds
    }

    #[test]
    fn the_hello_looks_like_a_browsers_and_is_signed() {
        let hello = client_hello(&KEY, "example.com", TIME, &entropy());
        assert_eq!(hello.bytes.len(), HELLO_LEN);
        assert_eq!(&hello.bytes[..3], &[0x16, 0x03, 0x01]);
        assert_eq!(
            u16::from_be_bytes([hello.bytes[3], hello.bytes[4]]) as usize,
            HELLO_LEN - 5
        );
        assert_eq!(hello.bytes[5], 0x01);
        assert_eq!(&hello.bytes[6..9], &((HELLO_LEN - 9) as u32).to_be_bytes()[1..]);
        assert_eq!(&hello.bytes[RANDOM], &hello.random);
        // The session id follows, then the name the proxy pretends to be.
        assert_eq!(hello.bytes[43], 32);
        assert_eq!(&hello.bytes[44..76], &entropy()[..32]);
        let name = b"\x00\x00\x00\x10\x00\x0e\x00\x00\x0bexample.com";
        assert!(hello.bytes.windows(name.len()).any(|w| w == name));
        assert!(hello.bytes.windows(32).any(|w| w == &entropy()[32..64]));

        assert_eq!(proxy_reads(&KEY, &hello.bytes), Some(TIME));
        assert_eq!(proxy_reads(&[0x43; 16], &hello.bytes), None);
        let kinds = extension_kinds(&hello.bytes);
        assert_eq!(kinds.last(), Some(&[0x00, 0x15]));
        assert!(kinds.contains(&[0x00, 0x00]));
    }

    #[test]
    fn grease_values_follow_the_pattern_and_differ() {
        let mut entropy = entropy();
        entropy[66] = 0x31;
        entropy[67] = 0x3f;
        let hello = client_hello(&KEY, "a.io", TIME, &entropy);
        let extensions_at = 5 + 4 + 2 + 32 + 1 + 32 + 2 + 32 + 2 + 2;
        assert_eq!(
            &hello.bytes[extensions_at..extensions_at + 4],
            &[0x3a, 0x3a, 0x00, 0x00]
        );
        assert!(hello.bytes.windows(5).any(|w| w == [0x2a, 0x2a, 0x00, 0x01, 0x00]));
        // Ciphers start with GREASE too.
        assert_eq!(hello.bytes[78] & 0x0f, 0x0a);
        assert_eq!(hello.bytes[78], hello.bytes[79]);
    }

    #[test]
    fn a_long_domain_goes_without_padding() {
        let domain = "a".repeat(400);
        let hello = client_hello(&KEY, &domain, TIME, &entropy());
        assert!(hello.bytes.len() > HELLO_LEN);
        assert!(!extension_kinds(&hello.bytes).contains(&[0x00, 0x15]));
        assert_eq!(proxy_reads(&KEY, &hello.bytes), Some(TIME));
    }

    #[test]
    fn the_answer_is_checked_and_read_in_any_pieces() {
        let hello = client_hello(&KEY, "example.com", TIME, &entropy());
        let mut response = answer(&KEY, &hello.random);
        let whole = response.len();
        for cut in 0..whole {
            assert_eq!(
                check_server_hello(&KEY, &hello.random, &response[..cut]),
                Ok(None),
                "{cut}"
            );
        }
        response.extend_from_slice(b"\x17\x03\x03\x00\x01x");
        assert_eq!(check_server_hello(&KEY, &hello.random, &response), Ok(Some(whole)));

        // Signed with another key, or for another hello.
        let other = answer(&[0x43; 16], &hello.random);
        assert!(check_server_hello(&KEY, &hello.random, &other).is_err());
        assert!(check_server_hello(&KEY, &[0; 32], &response).is_err());
        let mut tampered = answer(&KEY, &hello.random);
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(check_server_hello(&KEY, &hello.random, &tampered).is_err());
    }

    #[test]
    fn what_isnt_tls_is_refused_early() {
        assert!(check_server_hello(&KEY, &[0; 32], b"HTTP/1.1 400").is_err());
        assert!(check_server_hello(&KEY, &[0; 32], &[0x16, 0x03, 0x01]).is_err());
        // A hello too short to hold its random.
        assert!(check_server_hello(&KEY, &[0; 32], &[0x16, 0x03, 0x03, 0x00, 0x10]).is_err());
        // No ChangeCipherSpec after the hello.
        let mut response = vec![0x16, 0x03, 0x03, 0x00, 0x26];
        response.extend_from_slice(&[0; 0x26]);
        response.push(0x17);
        assert!(check_server_hello(&KEY, &[0; 32], &response).is_err());
    }

    #[test]
    fn records_wrap_and_unwrap() {
        let mut records = Records::new();
        let data: Vec<u8> = (0..MAX_PAYLOAD + 10).map(|i| i as u8).collect();
        let mut out = Vec::new();
        records.wrap(&data, &mut out);
        assert_eq!(&out[..6], &CHANGE_CIPHER_SPEC);
        assert_eq!(&out[6..11], &[0x17, 0x03, 0x03, 0x40, 0x00]);
        let second = 6 + 5 + MAX_PAYLOAD;
        assert_eq!(&out[second..second + 5], &[0x17, 0x03, 0x03, 0x00, 0x0a]);
        assert_eq!(out.len(), second + 5 + 10);
        // Only the first write has the ChangeCipherSpec.
        let mut more = Vec::new();
        records.wrap(b"abc", &mut more);
        assert_eq!(more, b"\x17\x03\x03\x00\x03abc");

        // Unwrapping what was sent, a byte at a time.
        let mut raw = Vec::new();
        let mut got = Vec::new();
        for byte in out.iter().chain(&more) {
            raw.push(*byte);
            records.unwrap(&mut raw, &mut got).unwrap();
        }
        assert!(raw.is_empty());
        let mut expected = data.clone();
        expected.extend_from_slice(b"abc");
        assert!(got == expected);
    }

    #[test]
    fn strange_records_are_refused() {
        let mut records = Records::new();
        let mut got = Vec::new();
        assert!(records
            .unwrap(&mut b"\x16\x03\x03\x00\x01x".to_vec(), &mut got)
            .is_err());
        assert!(records.unwrap(&mut b"\x17\x03\x03\x48\x01".to_vec(), &mut got).is_err());
        // As long as TLS allows is fine, though not whole yet.
        let mut raw = b"\x17\x03\x03\x48\x00".to_vec();
        records.unwrap(&mut raw, &mut got).unwrap();
        assert_eq!(raw.len(), 5);
        assert!(got.is_empty());
    }
}
