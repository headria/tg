//! Runs the whole key exchange against a server written in this file.
//!
//! The server has its own RSA key and Diffie-Hellman prime, both generated
//! for this test, and undoes each of the client's steps with code that is
//! separate from the client's. It shows that the steps fit together, and that
//! a response which was tampered with is refused.

use num_bigint::BigUint;
use tg_crypto::aes::{ige_decrypt, ige_encrypt};
use tg_crypto::rsa::PublicKey;
use tg_crypto::{sha1, sha256, AuthKey};
use tg_mtproto::authentication::{self, Error, Step2Randomness};
use tg_tl::mtproto::{enums, types};
use tg_tl::{Cursor, Deserializable, Serializable};

const PQ: u64 = 0x17ED48941A08F981;
const P: u32 = 0x494C553B;
const Q: u32 = 0x53911073;
const DC: i32 = 10_002;
const NOW: i64 = 1_800_000_000;
const SERVER_CLOCK_AHEAD: i32 = 5;

fn hex_number(text: &str) -> BigUint {
    BigUint::parse_bytes(text.trim().as_bytes(), 16).unwrap()
}

struct Server {
    n: BigUint,
    d: BigUint,
    prime: BigUint,
    /// The server's Diffie-Hellman secret.
    a: BigUint,
    server_nonce: [u8; 16],
}

impl Server {
    fn new() -> Self {
        Self {
            n: hex_number(include_str!("../../tg-crypto/testdata/rsa_test_n.hex")),
            d: hex_number(include_str!("../../tg-crypto/testdata/rsa_test_d.hex")),
            prime: hex_number(include_str!("../testdata/dh_test_prime.hex")),
            a: BigUint::from_bytes_be(&[0x5a; 256]),
            server_nonce: [0x22; 16],
        }
    }

    fn public_key(&self) -> PublicKey {
        PublicKey::new(&self.n.to_bytes_be(), &[1, 0, 1])
    }

    fn res_pq(&self, request: &[u8]) -> Vec<u8> {
        let mut cursor = Cursor::new(request);
        assert_eq!(u32::deserialize(&mut cursor).unwrap(), 0xbe7e8ef1, "req_pq_multi");
        let nonce = <[u8; 16]>::deserialize(&mut cursor).unwrap();
        let res: enums::ResPQ = types::ResPQ {
            nonce,
            server_nonce: self.server_nonce,
            pq: PQ.to_be_bytes().to_vec(),
            server_public_key_fingerprints: vec![12345, self.public_key().fingerprint()],
        }
        .into();
        res.to_bytes()
    }

    /// Undoes `RSA_PAD` and returns the client's inner data.
    fn open_any_inner_data(&self, encrypted: &[u8]) -> enums::PQInnerData {
        let decrypted = BigUint::from_bytes_be(encrypted).modpow(&self.d, &self.n).to_bytes_be();
        let mut block = [0u8; 256];
        block[256 - decrypted.len()..].copy_from_slice(&decrypted);

        let (temp_key_xor, aes_encrypted) = block.split_at(32);
        let hash = sha256(&[aes_encrypted]);
        let temp_key: [u8; 32] = core::array::from_fn(|i| temp_key_xor[i] ^ hash[i]);

        let mut data_with_hash = aes_encrypted.to_vec();
        ige_decrypt(&mut data_with_hash, &temp_key, &[0; 32]);
        let data_with_padding: Vec<u8> = data_with_hash[..192].iter().rev().copied().collect();
        assert_eq!(data_with_hash[192..], sha256(&[&temp_key, &data_with_padding]));

        enums::PQInnerData::from_bytes(&data_with_padding).unwrap()
    }

    fn temp_key(&self, new_nonce: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
        let hash1 = sha1(&[new_nonce, &self.server_nonce]);
        let hash2 = sha1(&[&self.server_nonce, new_nonce]);
        let hash3 = sha1(&[new_nonce, new_nonce]);
        let key: Vec<u8> = [&hash1[..], &hash2[..12]].concat();
        let iv: Vec<u8> = [&hash2[12..], &hash3[..], &new_nonce[..4]].concat();
        (key.try_into().unwrap(), iv.try_into().unwrap())
    }

