//! Bounded messages over a same-user Unix socket.
use std::{fs, os::unix::fs::MetadataExt, path::Path};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};
use waja_util::{Error, Result, posix::effective_uid};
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
