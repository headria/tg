//! Framing of packets on a stream.
//!
//! A TCP connection is a stream of bytes, so each packet needs a length. The
//! protocol defines several framings, and the first bytes that a client sends
//! tell the server which one it uses.

use std::fmt;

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
