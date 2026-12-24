use crate::error::Result;
use crate::id::random_id;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

fn create_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

/// Replace `path` with `bytes`: temporary sibling, fsync, rename. The temporary file is private
/// (mode 0600) from its creation; an existing file passes its mode on to the new one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    create_parent(path)?;
    replace(path, bytes)
}

/// As [`write_atomic`], in a folder that is there already: a missing one is an error (`NotFound`)
/// and is not made, as whoever removed it wants it gone.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", random_id(8)));
    let written = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
        file.write_all(bytes)?;
        if let Ok(old) = fs::metadata(path) {
            file.set_permissions(old.permissions())?;
        }
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

/// Append `line` plus `\n` in one `O_APPEND` write.
pub fn append_line(path: &Path, line: &str) -> Result<()> {
    create_parent(path)?;
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    let mut data = String::with_capacity(line.len() + 1);
    data.push_str(line);
    data.push('\n');
    append_to(&file, data.as_bytes(), &mut &file)
}

/// Writes `data` to `out`, the writer of `file`. When the write fails, `file` is cut back to the
/// length it had before, so that no piece of the line stays for the next one to be glued to; the
/// error is the write's.
fn append_to(file: &File, data: &[u8], out: &mut impl Write) -> Result<()> {
    let before = file.metadata()?.len();
    if let Err(error) = out.write_all(data) {
        let _ = file.set_len(before);
        return Err(error.into());
    }
    Ok(())
}

/// File contents, or `None` when the file does not exist.
pub fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Make the file readable and writable by its owner only (mode 0600).
pub fn set_private(path: &Path) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

/// Make the new directory `path`, readable by its owner only (mode 0700), its parents as needed.
/// A `path` that exists already is an error.
pub fn create_private_dir(path: &Path) -> Result<()> {
    create_parent(path)?;
    fs::DirBuilder::new().mode(0o700).create(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?; // whatever the umask took away
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    /// Passes `left` bytes on to the file, then fails as a full disk does.
    struct Full<'a> {
        file: &'a File,
        left: usize,
    }

    impl Write for Full<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.left == 0 {
                return Err(io::Error::from(io::ErrorKind::StorageFull));
            }
            let n = self.file.write(&buf[..buf.len().min(self.left)])?;
            self.left -= n;
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_append_leaves_the_file_as_it_was() {
        let dir = crate::temp::TempDir::new("waja-fs").unwrap();
        let path = dir.path().join("log.jsonl");
        append_line(&path, "first").unwrap();
        let file = OpenOptions::new().append(true).open(&path).unwrap();
        let failed = append_to(&file, b"second\n", &mut Full { file: &file, left: 3 });
        match failed {
            Err(crate::Error::Io(error)) => assert_eq!(error.kind(), io::ErrorKind::StorageFull),
            other => panic!("expected the error of the write, got {other:?}"),
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\n");
        append_line(&path, "third").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\nthird\n");
    }
}
