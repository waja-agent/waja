//! How Waja runs git: in a folder it names, with the environment it names, and with nothing that a repository or
//! a setting adds.
use crate::{Error, Result};
use std::{ffi::OsStr, io::ErrorKind, path::Path, process::Stdio, time::Duration};
use tokio::process::Command;

/// How long one command may take.
pub(crate) const LIMIT: Duration = Duration::from_secs(90);

/// Git in this folder with this environment. It asks for no password, fetches nothing by itself and runs no hook.
pub(crate) fn command<K, V>(cwd: &Path, env: impl IntoIterator<Item = (K, V)>) -> Command
where
    K: AsRef<OsStr>,
    V: AsRef<OsStr>,
{
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env_clear()
        .envs(env)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "core.fsmonitor=false"])
        .args(["-c", "submodule.recurse=false"])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

/// Whether what git told means that it is not there: a Mac without the tools of Apple has a program of this name
/// that only offers to install them.
pub(crate) fn stands_in(stderr: &str) -> bool {
    stderr.contains("xcode-select") || stderr.contains("xcrun: error")
}

pub(crate) fn missing() -> Error {
    let how = if cfg!(target_os = "macos") {
        "with xcode-select --install"
    } else {
        "with the package manager of this computer"
    };
    Error::Runtime(format!("This needs git, which is not here. Install it {how}"))
}

/// Why git did not start.
pub(crate) fn not_started(error: std::io::Error) -> Error {
    match error.kind() {
        ErrorKind::NotFound => missing(),
        _ => error.into(),
    }
}

/// What the work gives, unless it takes longer than a command may.
pub(crate) async fn in_time<T>(work: impl Future<Output = T>, late: &str) -> Result<T> {
    let done = tokio::time::timeout(LIMIT, work).await;
    done.map_err(|_| Error::Runtime(late.to_owned()))
}
