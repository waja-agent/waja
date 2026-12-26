//! What the tests with real processes share: a user's machine in a temporary folder, a model on
//! localhost, and how a process is waited for.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use waja_util::TempDir;

pub const LIMIT: Duration = Duration::from_secs(30);

/// A user's machine: `<tmp>` is `HOME` and the cwd, `<tmp>/home` is `WAJA_HOME`.
pub struct Machine {
    dir: TempDir,
}

impl Machine {
    pub fn new() -> Machine {
        Machine {
            dir: TempDir::new("waja-binary").expect("make a temporary directory"),
        }
    }

    pub fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).expect("resolve the temporary directory")
    }

    pub fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    /// `waja` with `args`, in exactly the environment the test names.
    pub fn waja(&self, args: &[&OsStr]) -> Command {
        let mut command = bare(&self.root(), args);
        command.env("HOME", self.root()).env("WAJA_HOME", self.home());
        command
    }
}

/// `waja` with `args` in `cwd`, with only `PATH` in its environment.
pub fn bare(cwd: &Path, args: &[&OsStr]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_waja"));
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

pub fn os(args: &[&'static str]) -> Vec<&'static OsStr> {
    args.iter().map(|arg| OsStr::new(*arg)).collect()
}

/// Kills the process `pid` (a child of this test that did not end in time).
pub fn kill(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .args([signal, &pid.to_string()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .status()
        .expect("run kill");
    assert!(status.success(), "kill {signal} {pid}");
}

/// Waits for `child` and its output, at most [`LIMIT`]; kills it when the wait runs out.
pub fn finish(child: Child) -> Output {
    let pid = child.id();
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(child.wait_with_output());
    });
    match received.recv_timeout(LIMIT) {
        Ok(output) => output.expect("wait for waja"),
        Err(_) => {
            kill(pid, "-KILL");
            panic!("waja did not end within {LIMIT:?}");
        }
    }
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8 output")
}

pub fn scripted(replies: Vec<String>) -> (String, mpsc::Receiver<serde_json::Value>) {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen on localhost");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (asked, requests) = mpsc::channel();
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n == 1) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).to_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|n| n.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if length == 0 {
                // it looks for the list of models, which this one has not
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                continue;
            }
            let mut body = vec![0u8; length];
            let _ = stream.read_exact(&mut body);
            let _ = asked.send(serde_json::from_slice(&body).unwrap());
            let text = replies.next().unwrap_or_else(|| waja_ai_replay::chat_text("ok").body);
            let answer = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                text.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    (url, requests)
}

/// Whether the process `pid` exists.
pub fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap()
        .status
        .success()
}

/// Waits until `file` holds a line, and gives it. The program writes it when it runs.
pub fn written(file: &Path) -> String {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Ok(text) = std::fs::read_to_string(file)
            && text.ends_with('\n')
        {
            return text.trim().to_string();
        }
        assert!(Instant::now() < deadline, "{} was not written", file.display());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Sets the provider `custom` at this address with the model `m1`.
pub fn configure(machine: &Machine, url: &str) {
    let config = serde_json::json!({
        "provider": "custom",
        "model": "m1",
        "providers": {"custom": {"key": "$CUSTOM_API_KEY", "url": url}},
    });
    let folder = machine.home().join("config/.waja");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("config.json"), config.to_string()).unwrap();
}

pub fn terminal_monitor(session: &str) -> u32 {
    // Only signal a verified parent of the Bash started by this fixture.
    let ps = |pid: &str, field: &str| {
        let out = Command::new("ps").args(["-p", pid, "-o", field]).output().unwrap();
        assert!(out.status.success());
        text(&out.stdout).trim().to_owned()
    };
    assert!(ps(session, "command=").contains("--pty-session"));
    let monitor = ps(session, "ppid=");
    assert!(ps(&monitor, "command=").contains("--terminal-host"));
    monitor.parse().unwrap()
}
