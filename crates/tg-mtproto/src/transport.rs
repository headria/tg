//! Framing of packets on a stream.
//!
//! A TCP connection is a stream of bytes, so each packet needs a length. The
//! protocol defines several framings, and the first bytes that a client sends
//! tell the server which one it uses.
//!
//! [`Obfuscated`] hides any framing but the full one behind AES-256-CTR, so
//! that the stream looks like noise to a network that blocks Telegram by its
//! first bytes; with a secret, it is how a client talks to an MTProxy.

use std::fmt;

use tg_crypto::aes::Ctr;

/// Why incoming bytes could not be unpacked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The server sent a transport error in place of a packet, such as `-404`
    /// for an unknown authorization key or `-429` for too many connections.
    Status(i32),
    /// The packet's length is impossible.
    BadLength(usize),
    /// The packet's checksum is wrong (full transport).
    BadChecksum { expected: u32, actual: u32 },
    /// The packet's sequence number is wrong (full transport).
    BadSequence { expected: u32, actual: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(code) => write!(f, "transport error {code}"),
            Self::BadLength(len) => write!(f, "bad packet length {len}"),
            Self::BadChecksum { expected, actual } => {
                write!(f, "bad packet checksum {actual:#010x}, expected {expected:#010x}")
            }
            Self::BadSequence { expected, actual } => write!(f, "bad packet sequence {actual}, expected {expected}"),
        }
    }
}

impl std::error::Error for Error {}

/// A packet found at the front of a buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    /// Where the payload is in the buffer.
    pub payload: std::ops::Range<usize>,
    /// How many bytes of the buffer the packet took, which the caller drops.
    pub consumed: usize,
}

/// The largest packet that a client accepts. Telegram's own limit is lower.
const MAX_PACKET: usize = 16 * 1024 * 1024;

/// One framing.
pub trait Transport {
    /// Appends `payload`, framed, to `out`. The first call also writes the
    /// bytes that announce the framing.
    ///
    /// # Panics
    ///
    /// If the payload's length is not a multiple of four.
    fn pack(&mut self, payload: &[u8], out: &mut Vec<u8>);

    /// Looks for a whole packet at the front of `buf`. Returns `Ok(None)` if
    /// more bytes are needed.
    fn unpack(&mut self, buf: &[u8]) -> Result<Option<Unpacked>, Error>;

    /// Turns bytes as they arrive from the network into what
    /// [`unpack`](Self::unpack) reads, in place. Each byte goes through once,
    /// in order. Only the obfuscated framing changes them.
    fn receive(&mut self, _bytes: &mut [u8]) {}
}

/// A payload of four bytes is a negative error code, since no real message is that short.
fn check_status(payload: &[u8]) -> Result<(), Error> {
    if let Ok(bytes) = <[u8; 4]>::try_from(payload) {
        let code = i32::from_le_bytes(bytes);
        if code < 0 {
            return Err(Error::Status(code));
        }
    }
    Ok(())
}

/// The lightest framing: a length in words, in one byte or four.
#[derive(Debug, Default)]
pub struct Abridged {
    announced: bool,
}

impl Abridged {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Transport for Abridged {
    fn pack(&mut self, payload: &[u8], out: &mut Vec<u8>) {
        assert_eq!(payload.len() % 4, 0, "a payload is a whole number of words");
        if !self.announced {
            out.push(0xef);
            self.announced = true;
        }
        let words = payload.len() / 4;
        if words < 127 {
            out.push(words as u8);
        } else {
            out.push(0x7f);
            out.extend_from_slice(&(words as u32).to_le_bytes()[..3]);
        }
        out.extend_from_slice(payload);
    }

