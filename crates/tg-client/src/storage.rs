//! Where a session is kept between runs.
//!
//! [`Client::connect_with`](crate::Client::connect_with) loads the session
//! from a [`Storage`] and keeps it there: every few seconds, when something
//! changed (a new key, a sign-in, peers, the update state), and when
//! [`Client::save`](crate::Client::save) is called.
//!
//! ```no_run
//! # async fn example() -> Result<(), tg_client::Error> {
//! use std::sync::Arc;
//! use tg_client::storage::FileStorage;
//! use tg_client::{Client, Config};
//!
//! let storage = Arc::new(FileStorage::new("my.session"));
//! let client = Client::connect_with(Config::new(12345, "api hash"), storage).await?;
//! // ...
//! client.save().await?;
//! # Ok(())
//! # }
//! ```
//!
//! [`FileStorage`] writes one text file; `SqliteStorage` (with the
//! `sqlite` feature) keeps a database, and writes only the peers that
//! changed, which suits accounts that know many. Whoever has either can act
//! as the account: both are created readable by their owner alone.

use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::SessionData;

/// Somewhere to keep a session. Calls may block; the client makes them
/// away from its async tasks.
pub trait Storage: Send + Sync {
    /// The session as it was last saved, or an empty one the first time.
    fn load(&self) -> io::Result<SessionData>;
    fn save(&self, session: &SessionData) -> io::Result<()>;
}

/// A session in a text file. See [`SessionData::save`].
#[derive(Debug, Clone)]
pub struct FileStorage {
    path: PathBuf,
}

impl FileStorage {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl Storage for FileStorage {
    fn load(&self) -> io::Result<SessionData> {
        SessionData::load(&self.path)
    }

    fn save(&self, session: &SessionData) -> io::Result<()> {
        // Write beside it, then move over it: a crash leaves one whole file.
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(".new");
        let temporary = PathBuf::from(temporary);
        session.save(&temporary)?;
        std::fs::rename(&temporary, &self.path)
    }
}

/// A session kept in memory only, gone when the program ends. For tests,
/// and to keep sessions somewhere of your own by reading [`get`](Self::get).
#[derive(Debug, Default)]
pub struct MemoryStorage {
    session: Mutex<SessionData>,
    saves: Mutex<usize>,
}

impl MemoryStorage {
    pub fn new(session: SessionData) -> Self {
        Self {
            session: Mutex::new(session),
            saves: Mutex::new(0),
        }
    }

    /// The session as last saved.
    pub fn get(&self) -> SessionData {
        self.session.lock().unwrap().clone()
    }

    /// How many times it was saved.
    pub fn saves(&self) -> usize {
        *self.saves.lock().unwrap()
    }
}

impl Storage for MemoryStorage {
    fn load(&self) -> io::Result<SessionData> {
        Ok(self.get())
    }

    fn save(&self, session: &SessionData) -> io::Result<()> {
        *self.session.lock().unwrap() = session.clone();
        *self.saves.lock().unwrap() += 1;
        Ok(())
    }
}

#[cfg(feature = "sqlite")]
pub use sqlite::SqliteStorage;

#[cfg(feature = "sqlite")]
mod sqlite {
    use std::collections::HashMap;
    use std::io;
    use std::path::Path;
    use std::sync::Mutex;

    use rusqlite::{params, Connection, OptionalExtension};

    use super::Storage;
    use crate::peers::{CachedPeer, PeerId, PeerKind};
    use crate::{SessionData, UpdateState};

    const VERSION: i64 = 1;

    /// A session in an SQLite database: one row per key, per channel's
    /// update state and per peer, so that a save writes only what changed.
    pub struct SqliteStorage {
        connection: Mutex<Connection>,
        /// The peers as the database has them, to write only the changes.
        saved: Mutex<Option<HashMap<i64, CachedPeer>>>,
    }

    impl std::fmt::Debug for SqliteStorage {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("SqliteStorage").finish_non_exhaustive()
        }
    }

    fn error(error: rusqlite::Error) -> io::Error {
        io::Error::other(error)
    }

