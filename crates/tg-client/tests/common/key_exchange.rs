//! The server's side of the key exchange, for the fakes, with a test RSA
//! key and Diffie-Hellman prime. It makes permanent and temporary keys.

use num_bigint::BigUint;

use tg_crypto::aes::{ige_decrypt, ige_encrypt};
use tg_crypto::rsa::PublicKey;
use tg_crypto::{random_array, sha1, sha256, AuthKey};
use tg_tl::mtproto::{enums, types};
use tg_tl::{Cursor, Deserializable, Serializable};

const PQ: u64 = 0x17ED48941A08F981;
const P: u32 = 0x494C553B;
const Q: u32 = 0x53911073;
const G: i32 = 2;

fn hex_number(text: &str) -> BigUint {
    BigUint::parse_bytes(text.trim().as_bytes(), 16).unwrap()
}

fn modulus() -> BigUint {
    hex_number(include_str!("../../../tg-crypto/testdata/rsa_test_n.hex"))
}

fn private_exponent() -> BigUint {
    hex_number(include_str!("../../../tg-crypto/testdata/rsa_test_d.hex"))
}

fn prime() -> BigUint {
    hex_number(include_str!("../../../tg-crypto/testdata/dh_test_prime.hex"))
}

/// The public key that a client needs to make keys with the fake.
pub fn public_key() -> PublicKey {
    PublicKey::new(&modulus().to_bytes_be(), &[1, 0, 1])
}

/// A key that an exchange made.
#[derive(Debug, Clone)]
pub struct NewKey {
    pub key: AuthKey,
    /// For a temporary key, how long it lives, in seconds.
    pub expires_in: Option<i32>,
    /// The data centre that the client named.
    pub dc: i32,
}

/// Where one connection's exchange stands.
#[derive(Default)]
pub struct Exchange {
    nonce: [u8; 16],
    server_nonce: [u8; 16],
    new_nonce: [u8; 32],
    a: Option<BigUint>,
    expires_in: Option<i32>,
    dc: i32,
}

impl Exchange {
    /// Answers one request of the exchange. The last answer comes with the key.
    pub fn answer(&mut self, request: &[u8]) -> (Vec<u8>, Option<NewKey>) {
        let mut cursor = Cursor::new(request);
        match u32::deserialize(&mut cursor).unwrap() {
            0xbe7e8ef1 => (self.res_pq(&mut cursor), None),
            0xd712e4be => (self.server_dh_params(&mut cursor), None),
            0xf5045f1f => {
                let (answer, key) = self.dh_gen_ok(&mut cursor);
                (answer, Some(key))
            }
            id => panic!("not a request of the key exchange: {id:#x}"),
        }
    }

    fn res_pq(&mut self, cursor: &mut Cursor) -> Vec<u8> {
        *self = Self {
            nonce: <[u8; 16]>::deserialize(cursor).unwrap(),
            server_nonce: random_array(),
            ..Self::default()
        };
        let res: enums::ResPQ = types::ResPQ {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            pq: PQ.to_be_bytes().to_vec(),
            server_public_key_fingerprints: vec![public_key().fingerprint()],
        }
        .into();
        res.to_bytes()
    }

    /// The key and IV that protect the Diffie-Hellman messages.
    fn temp_aes(&self) -> ([u8; 32], [u8; 32]) {
        let new_nonce = &self.new_nonce;
        let hash1 = sha1(&[new_nonce, &self.server_nonce]);
        let hash2 = sha1(&[&self.server_nonce, new_nonce]);
        let hash3 = sha1(&[new_nonce, new_nonce]);
        let key: Vec<u8> = [&hash1[..], &hash2[..12]].concat();
        let iv: Vec<u8> = [&hash2[12..], &hash3[..], &new_nonce[..4]].concat();
        (key.try_into().unwrap(), iv.try_into().unwrap())
    }