    fn unpack(&mut self, buf: &[u8]) -> Result<Option<Unpacked>, Error> {
        let Some(&first) = buf.first() else {
            return Ok(None);
        };
        let (words, header) = if first < 127 {
            (first as usize, 1)
        } else {
            if buf.len() < 4 {
                return Ok(None);
            }
            (buf[1] as usize | (buf[2] as usize) << 8 | (buf[3] as usize) << 16, 4)
        };
        let len = words * 4;
        if len > MAX_PACKET {
            return Err(Error::BadLength(len));
        }
        if buf.len() < header + len {
            return Ok(None);
        }
        check_status(&buf[header..header + len])?;
        Ok(Some(Unpacked {
            payload: header..header + len,
            consumed: header + len,
        }))
    }
}

/// A four-byte length in bytes. The payload stays aligned to four bytes,
/// which the abridged framing doesn't give.
#[derive(Debug, Default)]
pub struct Intermediate {
    announced: bool,
}

impl Intermediate {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Transport for Intermediate {
    fn pack(&mut self, payload: &[u8], out: &mut Vec<u8>) {
        assert_eq!(payload.len() % 4, 0, "a payload is a whole number of words");
        if !self.announced {
            out.extend_from_slice(&[0xee; 4]);
            self.announced = true;
        }
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }

    fn unpack(&mut self, buf: &[u8]) -> Result<Option<Unpacked>, Error> {
        if buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        if len > MAX_PACKET {
            return Err(Error::BadLength(len));
        }
        if buf.len() < 4 + len {
            return Ok(None);
        }
        check_status(&buf[4..4 + len])?;
        Ok(Some(Unpacked {
            payload: 4..4 + len,
            consumed: 4 + len,
        }))
    }
}

/// The original framing: a length, a sequence number and a CRC-32. It needs
/// no announcement.
#[derive(Debug, Default)]
pub struct Full {
    send_seq: u32,
    recv_seq: u32,
}

impl Full {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Transport for Full {
    fn pack(&mut self, payload: &[u8], out: &mut Vec<u8>) {
        assert_eq!(payload.len() % 4, 0, "a payload is a whole number of words");
        let start = out.len();
        out.extend_from_slice(&((payload.len() + 12) as u32).to_le_bytes());
        out.extend_from_slice(&self.send_seq.to_le_bytes());
        out.extend_from_slice(payload);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_le_bytes());
        self.send_seq = self.send_seq.wrapping_add(1);
    }

    fn unpack(&mut self, buf: &[u8]) -> Result<Option<Unpacked>, Error> {
        if buf.len() < 4 {
            return Ok(None);
        }
        let raw = i32::from_le_bytes(buf[..4].try_into().unwrap());
        if raw < 0 {
            // An error code comes alone, with no frame around it.
            return Err(Error::Status(raw));
        }
        let len = raw as usize;
        if !(12..=MAX_PACKET).contains(&len) {
            return Err(Error::BadLength(len));
        }
        if buf.len() < len {
            return Ok(None);
        }

        let seq = u32::from_le_bytes(buf[4..8].try_into().unwrap());
        let expected = crc32(&buf[..len - 4]);
        let actual = u32::from_le_bytes(buf[len - 4..len].try_into().unwrap());
        if expected != actual {
            return Err(Error::BadChecksum { expected, actual });
        }
        if seq != self.recv_seq {
            return Err(Error::BadSequence {
                expected: self.recv_seq,
                actual: seq,
            });
        }
        self.recv_seq = self.recv_seq.wrapping_add(1);

        check_status(&buf[8..len - 4])?;
        Ok(Some(Unpacked {
            payload: 8..len - 4,
            consumed: len,
        }))
    }
}

/// The intermediate framing with 0 to 15 random bytes after each payload,
/// so that packet sizes say less. The length counts them; the receiver
/// finds the payload's own length inside it.
#[derive(Debug)]
pub struct PaddedIntermediate {
    announced: bool,
    /// A small generator for the padding, which needs to look random rather
    /// than be secret.
    state: u64,
}

impl PaddedIntermediate {
    /// `seed` starts the padding's generator.
    pub fn new(seed: u64) -> Self {
        Self {
            announced: false,
            state: seed | 1,
        }
    }

    fn next(&mut self) -> u64 {
        // xorshift64*
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
}

impl Transport for PaddedIntermediate {
    fn pack(&mut self, payload: &[u8], out: &mut Vec<u8>) {
        assert_eq!(payload.len() % 4, 0, "a payload is a whole number of words");
        if !self.announced {
            out.extend_from_slice(&[0xdd; 4]);
            self.announced = true;
        }
        let random = self.next();
        let padding = (random % 16) as usize;
        out.extend_from_slice(&((payload.len() + padding) as u32).to_le_bytes());
        out.extend_from_slice(payload);
        out.extend_from_slice(&random.to_le_bytes()[..padding.min(8)]);
        out.extend(std::iter::repeat(0x5a).take(padding.saturating_sub(8)));
    }

