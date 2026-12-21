//! Encryption of messages under an authorization key, as MTProto 2.0 defines it.
//!
//! An encrypted message is `auth_key_id (8) + msg_key (16) + ciphertext`. The
//! message key is the middle of a SHA-256 over part of the authorization key
//! and the padded plaintext, and the AES key and IV are derived from it. The
//! two directions use different parts of the authorization key.

use std::fmt;

use crate::aes::{ige_decrypt, ige_encrypt};
use crate::{constant_time_eq, random_array, sha256, AuthKey};

/// Who encrypted a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Client,
    Server,
}

impl Side {
    /// The offset into the authorization key that this direction uses.
    pub(crate) fn x(self) -> usize {
        match self {
            Side::Client => 0,
            Side::Server => 8,
        }
    }
}

/// Why a message could not be decrypted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The message is too short, or its ciphertext isn't whole blocks.
    InvalidLength,
    /// The message was encrypted with another authorization key.
    AuthKeyMismatch,
    /// The message key doesn't match the plaintext, so the message was
    /// corrupted or forged.
    MessageKeyMismatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLength => write!(f, "encrypted message has an invalid length"),
            Self::AuthKeyMismatch => write!(f, "message was encrypted with another authorization key"),
            Self::MessageKeyMismatch => write!(f, "message key does not match the message"),
        }
    }
}

impl std::error::Error for Error {}

/// The size of `auth_key_id` and `msg_key` together.
const HEADER: usize = 8 + 16;
const MIN_PADDING: usize = 12;

/// The number of padding bytes for a plaintext of `len` bytes: at least 12,
/// and enough to fill the last block.
pub fn padding_len(len: usize) -> usize {
    MIN_PADDING + (16 - (len + MIN_PADDING) % 16) % 16
}

fn calc_msg_key(auth_key: &AuthKey, padded_plaintext: &[u8], side: Side) -> [u8; 16] {
    let x = side.x();
    let large = sha256(&[&auth_key.data()[88 + x..88 + x + 32], padded_plaintext]);
    large[8..24].try_into().unwrap()
}

/// Derives the AES key and IV for a message from its message key.
pub fn calc_key(auth_key: &AuthKey, msg_key: &[u8; 16], side: Side) -> ([u8; 32], [u8; 32]) {
    let x = side.x();
    let data = auth_key.data();
    let a = sha256(&[msg_key, &data[x..x + 36]]);
    let b = sha256(&[&data[40 + x..40 + x + 36], msg_key]);

    let mut key = [0; 32];
    key[..8].copy_from_slice(&a[..8]);
    key[8..24].copy_from_slice(&b[8..24]);
    key[24..].copy_from_slice(&a[24..]);

    let mut iv = [0; 32];
    iv[..8].copy_from_slice(&b[..8]);
    iv[8..24].copy_from_slice(&a[8..24]);
    iv[24..].copy_from_slice(&b[24..]);

    (key, iv)
}

/// Encrypts `plaintext`, taking its padding from the front of `padding`.
pub fn encrypt_with(plaintext: &[u8], auth_key: &AuthKey, side: Side, padding: &[u8; 32]) -> Vec<u8> {
    let pad = padding_len(plaintext.len());
    let mut out = Vec::with_capacity(HEADER + plaintext.len() + pad);
    out.extend_from_slice(&auth_key.key_id());
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(plaintext);
    out.extend_from_slice(&padding[..pad]);

    let msg_key = calc_msg_key(auth_key, &out[HEADER..], side);
    out[8..HEADER].copy_from_slice(&msg_key);

    let (key, iv) = calc_key(auth_key, &msg_key, side);
    ige_encrypt(&mut out[HEADER..], &key, &iv);
    out
}

/// Encrypts a message from the client to the server, with random padding.
pub fn encrypt(plaintext: &[u8], auth_key: &AuthKey) -> Vec<u8> {
    encrypt_with(plaintext, auth_key, Side::Client, &random_array())
}

/// Decrypts a message that `sender` encrypted, and checks its message key.
/// The result still has its padding.
pub fn decrypt_from(message: &[u8], auth_key: &AuthKey, sender: Side) -> Result<Vec<u8>, Error> {
    if message.len() < HEADER + 16 || (message.len() - HEADER) % 16 != 0 {
        return Err(Error::InvalidLength);
    }
    if message[..8] != auth_key.key_id() {
        return Err(Error::AuthKeyMismatch);
    }
    let msg_key: [u8; 16] = message[8..HEADER].try_into().unwrap();
    let (key, iv) = calc_key(auth_key, &msg_key, sender);

    let mut plaintext = message[HEADER..].to_vec();
    ige_decrypt(&mut plaintext, &key, &iv);

    if !constant_time_eq(&calc_msg_key(auth_key, &plaintext, sender), &msg_key) {
        return Err(Error::MessageKeyMismatch);
    }
    Ok(plaintext)
}

/// Decrypts a message from the server.
pub fn decrypt(message: &[u8], auth_key: &AuthKey) -> Result<Vec<u8>, Error> {
    decrypt_from(message, auth_key, Side::Server)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> AuthKey {
        AuthKey::from_bytes(core::array::from_fn(|i| (i * 31 + 7) as u8))
    }

    #[test]
    fn padding_fills_the_block() {
        for len in 0..100 {
            let pad = padding_len(len);
            assert!((12..28).contains(&pad), "{len} -> {pad}");
            assert_eq!((len + pad) % 16, 0);
        }
    }

    #[test]
    fn roundtrip_in_both_directions() {
        let key = key();
        let plaintext: Vec<u8> = (0..77).collect();
        for side in [Side::Client, Side::Server] {
            let message = encrypt_with(&plaintext, &key, side, &[9; 32]);
            assert_eq!(&message[..8], key.key_id());
            assert_eq!((message.len() - 24) % 16, 0);
            let decrypted = decrypt_from(&message, &key, side).unwrap();
            assert_eq!(&decrypted[..plaintext.len()], plaintext);
            assert!(decrypted[plaintext.len()..].iter().all(|b| *b == 9));
        }
    }

    #[test]
    fn the_other_direction_is_refused() {
        let key = key();
        let message = encrypt_with(b"hello", &key, Side::Client, &[0; 32]);
        assert_eq!(
            decrypt_from(&message, &key, Side::Server),
            Err(Error::MessageKeyMismatch)
        );
    }

    #[test]
    fn tampering_is_detected() {
        let key = key();
        let mut message = encrypt_with(b"hello", &key, Side::Server, &[0; 32]);
        let last = message.len() - 1;
        message[last] ^= 1;
        assert_eq!(decrypt(&message, &key), Err(Error::MessageKeyMismatch));
    }

    #[test]
    fn bad_lengths_and_keys_are_refused() {
        let key = key();
        let message = encrypt_with(b"hello", &key, Side::Server, &[0; 32]);
        assert_eq!(decrypt(&message[..message.len() - 1], &key), Err(Error::InvalidLength));
        assert_eq!(decrypt(&message[..24], &key), Err(Error::InvalidLength));

        let other = AuthKey::from_bytes([1; 256]);
        assert_eq!(decrypt(&message, &other), Err(Error::AuthKeyMismatch));
    }
}
