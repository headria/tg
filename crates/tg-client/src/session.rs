//! What a client keeps between runs.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::net::IpAddr;
use std::path::Path;

use crate::peers::{text, CachedPeer};
use crate::UpdateState;

/// The state that lets a client come back as the same session: which data
/// centre it lives on, and its authorization key there.
///
/// Whoever has this can act as the account, so treat a saved copy as a password.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SessionData {
    /// The data centre that holds the account, once known.
    pub dc_id: Option<i32>,
    /// Whether the keys are for the test servers.
    pub test_mode: bool,
    /// The authorization key for each data centre that has one.
    pub auth_keys: BTreeMap<i32, [u8; 256]>,
    /// The account that the session is signed in as, once it is.
    pub user_id: Option<i64>,
    /// Whether that account is a bot.
    pub bot: bool,
    /// Where the account's updates stood, to catch up from.
    pub updates: Option<UpdateState>,
    /// The peer cache: users, groups and channels with their access hashes.
    pub peers: Vec<CachedPeer>,
}

const HEADER: &str = "tg-session 1";

impl SessionData {
    /// Reads a session that [`save`](Self::save) wrote. A missing file is a new session.
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                Self::parse(&text).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a tg session file"))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Writes the session to a file that only its owner can read.
    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        use std::io::Write;

        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path)?;
        file.write_all(self.serialize().as_bytes())
    }

    /// The session as text: a header line, then one line per field.
    pub fn serialize(&self) -> String {
        let mut out = format!("{HEADER}\n");
        if let Some(dc_id) = self.dc_id {
            out.push_str(&format!("dc {dc_id}\n"));
        }
        out.push_str(&format!("test {}\n", self.test_mode as u8));
        if let Some(user_id) = self.user_id {
            out.push_str(&format!("user {user_id} {}\n", self.bot as u8));
        }
        if let Some(updates) = &self.updates {
            let UpdateState {
                pts, qts, date, seq, ..
            } = updates;
            out.push_str(&format!("updates {pts} {qts} {date} {seq}\n"));
            for (channel_id, pts) in &updates.channels {
                out.push_str(&format!("channel {channel_id} {pts}\n"));
            }
        }
        for peer in &self.peers {
            out.push_str(&text::write(peer));
            out.push('\n');
        }
        for (dc_id, key) in &self.auth_keys {
            out.push_str(&format!("key {dc_id} "));
            for byte in key {
                out.push_str(&format!("{byte:02x}"));
            }
            out.push('\n');
        }
        out
    }

    /// Reads what [`serialize`](Self::serialize) wrote.
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut out = Self::default();
        for line in lines {
            let mut parts = line.split(' ');
            match parts.next()? {
                "dc" => out.dc_id = Some(parts.next()?.parse().ok()?),
                "test" => out.test_mode = parts.next()? == "1",
                "user" => {
                    out.user_id = Some(parts.next()?.parse().ok()?);
                    out.bot = parts.next()? == "1";
                }
                "key" => {
                    let dc_id = parts.next()?.parse().ok()?;
                    let hex = parts.next()?;
                    if hex.len() != 512 || !hex.is_ascii() {
                        return None;
                    }
                    let mut key = [0u8; 256];
                    for (i, byte) in key.iter_mut().enumerate() {
                        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
                    }
                    out.auth_keys.insert(dc_id, key);
                }
                "updates" => {
                    let mut number = || parts.next()?.parse::<i32>().ok();
                    let (pts, qts, date, seq) = (number()?, number()?, number()?, number()?);
                    let channels = out.updates.take().map(|state| state.channels).unwrap_or_default();
                    out.updates = Some(UpdateState {
                        pts,
                        qts,
                        date,
                        seq,
                        channels,
                    });
                }
                "channel" => {
                    let channel_id = parts.next()?.parse().ok()?;
                    let pts = parts.next()?.parse().ok()?;
                    // Before or after the `updates` line.
                    out.updates
                        .get_or_insert_with(UpdateState::default)
                        .channels
                        .insert(channel_id, pts);
                }
                "peer" => out
                    .peers
                    .push(text::read(parts.collect::<Vec<_>>().join(" ").as_str())?),
                "" => {}
                // A newer version may add fields.
                _ => {}
            }
        }
        Some(out)
    }
}

