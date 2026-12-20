//! The cryptography that MTProto 2.0 needs.
//!
//! Nothing here does IO. Functions that need randomness take it as an
//! argument, so that they can be tested against fixed vectors, and
//! [`random_bytes`] is the source that callers normally pass in.

pub mod aes;
pub mod auth_key;
pub mod dh;
pub mod factorize;
pub mod message;
pub mod rsa;
pub mod srp;

pub use auth_key::AuthKey;

use sha1::Sha1;
use sha2::{Digest, Sha256};

/// Fills `buf` from the operating system's random source.
///
/// # Panics
///
/// If the operating system has no random source. There is no safe way to go on.
pub fn random_bytes(buf: &mut [u8]) {
    getrandom::getrandom(buf).expect("the operating system's random source failed");
}

/// A random array.
pub fn random_array<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    random_bytes(&mut out);
    out
}

/// SHA-1 of the concatenation of `parts`.
pub fn sha1(parts: &[&[u8]]) -> [u8; 20] {
    let mut hasher = Sha1::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// SHA-256 of the concatenation of `parts`.
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

/// Compares two byte strings without stopping at the first difference, so
/// that the time taken says nothing about where they differ.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_of_parts_match_hashes_of_the_whole() {
        assert_eq!(sha1(&[b"ab", b"c"]), sha1(&[b"abc"]));
        assert_eq!(
            sha1(&[b"abc"]),
            [
                0xa9, 0x99, 0x3e, 0x36, 0x47, 0x06, 0x81, 0x6a, 0xba, 0x3e, 0x25, 0x71, 0x78, 0x50, 0xc2, 0x6c, 0x9c,
                0xd0, 0xd8, 0x9d
            ]
        );
        assert_eq!(sha256(&[b"a", b"bc"])[..4], [0xba, 0x78, 0x16, 0xbf]);
    }

    #[test]
    fn constant_time_eq_compares() {
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"sama"));
        assert!(!constant_time_eq(b"same", b"sam"));
    }
}
