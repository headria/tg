//! Signing in with the accounts of a Telegram Desktop installation, from
//! its `tdata` folder, as mtcute's converter and opentele do.
//!
//! The folder holds a local key, encrypted with the passcode (or with an
//! empty one when none is set), which in turn encrypts each account's
//! authorization: its user, home data centre and the keys it has.
//!
//! ```no_run
//! # fn example() -> Result<(), tg_client::tdata::Error> {
//! use tg_client::tdata;
//!
//! let desktop = tdata::read("/home/me/.local/share/TelegramDesktop/tdata", "")?;
//! for account in &desktop.accounts {
//!     println!("user {} on DC {}", account.user_id, account.dc_id);
//! }
//! let session = desktop.accounts[desktop.active].session();
//! # Ok(()) }
//! ```
//!
//! Whoever has the folder, and its passcode if it has one, can act as its
//! accounts. Telegram Desktop goes on using the same keys; signing out in
//! one signs out in both.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use tg_crypto::message::Side;
use tg_crypto::{aes, message_v1, AuthKey};

use crate::session::SessionData;

/// What is read from a `tdata` folder.
#[derive(Clone, PartialEq, Eq)]
pub struct Desktop {
    pub accounts: Vec<Account>,
    /// Which of the accounts is the one open in the app.
    pub active: usize,
}

/// One account of a Telegram Desktop installation.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// Its number in the app, from 0.
    pub index: i32,
    pub user_id: i64,
    /// The home data centre.
    pub dc_id: i32,
    /// The keys it has, by data centre.
    pub auth_keys: BTreeMap<i32, [u8; 256]>,
}

impl Account {
    /// A session with the account's keys, for [`Client::connect`](crate::Client::connect).
    pub fn session(&self) -> SessionData {
        SessionData {
            dc_id: Some(self.dc_id),
            user_id: Some(self.user_id),
            auth_keys: self.auth_keys.clone(),
            ..SessionData::default()
        }
    }
}

impl fmt::Debug for Desktop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Desktop")
            .field("accounts", &self.accounts)
            .field("active", &self.active)
            .finish()
    }
}

