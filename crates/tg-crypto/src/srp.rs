//! The proof of a two-step verification password.
//!
//! An account with a password asks for it after the login code. The password
//! never leaves the client: the two sides run SRP, a protocol in which the
//! client proves that it knows the password and the server learns nothing
//! that helps to guess it. The server sends the parameters and a number
//! `g_b`, and the client answers with `g_a` and the proof `M1`, as
//! <https://core.telegram.org/api/srp> describes.

use std::fmt;

use num_bigint::BigUint;
use num_traits::Zero;
use sha2::{Digest, Sha512};

use crate::{dh, random_array, sha256};

/// Why an answer could not be computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The prime or the generator is not one that the protocol allows.
    Params(dh::Error),
    /// The server's `g_b` is not between zero and the prime.
    ServerValueRange,
    /// The secret gave a public value that is out of range. Another secret won't.
    ClientValueRange,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Params(e) => write!(f, "bad password parameters: {e}"),
            Self::ServerValueRange => write!(f, "the server's public value is out of range"),
            Self::ClientValueRange => write!(f, "the client's public value is out of range"),
        }
    }
}

impl std::error::Error for Error {}

/// What the server says about the account's password, from `account.getPassword`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params<'a> {
    pub salt1: &'a [u8],
    pub salt2: &'a [u8],
    pub g: i32,
    /// The prime, big-endian.
    pub p: &'a [u8],
    /// The server's public value, big-endian (`srp_B`).
    pub g_b: &'a [u8],
}

/// What the client sends back, in `inputCheckPasswordSRP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The client's public value, `g^a mod p` (`A`).
    pub g_a: [u8; 256],
    /// The proof that the client knows the password (`M1`).
    pub m1: [u8; 32],
}

/// PBKDF2 with HMAC-SHA-512, for one block of output.
fn pbkdf2_hmac_sha512(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 64] {
    pbkdf2_hmac_sha512_block(password, salt, iterations, 1)
}

/// PBKDF2 with HMAC-SHA-512: the output's block of this number, from 1.
pub(crate) fn pbkdf2_hmac_sha512_block(password: &[u8], salt: &[u8], iterations: u32, number: u32) -> [u8; 64] {
    // HMAC's key is the password, hashed if it is longer than a block.
    let mut key = [0u8; 128];
    if password.len() > key.len() {
        key[..64].copy_from_slice(&Sha512::digest(password));
    } else {
        key[..password.len()].copy_from_slice(password);
    }
    // Both hashes start from the same state every time, so that state is
    // computed once and copied.
    let mut inner = Sha512::new();
    inner.update(key.map(|byte| byte ^ 0x36));
    let mut outer = Sha512::new();
    outer.update(key.map(|byte| byte ^ 0x5c));
    let hmac = |parts: &[&[u8]]| -> [u8; 64] {
        let mut hasher = inner.clone();
        for part in parts {
            hasher.update(part);
        }
        let mut hasher = outer.clone().chain_update(hasher.finalize());
        hasher.finalize_reset().into()
    };

    let mut block = hmac(&[salt, &number.to_be_bytes()]);
    let mut out = block;
    for _ in 1..iterations {
        block = hmac(&[&block]);
        for (out, block) in out.iter_mut().zip(block) {
            *out ^= block;
        }
    }
    out
}

/// A number as the hashes take it: big-endian, padded to 2048 bits.
fn pad(number: &BigUint) -> [u8; 256] {
    let bytes = number.to_bytes_be();
    let mut out = [0u8; 256];
    out[256 - bytes.len()..].copy_from_slice(&bytes);
    out
}

/// The password, stretched: the secret exponent `x`.
///
/// This is the slow part, on purpose: it makes each guess at a stolen
/// verifier cost a hundred thousand hashes.
pub fn password_hash(password: &[u8], salt1: &[u8], salt2: &[u8]) -> [u8; 32] {
    let salted = |data: &[u8], salt: &[u8]| sha256(&[salt, data, salt]);
    let first = salted(&salted(password, salt1), salt2);
    let stretched = pbkdf2_hmac_sha512(&first, salt1, 100_000);
    salted(&stretched, salt2)
}

/// What the server keeps in place of the password: `g^x mod p`. A client
/// sends this when it sets a new password.
pub fn verifier(g: i32, p: &[u8], password_hash: &[u8; 32]) -> [u8; 256] {
    let p = BigUint::from_bytes_be(p);
    pad(&BigUint::from(g as u32).modpow(&BigUint::from_bytes_be(password_hash), &p))
}

