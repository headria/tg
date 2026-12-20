//! Unencrypted messages, which only the key exchange uses.
//!
//! A plain message is `auth_key_id = 0 (8) + msg_id (8) + length (4) + body`.

use std::fmt;

/// Why a plain message was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The message is shorter than its header.
    TooShort,
    /// The message has an authorization key id, so it is encrypted.
    Encrypted,
    /// The message id is not one that a server makes.
    BadMsgId(i64),
    /// The body's length doesn't fit the message.
    BadLength { declared: usize, available: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort => write!(f, "plain message is too short"),
            Self::Encrypted => write!(f, "expected a plain message, got an encrypted one"),
            Self::BadMsgId(id) => write!(f, "plain message has a bad id {id}"),
            Self::BadLength { declared, available } => {
                write!(f, "plain message declares {declared} bytes, but has {available}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Wraps `body` as a plain message.
pub fn pack(msg_id: i64, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + body.len());
    out.extend_from_slice(&0i64.to_le_bytes());
    out.extend_from_slice(&msg_id.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// Takes the body out of a plain message from the server.
pub fn unpack(message: &[u8]) -> Result<&[u8], Error> {
    if message.len() < 20 {
        return Err(Error::TooShort);
    }
    if message[..8] != [0; 8] {
        return Err(Error::Encrypted);
    }
    let msg_id = i64::from_le_bytes(message[8..16].try_into().unwrap());
    // A server's reply to a client's message has an id that is 1 modulo 4.
    if msg_id <= 0 || msg_id % 4 != 1 {
        return Err(Error::BadMsgId(msg_id));
    }
    let declared = u32::from_le_bytes(message[16..20].try_into().unwrap()) as usize;
    let available = message.len() - 20;
    if declared == 0 || declared > available {
        return Err(Error::BadLength { declared, available });
    }
    Ok(&message[20..20 + declared])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_layout() {
        let message = pack(0x0102030405060708, &[9, 9, 9, 9]);
        assert_eq!(&message[..8], [0; 8]);
        assert_eq!(&message[8..16], [8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(&message[16..20], [4, 0, 0, 0]);
        assert_eq!(&message[20..], [9, 9, 9, 9]);
    }

    #[test]
    fn unpack_checks() {
        let good = pack(0x6000_0000_0000_0001, &[1, 2, 3, 4]);
        assert_eq!(unpack(&good).unwrap(), [1, 2, 3, 4]);

        assert_eq!(unpack(&good[..19]), Err(Error::TooShort));
        assert_eq!(
            unpack(&pack(0x6000_0000_0000_0004, &[1, 2, 3, 4])),
            Err(Error::BadMsgId(0x6000_0000_0000_0004))
        );

        let mut encrypted = good.clone();
        encrypted[0] = 1;
        assert_eq!(unpack(&encrypted), Err(Error::Encrypted));

        let mut long = good.clone();
        long[16] = 8;
        assert_eq!(
            unpack(&long),
            Err(Error::BadLength {
                declared: 8,
                available: 4
            })
        );
    }
}
