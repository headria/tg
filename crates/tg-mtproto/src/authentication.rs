//! The key exchange that creates an authorization key.
//!
//! It takes three requests, each sent as a [plain](crate::plain) message:
//!
//! 1. [`step1`] sends a nonce, and the server answers with its own nonce, a
//!    number `pq` to factorize, and the fingerprints of its RSA keys.
//! 2. [`step2`] proves the work by sending the factors, and sends a secret
//!    `new_nonce` under RSA. The server answers with its Diffie-Hellman
//!    parameters, encrypted with a key derived from the nonces.
//! 3. [`step3`] checks those parameters and sends the client's half of the
//!    exchange. [`finish`] checks the server's confirmation.
//!
//! Each step is a function from the previous step's state and the server's
//! response to the next request, so the caller owns the connection.
//!
//! [`step2_temp`] in place of [`step2`] makes a temporary key, for perfect
//! forward secrecy: the server forgets it after a given time.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use tg_crypto::aes::{ige_decrypt, ige_encrypt};
use tg_crypto::rsa::{self, PublicKey};
use tg_crypto::{dh, factorize::factorize, random_array, random_bytes, sha1, AuthKey};
use tg_tl::mtproto::{enums, functions, types};
use tg_tl::{Cursor, Deserializable, Serializable};

/// Why the key exchange failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The response is not the type that this step expects.
    Deserialize(tg_tl::Error),
    /// The response repeats another nonce than the one sent, so it answers
    /// some other exchange or was forged.
    NonceMismatch,
    /// The response has another server nonce than the first one.
    ServerNonceMismatch,
    /// `pq` is not eight bytes long.
    PqLength(usize),
    /// `pq` has no two factors.
    PqNotFactorized(u64),
    /// The server offered none of the known public keys.
    UnknownFingerprints(Vec<i64>),
    /// The server refused the factors or the encrypted data.
    DhParamsFail,
    /// The encrypted answer is not whole blocks, or is too short.
    AnswerLength(usize),
    /// The decrypted answer doesn't match its hash, so the temporary key is
    /// wrong or the answer was changed.
    AnswerHashMismatch,
    /// The server's Diffie-Hellman parameters are not safe to use.
    Dh(dh::Error),
    /// The server asked to retry with another `b`.
    DhGenRetry,
    /// The server refused the client's half of the exchange.
    DhGenFail,
    /// The server's confirmation doesn't match the computed key.
    NewNonceHashMismatch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Deserialize(e) => write!(f, "unexpected response: {e}"),
            Self::NonceMismatch => write!(f, "response has another nonce"),
            Self::ServerNonceMismatch => write!(f, "response has another server nonce"),
            Self::PqLength(len) => write!(f, "pq is {len} bytes long, expected 8"),
            Self::PqNotFactorized(pq) => write!(f, "pq {pq:#x} has no two factors"),
            Self::UnknownFingerprints(list) => write!(f, "server offered no known public key: {list:x?}"),
            Self::DhParamsFail => write!(f, "server refused the Diffie-Hellman request"),
            Self::AnswerLength(len) => write!(f, "encrypted answer has a bad length {len}"),
            Self::AnswerHashMismatch => write!(f, "encrypted answer doesn't match its hash"),
            Self::Dh(e) => write!(f, "{e}"),
            Self::DhGenRetry => write!(f, "server asked to retry the Diffie-Hellman exchange"),
            Self::DhGenFail => write!(f, "server refused the Diffie-Hellman exchange"),
            Self::NewNonceHashMismatch => write!(f, "server's confirmation doesn't match the key"),
        }
    }
}

impl std::error::Error for Error {}

impl From<tg_tl::Error> for Error {
    fn from(error: tg_tl::Error) -> Self {
        Self::Deserialize(error)
    }
}

impl From<dh::Error> for Error {
    fn from(error: dh::Error) -> Self {
        Self::Dh(error)
    }
}

/// The state after [`step1`].
#[derive(Debug)]
pub struct Step1 {
    nonce: [u8; 16],
}

/// The state after [`step2`].
pub struct Step2 {
    nonce: [u8; 16],
    server_nonce: [u8; 16],
    new_nonce: [u8; 32],
}

/// The state after [`step3`].
pub struct Step3 {
    nonce: [u8; 16],
    server_nonce: [u8; 16],
    new_nonce: [u8; 32],
    auth_key: AuthKey,
    time_offset: i32,
}

