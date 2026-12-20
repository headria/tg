//! RSA encryption of the key exchange's inner data, with Telegram's own
//! padding scheme (`RSA_PAD`).

use std::sync::OnceLock;

use num_bigint::BigUint;

use crate::aes::ige_encrypt;
use crate::{random_array, random_bytes, sha1, sha256};

/// One of a server's public keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    n: BigUint,
    e: BigUint,
}

/// The production data centres' key.
const PRODUCTION_N: &str = "e8bb3305c0b52c6cf2afdf7637313489e63e05268e5badb601af417786472e5f93b85438968e20e6729a301c0afc121bf7151f834436f7fda680847a66bf64accec78ee21c0b316f0edafe2f41908da7bd1f4a5107638eeb67040ace472a14f90d9f7c2b7def99688ba3073adb5750bb02964902a359fe745d8170e36876d4fd8a5d41b2a76cbff9a13267eb9580b2d06d10357448d20d9da2191cb5d8c93982961cdfdeda629e37f1fb09a0722027696032fe61ed663db7a37f6f263d370f69db53a0dc0a1748bdaaff6209d5645485e6e001d1953255757e4b8e42813347b11da6ab500fd0ace7e6dfa3736199ccaf9397ed0745a427dcfa6cd67bcb1acff3";
/// The test data centres' key.
const TEST_N: &str = "c8c11d635691fac091dd9489aedced2932aa8a0bcefef05fa800892d9b52ed03200865c9e97211cb2ee6c7ae96d3fb0e15aeffd66019b44a08a240cfdd2868a85e1f54d6fa5deaa041f6941ddf302690d61dc476385c2fa655142353cb4e4b59f6e5b6584db76fe8b1370263246c010c93d011014113ebdf987d093f9d37c2be48352d69a1683f8f6e6c2167983c761e3ab169fde5daaa12123fa1beab621e4da5935e9c198f82f35eae583a99386d8110ea6bd1abb0f568759f62694419ea5f69847c43462abef858b4cb5edc84e7b9226cd7bd7e183aa974a712c079dde85b9dc063b8a5c08e8f859c0ee5dcd824c7807f20153361a7f63cfd2a433a1be7f5";

/// The fingerprint of the production key.
pub const PRODUCTION_FINGERPRINT: i64 = 0xd09d1d85de64fd85u64 as i64;
/// The fingerprint of the test key.
pub const TEST_FINGERPRINT: i64 = 0xb25898df208d2603u64 as i64;

/// The most that [`PublicKey::encrypt_with`] can carry.
pub const MAX_DATA_LEN: usize = 144;

/// Appends `data` as a TL `bytes` value. This crate doesn't depend on the
/// serialization crate, and needs only this much of it.
fn write_tl_bytes(data: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    if data.len() < 254 {
        out.push(data.len() as u8);
    } else {
        out.push(254);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes()[..3]);
    }
    out.extend_from_slice(data);
    while (out.len() - start) % 4 != 0 {
        out.push(0);
    }
}

impl PublicKey {
    /// A key from its modulus and exponent, both big-endian.
    pub fn new(n: &[u8], e: &[u8]) -> Self {
        Self {
            n: BigUint::from_bytes_be(n),
            e: BigUint::from_bytes_be(e),
        }
    }