    /// Answers `req_DH_params`. Returns the response and the client's secret nonce.
    fn server_dh_params(&self, request: &[u8]) -> (Vec<u8>, [u8; 32]) {
        let mut cursor = Cursor::new(request);
        assert_eq!(u32::deserialize(&mut cursor).unwrap(), 0xd712e4be, "req_DH_params");
        let nonce = <[u8; 16]>::deserialize(&mut cursor).unwrap();
        assert_eq!(<[u8; 16]>::deserialize(&mut cursor).unwrap(), self.server_nonce);
        assert_eq!(cursor.read_bytes().unwrap(), P.to_be_bytes());
        assert_eq!(cursor.read_bytes().unwrap(), Q.to_be_bytes());
        assert_eq!(i64::deserialize(&mut cursor).unwrap(), self.public_key().fingerprint());
        let encrypted = cursor.read_bytes().unwrap();
        assert_eq!(encrypted.len(), 256);
        assert_eq!(cursor.remaining(), 0);

        let inner = match self.open_any_inner_data(encrypted) {
            enums::PQInnerData::Dc(inner) => inner,
            // The same fields and a lifetime, which changes nothing here.
            enums::PQInnerData::TempDc(temp) => types::PQInnerDataDc {
                pq: temp.pq,
                p: temp.p,
                q: temp.q,
                nonce: temp.nonce,
                server_nonce: temp.server_nonce,
                new_nonce: temp.new_nonce,
                dc: temp.dc,
            },
            other => panic!("unexpected inner data {other:?}"),
        };
        assert_eq!(inner.pq, PQ.to_be_bytes());
        assert_eq!(inner.nonce, nonce);
        assert_eq!(inner.server_nonce, self.server_nonce);
        assert_eq!(inner.dc, DC);

        let g_a = BigUint::from(2u32).modpow(&self.a, &self.prime);
        let data: enums::ServerDHInnerData = types::ServerDHInnerData {
            nonce,
            server_nonce: self.server_nonce,
            g: 2,
            dh_prime: self.prime.to_bytes_be(),
            g_a: g_a.to_bytes_be(),
            server_time: (NOW + SERVER_CLOCK_AHEAD as i64) as i32,
        }
        .into();
        let data = data.to_bytes();

        let mut answer = sha1(&[&data]).to_vec();
        answer.extend_from_slice(&data);
        answer.resize(answer.len().div_ceil(16) * 16, 0xcc);
        let (key, iv) = self.temp_key(&inner.new_nonce);
        ige_encrypt(&mut answer, &key, &iv);

        let response: enums::ServerDHParams = types::ServerDHParamsOk {
            nonce,
            server_nonce: self.server_nonce,
            encrypted_answer: answer,
        }
        .into();
        (response.to_bytes(), inner.new_nonce)
    }

    /// Answers `set_client_DH_params`. Returns the response and the key that
    /// the server computed.
    fn dh_gen_ok(&self, request: &[u8], new_nonce: &[u8; 32]) -> (Vec<u8>, [u8; 256]) {
        let mut cursor = Cursor::new(request);
        assert_eq!(
            u32::deserialize(&mut cursor).unwrap(),
            0xf5045f1f,
            "set_client_DH_params"
        );
        let nonce = <[u8; 16]>::deserialize(&mut cursor).unwrap();
        assert_eq!(<[u8; 16]>::deserialize(&mut cursor).unwrap(), self.server_nonce);
        let mut encrypted = cursor.read_bytes().unwrap().to_vec();
        assert_eq!(encrypted.len() % 16, 0);

        let (key, iv) = self.temp_key(new_nonce);
        ige_decrypt(&mut encrypted, &key, &iv);
        let mut inner_cursor = Cursor::new(&encrypted[20..]);
        let enums::ClientDHInnerData::ClientDHInnerData(inner) =
            enums::ClientDHInnerData::deserialize(&mut inner_cursor).unwrap();
        assert_eq!(encrypted[..20], sha1(&[&encrypted[20..20 + inner_cursor.pos()]]));
        assert_eq!(inner.nonce, nonce);
        assert_eq!(inner.retry_id, 0);

        let shared = BigUint::from_bytes_be(&inner.g_b)
            .modpow(&self.a, &self.prime)
            .to_bytes_be();
        let mut auth_key = [0u8; 256];
        auth_key[256 - shared.len()..].copy_from_slice(&shared);

        let response: enums::SetClientDHParamsAnswer = types::DhGenOk {
            nonce,
            server_nonce: self.server_nonce,
            new_nonce_hash1: AuthKey::from_bytes(auth_key).calc_new_nonce_hash(new_nonce, 1),
        }
        .into();
        (response.to_bytes(), auth_key)
    }
}

fn randomness() -> Step2Randomness {
    Step2Randomness {
        new_nonce: core::array::from_fn(|i| (i * 3 + 1) as u8),
        padding: [0x77; 192],
        temp_key: [0x31; 32],
    }
}

/// Runs the second step as the client does: a temporary key whose padded
/// block isn't below the modulus is replaced by another.
fn step2(state: &authentication::Step1, response: &[u8], keys: &[PublicKey]) -> (Vec<u8>, authentication::Step2) {
    for seed in 0..=255u8 {
        let randomness = Step2Randomness {
            temp_key: [seed; 32],
            ..randomness()
        };
        if let Some(out) = authentication::step2_with(state, response, DC, keys, &randomness).unwrap() {
            return out;
        }
    }
    panic!("no temporary key suits the test key");
}

const B: [u8; 256] = [0x3c; 256];

#[test]
fn whole_exchange() {
    let server = Server::new();
    let keys = [server.public_key()];

    let (request, state) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);

    let (request, state) = step2(&state, &response, &keys);
    let (response, new_nonce) = server.server_dh_params(&request);
    assert_eq!(new_nonce, randomness().new_nonce);

    let (request, state) = authentication::step3_with(&state, &response, &B, &[0xdd; 16], NOW).unwrap();
    let (response, server_key) = server.dh_gen_ok(&request, &new_nonce);

    let finished = authentication::finish(state, &response).unwrap();
    assert_eq!(
        finished.auth_key.to_bytes(),
        server_key,
        "both sides computed the same key"
    );
    assert_eq!(finished.time_offset, SERVER_CLOCK_AHEAD);

    let expected_salt: [u8; 8] = core::array::from_fn(|i| new_nonce[i] ^ server.server_nonce[i]);
    assert_eq!(finished.first_salt, i64::from_le_bytes(expected_salt));
}

