//! Encryption of messages as MTProto 1.0 defined it.
//!
//! Only one message still uses it: the inner message of
//! `auth.bindTempAuthKey`, which the permanent key encrypts to bind a
//! temporary key to it. The message key is the low 128 bits of the SHA-1 of
//! the plaintext before padding, and four SHA-1s over parts of the
//! authorization key derive the AES key and IV from it. The plaintext is a
//! whole MTProto message, `salt (8) + session_id (8) + msg_id (8) +
//! seq_no (4) + length (4) + body`, padded to whole blocks.

use crate::aes::{ige_decrypt, ige_encrypt};
use crate::message::{Error, Side};
use crate::{constant_time_eq, random_array, sha1, AuthKey};

/// The size of `auth_key_id` and `msg_key` together.
const HEADER: usize = 8 + 16;
/// Where a message's length is, in its plaintext.
const LENGTH_AT: usize = 28;

/// The message key of a plaintext: the low 128 bits of its SHA-1.
pub fn calc_msg_key(plaintext: &[u8]) -> [u8; 16] {
    sha1(&[plaintext])[4..].try_into().unwrap()
}

/// Derives the AES key and IV for a message from its message key.
pub fn calc_key(auth_key: &AuthKey, msg_key: &[u8; 16], side: Side) -> ([u8; 32], [u8; 32]) {
    let x = side.x();
    let data = auth_key.data();
    let a = sha1(&[msg_key, &data[x..x + 32]]);
    let b = sha1(&[&data[32 + x..48 + x], msg_key, &data[48 + x..64 + x]]);
    let c = sha1(&[&data[64 + x..96 + x], msg_key]);
    let d = sha1(&[msg_key, &data[96 + x..128 + x]]);

    let mut key = [0; 32];
    key[..8].copy_from_slice(&a[..8]);
    key[8..20].copy_from_slice(&b[8..]);
    key[20..].copy_from_slice(&c[4..16]);

    let mut iv = [0; 32];
    iv[..12].copy_from_slice(&a[8..]);
    iv[12..20].copy_from_slice(&b[..8]);
    iv[20..24].copy_from_slice(&c[16..]);
    iv[24..].copy_from_slice(&d[..8]);

    (key, iv)
}

/// The number of padding bytes for a plaintext of `len` bytes: enough to
/// fill the last block, and no more.
pub fn padding_len(len: usize) -> usize {
    (16 - len % 16) % 16
}

/// Encrypts `plaintext`, taking its padding from the front of `padding`.
pub fn encrypt_with(plaintext: &[u8], auth_key: &AuthKey, side: Side, padding: &[u8; 16]) -> Vec<u8> {
    let pad = padding_len(plaintext.len());
    let msg_key = calc_msg_key(plaintext);
    let mut out = Vec::with_capacity(HEADER + plaintext.len() + pad);
    out.extend_from_slice(&auth_key.key_id());
    out.extend_from_slice(&msg_key);
    out.extend_from_slice(plaintext);
    out.extend_from_slice(&padding[..pad]);

    let (key, iv) = calc_key(auth_key, &msg_key, side);
    ige_encrypt(&mut out[HEADER..], &key, &iv);
    out
}

/// Encrypts a message from the client, with random padding.
pub fn encrypt(plaintext: &[u8], auth_key: &AuthKey) -> Vec<u8> {
    encrypt_with(plaintext, auth_key, Side::Client, &random_array())
}