/// The result of the key exchange.
#[derive(Debug, Clone)]
pub struct Finished {
    pub auth_key: AuthKey,
    /// What to add to the local clock to get the server's time, in seconds.
    pub time_offset: i32,
    /// The salt for the first encrypted messages.
    pub first_salt: i64,
}

/// Starts the exchange. Returns the body of the first request.
pub fn step1() -> (Vec<u8>, Step1) {
    step1_with(random_array())
}

/// [`step1`] with a given nonce.
pub fn step1_with(nonce: [u8; 16]) -> (Vec<u8>, Step1) {
    (functions::ReqPqMulti { nonce }.to_bytes(), Step1 { nonce })
}

/// Answers the server's challenge. `dc` is the data centre's number, plus
/// 10000 for a test server, and negated for a media-only one.
pub fn step2(state: Step1, response: &[u8], dc: i32) -> Result<(Vec<u8>, Step2), Error> {
    step2_using(state, response, dc, rsa::telegram_keys())
}

/// [`step2`] with other keys than Telegram's own, as a CDN's are.
pub fn step2_using(state: Step1, response: &[u8], dc: i32, keys: &[PublicKey]) -> Result<(Vec<u8>, Step2), Error> {
    step2_retrying(&state, response, dc, keys, None)
}

/// [`step2`] for a temporary key, which the server forgets `expires_in`
/// seconds from now. Such a key works once it is bound to a permanent
/// one (see [`bind`](crate::bind)).
pub fn step2_temp(state: Step1, response: &[u8], dc: i32, expires_in: i32) -> Result<(Vec<u8>, Step2), Error> {
    step2_temp_using(state, response, dc, rsa::telegram_keys(), expires_in)
}

/// [`step2_temp`] with other keys than Telegram's own.
pub fn step2_temp_using(
    state: Step1,
    response: &[u8],
    dc: i32,
    keys: &[PublicKey],
    expires_in: i32,
) -> Result<(Vec<u8>, Step2), Error> {
    step2_retrying(&state, response, dc, keys, Some(expires_in))
}

fn step2_retrying(
    state: &Step1,
    response: &[u8],
    dc: i32,
    keys: &[PublicKey],
    expires_in: Option<i32>,
) -> Result<(Vec<u8>, Step2), Error> {
    let mut padding = [0u8; 192];
    random_bytes(&mut padding);
    // The padded block is below the key's modulus for all but a few in a
    // hundred temporary keys, so this rarely takes a second try.
    loop {
        let randomness = Step2Randomness {
            new_nonce: random_array(),
            padding,
            temp_key: random_array(),
        };
        if let Some(out) = step2_inner(state, response, dc, keys, &randomness, expires_in)? {
            return Ok(out);
        }
    }
}

/// The random values that [`step2`] uses.
pub struct Step2Randomness {
    pub new_nonce: [u8; 32],
    pub padding: [u8; 192],
    pub temp_key: [u8; 32],
}

/// [`step2`] with given keys and randomness. Returns `Ok(None)` if
/// `temp_key` doesn't suit the key, in which case the caller picks another.
pub fn step2_with(
    state: &Step1,
    response: &[u8],
    dc: i32,
    keys: &[PublicKey],
    randomness: &Step2Randomness,
) -> Result<Option<(Vec<u8>, Step2)>, Error> {
    step2_inner(state, response, dc, keys, randomness, None)
}

/// [`step2_temp`] with given keys and randomness, as [`step2_with`].
pub fn step2_temp_with(
    state: &Step1,
    response: &[u8],
    dc: i32,
    keys: &[PublicKey],
    randomness: &Step2Randomness,
    expires_in: i32,
) -> Result<Option<(Vec<u8>, Step2)>, Error> {
    step2_inner(state, response, dc, keys, randomness, Some(expires_in))
}

