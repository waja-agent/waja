//! Where `waja` is, and where the programs of the user are. An app that was not started in a terminal
//! does not know the second: the login shell of the user is asked for its `PATH`, and for the folders in which
//! the user keeps the settings of Claude Code and Codex, if these are others than the usual ones.

use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::process::{start, stream};

/// The `PATH` when the shell of the user gives none.
pub const USUAL: &str = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// The `waja` that belongs to the app whose program is `app`: it lies in the same bundle. While the
/// app is made there is no bundle, and it is the one that was built last in the same repository.
pub fn waja(app: &Path) -> PathBuf {
    let up = |count: usize| app.ancestors().nth(count).unwrap_or(Path::new(""));
    let bundled = up(2).join("Helpers/waja");
    let built = up(4).join("target/debug/waja");
    if cfg!(debug_assertions) && !bundled.is_file() && built.is_file() {
        built
    } else {
        bundled
    }
}

/// The `waja` that the app runs. Who makes the app can name another one in `WAJA_PROGRAM`; a build for
/// others does not take it.
pub fn program(app: &Path, named: Option<PathBuf>) -> PathBuf {
    named.filter(|_| cfg!(debug_assertions)).unwrap_or_else(|| waja(app))
}

/// What a program of the app gets of the environment, beside `PATH`. The rest may hold secrets.
const NAMES: [&str; 7] = ["HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "WAJA_HOME"];
/// The language of programs when the app has none, as when it was started from Finder. Without one they
/// know no letters but the English ones. Every Mac has the first; a Linux may have none but the second.
const LANGUAGE: &str = if cfg!(target_os = "macos") {
    "en_US.UTF-8"
} else {
    "C.UTF-8"
};

/// The environment of the programs of the app, as far as `of` tells it, but for `PATH`.
pub fn children(of: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let all = NAMES.iter().filter_map(|name| {
        let value = of(name).filter(|value| !value.is_empty());
        let value = value.or_else(|| (*name == "LANG").then(|| LANGUAGE.into()))?;
        Some((name.to_string(), value))
    });
    all.collect()
}

/// What the shell is asked for beside `PATH`. Without them these programs seem not to be signed in.
const FOLDERS: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME"];
/// What the shell runs. Its files may print anything around it, but not this mark. Each shell has rules of its
/// own for a variable that is not set, so another one looks for these. `PATH` need not be exported.
const ASK: &str = r#"/bin/sh -c 'printf "\036%s\037%s\037%s\036" "$1" "$CLAUDE_CONFIG_DIR" "$CODEX_HOME"' sh "$PATH""#;
const MARK: u8 = 0x1e;
const BETWEEN: char = '\u{1f}';

/// The `PATH` and the [`FOLDERS`] that `shell` has when the user opens a terminal; `None` when it gives none within
/// `limit`. What else it prints is kept nowhere. A shell that does not end in time is ended with all
/// it runs. What one that answered left in the background belongs to the user and stays.
///
/// Under a controlling terminal, as with `cargo run`, zsh stops, as it is not the program in front
/// there: the limit passes, the answer is `None`, and [`USUAL`] is used. An app that was started
/// from Finder has no such terminal.
pub fn asked(shell: &Path, limit: Duration) -> Option<Vec<(String, String)>> {
    let until = Instant::now() + limit;
    let (output, stdout) = stream().ok()?;
    let mut command = Command::new(shell);
    command.args(["-l", "-i", "-c", ASK]).env_clear();
    for name in ["HOME", "USER", "LOGNAME"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("SHELL", shell)
        .env("TERM", "dumb")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null());
    let mut child = start(&mut command).ok()?;
    drop(command); // it holds the end of the output that is the shell's
    let told = marked(&output, until);
    if told.is_none() || !ended(&mut child, until) {
        end_group(&mut child);
    }
    let told = told?;
    let names = ["PATH"].into_iter().chain(FOLDERS);
    let all = names.zip(told.split(BETWEEN)).filter(|(_, value)| !value.is_empty());
    let all: Vec<_> = all.map(|(name, value)| (name.to_string(), value.to_string())).collect();
    all.iter().any(|(name, _)| name == "PATH").then_some(all)
}

/// Reads until something stands between two marks: not nothing, and no more than one line.
fn marked(mut output: &UnixStream, until: Instant) -> Option<String> {
    let mut buffer = vec![0; 16 * 1024];
    let mut text: Option<Vec<u8>> = None; // what came behind the last mark
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        // This fails only when the other end is closed, and then no read waits.
        let _ = output.set_read_timeout(Some(left));
        let count = match output.read(&mut buffer) {
            Ok(0) => return None,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None, // the time is over
        };
        for byte in &buffer[..count] {
            match (*byte, &mut text) {
                (MARK, _) => {
                    let found = text.replace(Vec::new()).filter(|found| !found.is_empty());
                    if let Some(path) = found.and_then(|found| String::from_utf8(found).ok()) {
                        return Some(path);
                    }
                }
                (b'\n', _) => text = None,
                (byte, Some(text)) => text.push(byte),
                (_, None) => {}
            }
        }
    }
}

/// Whether the shell ends by itself in time.
fn ended(child: &mut Child, until: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(5)),
            Ok(None) => return false,
            _ => return true,
        }
    }
}

/// Ends the shell and what runs in its group. It was not waited for before, so the number of the
/// group is still its own. The standard library can signal one process only.
fn end_group(child: &mut Child) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{}", child.id())])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}
