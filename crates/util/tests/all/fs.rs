use waja_util::TempDir;
use waja_util::fs::{append_line, read_optional, write_atomic};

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
