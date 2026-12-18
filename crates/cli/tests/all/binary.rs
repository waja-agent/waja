//! The built program, run as a process. Each run gets a cleared environment with only `PATH`,
//! `HOME` and `WAJA_HOME`, a temporary folder as its cwd, and never the network.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use waja_util::TempDir;

const LIMIT: Duration = Duration::from_secs(30);

const REFUSED: &str = "Use --isolated [resume <id>] pipe with piped input";

/// A user's machine: `<tmp>` is `HOME` and the cwd, `<tmp>/home` is `WAJA_HOME`.
struct Machine {
    dir: TempDir,
}

impl Machine {
    fn new() -> Machine {
        Machine {
            dir: TempDir::new("waja-binary").expect("make a temporary directory"),
        }
    }

    fn root(&self) -> PathBuf {
        std::fs::canonicalize(self.dir.path()).expect("resolve the temporary directory")
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    /// `waja` with `args`, in exactly the environment the test names.
    fn waja(&self, args: &[&OsStr]) -> Command {
        let mut command = bare(&self.root(), args);
        command.env("HOME", self.root()).env("WAJA_HOME", self.home());
        command
    }
}

/// `waja` with `args` in `cwd`, with only `PATH` in its environment.
fn bare(cwd: &Path, args: &[&OsStr]) -> Command {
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

fn os(args: &[&'static str]) -> Vec<&'static OsStr> {
    args.iter().map(|arg| OsStr::new(*arg)).collect()
}

/// Kills the process `pid` (a child of this test that did not end in time).
fn kill(pid: u32, signal: &str) {
    let status = Command::new("kill")
        .args([signal, &pid.to_string()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .status()
        .expect("run kill");
    assert!(status.success(), "kill {signal} {pid}");
}

/// Waits for `child` and its output, at most [`LIMIT`]; kills it when the wait runs out.
fn finish(child: Child) -> Output {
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

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8 output")
}

#[test]
fn help_lists_the_commands() {
    let machine = Machine::new();
    let output = finish(machine.waja(&os(&["help"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let out = text(&output.stdout);
    for command in ["/provider", "/model", "/models", "/terminals", "/stop", "/resume"] {
        assert!(out.contains(command), "{command} in {out:?}");
    }
}

#[test]
fn a_pipe_at_the_end_of_its_input_says_only_its_session() {
    let machine = Machine::new();
    let output = finish(machine.waja(&os(&["--isolated", "pipe"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let out = text(&output.stdout);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 1, "{out:?}");
    let line: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(line["session"].as_str().map(str::len), Some(10), "{out:?}");
}

#[test]
fn ctrl_c_ends_a_waiting_pipe_with_130() {
    let machine = Machine::new();
    let mut child = machine
        .waja(&os(&["--isolated", "pipe"]))
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let input = child.stdin.take(); // held open: the pipe waits for a line
    let stdout = child.stdout.take().unwrap();
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if sent.send(line).is_err() {
                break;
            }
        }
    });
    let first = match received.recv_timeout(LIMIT) {
        Ok(line) => line.unwrap(),
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("no session line within {LIMIT:?}");
        }
    };
    assert!(first.starts_with("{\"session\":"), "{first:?}");
    kill(child.id(), "-INT");
    let deadline = Instant::now() + LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("waja did not end within {LIMIT:?} of SIGINT");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    drop(input);
    assert_eq!(status.code(), Some(130));
}

#[test]
fn a_pipe_that_is_not_isolated_is_refused() {
    let machine = Machine::new();
    let output = finish(machine.waja(&os(&["pipe"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(1));
    let err = text(&output.stderr);
    assert!(err.contains(REFUSED), "{err:?}");
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn a_broken_config_ends_the_program_and_names_the_file() {
    let machine = Machine::new();
    let folder = machine.home().join("config/.waja");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("config.json");
    std::fs::write(&file, "{\"model\": ").unwrap();
    let output = finish(machine.waja(&os(&["help"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(1));
    let err = text(&output.stderr);
    assert!(err.starts_with("Error: "), "{err:?}");
    assert!(err.contains(&file.display().to_string()), "{err:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"model\": ");
}

#[test]
fn without_a_home_the_program_says_so() {
    let machine = Machine::new();
    let output = finish(bare(&machine.root(), &os(&["help"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stderr), "Error: Neither WAJA_HOME nor HOME is set\n");
    assert_eq!(text(&output.stdout), "");
}

#[test]
fn an_argument_that_is_not_utf8_is_refused() {
    let machine = Machine::new();
    let output = finish(machine.waja(&[OsStr::from_bytes(b"\xff")]).spawn().unwrap());
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stderr), "Error: An argument is not valid UTF-8\n");
}

#[test]
fn a_relative_home_is_in_the_working_directory() {
    let machine = Machine::new();
    let mut command = bare(&machine.root(), &os(&["help"]));
    command.env("HOME", "user");
    let output = finish(command.spawn().unwrap());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(machine.root().join("user/.waja").is_dir());
}