    fn server_dh_params(&mut self, cursor: &mut Cursor) -> Vec<u8> {
        assert_eq!(<[u8; 16]>::deserialize(cursor).unwrap(), self.nonce);
        assert_eq!(<[u8; 16]>::deserialize(cursor).unwrap(), self.server_nonce);
        assert_eq!(cursor.read_bytes().unwrap(), P.to_be_bytes());
        assert_eq!(cursor.read_bytes().unwrap(), Q.to_be_bytes());
        assert_eq!(i64::deserialize(cursor).unwrap(), public_key().fingerprint());
        let encrypted = cursor.read_bytes().unwrap();

        // Undo RSA_PAD.
        let n = modulus();
        let decrypted = BigUint::from_bytes_be(encrypted)
            .modpow(&private_exponent(), &n)
            .to_bytes_be();
        let mut block = [0u8; 256];
        block[256 - decrypted.len()..].copy_from_slice(&decrypted);
        let (temp_key_xor, aes_encrypted) = block.split_at(32);
        let hash = sha256(&[aes_encrypted]);
        let temp_key: [u8; 32] = core::array::from_fn(|i| temp_key_xor[i] ^ hash[i]);
        let mut data_with_hash = aes_encrypted.to_vec();
        ige_decrypt(&mut data_with_hash, &temp_key, &[0; 32]);
        let data_with_padding: Vec<u8> = data_with_hash[..192].iter().rev().copied().collect();
        assert_eq!(data_with_hash[192..], sha256(&[&temp_key, &data_with_padding]));

        let (pq, nonce, server_nonce, new_nonce, dc, expires_in) =
            match enums::PQInnerData::from_bytes(&data_with_padding).unwrap() {
                enums::PQInnerData::Dc(x) => (x.pq, x.nonce, x.server_nonce, x.new_nonce, x.dc, None),
                enums::PQInnerData::TempDc(x) => (x.pq, x.nonce, x.server_nonce, x.new_nonce, x.dc, Some(x.expires_in)),
                other => panic!("unexpected inner data {other:?}"),
            };
        assert_eq!(pq, PQ.to_be_bytes());
        assert_eq!((nonce, server_nonce), (self.nonce, self.server_nonce));
        self.new_nonce = new_nonce;
        self.dc = dc;
        self.expires_in = expires_in;

        let p = prime();
        let a = BigUint::from_bytes_be(&random_array::<256>()) % &p;
        let g_a = BigUint::from(G as u32).modpow(&a, &p);
        self.a = Some(a);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i32;
        let data: enums::ServerDHInnerData = types::ServerDHInnerData {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            g: G,
            dh_prime: p.to_bytes_be(),
            g_a: g_a.to_bytes_be(),
            server_time: now,
        }
        .into();
        let data = data.to_bytes();
        let mut answer = sha1(&[&data]).to_vec();
        answer.extend_from_slice(&data);
        answer.resize(answer.len().div_ceil(16) * 16, 0);
        let (key, iv) = self.temp_aes();
        ige_encrypt(&mut answer, &key, &iv);

        let response: enums::ServerDHParams = types::ServerDHParamsOk {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            encrypted_answer: answer,
        }
        .into();
        response.to_bytes()
    }

    fn dh_gen_ok(&mut self, cursor: &mut Cursor) -> (Vec<u8>, NewKey) {
        assert_eq!(<[u8; 16]>::deserialize(cursor).unwrap(), self.nonce);
        assert_eq!(<[u8; 16]>::deserialize(cursor).unwrap(), self.server_nonce);
        let mut encrypted = cursor.read_bytes().unwrap().to_vec();
        let (key, iv) = self.temp_aes();
        ige_decrypt(&mut encrypted, &key, &iv);
        let mut inner_cursor = Cursor::new(&encrypted[20..]);
        let enums::ClientDHInnerData::ClientDHInnerData(inner) =
            enums::ClientDHInnerData::deserialize(&mut inner_cursor).unwrap();
        assert_eq!(encrypted[..20], sha1(&[&encrypted[20..20 + inner_cursor.pos()]]));

        let shared = BigUint::from_bytes_be(&inner.g_b)
            .modpow(self.a.as_ref().unwrap(), &prime())
            .to_bytes_be();
        let mut bytes = [0u8; 256];
        bytes[256 - shared.len()..].copy_from_slice(&shared);
        let auth_key = AuthKey::from_bytes(bytes);

        let response: enums::SetClientDHParamsAnswer = types::DhGenOk {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            new_nonce_hash1: auth_key.calc_new_nonce_hash(&self.new_nonce, 1),
        }
        .into();
        let key = NewKey {
            key: auth_key,
            expires_in: self.expires_in,
            dc: self.dc,
        };
        (response.to_bytes(), key)
    }
}

/// Opens a message that MTProto 1.0 encrypted, as the inner message of
/// `auth.bindTempAuthKey` is, with the client's half of `key`. Returns the
/// plaintext without its padding, or `None` if the message key doesn't match.
pub fn open_v1(message: &[u8], key: &AuthKey) -> Option<Vec<u8>> {
    if message.len() < 24 + 32 || message[..8] != key.key_id() {
        return None;
    }
    let msg_key = &message[8..24];
    let k = key.to_bytes();
    let a = sha1(&[msg_key, &k[..32]]);
    let b = sha1(&[&k[32..48], msg_key, &k[48..64]]);
    let c = sha1(&[&k[64..96], msg_key]);
    let d = sha1(&[msg_key, &k[96..128]]);
    let aes_key: Vec<u8> = [&a[..8], &b[8..], &c[4..16]].concat();
    let aes_iv: Vec<u8> = [&a[8..], &b[..8], &c[16..], &d[..8]].concat();
    let mut plaintext = message[24..].to_vec();
    ige_decrypt(
        &mut plaintext,
        &aes_key.try_into().unwrap(),
        &aes_iv.try_into().unwrap(),
    );
    let len = u32::from_le_bytes(plaintext[28..32].try_into().unwrap()) as usize;
    if 32 + len > plaintext.len() || plaintext.len() - (32 + len) >= 16 {
        return None;
    }
    plaintext.truncate(32 + len);
    (sha1(&[&plaintext])[4..] == *msg_key).then_some(plaintext)
}