/// The parts of a session string after its data centre: the API id, then
/// a test flag, the key, a 64-bit user id and a bot flag.
const STRING_SIZE: usize = 1 + 4 + 1 + 256 + 8 + 1;
/// Older session strings: no API id, and a 32-bit or 64-bit user id.
const OLD_STRING_SIZE: usize = 1 + 1 + 256 + 4 + 1;
const OLD_STRING_SIZE_64: usize = 1 + 1 + 256 + 8 + 1;

impl SessionData {
    /// The session as a session string, the format that Pyrogram and
    /// Kurigram use: the home data centre, `api_id`, the key there, and the
    /// account. Peers and the update state are left out. `None` before the
    /// session has signed in.
    ///
    /// Whoever has the string can act as the account.
    pub fn to_session_string(&self, api_id: i32) -> Option<String> {
        let dc_id = self.dc_id?;
        let key = self.auth_keys.get(&dc_id)?;
        let user_id = self.user_id?;
        let mut out = Vec::with_capacity(STRING_SIZE);
        out.push(u8::try_from(dc_id).ok()?);
        out.extend(api_id.to_be_bytes());
        out.push(self.test_mode as u8);
        out.extend(key);
        out.extend(user_id.to_be_bytes());
        out.push(self.bot as u8);
        Some(crate::file_id::base64_encode(&out))
    }

    /// Reads a session string, as [`to_session_string`](Self::to_session_string)
    /// or Pyrogram and Kurigram write it, with the API id it names (older
    /// strings name none).
    pub fn from_session_string(text: &str) -> Option<(Self, Option<i32>)> {
        let bytes = crate::file_id::base64_decode(text.trim())?;
        let flag = |byte: u8| match byte {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let (dc_id, api_id, rest) = match bytes.len() {
            STRING_SIZE => (
                bytes[0],
                Some(i32::from_be_bytes(bytes[1..5].try_into().ok()?)),
                &bytes[5..],
            ),
            OLD_STRING_SIZE | OLD_STRING_SIZE_64 => (bytes[0], None, &bytes[1..]),
            _ => return None,
        };
        let test_mode = flag(rest[0])?;
        let key: [u8; 256] = rest[1..257].try_into().ok()?;
        let user = &rest[257..rest.len() - 1];
        let user_id = match user.len() {
            4 => i64::from(u32::from_be_bytes(user.try_into().ok()?)),
            _ => i64::from_be_bytes(user.try_into().ok()?),
        };
        let mut session = Self {
            dc_id: Some(i32::from(dc_id)),
            test_mode,
            user_id: Some(user_id),
            bot: flag(rest[rest.len() - 1])?,
            ..Self::default()
        };
        session.auth_keys.insert(i32::from(dc_id), key);
        Some((session, api_id))
    }
}

/// The key of a Telethon or GramJS string, and where it was used.
fn key_session(dc_id: u8, ip: IpAddr, key: &[u8]) -> Option<SessionData> {
    let dc_id = i32::from(dc_id);
    let key: [u8; 256] = key.try_into().ok()?;
    // Those strings don't say; the address does.
    let listed = |test| {
        [false, true]
            .into_iter()
            .any(|ipv6| crate::dc::tcp_address(dc_id, test, ipv6).is_some_and(|address| address.ip() == ip))
    };
    let test_mode = listed(true) && !listed(false);
    let mut session = SessionData {
        dc_id: Some(dc_id),
        test_mode,
        ..SessionData::default()
    };
    session.auth_keys.insert(dc_id, key);
    Some(session)
}

/// A GramJS string's data centre, address and key: the address is
/// written out, after its length.
fn gramjs_parts(bytes: &[u8]) -> Option<(u8, IpAddr, &[u8])> {
    let length = usize::from(u16::from_be_bytes(bytes.get(1..3)?.try_into().ok()?));
    let address = std::str::from_utf8(bytes.get(3..3 + length)?).ok()?;
    if bytes.len() != 3 + length + 2 + 256 {
        return None;
    }
    Some((bytes[0], address.parse().ok()?, &bytes[3 + length + 2..]))
}

/// Base64 with the standard alphabet, or the URL-safe one, and padding.
fn padded_base64(bytes: &[u8], url_safe: bool) -> String {
    let mut text = crate::file_id::base64_encode(bytes);
    if !url_safe {
        text = text.replace('-', "+").replace('_', "/");
    }
    while text.len() % 4 != 0 {
        text.push('=');
    }
    text
}

impl SessionData {
    /// The home data centre and its address, for strings that hold one.
    fn home_address(&self) -> Option<(i32, &[u8; 256], std::net::SocketAddr)> {
        let dc_id = self.dc_id?;
        let key = self.auth_keys.get(&dc_id)?;
        Some((dc_id, key, crate::dc::tcp_address(dc_id, self.test_mode, false)?))
    }

