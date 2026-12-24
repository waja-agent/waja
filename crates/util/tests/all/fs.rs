use std::os::unix::fs::PermissionsExt;
use waja_util::TempDir;
use waja_util::fs::{append_line, create_private_dir, read_optional, replace, set_private, write_atomic};

fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn replace_writes_as_write_atomic_but_makes_no_folder() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("f.txt");
    replace(&path, b"a").unwrap();
    replace(&path, b"bb").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"bb");
    assert_eq!(mode(&path), 0o600);
    let gone = dir.path().join("gone");
    assert!(replace(&gone.join("f.txt"), b"a").is_err());
    assert!(!gone.exists());
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no temporary file is left"
    );
}

#[test]
fn write_atomic_replaces_the_whole_file() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("sub").join("f.txt");
    write_atomic(&path, b"a").unwrap();
    write_atomic(&path, b"bb").unwrap();
    assert_eq!(read_optional(&path).unwrap(), Some("bb".to_string()));
    let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
    assert_eq!(entries.len(), 1);
}

#[test]
fn append_line_adds_one_line_each_time() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("a").join("log");
    append_line(&path, "x").unwrap();
    append_line(&path, "y").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "x\ny\n");
}

#[test]
fn read_optional_is_none_for_a_missing_file() {
    let dir = TempDir::new("waja-fs").unwrap();
    assert_eq!(read_optional(&dir.path().join("nope")).unwrap(), None);
}

#[test]
fn a_new_file_is_private() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("secret");
    write_atomic(&path, b"k").unwrap();
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn a_rewritten_file_keeps_its_mode() {
    let dir = TempDir::new("waja-fs").unwrap();
    for wanted in [0o644, 0o600] {
        let path = dir.path().join(format!("f{wanted:o}"));
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(wanted)).unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(mode(&path), wanted);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        2,
        "no temporary file is left"
    );
}

#[test]
fn set_private_makes_the_file_readable_by_its_owner_only() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("f");
    std::fs::write(&path, "x").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    set_private(&path).unwrap();
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn append_line_creates_a_private_file_and_keeps_the_mode_of_an_existing_one() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("log");
    append_line(&path, "x").unwrap();
    assert_eq!(mode(&path), 0o600);
    let old = dir.path().join("old");
    std::fs::write(&old, "a\n").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
    append_line(&old, "b").unwrap();
    assert_eq!(mode(&old), 0o644);
}

#[test]
fn create_private_dir_makes_a_new_folder_for_its_owner_only() {
    let dir = TempDir::new("waja-fs").unwrap();
    let path = dir.path().join("parent").join("new");
    create_private_dir(&path).unwrap();
    assert!(path.is_dir());
    assert_eq!(mode(&path), 0o700);
    assert!(create_private_dir(&path).is_err(), "an existing folder is refused");
}
