use crate::error::Result;
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// An advisory `flock` on a file or directory; released on drop.
#[derive(Debug)]
pub struct FileLock {
    _file: File,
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
                Ok(()) => return Ok(FileLock { _file: file }),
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
            Ok(()) => Ok(Some(FileLock { _file: file })),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// `None` when another holder has the lock.
    pub fn try_exclusive(path: &Path) -> Result<Option<FileLock>> {
        Self::try_file(open(path)?)
    }

    /// As [`FileLock::try_exclusive`], on a file or directory that another program may remove at any
    /// moment: a missing one is an error (`NotFound`), and nothing is made in its place.
    pub fn try_existing(path: &Path) -> Result<Option<FileLock>> {
        Self::try_file(File::open(path)?)
    }

    fn try_file(file: File) -> Result<Option<FileLock>> {
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(FileLock { _file: file })),
            Err(Errno::WOULDBLOCK) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
