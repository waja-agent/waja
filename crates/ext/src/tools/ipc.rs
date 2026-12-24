//! Bounded messages over a same-user Unix socket, and the lease of its folder. The owner of a
//! socket holds the lease as long as it runs, and removes the folder as it ends.
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};
use waja_util::{Error, FileLock, Result, posix::effective_uid};
fn err(s: &str) -> Error {
    Error::Runtime(s.into())
}
pub(crate) fn check(dir: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != effective_uid() || meta.mode() & 0o077 != 0 {
        return Err(err("Unsafe local socket directory"));
    }
    Ok(())
}
/// `None` for what is missing. An owner removes its files as it ends, so what
/// was there a moment ago may be gone at the next step.
pub(crate) fn found<T>(looked: Result<T>) -> Result<Option<T>> {
    match looked {
        Ok(v) => Ok(Some(v)),
        Err(Error::Io(e)) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
/// Whether a folder went, or came, between two steps: look again.
pub(crate) fn vanished(e: &Error) -> bool {
    matches!(e, Error::Io(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::AlreadyExists))
}
/// The lease of an owner that starts, in the folder it makes when there is none.
/// `None` when another owner has it.
pub(crate) async fn take(dir: &Path) -> Result<Option<FileLock>> {
    let lease = || {
        super::store::private(dir)?;
        check(dir)?;
        FileLock::try_existing(dir)
    };
    let begun = Instant::now();
    loop {
        let taken = lease();
        // Who looks at the owner, or deletes what is left of it, is done at
        // once. Only who keeps the lease is an owner, and nobody starts it twice.
        let again = match &taken {
            Ok(lease) => lease.is_none(),
            Err(e) => vanished(e),
        };
        if !again || begun.elapsed() > Duration::from_secs(1) {
            return taken;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
pub(crate) fn peer(stream: &UnixStream) -> Result<()> {
    if stream.peer_cred()?.uid() != effective_uid() {
        return Err(err("Local peer owner mismatch"));
    }
    Ok(())
}
const MAX_FRAME: usize = 4 * 1024 * 1024;
pub(crate) async fn send_frame(stream: &mut UnixStream, item: &impl serde::Serialize) -> Result<()> {
    let data = serde_json::to_vec(item)?;
    if data.len() > MAX_FRAME {
        return Err(err("Local frame too large"));
    }
    stream.write_u32(data.len() as u32).await?;
    stream.write_all(&data).await?;
    Ok(())
}
pub(crate) async fn receive<T: serde::de::DeserializeOwned>(stream: &mut UnixStream) -> Result<T> {
    let len = stream.read_u32().await? as usize;
    if len > MAX_FRAME {
        return Err(err("Local frame too large"));
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}
