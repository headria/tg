//! The Diffie-Hellman half of the key exchange, and the checks that the
//! protocol requires a client to make on the server's parameters.

use std::fmt;
use std::sync::{Mutex, OnceLock};

use num_bigint::BigUint;
use num_traits::{One, Zero};

use crate::{random_bytes, sha256};

/// Why the server's Diffie-Hellman parameters were refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The prime is not exactly 2048 bits long.
    PrimeLength,
    /// `p` or `(p - 1) / 2` is not prime.
    NotSafePrime,
    /// The generator is not one that the protocol allows for this prime.
    Generator,
    /// A public value is too close to 0 or to `p`.
    PublicValueRange,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PrimeLength => write!(f, "Diffie-Hellman prime is not 2048 bits long"),
            Self::NotSafePrime => write!(f, "Diffie-Hellman prime is not a safe prime"),
            Self::Generator => write!(f, "Diffie-Hellman generator is not allowed for this prime"),
            Self::PublicValueRange => write!(f, "Diffie-Hellman public value is out of range"),
        }
    }
}

impl std::error::Error for Error {}

const SMALL_PRIMES: [u32; 30] = [
    2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97, 101, 103, 107, 109,
    113,
];

/// The Miller-Rabin test with `rounds` random bases. A composite passes with
/// probability at most `4^-rounds`.
pub fn is_probable_prime(n: &BigUint, rounds: usize) -> bool {
    let two = BigUint::from(2u32);
    if *n < two {
        return false;
    }
    for small in SMALL_PRIMES {
        let small = BigUint::from(small);
        if *n == small {
            return true;
        }
        if (n % &small).is_zero() {
            return false;
        }
    }

    let one = BigUint::one();
    let n_minus_1 = n - &one;
    let s = n_minus_1.trailing_zeros().unwrap_or(0);
    let d = &n_minus_1 >> s;

    let byte_len = n.bits().div_ceil(8) as usize;
    let mut bytes = vec![0u8; byte_len + 8];

    'witness: for _ in 0..rounds {
        // A base in [2, n - 2]. The extra 64 bits make the reduction's bias negligible.
        random_bytes(&mut bytes);
        let base = BigUint::from_bytes_be(&bytes) % (n - 3u32) + 2u32;

        let mut x = base.modpow(&d, n);
        if x == one || x == n_minus_1 {
            continue;
        }
        for _ in 1..s {
            x = x.modpow(&two, n);
            if x == n_minus_1 {
                continue 'witness;
            }
        }
        return false;
    }
    true
}

fn verified_params() -> &'static Mutex<Vec<[u8; 32]>> {
    static CACHE: OnceLock<Mutex<Vec<[u8; 32]>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Checks that `prime` is a 2048-bit safe prime and that `g` generates a
/// subgroup of prime order, as the protocol requires.
///
/// The primality tests take a noticeable fraction of a second, so parameters
/// that passed once are remembered for the life of the process.
pub fn check_params(g: i32, prime: &[u8]) -> Result<(), Error> {
    let id = sha256(&[&g.to_le_bytes(), prime]);
    if verified_params().lock().unwrap().contains(&id) {
        return Ok(());
    }
    check_params_uncached(g, prime)?;
    verified_params().lock().unwrap().push(id);
    Ok(())
}

/// [`check_params`] without the cache.
pub fn check_params_uncached(g: i32, prime: &[u8]) -> Result<(), Error> {
    let p = BigUint::from_bytes_be(prime);
    if p.bits() != 2048 {
        return Err(Error::PrimeLength);
    }

    // The generator has to be a quadratic residue or non-residue as the
    // protocol lists, which depends only on `p` modulo a small number.
    let rem = |m: u32| -> u32 { (&p % m).try_into().unwrap() };
    let generator_ok = match g {
        2 => rem(8) == 7,
        3 => rem(3) == 2,
        4 => true,
        5 => matches!(rem(5), 1 | 4),
        6 => matches!(rem(24), 19 | 23),
        7 => matches!(rem(7), 3 | 5 | 6),
        _ => false,
    };
    if !generator_ok {
        return Err(Error::Generator);
    }

    // 4^-32 is far below the chance of a hardware fault.
    const ROUNDS: usize = 32;
    let half = (&p - 1u32) >> 1;
    if !is_probable_prime(&p, ROUNDS) || !is_probable_prime(&half, ROUNDS) {
        return Err(Error::NotSafePrime);
    }
    Ok(())
}

/// Checks that a public value (`g_a` or `g_b`) is between `2^(2048-64)` and
/// `p - 2^(2048-64)`, which also rules out 0, 1 and `p - 1`.
pub fn check_public_value(value: &BigUint, p: &BigUint) -> Result<(), Error> {
    let margin = BigUint::one() << (2048 - 64);
    if *value <= margin || *value >= p - &margin {
        return Err(Error::PublicValueRange);
    }
    Ok(())
}