    fn unpack(&mut self, buf: &[u8]) -> Result<Option<Unpacked>, Error> {
        if buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        if len > MAX_PACKET {
            return Err(Error::BadLength(len));
        }
        if buf.len() < 4 + len {
            return Ok(None);
        }
        let padded = &buf[4..4 + len];
        let payload = payload_len(padded)?;
        Ok(Some(Unpacked {
            payload: 4..4 + payload,
            consumed: 4 + len,
        }))
    }
}

/// How much of a padded payload is the message: an unencrypted message says
/// its length, and an encrypted one is 24 bytes and whole blocks.
fn payload_len(padded: &[u8]) -> Result<usize, Error> {
    if padded.len() < 24 {
        // Short of any message: a transport error, padded.
        if padded.len() >= 4 {
            check_status(&padded[..4])?;
        }
        return Err(Error::BadLength(padded.len()));
    }
    let len = if padded[..8] == [0; 8] {
        20 + u32::from_le_bytes(padded[16..20].try_into().unwrap()) as usize
    } else {
        24 + (padded.len() - 24) / 16 * 16
    };
    if len > padded.len() {
        return Err(Error::BadLength(len));
    }
    Ok(len)
}

/// Which framing goes inside the obfuscation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObfuscatedFraming {
    Abridged,
    Intermediate,
    /// The only framing that MTProxies with a `dd` secret take.
    PaddedIntermediate,
}

impl ObfuscatedFraming {
    fn tag(self) -> [u8; 4] {
        match self {
            Self::Abridged => [0xef; 4],
            Self::Intermediate => [0xee; 4],
            Self::PaddedIntermediate => [0xdd; 4],
        }
    }
}

/// A framing inside AES-256-CTR, keyed by 64 random bytes that the client
/// sends first. The bytes also name the framing and the data centre, and
/// with an MTProxy's secret mixed into the keys, only the proxy can read them.
pub struct Obfuscated {
    inner: Box<dyn Transport + Send>,
    header: Option<[u8; 64]>,
    encrypt: Ctr,
    decrypt: Ctr,
}

impl fmt::Debug for Obfuscated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Obfuscated")
    }
}

/// What the first four bytes must not look like, so that the server doesn't
/// take the stream for another protocol: HTTP, a plain framing, or TLS.
const RESERVED_STARTS: [[u8; 4]; 7] = [
    *b"HEAD",
    *b"POST",
    *b"GET ",
    *b"OPTI",
    [0xee; 4],
    [0xdd; 4],
    [0x16, 0x03, 0x01, 0x02],
];

impl Obfuscated {
    /// `random` is 64 random bytes; a few are changed when they would look
    /// like something else. `dc_id` is the data centre to reach, plus 10000
    /// on the test servers, and negative for a media one; a proxy needs it.
    /// `secret` is an MTProxy's 16-byte secret.
    pub fn new(framing: ObfuscatedFraming, dc_id: i16, secret: Option<&[u8; 16]>, random: [u8; 64]) -> Self {
        let mut init = random;
        while init[0] == 0xef || RESERVED_STARTS.iter().any(|start| init[..4] == *start) {
            init[0] = init[0].wrapping_add(1);
        }
        if init[4..8] == [0; 4] {
            init[4] = 1;
        }
        init[56..60].copy_from_slice(&framing.tag());
        init[60..62].copy_from_slice(&dc_id.to_le_bytes());

        let (encrypt, decrypt) = keys(&init, secret);
        let mut encrypt = Ctr::new(&encrypt.0, &encrypt.1);
        let mut encrypted = init;
        encrypt.apply(&mut encrypted);
        // The tag and what follows it go encrypted; the keys can't.
        let mut header = init;
        header[56..].copy_from_slice(&encrypted[56..]);
        let decrypt = Ctr::new(&decrypt.0, &decrypt.1);

        let inner: Box<dyn Transport + Send> = match framing {
            ObfuscatedFraming::Abridged => Box::new(Abridged { announced: true }),
            ObfuscatedFraming::Intermediate => Box::new(Intermediate { announced: true }),
            ObfuscatedFraming::PaddedIntermediate => {
                let seed = u64::from_le_bytes(random[..8].try_into().unwrap());
                Box::new(PaddedIntermediate {
                    announced: true,
                    ..PaddedIntermediate::new(seed)
                })
            }
        };
        Self {
            inner,
            header: Some(header),
            encrypt,
            decrypt,
        }
    }
}

