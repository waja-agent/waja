use waja_util::{Error, FileLock, TempDir};

#[test]
fn second_exclusive_lock_is_refused_until_the_first_drops() {
    let dir = TempDir::new("waja-lock").unwrap();
    let p = dir.path().join("x").join("lock");
    let a = FileLock::try_exclusive(&p).unwrap();
    assert!(a.is_some());
    assert!(FileLock::try_exclusive(&p).unwrap().is_none());
    drop(a);
    assert!(FileLock::try_exclusive(&p).unwrap().is_some());
}

#[test]
fn a_directory_can_be_locked() {
    let dir = TempDir::new("waja-lock").unwrap();
    let a = FileLock::try_exclusive(dir.path()).unwrap();
    assert!(a.is_some());
    assert!(FileLock::try_exclusive(dir.path()).unwrap().is_none());
    drop(a);
    assert!(FileLock::exclusive(dir.path()).is_ok());
}

#[test]
fn an_existing_directory_is_locked_and_a_missing_one_is_not_made() {
    let dir = TempDir::new("waja-lock").unwrap();
    let a = FileLock::try_existing(dir.path()).unwrap();
    assert!(a.is_some());
    assert!(FileLock::try_existing(dir.path()).unwrap().is_none());
    drop(a);
    assert!(FileLock::try_existing(dir.path()).unwrap().is_some());
    let gone = dir.path().join("gone");
    let refused = FileLock::try_existing(&gone).unwrap_err();
    assert!(
        matches!(&refused, Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound),
        "{refused}"
    );
    assert!(!gone.exists());
}

fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_missing_lock_file_is_made_private_and_an_existing_one_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("waja-lock").unwrap();
    let new = dir.path().join("new.lock");
    let _held = FileLock::try_exclusive(&new).unwrap().expect("free");
    assert_eq!(mode(&new), 0o600);
    let _again = FileLock::exclusive(&dir.path().join("blocking.lock")).unwrap();
    assert_eq!(mode(&dir.path().join("blocking.lock")), 0o600);
    let old = dir.path().join("old.lock");
    std::fs::write(&old, "").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
    let _kept = FileLock::try_exclusive(&old).unwrap().expect("free");
    assert_eq!(mode(&old), 0o644);
}

#[test]
fn shared_locks_agree_and_an_exclusive_one_does_not_join_them() {
    let dir = TempDir::new("waja-lock").unwrap();
    let p = dir.path().join("x").join("lock");
    let a = FileLock::try_shared(&p).unwrap().expect("free");
    let b = FileLock::try_shared(&p)
        .unwrap()
        .expect("a shared lock joins a shared lock");
    assert!(FileLock::try_exclusive(&p).unwrap().is_none());
    drop(a);
    assert!(FileLock::try_exclusive(&p).unwrap().is_none());
    drop(b);
    let e = FileLock::try_exclusive(&p).unwrap().expect("free");
    assert!(
        FileLock::try_shared(&p).unwrap().is_none(),
        "an exclusive lock keeps a shared one out"
    );
    drop(e);
    assert!(FileLock::try_shared(&p).unwrap().is_some());
}