    /// A key in PEM, as `help.getCdnConfig` gives the CDN's: PKCS#1
    /// (`BEGIN RSA PUBLIC KEY`) or SubjectPublicKeyInfo (`BEGIN PUBLIC KEY`).
    pub fn from_pem(pem: &str) -> Option<Self> {
        let body: String = pem
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("-----"))
            .collect();
        let der = base64(&body)?;
        let (sequence, _) = der_element(&der, 0x30)?;
        let (first, rest) = der_any(sequence)?;
        let pkcs1 = if first.0 == 0x30 {
            // SubjectPublicKeyInfo: the algorithm, then the PKCS#1 key in a
            // bit string, after its count of unused bits.
            let (bits, _) = der_element(rest, 0x03)?;
            let (key, _) = der_element(bits.strip_prefix(&[0])?, 0x30)?;
            key
        } else {
            sequence
        };
        let (n, rest) = der_element(pkcs1, 0x02)?;
        let (e, _) = der_element(rest, 0x02)?;
        Some(Self::new(n, e))
    }

    fn from_hex(n: &str) -> Self {
        Self {
            n: BigUint::parse_bytes(n.as_bytes(), 16).expect("the built-in keys are valid hexadecimal"),
            e: BigUint::from(65537u32),
        }
    }

    /// The low 64 bits of the SHA-1 of the serialized key, which is how a
    /// server names the keys that it accepts.
    pub fn fingerprint(&self) -> i64 {
        let mut buf = Vec::with_capacity(272);
        write_tl_bytes(&self.n.to_bytes_be(), &mut buf);
        write_tl_bytes(&self.e.to_bytes_be(), &mut buf);
        let hash = sha1(&[&buf]);
        i64::from_le_bytes(hash[12..].try_into().unwrap())
    }

    /// Pads and encrypts `data` with the given randomness. Returns `None` if
    /// the padded block is not below the modulus, in which case the caller
    /// tries again with another `temp_key`.
    ///
    /// # Panics
    ///
    /// If `data` is longer than [`MAX_DATA_LEN`], or the key isn't 2048 bits.
    pub fn encrypt_with(&self, data: &[u8], padding: &[u8; 192], temp_key: &[u8; 32]) -> Option<[u8; 256]> {
        assert!(data.len() <= MAX_DATA_LEN, "RSA_PAD carries at most 144 bytes");
        assert_eq!(self.n.bits(), 2048, "RSA_PAD needs a 2048-bit key");

        let mut data_with_padding = [0u8; 192];
        data_with_padding[..data.len()].copy_from_slice(data);
        data_with_padding[data.len()..].copy_from_slice(&padding[data.len()..]);

        let mut data_with_hash = [0u8; 224];
        for (out, byte) in data_with_hash[..192].iter_mut().zip(data_with_padding.iter().rev()) {
            *out = *byte;
        }
        data_with_hash[192..].copy_from_slice(&sha256(&[temp_key, &data_with_padding]));

        ige_encrypt(&mut data_with_hash, temp_key, &[0; 32]);
        let aes_encrypted = data_with_hash;

        let mut key_aes_encrypted = [0u8; 256];
        let hash = sha256(&[&aes_encrypted]);
        for i in 0..32 {
            key_aes_encrypted[i] = temp_key[i] ^ hash[i];
        }
        key_aes_encrypted[32..].copy_from_slice(&aes_encrypted);

        let number = BigUint::from_bytes_be(&key_aes_encrypted);
        if number >= self.n {
            return None;
        }

        let encrypted = number.modpow(&self.e, &self.n).to_bytes_be();
        let mut out = [0u8; 256];
        out[256 - encrypted.len()..].copy_from_slice(&encrypted);
        Some(out)
    }

    /// Pads and encrypts `data` with fresh randomness.
    pub fn encrypt(&self, data: &[u8]) -> [u8; 256] {
        let mut padding = [0u8; 192];
        random_bytes(&mut padding);
        loop {
            if let Some(out) = self.encrypt_with(data, &padding, &random_array()) {
                return out;
            }
        }
    }
}

/// A DER element of this tag: its contents, and what follows it.
fn der_element(der: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let ((found, contents), rest) = der_any(der)?;
    (found == tag).then_some((contents, rest))
}

/// A DER element's tag and contents.
type Element<'a> = (u8, &'a [u8]);

fn der_any(der: &[u8]) -> Option<(Element<'_>, &[u8])> {
    let (&tag, rest) = der.split_first()?;
    let (&first, mut rest) = rest.split_first()?;
    let len = if first < 0x80 {
        first as usize
    } else {
        let count = (first & 0x7f) as usize;
        if count == 0 || count > 4 || rest.len() < count {
            return None;
        }
        let (bytes, after) = rest.split_at(count);
        rest = after;
        bytes.iter().fold(0usize, |len, byte| len << 8 | *byte as usize)
    };
    if rest.len() < len {
        return None;
    }
    let (contents, rest) = rest.split_at(len);
    Some(((tag, contents), rest))
}

/// Standard base64, with or without padding.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0);
    for c in text.bytes().filter(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = buffer << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// Telegram's own public keys: the production one, then the test one.
pub fn telegram_keys() -> &'static [PublicKey] {
    static KEYS: OnceLock<Vec<PublicKey>> = OnceLock::new();
    KEYS.get_or_init(|| vec![PublicKey::from_hex(PRODUCTION_N), PublicKey::from_hex(TEST_N)])
}