/// Computes the answer with a random secret.
pub fn answer(params: &Params<'_>, password: &[u8]) -> Result<Answer, Error> {
    let hash = password_hash(password, params.salt1, params.salt2);
    loop {
        match answer_with(params, &hash, &random_array()) {
            Err(Error::ClientValueRange) => continue,
            result => return result,
        }
    }
}

/// [`answer`] with the stretched password from [`password_hash`] and the
/// secret `a` given.
pub fn answer_with(params: &Params<'_>, password_hash: &[u8; 32], a: &[u8; 256]) -> Result<Answer, Error> {
    dh::check_params(params.g, params.p).map_err(Error::Params)?;
    let p = BigUint::from_bytes_be(params.p);
    let g = BigUint::from(params.g as u32);
    let g_b = BigUint::from_bytes_be(params.g_b);
    if g_b.is_zero() || g_b >= p {
        return Err(Error::ServerValueRange);
    }

    let a = BigUint::from_bytes_be(a);
    let g_a = g.modpow(&a, &p);
    dh::check_public_value(&g_a, &p).map_err(|_| Error::ClientValueRange)?;
    let (p_bytes, g_bytes, g_a_bytes, g_b_bytes) = (pad(&p), pad(&g), pad(&g_a), pad(&g_b));

    let x = BigUint::from_bytes_be(password_hash);
    let v = g.modpow(&x, &p);
    let k = BigUint::from_bytes_be(&sha256(&[&p_bytes, &g_bytes]));
    let u = BigUint::from_bytes_be(&sha256(&[&g_a_bytes, &g_b_bytes]));
    if u.is_zero() {
        return Err(Error::ClientValueRange);
    }

    // The server's value hides `g^b` behind the verifier. Take it off, and
    // both sides can reach the same secret: the client from its `a` and the
    // password, the server from its `b` and the verifier.
    let k_v = (k * v) % &p;
    let t = (&g_b + &p - k_v) % &p;
    let s_a = t.modpow(&(a + u * x), &p);
    let k_a = sha256(&[&pad(&s_a)]);

    let mut mixed = sha256(&[&p_bytes]);
    for (mixed, byte) in mixed.iter_mut().zip(sha256(&[&g_bytes])) {
        *mixed ^= byte;
    }
    let m1 = sha256(&[
        &mixed,
        &sha256(&[params.salt1]),
        &sha256(&[params.salt2]),
        &g_a_bytes,
        &g_b_bytes,
        &k_a,
    ]);
    Ok(Answer { g_a: g_a_bytes, m1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let text = text.trim();
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    /// A value from the vector that `testdata/srp_vector.txt` holds. The
    /// vector was computed by a separate program from the same formulas,
    /// with Python's `hashlib` and `pow`.
    fn vector(name: &str) -> Vec<u8> {
        let line = include_str!("../testdata/srp_vector.txt")
            .lines()
            .find(|line| line.split(' ').next() == Some(name))
            .unwrap();
        hex(line.split(' ').nth(1).unwrap())
    }

    const PASSWORD: &str = "correct horse battery staple ✓";
    const G: i32 = 3;

    fn prime() -> Vec<u8> {
        hex(include_str!("../testdata/dh_test_prime.hex"))
    }

    fn salts() -> (Vec<u8>, Vec<u8>) {
        ((0..40).collect(), (100..132).collect())
    }

    #[test]
    fn pbkdf2_matches_known_answers() {
        // The first is the usual test vector for PBKDF2-HMAC-SHA-512. The
        // second has a password that is longer than a block.
        assert_eq!(
            pbkdf2_hmac_sha512(b"password", b"salt", 4096).to_vec(),
            hex("d197b1b33db0143e018b12f3d1d1479e6cdebdcc97c5c0f87f6902e072f457b5\
                 143f30602641b3d55cd335988cb36b84376060ecd532e039b742a239434af2d5")
        );
        assert_eq!(
            pbkdf2_hmac_sha512(&[b'k'; 200], b"salt", 3).to_vec(),
            hex("35af7cebd2e1c297550a8cdeae79788b876bbd859d95d49da98b89812d99542e\
                 35fe4c71ab53970bf637721774594169913c31b29e3a1f03b3d601d30215647f")
        );
    }

    #[test]
    fn the_answer_matches_an_independent_computation() {
        let (salt1, salt2) = salts();
        let hash = password_hash(PASSWORD.as_bytes(), &salt1, &salt2);
        assert_eq!(hash.to_vec(), vector("x"));
        assert_eq!(verifier(G, &prime(), &hash).to_vec(), vector("v"));

        let prime = prime();
        let g_b = vector("g_b");
        let params = Params {
            salt1: &salt1,
            salt2: &salt2,
            g: G,
            p: &prime,
            g_b: &g_b,
        };
        let a: [u8; 256] = core::array::from_fn(|i| (i * 7 + 3) as u8);
        let answer = answer_with(&params, &hash, &a).unwrap();
        assert_eq!(answer.g_a.to_vec(), vector("g_a"));
        assert_eq!(answer.m1.to_vec(), vector("m1"));
    }

    #[test]
    fn a_server_that_knows_only_the_verifier_reaches_the_same_proof() {
        let (salt1, salt2) = salts();
        let prime = prime();
        let p = BigUint::from_bytes_be(&prime);
        let g = BigUint::from(G as u32);

        // What the server stored when the password was set.
        let v = BigUint::from_bytes_be(&verifier(G, &prime, &password_hash(b"hunter2", &salt1, &salt2)));
        let b = BigUint::from_bytes_be(&[0x42; 256]);
        let k = BigUint::from_bytes_be(&sha256(&[&pad(&p), &pad(&g)]));
        let g_b = pad(&((k * &v + g.modpow(&b, &p)) % &p));

        let params = Params {
            salt1: &salt1,
            salt2: &salt2,
            g: G,
            p: &prime,
            g_b: &g_b,
        };
        let proof = |password: &[u8]| {
            let answer = answer(&params, password).unwrap();
            let g_a = BigUint::from_bytes_be(&answer.g_a);
            let u = BigUint::from_bytes_be(&sha256(&[&answer.g_a, &g_b]));
            let s_b = (&g_a * v.modpow(&u, &p)).modpow(&b, &p);
            let mut mixed = sha256(&[&pad(&p)]);
            for (mixed, byte) in mixed.iter_mut().zip(sha256(&[&pad(&g)])) {
                *mixed ^= byte;
            }
            let expected = sha256(&[
                &mixed,
                &sha256(&[&salt1]),
                &sha256(&[&salt2]),
                &answer.g_a,
                &g_b,
                &sha256(&[&pad(&s_b)]),
            ]);
            (answer.m1, expected)
        };

        let (sent, expected) = proof(b"hunter2");
        assert_eq!(sent, expected);
        let (sent, expected) = proof(b"hunter3");
        assert_ne!(sent, expected);
    }

    #[test]
    fn bad_parameters_are_refused() {
        let (salt1, salt2) = salts();
        let prime = prime();
        let hash = [7u8; 32];
        let a = [9u8; 256];
        let params = |g: i32, p: &'static [u8], g_b: &'static [u8]| Params {
            salt1: Box::leak(salt1.clone().into_boxed_slice()),
            salt2: Box::leak(salt2.clone().into_boxed_slice()),
            g,
            p,
            g_b,
        };
        let prime: &'static [u8] = Box::leak(prime.into_boxed_slice());
        let composite: &'static [u8] = Box::leak(vec![0xff; 256].into_boxed_slice());
        let zero: &'static [u8] = &[0; 256];
        let good_g_b: &'static [u8] = &[0x55; 256];

        assert!(matches!(
            answer_with(&params(G, composite, good_g_b), &hash, &a),
            Err(Error::Params(_))
        ));
        assert!(matches!(
            answer_with(&params(8, prime, good_g_b), &hash, &a),
            Err(Error::Params(_))
        ));
        assert_eq!(
            answer_with(&params(G, prime, zero), &hash, &a),
            Err(Error::ServerValueRange)
        );
        assert_eq!(
            answer_with(&params(G, prime, prime), &hash, &a),
            Err(Error::ServerValueRange)
        );
        // A secret of one gives `g` itself, which is far too small.
        let mut one = [0u8; 256];
        one[255] = 1;
        assert_eq!(
            answer_with(&params(G, prime, good_g_b), &hash, &one),
            Err(Error::ClientValueRange)
        );
        assert!(answer_with(&params(G, prime, good_g_b), &hash, &a).is_ok());
    }
}