#[test]
fn a_response_to_another_nonce_is_refused() {
    let server = Server::new();
    let (request, _) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);
    let (_, other_state) = authentication::step1_with([0x99; 16]);
    let result = authentication::step2_with(&other_state, &response, DC, &[server.public_key()], &randomness());
    assert_eq!(result.err(), Some(Error::NonceMismatch));
}

#[test]
fn unknown_server_keys_are_refused() {
    let server = Server::new();
    let (request, state) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);
    // Telegram's own keys are not the test server's.
    let result = authentication::step2_with(&state, &response, DC, tg_crypto::rsa::telegram_keys(), &randomness());
    assert!(matches!(result.err(), Some(Error::UnknownFingerprints(list)) if list.len() == 2));
}

#[test]
fn a_changed_answer_is_refused() {
    let server = Server::new();
    let keys = [server.public_key()];
    let (request, state) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);
    let (request, state) = step2(&state, &response, &keys);
    let (mut response, _) = server.server_dh_params(&request);

    // Flip one bit in the middle of the encrypted answer.
    let middle = response.len() / 2;
    response[middle] ^= 1;
    let result = authentication::step3_with(&state, &response, &B, &[0; 16], NOW);
    assert_eq!(result.err(), Some(Error::AnswerHashMismatch));
}

#[test]
fn a_confirmation_for_another_key_is_refused() {
    let server = Server::new();
    let keys = [server.public_key()];
    let (request, state) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);
    let (request, state) = step2(&state, &response, &keys);
    let (response, new_nonce) = server.server_dh_params(&request);
    let (request, state) = authentication::step3_with(&state, &response, &B, &[0; 16], NOW).unwrap();
    let (mut response, _) = server.dh_gen_ok(&request, &new_nonce);

    let last = response.len() - 1;
    response[last] ^= 1;
    assert_eq!(
        authentication::finish(state, &response).err(),
        Some(Error::NewNonceHashMismatch)
    );
}

#[test]
fn a_temporary_key_says_how_long_it_lives() {
    let server = Server::new();
    let keys = [server.public_key()];
    let (request, state) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);
    let (request, _) = (0..=255u8)
        .find_map(|seed| {
            let randomness = Step2Randomness {
                temp_key: [seed; 32],
                ..randomness()
            };
            authentication::step2_temp_with(&state, &response, DC, &keys, &randomness, 86_400).unwrap()
        })
        .unwrap();

    let mut cursor = Cursor::new(&request);
    assert_eq!(u32::deserialize(&mut cursor).unwrap(), 0xd712e4be, "req_DH_params");
    let _nonce = <[u8; 16]>::deserialize(&mut cursor).unwrap();
    let _server_nonce = <[u8; 16]>::deserialize(&mut cursor).unwrap();
    let _p = cursor.read_bytes().unwrap();
    let _q = cursor.read_bytes().unwrap();
    let _fingerprint = i64::deserialize(&mut cursor).unwrap();
    let encrypted = cursor.read_bytes().unwrap();
    match server.open_any_inner_data(encrypted) {
        enums::PQInnerData::TempDc(inner) => {
            assert_eq!(inner.expires_in, 86_400);
            assert_eq!(inner.dc, DC);
            assert_eq!(inner.nonce, [0x11; 16]);
            assert_eq!(inner.server_nonce, server.server_nonce);
            assert_eq!(inner.new_nonce, randomness().new_nonce);
            assert_eq!(inner.pq, PQ.to_be_bytes());
            assert_eq!((inner.p, inner.q), (P.to_be_bytes().to_vec(), Q.to_be_bytes().to_vec()));
        }
        other => panic!("not a temporary key's inner data: {other:?}"),
    }
}

#[test]
fn a_temporary_exchange_runs_to_the_end() {
    let server = Server::new();
    let keys = [server.public_key()];
    let (request, state) = authentication::step1_with([0x11; 16]);
    let response = server.res_pq(&request);
    let (request, state) = authentication::step2_temp_using(state, &response, DC, &keys, 3600).unwrap();
    // The encrypted inner data is the request's last 256 bytes.
    assert!(matches!(
        server.open_any_inner_data(&request[request.len() - 256..]),
        enums::PQInnerData::TempDc(inner) if inner.expires_in == 3600
    ));
    let (response, new_nonce) = server.server_dh_params(&request);
    let (request, state) = authentication::step3_with(&state, &response, &B, &[0; 16], NOW).unwrap();
    let (response, server_key) = server.dh_gen_ok(&request, &new_nonce);
    let finished = authentication::finish(state, &response).unwrap();
    assert_eq!(finished.auth_key.to_bytes(), server_key);
}