    /// Reads a string session of Telethon (`StringSession.save()`): the
    /// home data centre, its address and the key there. The account isn't
    /// in it; the client finds it once connected.
    pub fn from_telethon_string(text: &str) -> Option<Self> {
        let bytes = crate::file_id::base64_decode(text.trim().strip_prefix('1')?)?;
        // As long as a GramJS string with an address of 14 characters.
        if gramjs_parts(&bytes).is_some() {
            return None;
        }
        let ip = match bytes.len() {
            263 => IpAddr::V4(<[u8; 4]>::try_from(&bytes[1..5]).ok()?.into()),
            275 => IpAddr::V6(<[u8; 16]>::try_from(&bytes[1..17]).ok()?.into()),
            _ => return None,
        };
        key_session(bytes[0], ip, &bytes[bytes.len() - 256..])
    }

    /// The session as Telethon's `StringSession` writes one, which
    /// Telethon can sign in with. `None` without a key at home.
    ///
    /// Whoever has the string can act as the account.
    pub fn to_telethon_string(&self) -> Option<String> {
        let (dc_id, key, address) = self.home_address()?;
        let mut out = vec![u8::try_from(dc_id).ok()?];
        match address.ip() {
            IpAddr::V4(ip) => out.extend(ip.octets()),
            IpAddr::V6(ip) => out.extend(ip.octets()),
        }
        out.extend(address.port().to_be_bytes());
        out.extend(key);
        Some(format!("1{}", padded_base64(&out, true)))
    }

    /// Reads a string session of GramJS (`StringSession.save()`): the home
    /// data centre, its address and the key there.
    pub fn from_gramjs_string(text: &str) -> Option<Self> {
        let bytes = crate::file_id::base64_decode(text.trim().strip_prefix('1')?)?;
        let (dc_id, ip, key) = gramjs_parts(&bytes)?;
        key_session(dc_id, ip, key)
    }

    /// The session as GramJS's `StringSession` writes one.
    ///
    /// Whoever has the string can act as the account.
    pub fn to_gramjs_string(&self) -> Option<String> {
        let (dc_id, key, address) = self.home_address()?;
        let ip = address.ip().to_string();
        let mut out = vec![u8::try_from(dc_id).ok()?];
        out.extend(u16::try_from(ip.len()).ok()?.to_be_bytes());
        out.extend(ip.as_bytes());
        out.extend(address.port().to_be_bytes());
        out.extend(key);
        Some(format!("1{}", padded_base64(&out, false)))
    }

