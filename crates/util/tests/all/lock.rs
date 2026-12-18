use waja_util::{FileLock, TempDir};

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
