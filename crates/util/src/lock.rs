use crate::error::Result;
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

/// An advisory `flock` on a file or directory; released on drop.
#[derive(Debug)]
pub struct FileLock {
    file: File,
}

/// Closing the file is not enough: a program that is being started has a copy of it until it begins, and
/// the lock would last as long.
impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = flock(&self.file, FlockOperation::Unlock);
    }
}

fn open(path: &Path) -> Result<File> {
    if path.is_dir() {
        return Ok(File::open(path)?);
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    Ok(OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600) // a new lock file is the owner's only; an existing one keeps its mode
        .open(path)?)
}

impl FileLock {
    /// Block until the exclusive lock is held.
    pub fn exclusive(path: &Path) -> Result<FileLock> {
        let file = open(path)?;
        loop {
            match flock(&file, FlockOperation::LockExclusive) {
                Ok(()) => return Ok(FileLock { file }),
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// A lock that other shared locks may join, to look at whether an exclusive one is held.
    /// `None` when another holder has the exclusive lock.
    pub fn try_shared(path: &Path) -> Result<Option<FileLock>> {
        let file = open(path)?;
        match flock(&file, FlockOperation::NonBlockingLockShared) {
            Ok(()) => Ok(Some(FileLock { file })),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// What the holder of the lock `path` has to say about itself; nobody else writes the file. It is
    /// there as long as it is not taken back, so it counts only while the lock is held.
    pub fn say(&self, word: &str) -> Result<()> {
        self.file.set_len(0)?;
        self.file.write_all_at(word.as_bytes(), 0)?;
        Ok(())
    }

    /// `None` when another holder has the lock.
    pub fn try_exclusive(path: &Path) -> Result<Option<FileLock>> {
        Self::try_file(open(path)?)
    }

    /// As [`FileLock::try_exclusive`], on a file or directory that another program may remove at any
    /// moment: a missing one is an error (`NotFound`), and nothing is made in its place. So is one
    /// that was removed before it was locked: its lock would keep nobody out.
    pub fn try_existing(path: &Path) -> Result<Option<FileLock>> {
        let lock = Self::try_file(File::open(path)?)?;
        if let Some(lock) = &lock {
            let (held, there) = (lock.file.metadata()?, std::fs::metadata(path)?);
            if (held.dev(), held.ino()) != (there.dev(), there.ino()) {
                return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
            }
        }
        Ok(lock)
    }

    /// Whether someone has the exclusive lock of an existing file or directory. Those who only look
    /// share the lock, so none of them takes another one for its holder.
    pub fn held(path: &Path) -> Result<bool> {
        let file = File::open(path)?;
        match flock(&file, FlockOperation::NonBlockingLockShared) {
            Ok(()) => {
                drop(FileLock { file });
                Ok(false)
            }
            Err(Errno::WOULDBLOCK) => Ok(true),
            Err(e) => Err(e.into()),
        }
    }

    fn try_file(file: File) -> Result<Option<FileLock>> {
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(FileLock { file })),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FileLock;
    use crate::TempDir;

    /// A program that is being started has a copy of every open file until it begins.
    #[test]
    fn a_lock_given_back_is_free_although_a_child_has_a_copy_of_its_file() {
        let dir = TempDir::new("waja-lock").unwrap();
        let lock = FileLock::try_exclusive(dir.path()).unwrap().expect("free");
        let _copy = lock.file.try_clone().unwrap();
        assert!(FileLock::try_exclusive(dir.path()).unwrap().is_none());
        drop(lock);
        assert!(FileLock::try_exclusive(dir.path()).unwrap().is_some());
    }
}
