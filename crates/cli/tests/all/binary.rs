//! The built program, run as a process. Each run gets a cleared environment with only `PATH`,
//! `HOME` and `WAJA_HOME`, a temporary folder as its cwd, and never the network.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use waja_protocol::{FromWaja, Query, Why, decode_from, decode_query};
use waja_util::TempDir;

const LIMIT: Duration = Duration::from_secs(30);

/// The most a process of `pipe 2` takes to end once its input is closed. It is a bound, not a time
/// the tests wait: they go on as soon as the process has ended.
const ENDS: Duration = Duration::from_secs(5);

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

/// A front end: `waja --isolated ... pipe 2` on real pipes. What it says is read by a thread, so a
/// test waits for a line or for the end of the output, never for a time.
struct Front {
    child: Child,
    input: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
}

impl Front {
    fn start(machine: &Machine, args: &[&str]) -> Front {
        Front::start_in(machine, &machine.root(), args)
    }

    fn start_in(machine: &Machine, cwd: &Path, args: &[&str]) -> Front {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let mut command = machine.waja(&args);
        command.current_dir(cwd).stdin(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (sent, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sent.send(line).is_err() {
                    break;
                }
            }
        });
        Front { child, input, lines }
    }

    fn send(&mut self, line: &str) {
        let input = self.input.as_mut().expect("the input is open");
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .expect("write to waja");
    }

    /// The next line of stdout, as the front end decodes it; `None` once the output ended.
    fn next(&mut self) -> Option<FromWaja> {
        match self.lines.recv_timeout(LIMIT) {
            Ok(line) => Some(decode_from(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = self.child.kill();
                panic!("no line within {LIMIT:?}");
            }
        }
    }

    /// Closes the input and waits for the process to end, at most [`ENDS`]. Gives what it still said
    /// and what it wrote to stderr.
    fn close(mut self) -> (Option<i32>, Vec<FromWaja>, String) {
        drop(self.input.take());
        let mut rest = Vec::new();
        while let Some(message) = self.next() {
            rest.push(message);
        }
        let deadline = Instant::now() + ENDS;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("waja did not end within {ENDS:?} of the end of its input");
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let mut err = String::new();
        std::io::Read::read_to_string(&mut self.child.stderr.take().unwrap(), &mut err).unwrap();
        (status.code(), rest, err)
    }
}

const MESSAGE: &str = r#"{"message":{"id":1,"text":"hello"}}"#;
const NO_MODEL: &str = "No model is set. Run /model to choose one.";

/// The id a `session` line gives.
fn session_id(first: Option<FromWaja>) -> String {
    match first {
        Some(FromWaja::Session { id, protocol, .. }) => {
            assert_eq!(protocol, 2);
            id
        }
        other => panic!("the first line is a session, not {other:?}"),
    }
}

#[test]
fn pipe_two_talks_over_real_pipes() {
    let machine = Machine::new();
    let mut front = Front::start(&machine, &["--isolated", "pipe", "2", "approve=changes"]);
    let id = session_id(front.next());
    assert_eq!(id.len(), 10);
    front.send(MESSAGE);
    assert_eq!(front.next(), Some(FromWaja::Turn { why: Why::Message }));
    assert_eq!(front.next(), Some(FromWaja::Error { text: NO_MODEL.into() }));
    assert_eq!(
        front.child.try_wait().unwrap(),
        None,
        "the process goes on after a turn"
    );
    let (code, rest, err) = front.close();
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(rest, [], "nothing is said once the input is closed");
}

#[test]
fn a_closed_input_leaves_no_lock_and_no_program() {
    let machine = Machine::new();
    let mut front = Front::start(&machine, &["--isolated", "pipe", "2"]);
    let id = session_id(front.next());
    let pid = front.child.id();
    let (code, _, err) = front.close();
    assert_eq!(code, Some(0), "{err}");
    let gone = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(!gone.status.success(), "the process {pid} is still there");

    let mut again = Front::start(&machine, &["--isolated", "resume", &id, "pipe", "2"]);
    assert_eq!(session_id(again.next()), id, "the chat opens at once");
    let (code, _, err) = again.close();
    assert_eq!(code, Some(0), "{err}");

    let output = finish(machine.waja(&os(&["query", "chats"])).spawn().unwrap());
    let Ok(Query::Chats(chats)) = decode_query(text(&output.stdout).trim_end()) else {
        panic!("chats: {}", text(&output.stdout));
    };
    assert_eq!(chats.len(), 1);
    assert!(!chats[0].open, "nothing holds the chat");
}

#[test]
fn stdout_holds_only_the_protocol() {
    let machine = Machine::new();
    let project = machine.root().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("AGENTS.md"), "Be brief.\n").unwrap();
    let mut front = Front::start_in(&machine, &project, &["--isolated", "pipe", "2"]);
    session_id(front.next());
    front.send(MESSAGE);
    let mut said = Vec::new();
    while !matches!(said.last(), Some(FromWaja::Error { .. })) {
        said.push(front.next().expect("the turn ends"));
    }
    assert_eq!(said[0], FromWaja::Turn { why: Why::Message });
    let (code, rest, err) = front.close();
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(rest, [], "decode_from took every line of stdout");
    assert!(err.starts_with("Not trusted yet, so not used: "), "{err:?}");
    assert!(err.contains(&project.display().to_string()), "{err:?}");
}

#[test]
fn query_works_on_an_empty_home() {
    let machine = Machine::new();
    let output = finish(machine.waja(&os(&["query", "chats"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "{\"chats\":[]}\n");
    assert_eq!(text(&output.stderr), "");

    let output = finish(machine.waja(&os(&["query", "setup"])).spawn().unwrap());
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let Ok(Query::Setup(setup)) = decode_query(text(&output.stdout).trim_end()) else {
        panic!("setup: {}", text(&output.stdout));
    };
    assert!(!setup.ready);
    assert_eq!(text(&output.stderr), "");
}