/// An AES-256 key, and the counter that CTR starts from.
pub type KeyAndIv = ([u8; 32], [u8; 16]);

/// The keys and counters of both directions, from the client's 64 bytes:
/// bytes 8 to 56 for sending, the same reversed for receiving. A secret is
/// hashed into each key.
pub fn keys(init: &[u8; 64], secret: Option<&[u8; 16]>) -> (KeyAndIv, KeyAndIv) {
    let derive = |material: &[u8]| {
        let mut key: [u8; 32] = material[..32].try_into().unwrap();
        if let Some(secret) = secret {
            key = tg_crypto::sha256(&[&key, secret]);
        }
        let iv: [u8; 16] = material[32..48].try_into().unwrap();
        (key, iv)
    };
    let mut reversed = init[8..56].to_vec();
    reversed.reverse();
    (derive(&init[8..56]), derive(&reversed))
}

impl Transport for Obfuscated {
    fn pack(&mut self, payload: &[u8], out: &mut Vec<u8>) {
        if let Some(header) = self.header.take() {
            out.extend_from_slice(&header);
        }
        let start = out.len();
        self.inner.pack(payload, out);
        self.encrypt.apply(&mut out[start..]);
    }

    fn unpack(&mut self, buf: &[u8]) -> Result<Option<Unpacked>, Error> {
        self.inner.unpack(buf)
    }

    fn receive(&mut self, bytes: &mut [u8]) {
        self.decrypt.apply(bytes);
    }
}

const fn crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

static CRC32_TABLE: [u32; 256] = crc32_table();