fn step2_inner(
    state: &Step1,
    response: &[u8],
    dc: i32,
    keys: &[PublicKey],
    randomness: &Step2Randomness,
    expires_in: Option<i32>,
) -> Result<Option<(Vec<u8>, Step2)>, Error> {
    let enums::ResPQ::ResPQ(res) = enums::ResPQ::from_bytes(response)?;
    if res.nonce != state.nonce {
        return Err(Error::NonceMismatch);
    }

    let pq_bytes: [u8; 8] = res
        .pq
        .as_slice()
        .try_into()
        .map_err(|_| Error::PqLength(res.pq.len()))?;
    let pq = u64::from_be_bytes(pq_bytes);
    let (p, q) = factorize(pq);
    if p == 1 {
        return Err(Error::PqNotFactorized(pq));
    }

    let (key, fingerprint) = keys
        .iter()
        .find_map(|key| {
            let fingerprint = key.fingerprint();
            res.server_public_key_fingerprints
                .contains(&fingerprint)
                .then_some((key, fingerprint))
        })
        .ok_or_else(|| Error::UnknownFingerprints(res.server_public_key_fingerprints.clone()))?;

    let p_bytes = trim_be(p);
    let q_bytes = trim_be(q);
    let inner: enums::PQInnerData = match expires_in {
        None => types::PQInnerDataDc {
            pq: res.pq.clone(),
            p: p_bytes.clone(),
            q: q_bytes.clone(),
            nonce: state.nonce,
            server_nonce: res.server_nonce,
            new_nonce: randomness.new_nonce,
            dc,
        }
        .into(),
        Some(expires_in) => types::PQInnerDataTempDc {
            pq: res.pq.clone(),
            p: p_bytes.clone(),
            q: q_bytes.clone(),
            nonce: state.nonce,
            server_nonce: res.server_nonce,
            new_nonce: randomness.new_nonce,
            dc,
            expires_in,
        }
        .into(),
    };

    let Some(encrypted_data) = key.encrypt_with(&inner.to_bytes(), &randomness.padding, &randomness.temp_key) else {
        return Ok(None);
    };

    let request = functions::ReqDHParams {
        nonce: state.nonce,
        server_nonce: res.server_nonce,
        p: p_bytes,
        q: q_bytes,
        public_key_fingerprint: fingerprint,
        encrypted_data: encrypted_data.to_vec(),
    };
    Ok(Some((
        request.to_bytes(),
        Step2 {
            nonce: state.nonce,
            server_nonce: res.server_nonce,
            new_nonce: randomness.new_nonce,
        },
    )))
}

/// A number as big-endian bytes with no leading zeros.
fn trim_be(value: u64) -> Vec<u8> {
    let bytes = value.to_be_bytes();
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len() - 1);
    bytes[start..].to_vec()
}

/// The temporary AES key and IV that protect the Diffie-Hellman messages.
fn temp_key(new_nonce: &[u8; 32], server_nonce: &[u8; 16]) -> ([u8; 32], [u8; 32]) {
    let hash1 = sha1(&[new_nonce, server_nonce]);
    let hash2 = sha1(&[server_nonce, new_nonce]);
    let hash3 = sha1(&[new_nonce, new_nonce]);

    let mut key = [0u8; 32];
    key[..20].copy_from_slice(&hash1);
    key[20..].copy_from_slice(&hash2[..12]);

    let mut iv = [0u8; 32];
    iv[..8].copy_from_slice(&hash2[12..]);
    iv[8..28].copy_from_slice(&hash3);
    iv[28..].copy_from_slice(&new_nonce[..4]);

    (key, iv)
}

/// Checks the server's Diffie-Hellman parameters and sends the client's half.
pub fn step3(state: Step2, response: &[u8]) -> Result<(Vec<u8>, Step3), Error> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // A public value out of range is all but impossible, so one retry is plenty.
    let mut last = Error::Dh(dh::Error::PublicValueRange);
    for _ in 0..4 {
        let mut b = [0u8; 256];
        random_bytes(&mut b);
        match step3_with(&state, response, &b, &random_array(), now) {
            Err(Error::Dh(dh::Error::PublicValueRange)) => last = Error::Dh(dh::Error::PublicValueRange),
            other => return other,
        }
    }
    Err(last)
}

