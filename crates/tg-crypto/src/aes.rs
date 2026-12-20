//! AES-256 in Infinite Garble Extension (IGE) mode, which MTProto uses for
//! every encrypted message.
//!
//! Each block depends on the previous plaintext and ciphertext blocks:
//!
//! ```text
//! c[i] = E(p[i] ^ c[i-1]) ^ p[i-1]
//! p[i] = D(c[i] ^ p[i-1]) ^ c[i-1]
//! ```
//!
//! The 32-byte IV is `c[0]` followed by `p[0]`.

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes256;

const BLOCK: usize = 16;

#[inline]
fn xor(a: &mut [u8; BLOCK], b: &[u8; BLOCK]) {
    for (x, y) in a.iter_mut().zip(b) {
        *x ^= y;
    }
}

/// Encrypts `data` in place.
///
/// # Panics
///
/// If the length of `data` is not a multiple of 16.
pub fn ige_encrypt(data: &mut [u8], key: &[u8; 32], iv: &[u8; 32]) {
    assert_eq!(data.len() % BLOCK, 0, "AES-IGE needs whole blocks");
    let cipher = Aes256::new(GenericArray::from_slice(key));

    let mut prev_cipher: [u8; BLOCK] = iv[..BLOCK].try_into().unwrap();
    let mut prev_plain: [u8; BLOCK] = iv[BLOCK..].try_into().unwrap();

    for chunk in data.chunks_exact_mut(BLOCK) {
        let plain: [u8; BLOCK] = (&*chunk).try_into().unwrap();
        let mut block = plain;
        xor(&mut block, &prev_cipher);
        cipher.encrypt_block(GenericArray::from_mut_slice(&mut block));
        xor(&mut block, &prev_plain);
        chunk.copy_from_slice(&block);
        prev_cipher = block;
        prev_plain = plain;
    }
}

/// Decrypts `data` in place.
///
/// # Panics
///
/// If the length of `data` is not a multiple of 16.
pub fn ige_decrypt(data: &mut [u8], key: &[u8; 32], iv: &[u8; 32]) {
    assert_eq!(data.len() % BLOCK, 0, "AES-IGE needs whole blocks");
    let cipher = Aes256::new(GenericArray::from_slice(key));

    let mut prev_cipher: [u8; BLOCK] = iv[..BLOCK].try_into().unwrap();
    let mut prev_plain: [u8; BLOCK] = iv[BLOCK..].try_into().unwrap();

    for chunk in data.chunks_exact_mut(BLOCK) {
        let ciphertext: [u8; BLOCK] = (&*chunk).try_into().unwrap();
        let mut block = ciphertext;
        xor(&mut block, &prev_plain);
        cipher.decrypt_block(GenericArray::from_mut_slice(&mut block));
        xor(&mut block, &prev_cipher);
        chunk.copy_from_slice(&block);
        prev_cipher = ciphertext;
        prev_plain = block;
    }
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

    /// The expected bytes come from an independent implementation: OpenSSL's
    /// AES-256-ECB, chained by hand in Python.
    #[test]
    fn matches_an_independent_implementation() {
        let key: [u8; 32] = core::array::from_fn(|i| i as u8);
        let iv: [u8; 32] = core::array::from_fn(|i| (255 - i) as u8);
        let plain: Vec<u8> = (0..48u8).map(|i| i.wrapping_mul(7).wrapping_add(3)).collect();
        let expected = hex(include_str!("../testdata/ige_vector.hex").trim());

        let mut data = plain.clone();
        ige_encrypt(&mut data, &key, &iv);
        assert_eq!(data, expected);

        ige_decrypt(&mut data, &key, &iv);
        assert_eq!(data, plain);
    }

    #[test]
    fn empty_input_is_allowed() {
        let mut data = [];
        ige_encrypt(&mut data, &[0; 32], &[0; 32]);
        ige_decrypt(&mut data, &[0; 32], &[0; 32]);
    }

    #[test]
    #[should_panic(expected = "whole blocks")]
    fn partial_blocks_are_refused() {
        ige_encrypt(&mut [0; 17], &[0; 32], &[0; 32]);
    }
}