/// [`check_public_value`] on big-endian bytes.
pub fn check_public_bytes(value: &[u8], prime: &[u8]) -> Result<(), Error> {
    check_public_value(&BigUint::from_bytes_be(value), &BigUint::from_bytes_be(prime))
}

/// `g^secret mod p`, big-endian, for the side that sends its public value
/// first, as a secret chat's creator does. Returns
/// [`Error::PublicValueRange`] if it is out of range, in which case the
/// caller picks another secret.
///
/// The parameters have to pass [`check_params`] first.
pub fn public_value(g: i32, prime: &[u8], secret: &[u8; 256]) -> Result<Vec<u8>, Error> {
    let p = BigUint::from_bytes_be(prime);
    let value = BigUint::from(g as u32).modpow(&BigUint::from_bytes_be(secret), &p);
    check_public_value(&value, &p)?;
    Ok(value.to_bytes_be())
}

/// The client's half of the exchange.
#[derive(Clone, PartialEq, Eq)]
pub struct Exchange {
    /// The client's public value, `g^b mod p`, big-endian.
    pub g_b: Vec<u8>,
    /// The shared key, `g_a^b mod p`.
    pub key: [u8; 256],
}

/// Computes the client's public value and the shared key from the server's
/// parameters and the client's secret `b`. Returns [`Error::PublicValueRange`]
/// if `g_b` is out of range, in which case the caller picks another `b`.
///
/// The parameters have to pass [`check_params`] first.
pub fn exchange(g: i32, prime: &[u8], g_a: &[u8], b: &[u8; 256]) -> Result<Exchange, Error> {
    let p = BigUint::from_bytes_be(prime);
    let g_a = BigUint::from_bytes_be(g_a);
    check_public_value(&g_a, &p)?;

    let b = BigUint::from_bytes_be(b);
    let g_b = BigUint::from(g as u32).modpow(&b, &p);
    check_public_value(&g_b, &p)?;

    let shared = g_a.modpow(&b, &p).to_bytes_be();
    let mut key = [0u8; 256];
    key[256 - shared.len()..].copy_from_slice(&shared);

    Ok(Exchange {
        g_b: g_b.to_bytes_be(),
        key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miller_rabin_on_small_numbers() {
        let primes = [2u32, 3, 113, 127, 7919, 65_537, 2_147_483_647];
        let composites = [0u32, 1, 4, 121, 127 * 131, 561, 41_041, 825_265, 4_294_967_295];
        for n in primes {
            assert!(is_probable_prime(&BigUint::from(n), 16), "{n}");
        }
        for n in composites {
            assert!(!is_probable_prime(&BigUint::from(n), 16), "{n}");
        }
    }

    #[test]
    fn miller_rabin_on_large_numbers() {
        // 2^127 - 1 is prime, and 2^128 + 1 is not.
        let mersenne = (BigUint::one() << 127) - 1u32;
        assert!(is_probable_prime(&mersenne, 16));
        assert!(!is_probable_prime(&((BigUint::one() << 128) + 1u32), 16));
        // A product of two primes has no small factor, so only the witnesses catch it.
        assert!(!is_probable_prime(&(&mersenne * BigUint::from(2_147_483_647u32)), 16));
    }

    #[test]
    fn short_primes_and_bad_generators_are_refused() {
        assert_eq!(check_params_uncached(2, &[0xff; 255]), Err(Error::PrimeLength));
        assert_eq!(check_params_uncached(2, &[0x7f; 256]), Err(Error::PrimeLength));
        assert_eq!(check_params_uncached(1, &[0xff; 256]), Err(Error::Generator));
        assert_eq!(check_params_uncached(8, &[0xff; 256]), Err(Error::Generator));
        // 2^2048 - 1 is 7 modulo 8, so the generator passes, and it is divisible by 3.
        assert_eq!(check_params_uncached(2, &[0xff; 256]), Err(Error::NotSafePrime));
    }

    #[test]
    fn public_values_near_the_ends_are_refused() {
        let p = (BigUint::one() << 2048) - 1u32;
        let margin = BigUint::one() << (2048 - 64);
        assert_eq!(check_public_value(&BigUint::one(), &p), Err(Error::PublicValueRange));
        assert_eq!(check_public_value(&margin, &p), Err(Error::PublicValueRange));
        assert_eq!(check_public_value(&(&p - 1u32), &p), Err(Error::PublicValueRange));
        assert_eq!(check_public_value(&(&margin + 1u32), &p), Ok(()));
        assert_eq!(check_public_value(&(&p >> 1), &p), Ok(()));
    }
}
