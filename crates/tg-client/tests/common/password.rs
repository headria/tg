//! The server's side of two-step verification, for the fakes.

use num_bigint::BigUint;

use tg_crypto::{sha256, srp};
use tg_tl::{enums, types};

pub const G: i32 = 3;

pub fn prime() -> Vec<u8> {
    let text = include_str!("../../../tg-crypto/testdata/dh_test_prime.hex").trim();
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
        .collect()
}

pub fn pad(number: &BigUint) -> Vec<u8> {
    let bytes = number.to_bytes_be();
    let mut out = vec![0u8; 256 - bytes.len()];
    out.extend_from_slice(&bytes);
    out
}

/// The server's side of the password check. It knows only the verifier,
/// never the password.
pub struct PasswordServer {
    /// No password, until one is set.
    pub has_password: bool,
    pub salt1: Vec<u8>,
    pub salt2: Vec<u8>,
    pub p: BigUint,
    pub verifier: BigUint,
    pub b: BigUint,
    pub srp_id: i64,
    pub hint: Option<String>,
}

impl PasswordServer {
    pub fn new(password: &str) -> Self {
        let (salt1, salt2): (Vec<u8>, Vec<u8>) = ((1..=40).collect(), (50..82).collect());
        let hash = srp::password_hash(password.as_bytes(), &salt1, &salt2);
        let prime = prime();
        Self {
            has_password: true,
            verifier: BigUint::from_bytes_be(&srp::verifier(G, &prime, &hash)),
            p: BigUint::from_bytes_be(&prime),
            salt1,
            salt2,
            b: BigUint::from_bytes_be(&[0x5b; 256]),
            srp_id: 1,
            hint: Some("the usual".into()),
        }
    }

    /// An account without a password.
    pub fn none() -> Self {
        Self {
            has_password: false,
            hint: None,
            ..Self::new("")
        }
    }

    fn k(&self) -> BigUint {
        BigUint::from_bytes_be(&sha256(&[&pad(&self.p), &pad(&BigUint::from(G as u32))]))
    }

    fn g_b(&self) -> Vec<u8> {
        let g = BigUint::from(G as u32);
        pad(&((self.k() * &self.verifier + g.modpow(&self.b, &self.p)) % &self.p))
    }

    /// The algorithm with the salts in use, or for a new password, the
    /// server's own part of the first salt.
    pub fn algo(&self, salt1: &[u8]) -> enums::PasswordKdfAlgo {
        types::PasswordKdfAlgoSHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow {
            salt1: salt1.to_vec(),
            salt2: self.salt2.clone(),
            g: G,
            p: pad(&self.p),
        }
        .into()
    }

    /// The answer to `account.getPassword`.
    pub fn password(&self) -> enums::account::Password {
        types::account::Password {
            has_recovery: false,
            has_secure_values: false,
            has_password: self.has_password,
            current_algo: self.has_password.then(|| self.algo(&self.salt1)),
            srp_b: self.has_password.then(|| self.g_b()),
            srp_id: self.has_password.then_some(self.srp_id),
            hint: self.hint.clone(),
            email_unconfirmed_pattern: None,
            new_algo: self.algo(&self.salt1[..8]),
            new_secure_algo: enums::SecurePasswordKdfAlgo::Unknown,
            secure_random: vec![1; 32],
            pending_reset_date: None,
            login_email_pattern: None,
        }
        .into()
    }

    /// Checks a proof of the password, as the server would, and answers
    /// with the error the server would give if it is wrong.
    pub fn verify(&self, input: &enums::InputCheckPasswordSRP) -> Result<(), &'static str> {
        let enums::InputCheckPasswordSRP::InputCheckPasswordSRP(input) = input else {
            return if self.has_password {
                Err("PASSWORD_HASH_INVALID")
            } else {
                Ok(())
            };
        };
        if input.srp_id != self.srp_id {
            return Err("SRP_ID_INVALID");
        }
        let g_a = BigUint::from_bytes_be(&input.a);
        let g_b = self.g_b();
        let u = BigUint::from_bytes_be(&sha256(&[&pad(&g_a), &g_b]));
        let s_b = (&g_a * self.verifier.modpow(&u, &self.p)).modpow(&self.b, &self.p);
        let mut mixed = sha256(&[&pad(&self.p)]);
        for (mixed, byte) in mixed.iter_mut().zip(sha256(&[&pad(&BigUint::from(G as u32))])) {
            *mixed ^= byte;
        }
        let expected = sha256(&[
            &mixed,
            &sha256(&[&self.salt1]),
            &sha256(&[&self.salt2]),
            &pad(&g_a),
            &g_b,
            &sha256(&[&pad(&s_b)]),
        ]);
        if input.m1 == expected {
            Ok(())
        } else {
            Err("PASSWORD_HASH_INVALID")
        }
    }

    /// Takes new settings, as `account.updatePasswordSettings` does.
    pub fn update(&mut self, settings: &types::account::PasswordInputSettings) -> Result<(), &'static str> {
        match &settings.new_algo {
            Some(enums::PasswordKdfAlgo::Unknown) => {
                self.has_password = false;
                self.hint = None;
            }
            Some(enums::PasswordKdfAlgo::SHA256SHA256PBKDF2HMACSHA512iter100000SHA256ModPow(algo)) => {
                // The client adds to the first salt, and keeps the rest.
                if !algo.salt1.starts_with(&self.salt1[..8]) || algo.salt1.len() != 8 + 32 {
                    return Err("NEW_SALT_INVALID");
                }
                assert_eq!((algo.salt2.as_slice(), algo.g), (self.salt2.as_slice(), G));
                let verifier = settings.new_password_hash.as_ref().ok_or("NEW_SETTINGS_INVALID")?;
                self.has_password = true;
                self.salt1 = algo.salt1.clone();
                self.verifier = BigUint::from_bytes_be(verifier);
                self.hint = settings.hint.clone().filter(|hint| !hint.is_empty());
                self.srp_id += 1;
            }
            None => {}
        }
        Ok(())
    }
}
