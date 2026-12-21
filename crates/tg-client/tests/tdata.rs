//! Accounts read from Telegram Desktop's tdata folders. The folders in
//! testdata were written by a script of their own, as Telegram Desktop
//! lays them out, with made-up keys.

use std::path::PathBuf;

use tg_client::tdata::{self, Error};

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata").join(name)
}

fn key(seed: usize) -> [u8; 256] {
    core::array::from_fn(|i| ((i * seed + seed) % 256) as u8)
}

fn check_accounts(desktop: &tdata::Desktop) {
    assert_eq!(desktop.accounts.len(), 2);
    assert_eq!(desktop.active, 0);
    let first = &desktop.accounts[0];
    assert_eq!((first.index, first.user_id, first.dc_id), (0, 777_000_123, 2));
    assert_eq!(first.auth_keys.keys().copied().collect::<Vec<_>>(), [2, 4]);
    assert_eq!(first.auth_keys[&2], key(3));
    assert_eq!(first.auth_keys[&4], key(5));
    // A 64-bit user id, in the newer layout; keys to destroy left out.
    let second = &desktop.accounts[1];
    assert_eq!((second.index, second.user_id, second.dc_id), (1, 5_000_000_001, 1));
    assert_eq!(second.auth_keys.keys().copied().collect::<Vec<_>>(), [1]);
    assert_eq!(second.auth_keys[&1], key(7));

    let session = second.session();
    assert_eq!(
        (session.dc_id, session.user_id, session.test_mode),
        (Some(1), Some(5_000_000_001), false)
    );
    assert_eq!(session.auth_keys[&1], key(7));
    // Debug output never shows a key.
    let shown = format!("{desktop:?}");
    assert!(shown.contains("5000000001") && !shown.contains(&format!("{:?}", &key(7)[..4])));
}

#[test]
fn the_accounts_of_a_folder_without_a_passcode_are_read() {
    check_accounts(&tdata::read(folder("tdata"), "").unwrap());
    assert!(matches!(
        tdata::read(folder("tdata"), "guess"),
        Err(Error::WrongPasscode)
    ));
}

#[test]
fn a_folder_with_a_passcode_needs_it() {
    check_accounts(&tdata::read(folder("tdata_passcode"), "secret").unwrap());
    assert!(matches!(
        tdata::read(folder("tdata_passcode"), ""),
        Err(Error::WrongPasscode)
    ));
}

#[test]
fn missing_and_damaged_files_are_told_apart() {
    let dir = std::env::temp_dir().join(format!("tg-tdata-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(matches!(tdata::read(&dir, ""), Err(Error::Missing(name)) if name == "key_data"));

    for entry in std::fs::read_dir(folder("tdata")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    // A damaged copy, and a whole one under another suffix: the whole one is read.
    let account = dir.join("D877F783D5D3EF8Cs");
    let whole = std::fs::read(&account).unwrap();
    let mut damaged = whole.clone();
    damaged[20] ^= 1;
    std::fs::write(&account, &damaged).unwrap();
    assert!(matches!(tdata::read(&dir, ""), Err(Error::Malformed(_))));
    std::fs::write(dir.join("D877F783D5D3EF8C1"), &whole).unwrap();
    check_accounts(&tdata::read(&dir, "").unwrap());

    std::fs::remove_file(dir.join("A7FDF864FBC10B77s")).unwrap();
    assert!(matches!(tdata::read(&dir, ""), Err(Error::Missing(name)) if name == "A7FDF864FBC10B77"));
    std::fs::remove_dir_all(&dir).unwrap();
}
