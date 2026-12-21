//! Binding a temporary authorization key to the permanent one, for perfect
//! forward secrecy.
//!
//! A temporary key comes from the usual key exchange, with
//! [`step2_temp`](crate::authentication::step2_temp). The server takes no
//! requests under it until `auth.bindTempAuthKey` ties it to the account's
//! permanent key. That request goes under the temporary key, like any other,
//! and carries a `bind_auth_key_inner` that the permanent key encrypts as an
//! MTProto 1.0 message. That message has a random salt and session id, the
//! same message id as the request itself, and sequence number 0.
//!
//! Once bound, the permanent key encrypts nothing else, so a key that leaks
//! later can't read what the temporary keys carried.

use tg_crypto::{message_v1, random_array, AuthKey};
use tg_tl::functions;
use tg_tl::mtproto::{enums, types};
use tg_tl::Serializable;

/// A key's id as the requests name it.
pub fn auth_key_id(key: &AuthKey) -> i64 {
    i64::from_le_bytes(key.key_id())
}

/// The random values in a bind request.
#[derive(Debug, Clone)]
pub struct BindRandomness {
    /// Repeated in the request and the inner message.
    pub nonce: i64,
    /// The salt and session id of the inner message, which no session uses.
    pub salt: i64,
    pub session_id: i64,
    pub padding: [u8; 16],
}

impl BindRandomness {
    pub fn random() -> Self {
        Self {
            nonce: i64::from_le_bytes(random_array()),
            salt: i64::from_le_bytes(random_array()),
            session_id: i64::from_le_bytes(random_array()),
            padding: random_array(),
        }
    }
}

/// The request that binds `temp_key` to `perm_key` until `expires_at`, in
/// the server's Unix time. It has to go as message `msg_id` of session
/// `temp_session_id` under the temporary key.
pub fn bind_request(
    perm_key: &AuthKey,
    temp_key: &AuthKey,
    temp_session_id: i64,
    msg_id: i64,
    expires_at: i32,
) -> functions::auth::BindTempAuthKey {
    bind_request_with(
        perm_key,
        temp_key,
        temp_session_id,
        msg_id,
        expires_at,
        &BindRandomness::random(),
    )
}

/// [`bind_request`] with given randomness.
pub fn bind_request_with(
    perm_key: &AuthKey,
    temp_key: &AuthKey,
    temp_session_id: i64,
    msg_id: i64,
    expires_at: i32,
    randomness: &BindRandomness,
) -> functions::auth::BindTempAuthKey {
    let perm_auth_key_id = auth_key_id(perm_key);
    let inner: enums::BindAuthKeyInner = types::BindAuthKeyInner {
        nonce: randomness.nonce,
        temp_auth_key_id: auth_key_id(temp_key),
        perm_auth_key_id,
        temp_session_id,
        expires_at,
    }
    .into();
    let inner = inner.to_bytes();

    let mut plaintext = Vec::with_capacity(32 + inner.len());
    randomness.salt.serialize(&mut plaintext);
    randomness.session_id.serialize(&mut plaintext);
    msg_id.serialize(&mut plaintext);
    0i32.serialize(&mut plaintext);
    (inner.len() as i32).serialize(&mut plaintext);
    plaintext.extend_from_slice(&inner);

    functions::auth::BindTempAuthKey {
        perm_auth_key_id,
        nonce: randomness.nonce,
        expires_at,
        encrypted_message: message_v1::encrypt_with(
            &plaintext,
            perm_key,
            tg_crypto::message::Side::Client,
            &randomness.padding,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_crypto::message::Side;
    use tg_tl::{Cursor, Deserializable};

    fn perm() -> AuthKey {
        AuthKey::from_bytes(core::array::from_fn(|i| (i * 7 + 1) as u8))
    }

    fn temp() -> AuthKey {
        AuthKey::from_bytes(core::array::from_fn(|i| (i * 11 + 3) as u8))
    }

    fn randomness() -> BindRandomness {
        BindRandomness {
            nonce: 0x1122_3344_5566_7788,
            salt: 0x0102_0304_0506_0708,
            session_id: -99,
            padding: [0xee; 16],
        }
    }

    #[test]
    fn the_permanent_key_opens_the_inner_message() {
        let (perm, temp) = (perm(), temp());
        let msg_id = 0x6500_0000_0000_0004;
        let request = bind_request_with(&perm, &temp, 4242, msg_id, 1_900_000_000, &randomness());
        assert_eq!(request.perm_auth_key_id, i64::from_le_bytes(perm.key_id()));
        assert_eq!(request.nonce, 0x1122_3344_5566_7788);
        assert_eq!(request.expires_at, 1_900_000_000);
        assert_eq!(request.encrypted_message[..8], perm.key_id());

        let plaintext = message_v1::decrypt_from(&request.encrypted_message, &perm, Side::Client).unwrap();
        let mut cursor = Cursor::new(&plaintext);
        assert_eq!(i64::deserialize(&mut cursor).unwrap(), 0x0102_0304_0506_0708, "salt");
        assert_eq!(i64::deserialize(&mut cursor).unwrap(), -99, "session id");
        assert_eq!(i64::deserialize(&mut cursor).unwrap(), msg_id);
        assert_eq!(i32::deserialize(&mut cursor).unwrap(), 0, "sequence number");
        let len = i32::deserialize(&mut cursor).unwrap() as usize;
        assert_eq!(len, cursor.remaining());
        let enums::BindAuthKeyInner::BindAuthKeyInner(inner) =
            enums::BindAuthKeyInner::deserialize(&mut cursor).unwrap();
        assert_eq!(inner.nonce, 0x1122_3344_5566_7788);
        assert_eq!(inner.temp_auth_key_id, i64::from_le_bytes(temp.key_id()));
        assert_eq!(inner.perm_auth_key_id, i64::from_le_bytes(perm.key_id()));
        assert_eq!(inner.temp_session_id, 4242);
        assert_eq!(inner.expires_at, 1_900_000_000);
        assert_eq!(cursor.remaining(), 0);

        // The temporary key can't open it.
        assert!(message_v1::decrypt_from(&request.encrypted_message, &temp, Side::Client).is_err());
    }

    #[test]
    fn the_inner_message_is_its_whole_constructor() {
        let request = bind_request_with(&perm(), &temp(), 1, 4, 2, &randomness());
        // 32 bytes of header, 4 of constructor and 36 of fields, padded to 80,
        // after the key id and the message key.
        assert_eq!(request.encrypted_message.len(), 24 + 80);
        let plaintext = message_v1::decrypt_from(&request.encrypted_message, &perm(), Side::Client).unwrap();
        assert_eq!(plaintext[32..36], 0x75a3f765u32.to_le_bytes());
        assert_eq!(plaintext[28..32], 40u32.to_le_bytes());
    }

    #[test]
    fn each_request_is_new() {
        let a = bind_request(&perm(), &temp(), 1, 4, 2);
        let b = bind_request(&perm(), &temp(), 1, 4, 2);
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.encrypted_message, b.encrypted_message);
    }
}