impl fmt::Debug for Account {
    /// Shows which data centres have a key, and never a key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("index", &self.index)
            .field("user_id", &self.user_id)
            .field("dc_id", &self.dc_id)
            .field("auth_keys", &self.auth_keys.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Why a `tdata` folder couldn't be read.
#[derive(Debug)]
pub enum Error {
    /// A file couldn't be read.
    Io(io::Error),
    /// A file that should be there isn't, by its name.
    Missing(String),
    /// The passcode isn't the folder's.
    WrongPasscode,
    /// A file isn't as Telegram Desktop writes it.
    Malformed(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Missing(name) => write!(f, "no {name} in the tdata folder"),
            Self::WrongPasscode => write!(f, "the passcode is wrong"),
            Self::Malformed(what) => write!(f, "a tdata file that doesn't read: {what}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The block of an account's settings that holds its authorization.
const MTP_AUTHORIZATION: u32 = 0x4B;

/// Reads the accounts of a `tdata` folder, with its local passcode (`""`
/// when none is set).
pub fn read(dir: impl AsRef<Path>, passcode: &str) -> Result<Desktop, Error> {
    let dir = dir.as_ref();
    let key_data = read_file(dir, "key_data")?;
    let mut stream = Stream::new(&key_data);
    let salt = stream.bytes()?;
    let encrypted_key = stream.bytes()?;
    let encrypted_info = stream.bytes()?;

    let passcode_key = passcode_key(passcode.as_bytes(), salt);
    let local_key = decrypt(encrypted_key, &passcode_key).ok_or(Error::WrongPasscode)?;
    let local_key: [u8; 256] = local_key.try_into().map_err(|_| Error::Malformed("local key"))?;

    let info = decrypt(encrypted_info, &local_key).ok_or(Error::Malformed("accounts"))?;
    let mut stream = Stream::new(&info);
    let count = stream.count()?;
    let indexes: Vec<i32> = (0..count).map(|_| stream.i32()).collect::<Result<_, _>>()?;
    let active_index = stream.i32()?;

    let mut accounts = Vec::new();
    for index in indexes {
        let name = if index > 0 {
            format!("data#{}", index + 1)
        } else {
            "data".to_owned()
        };
        let data = read_file(dir, &file_part(&name))?;
        let encrypted = Stream::new(&data).bytes()?;
        let block = decrypt(encrypted, &local_key).ok_or(Error::Malformed("account"))?;
        accounts.push(account(index, &block)?);
    }
    let active = accounts
        .iter()
        .position(|account| account.index == active_index)
        .unwrap_or(0);
    Ok(Desktop { accounts, active })
}

fn account(index: i32, block: &[u8]) -> Result<Account, Error> {
    let mut stream = Stream::new(block);
    if stream.u32()? != MTP_AUTHORIZATION {
        return Err(Error::Malformed("not an authorization"));
    }
    let mut stream = Stream::new(stream.bytes()?);
    let (legacy_user, legacy_dc) = (stream.i32()?, stream.i32()?);
    let (user_id, dc_id) = if (legacy_user, legacy_dc) == (-1, -1) {
        (stream.u64()? as i64, stream.i32()?)
    } else {
        (i64::from(legacy_user), legacy_dc)
    };
    let mut auth_keys = BTreeMap::new();
    for _ in 0..stream.count()? {
        let dc = stream.i32()?;
        auth_keys.insert(dc, stream.take(256)?.try_into().expect("256 bytes"));
    }
    // Keys to destroy follow; they aren't for signing in with.
    if !auth_keys.contains_key(&dc_id) {
        return Err(Error::Malformed("no key for the home data centre"));
    }
    Ok(Account {
        index,
        user_id,
        dc_id,
        auth_keys,
    })
}

/// The key that the passcode makes with the folder's salt.
fn passcode_key(passcode: &[u8], salt: &[u8]) -> [u8; 256] {
    // Without a passcode, one round: there is nothing to slow down.
    let iterations = if passcode.is_empty() { 1 } else { 100_000 };
    let hash = tg_crypto::sha512(&[salt, passcode, salt]);
    let mut key = [0u8; 256];
    tg_crypto::pbkdf2_hmac_sha512(&hash, salt, iterations, &mut key);
    key
}

/// Data encrypted as Telegram Desktop encrypts its files: a message key
/// (the start of the SHA-1 of the padded plaintext), then AES-IGE with
/// a key and IV from MTProto 1.0's derivation; the plaintext starts with
/// its length.
fn decrypt(encrypted: &[u8], key: &[u8; 256]) -> Option<Vec<u8>> {
    if encrypted.len() < 32 || encrypted.len() % 16 != 0 {
        return None;
    }
    let msg_key: [u8; 16] = encrypted[..16].try_into().ok()?;
    let (aes_key, aes_iv) = message_v1::calc_key(&AuthKey::from_bytes(*key), &msg_key, Side::Server);
    let mut plain = encrypted[16..].to_vec();
    aes::ige_decrypt(&mut plain, &aes_key, &aes_iv);
    if !tg_crypto::constant_time_eq(&tg_crypto::sha1(&[&plain])[..16], &msg_key) {
        return None;
    }
    let length = u32::from_le_bytes(plain[..4].try_into().ok()?) as usize;
    if length < 4 || length > plain.len() || length + 16 <= plain.len() {
        return None;
    }
    plain.truncate(length);
    Some(plain.split_off(4))
}

/// Reads a file of the folder by its name, of the copies Telegram Desktop
/// keeps (`s`, then `1` and `0`) the first that is whole.
fn read_file(dir: &Path, name: &str) -> Result<Vec<u8>, Error> {
    let mut found = false;
    for suffix in ["s", "1", "0"] {
        let path: PathBuf = dir.join(format!("{name}{suffix}"));
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        found = true;
        if let Some(data) = unwrap_file(&bytes) {
            return Ok(data.to_vec());
        }
    }
    Err(if found {
        Error::Malformed("a file's checksum")
    } else {
        Error::Missing(name.to_owned())
    })
}

/// A file's data, inside its "TDF$" and version, checked by its MD5.
fn unwrap_file(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.len() < 8 + 16 || &bytes[..4] != b"TDF$" {
        return None;
    }
    let version = &bytes[4..8];
    let (data, md5) = bytes[8..].split_at(bytes.len() - 8 - 16);
    let length = i32::try_from(data.len()).ok()?.to_le_bytes();
    (tg_crypto::md5(&[data, &length, version, b"TDF$"]) == md5).then_some(data)
}

/// The name Telegram Desktop gives a file for a key: the start of the
/// key's MD5, as hex digits from the lowest.
fn file_part(name: &str) -> String {
    tg_crypto::md5(&[name.as_bytes()])[..8]
        .iter()
        .flat_map(|byte| [byte & 0xF, byte >> 4])
        .map(|digit| {
            char::from_digit(u32::from(digit), 16)
                .expect("a digit")
                .to_ascii_uppercase()
        })
        .collect()
}

/// Qt's `QDataStream`, big-endian, as far as these files need it.
struct Stream<'a> {
    bytes: &'a [u8],
}

impl<'a> Stream<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.bytes.len() < n {
            return Err(Error::Malformed("cut short"));
        }
        let (taken, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(taken)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }

    fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.u32()? as i32)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().expect("8 bytes")))
    }

    /// A count of what follows, which can't be more than what is left.
    fn count(&mut self) -> Result<usize, Error> {
        let count = usize::try_from(self.i32()?).map_err(|_| Error::Malformed("a count"))?;
        if count > self.bytes.len() {
            return Err(Error::Malformed("a count"));
        }
        Ok(count)
    }

    /// A `QByteArray`: its length, then its bytes; a null one is empty.
    fn bytes(&mut self) -> Result<&'a [u8], Error> {
        match self.u32()? {
            u32::MAX => Ok(&[]),
            length => self.take(length as usize),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_as_telegram_desktop_names_them() {
        // The folder every installation has.
        assert_eq!(file_part("data"), "D877F783D5D3EF8C");
        assert_eq!(file_part("data#2"), "A7FDF864FBC10B77");
    }

    #[test]
    fn a_file_whose_checksum_is_wrong_is_not_read() {
        let mut bytes = b"TDF$\x01\x00\x00\x00abc".to_vec();
        let length = 3i32.to_le_bytes();
        bytes.extend(tg_crypto::md5(&[b"abc", &length, &[1, 0, 0, 0], b"TDF$"]));
        assert_eq!(unwrap_file(&bytes), Some(&b"abc"[..]));
        bytes[9] ^= 1;
        assert_eq!(unwrap_file(&bytes), None);
        assert_eq!(unwrap_file(b"TDF"), None);
    }
}
