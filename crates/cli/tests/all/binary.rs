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
        Front::spawn(command)
    }

    fn spawn(mut command: Command) -> Front {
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

/// A model on localhost that answers the first request with `reply` (a chat-completions stream) and
/// every other with a short text. Gives its address and the requests it got, as they come.
fn model(reply: String) -> (String, mpsc::Receiver<serde_json::Value>) {
    scripted(vec![reply])
}

fn scripted(replies: Vec<String>) -> (String, mpsc::Receiver<serde_json::Value>) {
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
fn alive(pid: &str) -> bool {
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
fn written(file: &Path) -> String {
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
fn configure(machine: &Machine, url: &str) {
    let config = serde_json::json!({
        "provider": "custom",
        "model": "m1",
        "providers": {"custom": {"key": "$CUSTOM_API_KEY", "url": url}},
    });
    let folder = machine.home().join("config/.waja");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("config.json"), config.to_string()).unwrap();
}

#[test]
fn a_closed_port_is_told_and_can_be_stopped() {
    let machine = Machine::new();
    configure(&machine, "http://127.0.0.1:1/v1"); // a port nothing listens on
    let mut front = Front::start(&machine, &["--isolated", "pipe", "2"]);
    session_id(front.next());
    front.send(MESSAGE);
    assert_eq!(front.next(), Some(FromWaja::Turn { why: Why::Message }));
    match front.next() {
        Some(FromWaja::Waiting { text }) => assert!(
            text.starts_with("custom cannot be reached at http://127.0.0.1:1/v1: "),
            "{text}"
        ),
        other => panic!("the front end is told why nothing comes, not {other:?}"),
    }
    front.send(r#"{"command":{"id":2,"line":"stop"}}"#);
    let said = [front.next(), front.next()];
    let stopped = FromWaja::Error {
        text: "Interrupted".into(),
    };
    assert!(said.contains(&Some(stopped)), "{said:?}");
    let (code, rest, err) = front.close();
    assert_eq!((code, rest), (Some(0), Vec::new()), "{err}");
}

#[test]
fn a_closed_input_leaves_no_lock_and_no_program() {
    let machine = Machine::new();
    let pidfile = machine.root().join("pid");
    // a shell that ignores the hang-up of its terminal, and the interrupt, stays until it is ended, and
    // so does the program it waits for
    let command = format!(
        "trap '' HUP INT TERM; sh -c 'echo $PPID $$ > {0}.tmp && mv {0}.tmp {0}; exec sleep 30'",
        pidfile.display()
    );
    let call = serde_json::json!({"command": command}).to_string();
    let (url, _) = model(waja_ai_replay::chat_tool_calls(&[("c1", "terminal", &call)]).body);
    configure(&machine, &url);

    let mut command = machine.waja(&os(&["--isolated", "pipe", "2"]));
    command.env("CUSTOM_API_KEY", "test").stdin(Stdio::piped());
    let mut front = Front::spawn(command);
    let id = session_id(front.next());
    front.send(MESSAGE);
    let pids = written(&pidfile);
    let pids: Vec<&str> = pids.split(' ').collect();
    assert_eq!(pids.len(), 2, "the shell of the model and its program: {pids:?}");
    assert!(pids.iter().all(|pid| alive(pid)), "{pids:?}");
    let (code, _, err) = front.close(); // the turn is still running
    assert_eq!(code, Some(0), "{err}");
    let deadline = Instant::now() + ENDS;
    while pids.iter().any(|pid| alive(pid)) {
        if Instant::now() > deadline {
            let left: Vec<&&str> = pids.iter().filter(|pid| alive(pid)).collect();
            for pid in &left {
                kill(pid.parse().unwrap(), "-KILL");
            }
            panic!("of the shell and its program {pids:?} still run: {left:?}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }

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
fn nothing_more_of_a_script_runs_once_the_input_is_closed() {
    for _ in 0..8 {
        let machine = Machine::new();
        let file = |name: &str| machine.root().join(name);
        let command = format!(
            "touch {0}; sleep 30; touch {1}; touch {1}",
            file("up").display(),
            file("later").display()
        );
        let call = serde_json::json!({"command": command}).to_string();
        let (url, _) = model(waja_ai_replay::chat_tool_calls(&[("c1", "terminal", &call)]).body);
        configure(&machine, &url);
        let mut front = Front::start(&machine, &["--isolated", "pipe", "2"]);
        session_id(front.next());
        front.send(MESSAGE);
        let deadline = Instant::now() + LIMIT;
        while !file("up").exists() {
            assert!(Instant::now() < deadline, "the command does not run");
            std::thread::sleep(Duration::from_millis(1));
        }
        let (code, _, err) = front.close();
        assert_eq!(code, Some(0), "{err}");
        assert!(
            !file("later").exists(),
            "its shell has ended, and ran the next command before"
        );
    }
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

fn team_front(machine: &Machine, url: &str, header: &str) -> Front {
    configure(machine, url);
    let mut command = machine.waja(&os(&["--isolated", "pipe", "2", "approve=all"]));
    command.env("CUSTOM_API_KEY", "test").stdin(Stdio::piped());
    let mut front = Front::spawn(command);
    session_id(front.next());
    front.send(&serde_json::json!({"message":{"id":1,"text":format!("@ทีม {header}\nตรวจโปรเจกต์")}}).to_string());
    assert_eq!(front.next(), Some(FromWaja::Turn { why: Why::Message }));
    front
}

#[test]
fn swarm_isolates_chat_histories_and_synthesizes_reports() {
    let machine = Machine::new();
    let (url, requests) = model(waja_ai_replay::chat_text("first-worker-output").body);
    let mut front = team_front(&machine, &url, "พร้อมกัน นักวิจัย ผู้ตรวจสอบ");
    let mut opened = vec![];
    let mut closed = vec![];
    loop {
        match front.next().expect("leader reply") {
            FromWaja::Step(step) if step.state == waja_protocol::StepState::Running => opened.push(step.id),
            FromWaja::Step(step) => {
                assert_eq!(opened.len(), 2);
                assert_eq!(step.state, waja_protocol::StepState::Ok, "{step:?}");
                closed.push(step.id);
            }
            FromWaja::Error { text } => panic!("{text}"),
            FromWaja::Done {} => break,
            _ => {}
        }
    }
    assert_eq!(requests.try_iter().count(), 3);
    closed.sort();
    assert_eq!(closed, opened);
    assert_eq!(front.close().0, Some(0));
    let mut children = Vec::new();
    let mut parent = None;
    for entry in std::fs::read_dir(machine.home().join("chats")).unwrap() {
        let dir = entry.unwrap().path();
        let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("meta.json")).unwrap()).unwrap();
        let messages = std::fs::read_to_string(dir.join("messages.jsonl")).unwrap();
        if let Some(id) = meta["parent_chat"].as_str() {
            children.push(id.to_owned());
            assert!(!messages.contains("independent worker reports"));
        } else {
            assert!(messages.contains("first-worker-output"), "{dir:?}");
            parent = Some(meta["id"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(children, vec![parent.unwrap(); 2]);
    let output = machine.waja(&os(&["query", "chats"])).output().unwrap();
    let list = String::from_utf8(output.stdout).unwrap();
    assert_eq!(list.matches("\"id\"").count(), 1, "{list}");
}

#[test]
fn subagent_approval_is_scoped_and_denial_reaches_only_the_child() {
    let machine = Machine::new();
    let (url, _) =
        model(waja_ai_replay::chat_tool_calls(&[("c", "terminal", r#"{"command":"touch forbidden"}"#)]).body);
    let mut front = team_front(&machine, &url, "ทีละคน นักพัฒนา");
    let Some(FromWaja::Step(step)) = front.next() else {
        panic!("no worker")
    };
    let Some(FromWaja::Ask(ask)) = front.next() else {
        panic!("no question")
    };
    assert_eq!(ask.member, Some(step.id));
    assert_eq!(ask.tool, "terminal");
    front.send(&serde_json::json!({"answer":{"id":ask.id,"allow":"no"}}).to_string());
    loop {
        match front.next().unwrap() {
            FromWaja::Done {} => break,
            FromWaja::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
    assert!(!machine.root().join("forbidden").exists());
    assert_eq!(front.close().0, Some(0));
}

#[test]
fn swarm_leader_can_delegate_a_fresh_follow_up_but_workers_cannot_recurse() {
    let machine = Machine::new();
    let call =
        waja_ai_replay::chat_tool_calls(&[("d1", "delegate", r#"{"agent":"นักพัฒนา","task":"check the second file"}"#)])
            .body;
    let (url, requests) = scripted(vec![
        waja_ai_replay::chat_text("first report").body,
        call,
        waja_ai_replay::chat_text("second report").body,
    ]);
    let mut front = team_front(&machine, &url, "พร้อมกัน นักพัฒนา");
    let mut delegated = false;
    loop {
        match front.next().expect("leader response") {
            FromWaja::Ask(ask) => {
                assert_eq!(ask.tool, "delegate");
                assert!(ask.member.is_none());
                front.send(&serde_json::json!({"answer":{"id":ask.id,"allow":"once"}}).to_string());
                delegated = true;
            }
            FromWaja::Error { text } => panic!("{text}"),
            FromWaja::Done {} => break,
            _ => {}
        }
    }
    assert!(delegated);
    front.send(MESSAGE);
    loop {
        match front.next().unwrap() {
            FromWaja::Done {} => break,
            FromWaja::Error { text } => panic!("{text}"),
            _ => {}
        }
    }
    assert_eq!(front.close().0, Some(0));
    let requests: Vec<_> = requests.try_iter().collect();
    assert_eq!(requests.len(), 5);
    let has_tool = |i: usize| {
        requests[i]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "delegate")
    };
    assert!(!has_tool(0) && has_tool(1) && !has_tool(2) && has_tool(3) && !has_tool(4));
    assert!(requests[2]["messages"].to_string().contains("check the second file"));
    assert!(!requests[2]["messages"].to_string().contains("first report"));
    let result = requests[3]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(result["role"], "tool");
    assert_eq!(result["content"], "second report");
}

#[test]
fn swarm_stop_interrupts_active_members_and_the_queue() {
    let machine = Machine::new();
    let mut front = team_front(&machine, "http://127.0.0.1:1/v1", "ทีละคน นักพัฒนา นักวิจัย");
    assert!(matches!(front.next(), Some(FromWaja::Step(_))));
    front.send(r#"{"command":{"id":2,"line":"stop"}}"#);
    let mut stopped = false;
    while !stopped {
        match front.next().unwrap() {
            FromWaja::Step(s) => assert_eq!(s.state, waja_protocol::StepState::Failed),
            FromWaja::Error { text } => {
                assert_eq!(text, "Interrupted");
                stopped = true;
            }
            FromWaja::Reply { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(front.close().0, Some(0));
}
