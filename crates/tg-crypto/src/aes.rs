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
//!
//! [`Ctr`] is AES-256 in counter mode, which the obfuscated transports use
//! on the whole stream.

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

/// AES-256 in counter mode, as a stream: each call goes on where the last
/// one stopped. The counter is the whole 16-byte block, big-endian.
#[derive(Clone)]
pub struct Ctr {
    cipher: Aes256,
    counter: [u8; BLOCK],
    keystream: [u8; BLOCK],
    /// How much of `keystream` was used.
    used: usize,
}

impl Ctr {
    pub fn new(key: &[u8; 32], iv: &[u8; 16]) -> Self {
        Self {
            cipher: Aes256::new(GenericArray::from_slice(key)),
            counter: *iv,
            keystream: [0; BLOCK],
            used: BLOCK,
        }
    }

    /// Encrypts or decrypts `data` in place: the two are the same.
    pub fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            if self.used == BLOCK {
                self.keystream = self.counter;
                self.cipher
                    .encrypt_block(GenericArray::from_mut_slice(&mut self.keystream));
                self.counter = u128::from_be_bytes(self.counter).wrapping_add(1).to_be_bytes();
                self.used = 0;
            }
            *byte ^= self.keystream[self.used];
            self.used += 1;
        }
    }
}

impl std::fmt::Debug for Ctr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key stays out of logs.
        f.write_str("Ctr")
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

    /// NIST SP 800-38A, F.5.5: CTR-AES256.Encrypt.
    #[test]
    fn counter_mode_matches_nist() {
        let key: [u8; 32] = hex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4")
            .try_into()
            .unwrap();
        let iv: [u8; 16] = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff").try_into().unwrap();
        let plain = hex(concat!(
            "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51",
            "30c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710"
        ));
        let expected = hex(concat!(
            "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c5",
            "2b0930daa23de94ce87017ba2d84988ddfc9c58db67aada613c2dd08457941a6"
        ));
        // In pieces that don't line up with the blocks, as a stream comes.
        let mut data = plain.clone();
        let mut ctr = Ctr::new(&key, &iv);
        let (a, rest) = data.split_at_mut(5);
        let (b, c) = rest.split_at_mut(20);
        ctr.apply(a);
        ctr.apply(b);
        ctr.apply(c);
        assert_eq!(data, expected);
        Ctr::new(&key, &iv).apply(&mut data);
        assert_eq!(data, plain);
    }

    #[test]
    fn the_counter_wraps_around() {
        let mut wrapped = [0u8; 32];
        Ctr::new(&[1; 32], &[0xff; 16]).apply(&mut wrapped);
        let mut zero = [0u8; 16];
        Ctr::new(&[1; 32], &[0; 16]).apply(&mut zero);
        assert_eq!(wrapped[16..], zero);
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