    /// Reads a session string of any kind this reads: Pyrogram's and
    /// Kurigram's, Telethon's or GramJS's. With the API id, for the kinds
    /// that name one.
    pub fn from_any_string(text: &str) -> Option<(Self, Option<i32>)> {
        Self::from_session_string(text)
            .or_else(|| Self::from_telethon_string(text).map(|session| (session, None)))
            .or_else(|| Self::from_gramjs_string(text).map(|session| (session, None)))
    }
}

impl fmt::Debug for SessionData {
    /// Shows which data centres have a key, and never a key.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionData")
            .field("dc_id", &self.dc_id)
            .field("test_mode", &self.test_mode)
            .field("auth_keys", &self.auth_keys.keys().collect::<Vec<_>>())
            .field("user_id", &self.user_id)
            .field("bot", &self.bot)
            .field("updates", &self.updates)
            .field("peers", &self.peers.len())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written by Python's `struct` and `base64`, as Pyrogram lays them out.
    const STRING: &str = "BAAAMDkAAAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0-P0BBQkNERUZHSElKS0xNTk9QUVJTVFVWV1hZWltcXV5fYGFiY2RlZmdoaWprbG1ub3BxcnN0dXZ3eHl6e3x9fn-AgYKDhIWGh4iJiouMjY6PkJGSk5SVlpeYmZqbnJ2en6ChoqOkpaanqKmqq6ytrq-wsbKztLW2t7i5uru8vb6_wMHCw8TFxsfIycrLzM3Oz9DR0tPU1dbX2Nna29zd3t_g4eLj5OXm5-jp6uvs7e7v8PHy8_T19vf4-fr7_P3-_wAAAAAAC9soAQ";
    const OLD_STRING: &str = "AgEAAQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyAhIiMkJSYnKCkqKywtLi8wMTIzNDU2Nzg5Ojs8PT4_QEFCQ0RFRkdISUpLTE1OT1BRUlNUVVZXWFlaW1xdXl9gYWJjZGVmZ2hpamtsbW5vcHFyc3R1dnd4eXp7fH1-f4CBgoOEhYaHiImKi4yNjo-QkZKTlJWWl5iZmpucnZ6foKGio6SlpqeoqaqrrK2ur7CxsrO0tba3uLm6u7y9vr_AwcLDxMXGx8jJysvMzc7P0NHS09TV1tfY2drb3N3e3-Dh4uPk5ebn6Onq6-zt7u_w8fLz9PX29_j5-vv8_f7_stBeAAA";
    const OLD_STRING_64: &str = "BQAAAQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyAhIiMkJSYnKCkqKywtLi8wMTIzNDU2Nzg5Ojs8PT4_QEFCQ0RFRkdISUpLTE1OT1BRUlNUVVZXWFlaW1xdXl9gYWJjZGVmZ2hpamtsbW5vcHFyc3R1dnd4eXp7fH1-f4CBgoOEhYaHiImKi4yNjo-QkZKTlJWWl5iZmpucnZ6foKGio6SlpqeoqaqrrK2ur7CxsrO0tba3uLm6u7y9vr_AwcLDxMXGx8jJysvMzc7P0NHS09TV1tfY2drb3N3e3-Dh4uPk5ebn6Onq6-zt7u_w8fLz9PX29_j5-vv8_f7_AAAAAWWgvAAB";

    /// Written by Python's `struct` and `base64`, as Telethon lays them out,
    /// over IPv4 and IPv6; and as GramJS does.
    const TELETHON: &str = "1ApWapzMBuwABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVpbXF1eX2BhYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ent8fX5_gIGCg4SFhoeIiYqLjI2Oj5CRkpOUlZaXmJmam5ydnp-goaKjpKWmp6ipqqusra6vsLGys7S1tre4ubq7vL2-v8DBwsPExcbHyMnKy8zNzs_Q0dLT1NXW19jZ2tvc3d7f4OHi4-Tl5ufo6err7O3u7_Dx8vP09fb3-Pn6-_z9_v8=";
    const TELETHON_V6: &str = "1ASABCyjyPfABAAAAAAAAAA4BuwABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVpbXF1eX2BhYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ent8fX5_gIGCg4SFhoeIiYqLjI2Oj5CRkpOUlZaXmJmam5ydnp-goaKjpKWmp6ipqqusra6vsLGys7S1tre4ubq7vL2-v8DBwsPExcbHyMnKy8zNzs_Q0dLT1NXW19jZ2tvc3d7f4OHi4-Tl5ufo6err7O3u7_Dx8vP09fb3-Pn6-_z9_v8=";
    const GRAMJS: &str = "1AgAOMTQ5LjE1NC4xNjcuNDABuwABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVpbXF1eX2BhYmNkZWZnaGlqa2xtbm9wcXJzdHV2d3h5ent8fX5/gIGCg4SFhoeIiYqLjI2Oj5CRkpOUlZaXmJmam5ydnp+goaKjpKWmp6ipqqusra6vsLGys7S1tre4ubq7vL2+v8DBwsPExcbHyMnKy8zNzs/Q0dLT1NXW19jZ2tvc3d7f4OHi4+Tl5ufo6err7O3u7/Dx8vP09fb3+Pn6+/z9/v8=";