/// Decrypts a message that `sender` encrypted, and checks its message key.
/// The result has no padding: the length inside the message says where the
/// plaintext ends, so a length that leaves 16 bytes or more over, or runs
/// past the end, means the wrong key or a changed message.
pub fn decrypt_from(message: &[u8], auth_key: &AuthKey, sender: Side) -> Result<Vec<u8>, Error> {
    if message.len() < HEADER + 2 * 16 || (message.len() - HEADER) % 16 != 0 {
        return Err(Error::InvalidLength);
    }
    if message[..8] != auth_key.key_id() {
        return Err(Error::AuthKeyMismatch);
    }
    let msg_key: [u8; 16] = message[8..HEADER].try_into().unwrap();
    let (key, iv) = calc_key(auth_key, &msg_key, sender);

    let mut plaintext = message[HEADER..].to_vec();
    ige_decrypt(&mut plaintext, &key, &iv);

    let declared = u32::from_le_bytes(plaintext[LENGTH_AT..LENGTH_AT + 4].try_into().unwrap()) as usize;
    let end = (LENGTH_AT + 4).saturating_add(declared);
    if end > plaintext.len() || plaintext.len() - end >= 16 {
        return Err(Error::MessageKeyMismatch);
    }
    plaintext.truncate(end);
    if !constant_time_eq(&calc_msg_key(&plaintext), &msg_key) {
        return Err(Error::MessageKeyMismatch);
    }
    Ok(plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn key() -> AuthKey {
        AuthKey::from_bytes(core::array::from_fn(|i| (i * 31 + 7) as u8))
    }

    /// A message of 52 bytes: a header, a length of 20, and 20 bytes of body.
    fn plaintext() -> Vec<u8> {
        let mut out: Vec<u8> = (0..28).map(|i| (i * 7 + 3) as u8).collect();
        out.extend_from_slice(&20u32.to_le_bytes());
        out.extend((0..20).map(|i| (i * 5 + 1) as u8));
        out
    }

    // The known answers below come from a separate Python script that
    // follows the formulas of MTProto 1.0, with `hashlib` and AES-ECB from
    // `cryptography`.

    #[test]
    fn known_keys() {
        let msg_key = calc_msg_key(&plaintext());
        assert_eq!(msg_key.to_vec(), hex("159f7aa645989351f3e6a076345ed2b8"));

        let (key, iv) = calc_key(&self::key(), &msg_key, Side::Client);
        assert_eq!(
            key.to_vec(),
            hex("1fe5d0eb231263a57f979ffe8491ebe70e7d2eac42136c147c1e68d199ac06f2")
        );
        assert_eq!(
            iv.to_vec(),
            hex("c8f186d15916f113916b0498cbcd49e7e993dfb50ca40d865c74e5eafb769237")
        );

        let (key, iv) = calc_key(&self::key(), &msg_key, Side::Server);
        assert_eq!(
            key.to_vec(),
            hex("0518a7cc4d3b99c18f30e6563b1a4d9411138d83b81bba3122dd9ab46e61c324")
        );
        assert_eq!(
            iv.to_vec(),
            hex("74e3b8881046650cc9cce18a5465721d6ec9781ac9e04aa611faf39c7cdfe7d0")
        );
    }

    #[test]
    fn known_message() {
        let message = encrypt_with(&plaintext(), &key(), Side::Client, &[0xab; 16]);
        assert_eq!(
            message,
            hex(concat!(
                "08d3c873b7e89ff2159f7aa645989351f3e6a076345ed2b843616d58992c05d7",
                "6627971153ac2bd1ebd7a56c8b6a38c949988f50c934bcd3928674f8d1510244",
                "15aaae784bcfb5a1e4326d1c1213f72d471179ce563661e6"
            ))
        );
        assert_eq!(decrypt_from(&message, &key(), Side::Client).unwrap(), plaintext());
    }

    #[test]
    fn padding_fills_the_block() {
        for len in 0..100 {
            let pad = padding_len(len);
            assert!(pad < 16, "{len} -> {pad}");
            assert_eq!((len + pad) % 16, 0);
        }
    }

    #[test]
    fn roundtrip_with_every_padding() {
        let key = key();
        for body in (0..64).step_by(4) {
            let mut plaintext = vec![0x11; 28];
            plaintext.extend_from_slice(&(body as u32).to_le_bytes());
            plaintext.extend((0..body).map(|i| i as u8));
            for side in [Side::Client, Side::Server] {
                let message = encrypt_with(&plaintext, &key, side, &random_array());
                assert_eq!((message.len() - 24) % 16, 0);
                assert_eq!(decrypt_from(&message, &key, side).unwrap(), plaintext);
            }
        }
        let message = encrypt(&plaintext(), &key);
        assert_eq!(decrypt_from(&message, &key, Side::Client).unwrap(), plaintext());
    }

    #[test]
    fn bad_messages_are_refused() {
        let key = key();
        let message = encrypt_with(&plaintext(), &key, Side::Client, &[0; 16]);
        assert_eq!(
            decrypt_from(&message, &key, Side::Server),
            Err(Error::MessageKeyMismatch)
        );
        let mut changed = message.clone();
        changed[30] ^= 1;
        assert_eq!(
            decrypt_from(&changed, &key, Side::Client),
            Err(Error::MessageKeyMismatch)
        );
        assert_eq!(
            decrypt_from(&message[..message.len() - 1], &key, Side::Client),
            Err(Error::InvalidLength)
        );
        assert_eq!(
            decrypt_from(&message[..40], &key, Side::Client),
            Err(Error::InvalidLength)
        );
        let other = AuthKey::from_bytes([1; 256]);
        assert_eq!(
            decrypt_from(&message, &other, Side::Client),
            Err(Error::AuthKeyMismatch)
        );
    }

    #[test]
    fn padding_of_a_block_or_more_is_refused() {
        // A message key over the plaintext alone, as a sender would make
        // it, but a whole block of padding or more after it.
        let key = key();
        let mut whole_blocks = vec![0x11; 28];
        whole_blocks.extend_from_slice(&16u32.to_le_bytes());
        whole_blocks.extend_from_slice(&[0x22; 16]);
        for (plaintext, padding) in [(plaintext(), 28), (whole_blocks, 16)] {
            let msg_key = calc_msg_key(&plaintext);
            let (aes_key, aes_iv) = calc_key(&key, &msg_key, Side::Client);
            let mut body = plaintext.clone();
            body.resize(plaintext.len() + padding, 0);
            ige_encrypt(&mut body, &aes_key, &aes_iv);
            let message = [&key.key_id()[..], &msg_key, &body].concat();
            assert_eq!(
                decrypt_from(&message, &key, Side::Client),
                Err(Error::MessageKeyMismatch),
                "{padding}"
            );
        }
    }

    #[test]
    fn a_wrong_length_is_refused() {
        let key = key();
        for declared in [16u32, 24, 36, 40, u32::MAX] {
            let mut plaintext = plaintext();
            plaintext[28..32].copy_from_slice(&declared.to_le_bytes());
            let message = encrypt_with(&plaintext, &key, Side::Client, &[0; 16]);
            assert_eq!(
                decrypt_from(&message, &key, Side::Client),
                Err(Error::MessageKeyMismatch),
                "{declared}"
            );
        }
    }
}