/// CRC-32 as in zlib and Ethernet.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc = CRC32_TABLE[((crc ^ *byte as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(transport: &mut dyn Transport, receiver: &mut dyn Transport, announce: usize) {
        for (index, len) in [0usize, 4, 16, 504, 508, 512, 4096].into_iter().enumerate() {
            let payload: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
            let mut wire = Vec::new();
            transport.pack(&payload, &mut wire);
            let framed = if index == 0 { &wire[announce..] } else { &wire[..] };

            // Every strict prefix needs more bytes.
            for cut in 0..framed.len() {
                assert_eq!(receiver_peek(receiver, &framed[..cut]), None, "len {len}, cut {cut}");
            }
            let unpacked = receiver.unpack(framed).unwrap().unwrap();
            assert_eq!(&framed[unpacked.payload.clone()], payload, "len {len}");
            assert_eq!(unpacked.consumed, framed.len());
        }
    }

    /// Unpacks without advancing the receiver's state, which only a whole packet does.
    fn receiver_peek(receiver: &mut dyn Transport, buf: &[u8]) -> Option<Unpacked> {
        receiver.unpack(buf).unwrap()
    }

    #[test]
    fn abridged() {
        roundtrip(&mut Abridged::new(), &mut Abridged::new(), 1);
        let mut wire = Vec::new();
        Abridged::new().pack(&[1, 2, 3, 4], &mut wire);
        assert_eq!(wire, [0xef, 1, 1, 2, 3, 4]);

        let mut wire = Vec::new();
        let mut transport = Abridged::new();
        transport.pack(&[], &mut Vec::new());
        transport.pack(&[0; 508], &mut wire);
        assert_eq!(&wire[..4], [0x7f, 127, 0, 0]);
    }

    #[test]
    fn intermediate() {
        roundtrip(&mut Intermediate::new(), &mut Intermediate::new(), 4);
        let mut wire = Vec::new();
        Intermediate::new().pack(&[1, 2, 3, 4], &mut wire);
        assert_eq!(wire, [0xee, 0xee, 0xee, 0xee, 4, 0, 0, 0, 1, 2, 3, 4]);
    }

    #[test]
    fn full() {
        roundtrip(&mut Full::new(), &mut Full::new(), 0);

        let mut wire = Vec::new();
        let mut sender = Full::new();
        sender.pack(&[1, 2, 3, 4], &mut wire);
        assert_eq!(&wire[..8], [16, 0, 0, 0, 0, 0, 0, 0]);

        let mut corrupted = wire.clone();
        corrupted[9] ^= 1;
        assert!(matches!(Full::new().unpack(&corrupted), Err(Error::BadChecksum { .. })));

        // A replayed packet has an old sequence number.
        let mut receiver = Full::new();
        receiver.unpack(&wire).unwrap().unwrap();
        assert_eq!(
            receiver.unpack(&wire),
            Err(Error::BadSequence { expected: 1, actual: 0 })
        );
    }

    /// An encrypted-looking payload: 24 bytes of header and whole blocks.
    fn encrypted(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i as u8) | 1).collect()
    }

    #[test]
    fn padded_intermediate() {
        let mut sender = PaddedIntermediate::new(7);
        let mut receiver = PaddedIntermediate::new(1);
        let mut paddings = std::collections::HashSet::new();
        for (index, len) in [24usize, 40, 504, 4120].into_iter().enumerate() {
            let payload = encrypted(len);
            let mut wire = Vec::new();
            sender.pack(&payload, &mut wire);
            let framed = if index == 0 {
                assert_eq!(wire[..4], [0xdd; 4]);
                &wire[4..]
            } else {
                &wire[..]
            };
            let padding = framed.len() - 4 - len;
            assert!(padding < 16);
            paddings.insert(padding);
            for cut in 0..framed.len() {
                assert_eq!(receiver.unpack(&framed[..cut]).unwrap(), None);
            }
            let unpacked = receiver.unpack(framed).unwrap().unwrap();
            assert_eq!(&framed[unpacked.payload], payload);
            assert_eq!(unpacked.consumed, framed.len());
        }
        assert!(paddings.len() > 1, "the padding varies");

        // An unencrypted message says its own length.
        let mut plain = vec![0u8; 8];
        plain.extend_from_slice(&7i64.to_le_bytes());
        plain.extend_from_slice(&8u32.to_le_bytes());
        plain.extend_from_slice(&[9; 8]);
        let mut framed = ((plain.len() + 3) as u32).to_le_bytes().to_vec();
        framed.extend_from_slice(&plain);
        framed.extend_from_slice(&[1, 2, 3]);
        let unpacked = PaddedIntermediate::new(1).unpack(&framed).unwrap().unwrap();
        assert_eq!(&framed[unpacked.payload], plain);

        let mut error = 6u32.to_le_bytes().to_vec();
        error.extend_from_slice(&(-404i32).to_le_bytes());
        error.extend_from_slice(&[0, 0]);
        assert_eq!(PaddedIntermediate::new(1).unpack(&error), Err(Error::Status(-404)));
    }

    /// The server's side of the obfuscation, as the docs describe it.
    struct ObfuscatedServer {
        decrypt: Ctr,
        encrypt: Ctr,
    }

    impl ObfuscatedServer {
        /// Reads the client's 64 bytes, and returns the tag and the data centre.
        fn accept(header: &[u8], secret: Option<&[u8; 16]>) -> (Self, [u8; 4], i16) {
            let init: [u8; 64] = header.try_into().unwrap();
            let (client_send, client_receive) = keys(&init, secret);
            let mut decrypt = Ctr::new(&client_send.0, &client_send.1);
            let mut plain = init;
            decrypt.apply(&mut plain);
            let tag = plain[56..60].try_into().unwrap();
            let dc_id = i16::from_le_bytes(plain[60..62].try_into().unwrap());
            let encrypt = Ctr::new(&client_receive.0, &client_receive.1);
            (Self { decrypt, encrypt }, tag, dc_id)
        }
    }

    #[test]
    fn obfuscated() {
        let secret = [3u8; 16];
        for (framing, tag) in [
            (ObfuscatedFraming::Abridged, [0xef; 4]),
            (ObfuscatedFraming::Intermediate, [0xee; 4]),
            (ObfuscatedFraming::PaddedIntermediate, [0xdd; 4]),
        ] {
            for secret in [None, Some(&secret)] {
                let mut client = Obfuscated::new(framing, -10002, secret, [0x44; 64]);
                let mut wire = Vec::new();
                client.pack(&encrypted(40), &mut wire);
                client.pack(&encrypted(24), &mut wire);
                assert_ne!(wire[56..60], tag, "the tag goes encrypted");

                let (mut server, got_tag, dc_id) = ObfuscatedServer::accept(&wire[..64], secret);
                assert_eq!((got_tag, dc_id), (tag, -10002));
                let mut stream = wire[64..].to_vec();
                server.decrypt.apply(&mut stream);
                let mut receiver: Box<dyn Transport> = match framing {
                    ObfuscatedFraming::Abridged => Box::new(Abridged { announced: true }),
                    ObfuscatedFraming::Intermediate => Box::new(Intermediate { announced: true }),
                    ObfuscatedFraming::PaddedIntermediate => Box::new(PaddedIntermediate::new(1)),
                };
                let first = receiver.unpack(&stream).unwrap().unwrap();
                assert_eq!(stream[first.payload.clone()], encrypted(40));
                let second = receiver.unpack(&stream[first.consumed..]).unwrap().unwrap();
                assert_eq!(second.payload.len(), 24);

                // And back: the server's packet, which the client decrypts as it arrives.
                let mut reply = Vec::new();
                Intermediate { announced: true }.pack(&encrypted(56), &mut reply);
                if framing == ObfuscatedFraming::Abridged {
                    reply.clear();
                    Abridged { announced: true }.pack(&encrypted(56), &mut reply);
                }
                server.encrypt.apply(&mut reply);
                let (a, b) = reply.split_at_mut(3);
                client.receive(a);
                client.receive(b);
                let unpacked = client.unpack(&reply).unwrap().unwrap();
                assert_eq!(reply[unpacked.payload], encrypted(56));
            }
        }
    }

    /// The expected bytes come from an independent implementation: the
    /// client's side as Telegram's documentation describes it, in Python
    /// with the `cryptography` package.
    #[test]
    fn obfuscated_matches_an_independent_implementation() {
        let random: [u8; 64] = core::array::from_fn(|i| i as u8);
        let mut client = Obfuscated::new(ObfuscatedFraming::Intermediate, 2, Some(&[0x11; 16]), random);
        let mut wire = Vec::new();
        client.pack(&encrypted(40), &mut wire);
        let expected = include_str!("../testdata/obfuscated_vector.hex").trim();
        let expected: Vec<u8> = (0..expected.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&expected[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(wire, expected);
    }

    #[test]
    fn obfuscated_headers_dont_look_like_other_protocols() {
        for start in [*b"POST", [0xef, 1, 2, 3], [0xee; 4], [0x16, 0x03, 0x01, 0x02]] {
            let mut random = [7u8; 64];
            random[..4].copy_from_slice(&start);
            random[4..8].fill(0);
            let mut wire = Vec::new();
            Obfuscated::new(ObfuscatedFraming::Abridged, 2, None, random).pack(&[0; 24], &mut wire);
            assert!(wire[0] != 0xef && !RESERVED_STARTS.contains(&wire[..4].try_into().unwrap()));
            assert_ne!(wire[4..8], [0; 4]);
        }
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn transport_errors_are_reported() {
        let code = (-404i32).to_le_bytes();

        let mut wire = vec![1];
        wire.extend_from_slice(&code);
        assert_eq!(Abridged::new().unpack(&wire), Err(Error::Status(-404)));

        let mut wire = vec![4, 0, 0, 0];
        wire.extend_from_slice(&code);
        assert_eq!(Intermediate::new().unpack(&wire), Err(Error::Status(-404)));

        assert_eq!(Full::new().unpack(&code), Err(Error::Status(-404)));
    }

    #[test]
    fn absurd_lengths_are_refused() {
        assert!(matches!(
            Intermediate::new().unpack(&[0xff, 0xff, 0xff, 0x7f]),
            Err(Error::BadLength(_))
        ));
        assert!(matches!(
            Abridged::new().unpack(&[0x7f, 0xff, 0xff, 0xff]),
            Err(Error::BadLength(_))
        ));
        assert!(matches!(Full::new().unpack(&[4, 0, 0, 0]), Err(Error::BadLength(4))));
    }
}