    #[test]
    fn telethon_and_gramjs_strings_are_read_and_written() {
        let key: [u8; 256] = core::array::from_fn(|i| i as u8);
        let session = SessionData::from_telethon_string(TELETHON).unwrap();
        assert_eq!(
            (session.dc_id, session.test_mode, session.user_id),
            (Some(2), false, None)
        );
        assert_eq!(session.auth_keys.get(&2), Some(&key));
        assert_eq!(session.to_telethon_string().as_deref(), Some(TELETHON));

        // Test servers are known by their address.
        let session = SessionData::from_telethon_string(TELETHON_V6).unwrap();
        assert_eq!((session.dc_id, session.test_mode), (Some(1), true));
        assert_eq!(session.auth_keys.get(&1), Some(&key));

        let session = SessionData::from_gramjs_string(GRAMJS).unwrap();
        assert_eq!((session.dc_id, session.test_mode), (Some(2), true));
        assert_eq!(session.auth_keys.get(&2), Some(&key));
        assert_eq!(session.to_gramjs_string().as_deref(), Some(GRAMJS));

        // Each read by the reader of any kind, and not by the others'.
        for text in [TELETHON, TELETHON_V6, GRAMJS, STRING, OLD_STRING] {
            assert!(SessionData::from_any_string(text).is_some(), "{text}");
        }
        assert_eq!(SessionData::from_any_string(TELETHON).unwrap().0.dc_id, Some(2));
        assert_eq!(SessionData::from_any_string(STRING).unwrap().1, Some(12345));
        assert!(SessionData::from_gramjs_string(TELETHON).is_none());
        assert!(SessionData::from_telethon_string(GRAMJS).is_none());
        assert!(SessionData::from_telethon_string(STRING).is_none());
        assert!(SessionData::from_session_string(TELETHON).is_none());
        assert!(SessionData::from_any_string("1AAAA").is_none());
        // Nothing to write without a key at home.
        assert_eq!(SessionData::default().to_telethon_string(), None);
        assert_eq!(SessionData::default().to_gramjs_string(), None);
    }