/// The first of Telegram's keys that the server offered, with its fingerprint.
pub fn find_key(fingerprints: &[i64]) -> Option<(&'static PublicKey, i64)> {
    telegram_keys().iter().find_map(|key| {
        let fingerprint = key.fingerprint();
        fingerprints.contains(&fingerprint).then_some((key, fingerprint))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The production key, as Python's `cryptography` writes it.
    const PKCS1: &str = "-----BEGIN RSA PUBLIC KEY-----
MIIBCgKCAQEA6LszBcC1LGzyr992NzE0ieY+BSaOW622Aa9Bd4ZHLl+TuFQ4lo4g
5nKaMBwK/BIb9xUfg0Q29/2mgIR6Zr9krM7HjuIcCzFvDtr+L0GQjae9H0pRB2OO
62cECs5HKhT5DZ98K33vmWiLowc621dQuwKWSQKjWf50XYFw42h21P2KXUGyp2y/
+aEyZ+uVgLLQbRA1dEjSDZ2iGRy12Mk5gpYc397aYp438fsJoHIgJ2lgMv5h7WY9
t6N/byY9Nw9p21Og3AoXSL2q/2IJ1WRUhebgAdGVMlV1fkuOQoEzR7EdpqtQD9Cs
5+bfo3Nhmcyvk5ftB0WkJ9z6bNZ7yxrP8wIDAQAB
-----END RSA PUBLIC KEY-----
";
    const SPKI: &str = "-----BEGIN PUBLIC KEY-----
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA6LszBcC1LGzyr992NzE0
ieY+BSaOW622Aa9Bd4ZHLl+TuFQ4lo4g5nKaMBwK/BIb9xUfg0Q29/2mgIR6Zr9k
rM7HjuIcCzFvDtr+L0GQjae9H0pRB2OO62cECs5HKhT5DZ98K33vmWiLowc621dQ
uwKWSQKjWf50XYFw42h21P2KXUGyp2y/+aEyZ+uVgLLQbRA1dEjSDZ2iGRy12Mk5
gpYc397aYp438fsJoHIgJ2lgMv5h7WY9t6N/byY9Nw9p21Og3AoXSL2q/2IJ1WRU
hebgAdGVMlV1fkuOQoEzR7EdpqtQD9Cs5+bfo3Nhmcyvk5ftB0WkJ9z6bNZ7yxrP
8wIDAQAB
-----END PUBLIC KEY-----
";

    #[test]
    fn pem_keys_are_read() {
        let pkcs1 = PublicKey::from_pem(PKCS1).unwrap();
        assert_eq!(pkcs1.fingerprint(), PRODUCTION_FINGERPRINT);
        assert_eq!(pkcs1, PublicKey::from_hex(PRODUCTION_N));
        assert_eq!(PublicKey::from_pem(SPKI).unwrap(), pkcs1);
        assert_eq!(
            PublicKey::from_pem("-----BEGIN RSA PUBLIC KEY-----\nnot*base64\n"),
            None
        );
        assert_eq!(PublicKey::from_pem(&PKCS1.replace("MIIBCgKCAQEA", "MIIBCgKCAQ")), None);
    }

    #[test]
    fn fingerprints_match_the_published_ones() {
        let keys = telegram_keys();
        assert_eq!(keys[0].fingerprint(), PRODUCTION_FINGERPRINT);
        assert_eq!(keys[1].fingerprint(), TEST_FINGERPRINT);
    }

    #[test]
    fn find_key_picks_a_known_fingerprint() {
        let (key, fingerprint) = find_key(&[1, TEST_FINGERPRINT, 2]).unwrap();
        assert_eq!(fingerprint, TEST_FINGERPRINT);
        assert_eq!(key, &telegram_keys()[1]);
        assert!(find_key(&[1, 2, 3]).is_none());
    }

    #[test]
    fn encryption_is_deterministic_given_its_randomness() {
        let key = &telegram_keys()[1];
        let data = [0x42; 100];
        let a = key.encrypt_with(&data, &[1; 192], &[2; 32]).unwrap();
        let b = key.encrypt_with(&data, &[1; 192], &[2; 32]).unwrap();
        let c = key.encrypt_with(&data, &[1; 192], &[3; 32]).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(BigUint::from_bytes_be(&a) < key.n);
    }

    /// With a key whose private exponent is known, the padding can be undone
    /// step by step, which checks each step of the scheme.
    #[test]
    fn padding_can_be_undone_with_the_private_key() {
        use crate::aes::ige_decrypt;

        // A throwaway 2048-bit key, generated for this test.
        let n = BigUint::parse_bytes(include_str!("../testdata/rsa_test_n.hex").trim().as_bytes(), 16).unwrap();
        let d = BigUint::parse_bytes(include_str!("../testdata/rsa_test_d.hex").trim().as_bytes(), 16).unwrap();
        let key = PublicKey {
            n: n.clone(),
            e: BigUint::from(65537u32),
        };

        let data: Vec<u8> = (0..120).collect();
        let padding = [0xaa; 192];
        let temp_key = [0x17; 32];
        let encrypted = key.encrypt_with(&data, &padding, &temp_key).unwrap();

        let decrypted = BigUint::from_bytes_be(&encrypted).modpow(&d, &n).to_bytes_be();
        let mut block = [0u8; 256];
        block[256 - decrypted.len()..].copy_from_slice(&decrypted);

        let (temp_key_xor, aes_encrypted) = block.split_at(32);
        let hash = sha256(&[aes_encrypted]);
        let recovered_key: [u8; 32] = core::array::from_fn(|i| temp_key_xor[i] ^ hash[i]);
        assert_eq!(recovered_key, temp_key);

        let mut data_with_hash = aes_encrypted.to_vec();
        ige_decrypt(&mut data_with_hash, &recovered_key, &[0; 32]);
        let data_with_padding: Vec<u8> = data_with_hash[..192].iter().rev().copied().collect();
        assert_eq!(&data_with_padding[..120], data);
        assert!(data_with_padding[120..].iter().all(|b| *b == 0xaa));
        assert_eq!(data_with_hash[192..], sha256(&[&recovered_key, &data_with_padding]));
    }
}