    fn kind_letter(kind: PeerKind) -> &'static str {
        match kind {
            PeerKind::User => "u",
            PeerKind::Bot => "b",
            PeerKind::Group => "g",
            PeerKind::Broadcast => "c",
            PeerKind::Megagroup => "s",
        }
    }

    fn kind_of(letter: &str) -> Option<PeerKind> {
        Some(match letter {
            "u" => PeerKind::User,
            "b" => PeerKind::Bot,
            "g" => PeerKind::Group,
            "c" => PeerKind::Broadcast,
            "s" => PeerKind::Megagroup,
            _ => return None,
        })
    }

    impl SqliteStorage {
        /// Opens the database, creating it, readable by its owner alone,
        /// when there is none.
        pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
            let path = path.as_ref();
            let new = !path.exists();
            let connection = Connection::open(path).map_err(error)?;
            #[cfg(unix)]
            if new {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            }
            Self::with_connection(connection)
        }

        /// A database in memory, for tests.
        pub fn in_memory() -> io::Result<Self> {
            Self::with_connection(Connection::open_in_memory().map_err(error)?)
        }

        fn with_connection(connection: Connection) -> io::Result<Self> {
            connection
                .execute_batch(
                    "PRAGMA journal_mode = WAL;
                     CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL);
                     CREATE TABLE IF NOT EXISTS auth_keys (dc_id INTEGER PRIMARY KEY, key BLOB NOT NULL);
                     CREATE TABLE IF NOT EXISTS channel_pts (channel_id INTEGER PRIMARY KEY, pts INTEGER NOT NULL);
                     CREATE TABLE IF NOT EXISTS peers (
                         id INTEGER PRIMARY KEY,
                         kind TEXT NOT NULL,
                         access_hash INTEGER,
                         min INTEGER NOT NULL,
                         username TEXT,
                         other_usernames TEXT NOT NULL,
                         phone TEXT,
                         name TEXT NOT NULL
                     );
                     CREATE INDEX IF NOT EXISTS peers_by_username ON peers (username);
                     CREATE INDEX IF NOT EXISTS peers_by_phone ON peers (phone);",
                )
                .map_err(error)?;
            let version: Option<i64> = connection
                .query_row("SELECT value FROM meta WHERE key = 'version'", [], |row| row.get(0))
                .optional()
                .map_err(error)?;
            match version {
                None => {
                    connection
                        .execute("INSERT INTO meta VALUES ('version', ?1)", [VERSION])
                        .map_err(error)?;
                }
                Some(VERSION) => {}
                Some(other) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("a session database of version {other}, newer than this library"),
                    ))
                }
            }
            Ok(Self {
                connection: Mutex::new(connection),
                saved: Mutex::new(None),
            })
        }

        fn read(connection: &Connection) -> rusqlite::Result<(SessionData, HashMap<i64, CachedPeer>)> {
            let mut session = SessionData::default();
            let meta: HashMap<String, i64> = connection
                .prepare("SELECT key, value FROM meta")?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_, _>>()?;
            session.dc_id = meta.get("dc_id").map(|&id| id as i32);
            session.test_mode = meta.get("test_mode") == Some(&1);
            session.user_id = meta.get("user_id").copied();
            session.bot = meta.get("bot") == Some(&1);
            if let (Some(&pts), Some(&qts), Some(&date), Some(&seq)) =
                (meta.get("pts"), meta.get("qts"), meta.get("date"), meta.get("seq"))
            {
                session.updates = Some(UpdateState {
                    pts: pts as i32,
                    qts: qts as i32,
                    date: date as i32,
                    seq: seq as i32,
                    channels: Default::default(),
                });
            }
            let mut keys = connection.prepare("SELECT dc_id, key FROM auth_keys")?;
            for row in keys.query_map([], |row| Ok((row.get::<_, i32>(0)?, row.get::<_, Vec<u8>>(1)?)))? {
                let (dc_id, key) = row?;
                if let Ok(key) = <[u8; 256]>::try_from(key) {
                    session.auth_keys.insert(dc_id, key);
                }
            }
            let mut channels = connection.prepare("SELECT channel_id, pts FROM channel_pts")?;
            for row in channels.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i32>(1)?)))? {
                let (channel_id, pts) = row?;
                session
                    .updates
                    .get_or_insert_with(UpdateState::default)
                    .channels
                    .insert(channel_id, pts);
            }
            let mut peers = HashMap::new();
            let mut rows = connection
                .prepare("SELECT id, kind, access_hash, min, username, other_usernames, phone, name FROM peers")?;
            let rows = rows.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, bool>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })?;
            for row in rows {
                let (id, kind, access_hash, min, username, others, phone, name) = row?;
                // Rows that this version can't read are left alone.
                let (Some(peer_id), Some(kind)) = (PeerId::from_bot_api_id(id), kind_of(&kind)) else {
                    continue;
                };
                let other_usernames = others.split(',').filter(|n| !n.is_empty()).map(str::to_owned).collect();
                peers.insert(
                    id,
                    CachedPeer {
                        id: peer_id,
                        kind,
                        access_hash,
                        min,
                        username,
                        other_usernames,
                        phone,
                        name,
                    },
                );
            }
            session.peers = peers.values().cloned().collect();
            session.peers.sort_by_key(|peer| peer.id.bot_api_id());
            Ok((session, peers))
        }

        fn write(
            connection: &mut Connection,
            session: &SessionData,
            saved: &HashMap<i64, CachedPeer>,
        ) -> rusqlite::Result<HashMap<i64, CachedPeer>> {
            let transaction = connection.transaction()?;
            {
                let mut set = transaction.prepare_cached("INSERT OR REPLACE INTO meta VALUES (?1, ?2)")?;
                let mut unset = transaction.prepare_cached("DELETE FROM meta WHERE key = ?1")?;
                let updates = session.updates.as_ref();
                let fields: [(&str, Option<i64>); 8] = [
                    ("dc_id", session.dc_id.map(i64::from)),
                    ("test_mode", Some(session.test_mode as i64)),
                    ("user_id", session.user_id),
                    ("bot", Some(session.bot as i64)),
                    ("pts", updates.map(|u| u.pts.into())),
                    ("qts", updates.map(|u| u.qts.into())),
                    ("date", updates.map(|u| u.date.into())),
                    ("seq", updates.map(|u| u.seq.into())),
                ];
                for (key, value) in fields {
                    match value {
                        Some(value) => set.execute(params![key, value])?,
                        None => unset.execute([key])?,
                    };
                }
                transaction.execute("DELETE FROM auth_keys", [])?;
                let mut key = transaction.prepare_cached("INSERT INTO auth_keys VALUES (?1, ?2)")?;
                for (dc_id, bytes) in &session.auth_keys {
                    key.execute(params![dc_id, &bytes[..]])?;
                }
                transaction.execute("DELETE FROM channel_pts", [])?;
                let mut channel = transaction.prepare_cached("INSERT INTO channel_pts VALUES (?1, ?2)")?;
                for (channel_id, pts) in session.updates.iter().flat_map(|u| &u.channels) {
                    channel.execute(params![channel_id, pts])?;
                }
            }
            let now: HashMap<i64, CachedPeer> = session
                .peers
                .iter()
                .map(|peer| (peer.id.bot_api_id(), peer.clone()))
                .collect();
            {
                let mut upsert = transaction
                    .prepare_cached("INSERT OR REPLACE INTO peers VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
                for (id, peer) in &now {
                    if saved.get(id) == Some(peer) {
                        continue;
                    }
                    upsert.execute(params![
                        id,
                        kind_letter(peer.kind),
                        peer.access_hash,
                        peer.min,
                        peer.username,
                        peer.other_usernames.join(","),
                        peer.phone,
                        peer.name,
                    ])?;
                }
                let mut delete = transaction.prepare_cached("DELETE FROM peers WHERE id = ?1")?;
                for id in saved.keys().filter(|id| !now.contains_key(id)) {
                    delete.execute([id])?;
                }
            }
            transaction.commit()?;
            Ok(now)
        }
    }

    impl Storage for SqliteStorage {
        fn load(&self) -> io::Result<SessionData> {
            let connection = self.connection.lock().unwrap();
            let (session, peers) = Self::read(&connection).map_err(error)?;
            *self.saved.lock().unwrap() = Some(peers);
            Ok(session)
        }

        fn save(&self, session: &SessionData) -> io::Result<()> {
            let mut connection = self.connection.lock().unwrap();
            let mut saved = self.saved.lock().unwrap();
            if saved.is_none() {
                *saved = Some(Self::read(&connection).map_err(error)?.1);
            }
            let now = Self::write(&mut connection, session, saved.as_ref().unwrap()).map_err(error)?;
            *saved = Some(now);
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_newer_database_is_refused() {
            let storage = SqliteStorage::in_memory().unwrap();
            let connection = storage.connection.lock().unwrap();
            connection
                .execute("UPDATE meta SET value = 99 WHERE key = 'version'", [])
                .unwrap();
            drop(connection);
            let SqliteStorage { connection, .. } = storage;
            let connection = connection.into_inner().unwrap();
            let error = SqliteStorage::with_connection(connection).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::peers::{CachedPeer, PeerId, PeerKind};
    use crate::UpdateState;

    pub(crate) fn sample() -> SessionData {
        let mut session = SessionData {
            dc_id: Some(4),
            test_mode: true,
            user_id: Some(777_000),
            bot: false,
            updates: Some(UpdateState {
                pts: 100,
                qts: -2,
                date: 1_700_000_000,
                seq: 7,
                channels: [(5, 10), (1_000_000_000_000, 99)].into_iter().collect(),
            }),
            peers: vec![
                CachedPeer {
                    id: PeerId::User(5),
                    kind: PeerKind::User,
                    access_hash: Some(-5),
                    min: false,
                    username: Some("ada".into()),
                    other_usernames: vec!["ada2".into(), "ada3".into()],
                    phone: Some("441234".into()),
                    name: "Ada, Countess".into(),
                },
                CachedPeer {
                    id: PeerId::Chat(6),
                    kind: PeerKind::Group,
                    access_hash: None,
                    min: false,
                    username: None,
                    other_usernames: Vec::new(),
                    phone: None,
                    name: "Friends".into(),
                },
                CachedPeer {
                    id: PeerId::Channel(7),
                    kind: PeerKind::Broadcast,
                    access_hash: Some(9),
                    min: true,
                    username: Some("news".into()),
                    other_usernames: Vec::new(),
                    phone: None,
                    name: "News".into(),
                },
            ],
            ..Default::default()
        };
        session.auth_keys.insert(2, core::array::from_fn(|i| i as u8));
        session.auth_keys.insert(4, [0xab; 256]);
        session
    }

    #[cfg(feature = "sqlite")]
    fn sorted(mut session: SessionData) -> SessionData {
        session.peers.sort_by_key(|peer| peer.id.bot_api_id());
        session
    }

    #[test]
    fn files_are_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("tg-storage-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let storage = FileStorage::new(dir.join("a.session"));
        assert_eq!(storage.load().unwrap(), SessionData::default());
        storage.save(&sample()).unwrap();
        assert_eq!(storage.load().unwrap(), sample());
        assert!(!dir.join("a.session.new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn sqlite_keeps_everything_and_writes_only_changes() {
        let dir = std::env::temp_dir().join(format!("tg-sqlite-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.db");
        let storage = SqliteStorage::open(&path).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(storage.load().unwrap(), SessionData::default());
        storage.save(&sample()).unwrap();
        assert_eq!(storage.load().unwrap(), sorted(sample()));

        // A peer changes, one goes, one comes, and the update state goes.
        let mut next = sample();
        next.peers[0].name = "Ada".into();
        next.peers.remove(1);
        next.peers.push(CachedPeer {
            id: PeerId::User(8),
            kind: PeerKind::Bot,
            access_hash: Some(1),
            min: false,
            username: None,
            other_usernames: Vec::new(),
            phone: None,
            name: "A bot".into(),
        });
        next.updates = None;
        next.auth_keys.remove(&2);
        storage.save(&next).unwrap();
        drop(storage);
        let reopened = SqliteStorage::open(&path).unwrap();
        assert_eq!(reopened.load().unwrap(), sorted(next.clone()));
        // Saving again before loading reads what is there first.
        let fresh = SqliteStorage::open(&path).unwrap();
        fresh.save(&SessionData::default()).unwrap();
        assert_eq!(fresh.load().unwrap(), SessionData::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