    #[test]
    fn session_strings_are_read_and_written() {
        let key: [u8; 256] = core::array::from_fn(|i| i as u8);
        let (session, api_id) = SessionData::from_session_string(STRING).unwrap();
        assert_eq!(api_id, Some(12345));
        assert_eq!(
            (session.dc_id, session.test_mode, session.user_id, session.bot),
            (Some(4), false, Some(777_000), true)
        );
        assert_eq!(session.auth_keys.into_iter().collect::<Vec<_>>(), [(4, key)]);
        let (session, _) = SessionData::from_session_string(STRING).unwrap();
        assert_eq!(session.to_session_string(12345).as_deref(), Some(STRING));

        let (old, api_id) = SessionData::from_session_string(OLD_STRING).unwrap();
        assert_eq!(api_id, None);
        assert_eq!(
            (old.dc_id, old.test_mode, old.user_id, old.bot),
            (Some(2), true, Some(3_000_000_000), false)
        );
        assert_eq!(old.auth_keys[&2], key);
        let (old, api_id) = SessionData::from_session_string(OLD_STRING_64).unwrap();
        assert_eq!(api_id, None);
        assert_eq!(
            (old.dc_id, old.test_mode, old.user_id, old.bot),
            (Some(5), false, Some(6_000_000_000), true)
        );
        assert_eq!(old.auth_keys[&5], key);

        // Padded, or in the standard alphabet, all the same.
        let padded = format!("{STRING}==").replace('-', "+").replace('_', "/");
        assert_eq!(SessionData::from_session_string(&padded).unwrap().0, session);
        assert_eq!(
            SessionData::from_session_string(&format!(" {STRING}\n")).unwrap().0,
            session
        );
        assert!(SessionData::from_session_string(&STRING[..300]).is_none());
        assert!(SessionData::from_session_string("not a session!").is_none());
        // A flag that is neither 0 nor 1.
        let mut bytes = crate::file_id::base64_decode(STRING).unwrap();
        bytes[5] = 2;
        assert!(SessionData::from_session_string(&crate::file_id::base64_encode(&bytes)).is_none());

        // The test flag, and the key of the home data centre among others.
        let (mut old, _) = SessionData::from_session_string(OLD_STRING).unwrap();
        old.auth_keys.insert(1, [9; 256]);
        let (again, api_id) = SessionData::from_session_string(&old.to_session_string(7).unwrap()).unwrap();
        assert_eq!(api_id, Some(7));
        assert!(again.test_mode);
        assert_eq!(again.auth_keys.into_iter().collect::<Vec<_>>(), [(2, key)]);

        // Not signed in yet: no string.
        let mut partial = session.clone();
        partial.user_id = None;
        assert_eq!(partial.to_session_string(1), None);
        let mut partial = session.clone();
        partial.auth_keys.clear();
        assert_eq!(partial.to_session_string(1), None);
        let mut partial = session;
        partial.dc_id = None;
        assert_eq!(partial.to_session_string(1), None);
    }

    fn sample() -> SessionData {
        let mut session = SessionData {
            dc_id: Some(4),
            test_mode: true,
            user_id: Some(777_000),
            bot: true,
            updates: Some(UpdateState {
                pts: 100,
                qts: -2,
                date: 1_700_000_000,
                seq: 7,
                channels: [(5, 10), (1_000_000_000_000, 99)].into_iter().collect(),
            }),
            peers: vec![crate::peers::CachedPeer {
                id: crate::PeerId::Channel(9),
                kind: crate::PeerKind::Megagroup,
                access_hash: Some(-5),
                min: false,
                username: Some("group".into()),
                other_usernames: vec!["group2".into()],
                phone: None,
                name: "A group".into(),
            }],
            ..Default::default()
        };
        session.auth_keys.insert(2, core::array::from_fn(|i| i as u8));
        session.auth_keys.insert(4, [0xab; 256]);
        session
    }

    #[test]
    fn text_roundtrip() {
        let session = sample();
        assert_eq!(SessionData::parse(&session.serialize()), Some(session));
        assert_eq!(
            SessionData::parse(&SessionData::default().serialize()),
            Some(SessionData::default())
        );
    }

    #[test]
    fn bad_text_is_refused() {
        assert_eq!(SessionData::parse(""), None);
        assert_eq!(SessionData::parse("something else\n"), None);
        assert_eq!(SessionData::parse("tg-session 1\nkey 2 abcd\n"), None);
        assert_eq!(SessionData::parse("tg-session 1\ndc two\n"), None);
    }

    #[test]
    fn file_roundtrip() {
        let path = std::env::temp_dir().join(format!("tg-session-test-{}", std::process::id()));
        let session = sample();
        session.save(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(SessionData::load(&path).unwrap(), session);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(SessionData::load(&path).unwrap(), SessionData::default());
    }

    #[test]
    fn debug_hides_keys() {
        let text = format!("{:?}", sample());
        assert!(text.contains("auth_keys: [2, 4]"), "{text}");
        assert!(!text.contains("171"), "{text}");
    }
}
