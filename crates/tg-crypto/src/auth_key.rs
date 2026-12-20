//! The 2048-bit key that a client and a data centre share after the key exchange.

use std::fmt;

use crate::sha1;

/// An authorization key, and the two hashes of it that the protocol uses.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthKey {
    data: [u8; 256],
    aux_hash: [u8; 8],
    key_id: [u8; 8],
}

impl AuthKey {
    pub fn from_bytes(data: [u8; 256]) -> Self {
        let hash = sha1(&[&data]);
        Self {
            data,
            aux_hash: hash[..8].try_into().unwrap(),
            key_id: hash[12..].try_into().unwrap(),
        }
    }

    /// The key itself. Whoever has it can read and send the account's messages.
    pub fn to_bytes(&self) -> [u8; 256] {
        self.data
    }

    pub(crate) fn data(&self) -> &[u8; 256] {
        &self.data
    }

    /// The low 64 bits of the key's SHA-1, which every encrypted message starts with.
    pub fn key_id(&self) -> [u8; 8] {
        self.key_id
    }

    /// The hash that the last step of the key exchange sends back, to show
    /// that both sides computed the same key. `number` is 1 for success, 2
    /// for a retry and 3 for a failure.
    pub fn calc_new_nonce_hash(&self, new_nonce: &[u8; 32], number: u8) -> [u8; 16] {
        let hash = sha1(&[new_nonce, &[number], &self.aux_hash]);
        hash[4..].try_into().unwrap()
    }
}

impl fmt::Debug for AuthKey {
    /// Shows only the key's id, so that a log line can't leak the key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AuthKey {{ key_id: {:02x?} }}", self.key_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> AuthKey {
        AuthKey::from_bytes(core::array::from_fn(|i| i as u8))
    }

    #[test]
    fn hashes_come_from_the_keys_sha1() {
        let key = key();
        let hash = sha1(&[&key.to_bytes()]);
        assert_eq!(key.key_id(), hash[12..]);
        assert_eq!(key.aux_hash, hash[..8]);
    }

    #[test]
    fn nonce_hashes_differ_by_number() {
        let key = key();
        let nonce = [7; 32];
        let one = key.calc_new_nonce_hash(&nonce, 1);
        assert_ne!(one, key.calc_new_nonce_hash(&nonce, 2));
        assert_eq!(one, sha1(&[&nonce, &[1], &key.aux_hash])[4..]);
    }

    #[test]
    fn debug_hides_the_key() {
        let text = format!("{:?}", key());
        assert!(text.starts_with("AuthKey { key_id: ["));
        assert!(text.len() < 80);
    }
}
