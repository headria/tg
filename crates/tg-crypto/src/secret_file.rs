//! Files in secret chats: each is encrypted with AES-256-IGE under a key
//! and IV of its own, which travel inside the end-to-end encrypted
//! message, and the server sees only a fingerprint of them.

use md5::{Digest, Md5};

use crate::aes::{ige_decrypt, ige_encrypt};

/// The fingerprint of a file's key and IV that the server keeps: the
/// first four bytes of `MD5(key + iv)` XORed with the next four.
pub fn fingerprint(key: &[u8; 32], iv: &[u8; 32]) -> i32 {
    let digest = Md5::new().chain_update(key).chain_update(iv).finalize();
    let word = |at: usize| i32::from_le_bytes(digest[at..at + 4].try_into().unwrap());
    word(0) ^ word(4)
}

/// Encrypts a file, padding it with zeros to whole blocks.
pub fn encrypt(data: &[u8], key: &[u8; 32], iv: &[u8; 32]) -> Vec<u8> {
    let mut out = data.to_vec();
    out.resize(data.len().div_ceil(16) * 16, 0);
    ige_encrypt(&mut out, key, iv);
    out
}

/// Decrypts a file and cuts it to its size, which the message gives.
/// `None` if the encrypted data is not whole blocks or is shorter than
/// `size`.
pub fn decrypt(data: &[u8], key: &[u8; 32], iv: &[u8; 32], size: usize) -> Option<Vec<u8>> {
    if data.len() % 16 != 0 || data.len() < size {
        return None;
    }
    let mut out = data.to_vec();
    ige_decrypt(&mut out, key, iv);
    out.truncate(size);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let (key, iv) = ([7u8; 32], [9u8; 32]);
        let data = b"a secret file of 33 bytes, or so!";
        let encrypted = encrypt(data, &key, &iv);
        assert_eq!(encrypted.len(), 48);
        assert_ne!(&encrypted[..data.len()], &data[..]);
        assert_eq!(decrypt(&encrypted, &key, &iv, data.len()).unwrap(), data);
        assert_eq!(decrypt(&encrypted[..47], &key, &iv, data.len()), None);
        assert_eq!(decrypt(&encrypted, &key, &iv, 49), None);
        // Whole blocks need no padding.
        assert_eq!(encrypt(&[1; 32], &key, &iv).len(), 32);
    }

    #[test]
    fn fingerprint_is_md5_folded() {
        // MD5 of 64 zero bytes is 3b5d3c7d207e37dceeedd301e35e2e58.
        let digest = [0x3bu8, 0x5d, 0x3c, 0x7d, 0x20, 0x7e, 0x37, 0xdc];
        let expected =
            i32::from_le_bytes(digest[..4].try_into().unwrap()) ^ i32::from_le_bytes(digest[4..].try_into().unwrap());
        assert_eq!(fingerprint(&[0; 32], &[0; 32]), expected);
        assert_ne!(fingerprint(&[0; 32], &[1; 32]), expected);
    }
}