/// [`step3`] with a given secret `b`, padding and clock.
pub fn step3_with(
    state: &Step2,
    response: &[u8],
    b: &[u8; 256],
    padding: &[u8; 16],
    now: i64,
) -> Result<(Vec<u8>, Step3), Error> {
    let params = match enums::ServerDHParams::from_bytes(response)? {
        enums::ServerDHParams::Ok(params) => params,
        enums::ServerDHParams::Fail(fail) => {
            if fail.nonce != state.nonce {
                return Err(Error::NonceMismatch);
            }
            return Err(Error::DhParamsFail);
        }
    };
    if params.nonce != state.nonce {
        return Err(Error::NonceMismatch);
    }
    if params.server_nonce != state.server_nonce {
        return Err(Error::ServerNonceMismatch);
    }

    let mut answer = params.encrypted_answer;
    if answer.len() % 16 != 0 || answer.len() < 32 {
        return Err(Error::AnswerLength(answer.len()));
    }
    let (key, iv) = temp_key(&state.new_nonce, &state.server_nonce);
    ige_decrypt(&mut answer, &key, &iv);

    // The answer is its SHA-1, the data, and up to 15 bytes of padding. Only
    // parsing the data says where it ends.
    let (hash, rest) = answer.split_at(20);
    let mut cursor = Cursor::new(rest);
    let parsed = enums::ServerDHInnerData::deserialize(&mut cursor);
    let data_len = cursor.pos();
    if parsed.is_err() || rest.len() - data_len >= 16 || sha1(&[&rest[..data_len]]) != hash {
        return Err(Error::AnswerHashMismatch);
    }
    let Ok(enums::ServerDHInnerData::ServerDHInnerData(inner)) = parsed else {
        return Err(Error::AnswerHashMismatch);
    };
    if inner.nonce != state.nonce {
        return Err(Error::NonceMismatch);
    }
    if inner.server_nonce != state.server_nonce {
        return Err(Error::ServerNonceMismatch);
    }

    dh::check_params(inner.g, &inner.dh_prime)?;
    let exchange = dh::exchange(inner.g, &inner.dh_prime, &inner.g_a, b)?;

    let client_inner: enums::ClientDHInnerData = types::ClientDHInnerData {
        nonce: state.nonce,
        server_nonce: state.server_nonce,
        retry_id: 0,
        g_b: exchange.g_b,
    }
    .into();
    let data = client_inner.to_bytes();

    let mut encrypted = Vec::with_capacity(20 + data.len() + 16);
    encrypted.extend_from_slice(&sha1(&[&data]));
    encrypted.extend_from_slice(&data);
    let pad = (16 - encrypted.len() % 16) % 16;
    encrypted.extend_from_slice(&padding[..pad]);
    ige_encrypt(&mut encrypted, &key, &iv);

    let request = functions::SetClientDHParams {
        nonce: state.nonce,
        server_nonce: state.server_nonce,
        encrypted_data: encrypted,
    };
    Ok((
        request.to_bytes(),
        Step3 {
            nonce: state.nonce,
            server_nonce: state.server_nonce,
            new_nonce: state.new_nonce,
            auth_key: AuthKey::from_bytes(exchange.key),
            time_offset: (inner.server_time as i64 - now) as i32,
        },
    ))
}

/// Checks the server's confirmation, and returns the key.
pub fn finish(state: Step3, response: &[u8]) -> Result<Finished, Error> {
    let (nonce, server_nonce, hash, number) = match enums::SetClientDHParamsAnswer::from_bytes(response)? {
        enums::SetClientDHParamsAnswer::DhGenOk(x) => (x.nonce, x.server_nonce, x.new_nonce_hash1, 1),
        enums::SetClientDHParamsAnswer::DhGenRetry(x) => (x.nonce, x.server_nonce, x.new_nonce_hash2, 2),
        enums::SetClientDHParamsAnswer::DhGenFail(x) => (x.nonce, x.server_nonce, x.new_nonce_hash3, 3),
    };
    if nonce != state.nonce {
        return Err(Error::NonceMismatch);
    }
    if server_nonce != state.server_nonce {
        return Err(Error::ServerNonceMismatch);
    }
    if !tg_crypto::constant_time_eq(&hash, &state.auth_key.calc_new_nonce_hash(&state.new_nonce, number)) {
        return Err(Error::NewNonceHashMismatch);
    }
    match number {
        1 => {}
        2 => return Err(Error::DhGenRetry),
        _ => return Err(Error::DhGenFail),
    }

    let mut salt = [0u8; 8];
    for (i, byte) in salt.iter_mut().enumerate() {
        *byte = state.new_nonce[i] ^ state.server_nonce[i];
    }
    Ok(Finished {
        auth_key: state.auth_key,
        time_offset: state.time_offset,
        first_salt: i64::from_le_bytes(salt),
    })
}
