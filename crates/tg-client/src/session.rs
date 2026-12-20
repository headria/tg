//! What a client keeps between runs.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;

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
                "" => {}
                // A newer version may add fields.
                _ => {}
            }
        }
        Some(out)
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
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SessionData {
        let mut session = SessionData {
            dc_id: Some(4),
            test_mode: true,
            user_id: Some(777_000),
            bot: true,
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
