//! Every program these tests start is a script of a few lines, or the built `waja`, in a folder of
//! its own and with no environment but the one the test names.

mod desk;
mod keeper;
mod life;
mod overlay;
mod path;
mod process;
mod real;
mod screen;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use waja_app::port::{Incoming, Sink};
use waja_protocol::FromWaja;

/// The most a test waits for what has to come. It is a bound: a test goes on as soon as it is there.
const LIMIT: Duration = Duration::from_secs(30);

/// A folder under the temporary folder of the system. At its end, also when the test fails, every
/// process that stands in its file `pids` is ended, and it is removed.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("waja-desktop-{}-{number}", std::process::id()));
        std::fs::create_dir(&path).expect("make a temporary folder");
        Folder(std::fs::canonicalize(path).expect("resolve the temporary folder"))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A program of `/bin/sh` in this folder, where it also puts its files: `$here`. It starts with
    /// its number in `pids`.
    fn script(&self, name: &str, body: &str) -> PathBuf {
        let path = self.file(name);
        let here = self.0.display();
        let text = format!("#!/bin/sh\nhere='{here}'\necho $$ >> \"$here/pids\"\n{body}\n");
        std::fs::write(&path, text).expect("write a script");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("make it a program");
        path
    }

    /// What a script wrote to a file here.
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.file(name)).unwrap_or_else(|e| panic!("read {name}: {e}"))
    }

    /// The numbers of the processes that the scripts wrote down.
    fn pids(&self) -> Vec<String> {
        let text = std::fs::read_to_string(self.file("pids")).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    /// Waits until `count` processes have written themselves down, and gives their numbers.
    fn started(&self, count: usize) -> Vec<String> {
        until(&format!("{count} processes start"), || self.pids().len() >= count);
        self.pids()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        for pid in self.pids().iter().filter(|pid| alive(pid)) {
            let _ = kill(&["-KILL", pid]);
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Waits until `done`, at most [`LIMIT`].
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < LIMIT, "within {LIMIT:?}: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn kill(args: &[&str]) -> bool {
    let status = Command::new("/bin/kill")
        .args(args)
        .env_clear()
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.expect("run kill").success()
}

/// Whether the process `pid` exists.
fn alive(pid: &str) -> bool {
    kill(&["-0", pid])
}

fn pairs(env: &[(&str, &str)]) -> Vec<(String, String)> {
    env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// What comes out of a link. The list ends when nobody is left who could say something.
struct Heard(mpsc::Receiver<Incoming>);

fn ear() -> (Sink, Heard) {
    let (sent, heard) = mpsc::channel();
    let sink = Arc::new(move |incoming| {
        let _ = sent.send(incoming);
    });
    (sink, Heard(heard))
}

impl Heard {
    fn next(&self) -> Incoming {
        self.0.recv_timeout(LIMIT).expect("something is said in time")
    }

    fn message(&self) -> FromWaja {
        match self.next() {
            Incoming::Message(message) => message,
            other => panic!("a message, not {other:?}"),
        }
    }

    /// Whether nothing more has been said by now.
    fn is_silent(&self) -> bool {
        self.0.try_recv().is_err()
    }

    /// What is still said, up to the end and the reason it gives. Nothing comes behind the end, and
    /// every thread that could say something has let go of the sink.
    fn end(&self) -> (Vec<FromWaja>, Option<String>) {
        let mut rest = Vec::new();
        loop {
            match self.next() {
                Incoming::Message(message) => rest.push(message),
                Incoming::Gone { said } => {
                    assert_eq!(self.0.recv_timeout(LIMIT), Err(mpsc::RecvTimeoutError::Disconnected));
                    return (rest, said);
                }
                other => panic!("only a keeper says {other:?}"),
            }
        }
    }
}

/// The built program of this repository.
fn waja() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/waja");
    assert!(path.is_file(), "build waja first: cargo build -p waja-cli");
    path
}
