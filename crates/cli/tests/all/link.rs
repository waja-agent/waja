//! What the tests of the keeper share: a machine with a keeper of its own, a model on localhost whose answers
//! may wait, and the link that the app has.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_plugins::keeper::wire;
use waja_protocol::keeper::{FromKeeper, Held, OpenChat, ToKeeper, decode_from_keeper, encode_to_keeper};
use waja_protocol::{FromWaja, PermissionMode, Permissions, Query, ToWaja, decode_query};

use crate::machine::{LIMIT, Machine, configure, os, text};

pub const KEY: &str = "0101010101010101010101010101010101010101010101010101010101010101";
pub const OTHER_KEY: &str = "0202020202020202020202020202020202020202020202020202020202020202";
/// What the tests shorten the minutes of the keeper to.
pub const SOON: u64 = 300;

// ---- a machine with a keeper ----

/// Ends the keeper of a machine with all its chats when the test is over, however it ends.
pub struct Home {
    pub machine: Machine,
}

impl Home {
    /// With a model that answers in this order, and then `ok` for ever.
    pub fn new(replies: Vec<Reply>) -> Home {
        let home = Home {
            machine: Machine::new(),
        };
        std::fs::create_dir_all(home.machine.home()).unwrap();
        configure(&home.machine, &model(replies));
        home
    }

    pub fn socket(&self) -> PathBuf {
        self.folder().join("keeper")
    }

    pub fn folder(&self) -> PathBuf {
        wire::folder(&self.machine.home()).unwrap()
    }

    /// The process that listens at the socket.
    pub fn pid(&self) -> String {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let socket = self.socket();
        let pid = runtime.block_on(async move {
            let stream = tokio::net::UnixStream::connect(socket).await.unwrap();
            stream.peer_cred().unwrap().pid()
        });
        pid.expect("a process").to_string()
    }

    /// `waja keeper <what>`: the exit code and what it printed.
    pub fn keeper(&self, what: &'static str) -> (Option<i32>, String) {
        let output = self.machine.waja(&os(&["keeper", what])).output().unwrap();
        (output.status.code(), text(&output.stdout) + &text(&output.stderr))
    }

    pub fn chats(&self) -> Vec<waja_protocol::ChatItem> {
        match self.query("chats") {
            Query::Chats(chats) => chats,
            other => panic!("{other:?}"),
        }
    }

    pub fn query(&self, what: &str) -> Query {
        let query = self
            .machine
            .waja(&os(&["query"]))
            .args(what.split_whitespace())
            .output()
            .unwrap();
        decode_query(text(&query.stdout).trim_end()).unwrap()
    }

    /// Waits until something is so.
    pub fn until(&self, what: &str, so: impl Fn(&Home) -> bool) {
        within(LIMIT, what, || so(self));
    }

    pub fn is_gone(&self) -> bool {
        !self.folder().exists()
    }
}

pub fn within(limit: Duration, what: &str, so: impl Fn() -> bool) {
    let deadline = Instant::now() + limit;
    while !so() {
        assert!(Instant::now() < deadline, "not within {limit:?}: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if let Ok(mut stream) = UnixStream::connect(self.socket()) {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
            let _ = stream.write_all(b"{\"stop_all\":{}}\n");
            let _ = stream.read(&mut [0; 64]);
        }
    }
}

// ---- a model ----

/// An answer of the model, of which the end may wait until the test lets it go.
pub struct Reply {
    pub head: String,
    pub tail: Option<(mpsc::Receiver<()>, String)>,
}

pub fn at_once(body: String) -> Reply {
    Reply { head: body, tail: None }
}

/// A text of which the second half comes when the test says so.
pub fn in_two(first: &str, second: &str) -> (Reply, mpsc::Sender<()>) {
    let (go, wait) = mpsc::channel();
    let whole = chat_text(first).body;
    let begin = whole.split_once("\n\n").unwrap().0.to_string() + "\n\n";
    let tail = Some((wait, chat_text(second).body));
    (Reply { head: begin, tail }, go)
}

pub fn model(replies: Vec<Reply>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen on localhost");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut verb = [0; 3];
            let _ = stream.set_read_timeout(Some(LIMIT));
            let _ = stream.peek(&mut verb);
            let _ = stream.set_read_timeout(None);
            // the size of its window is asked for once, which is no turn of the chat
            if &verb == b"GET" {
                let none = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                let _ = stream.write_all(none.as_bytes());
                continue;
            }
            let reply = replies.next().unwrap_or_else(|| at_once(chat_text("ok").body));
            std::thread::spawn(move || answer(&mut stream, reply));
        }
    });
    url
}

pub fn answer(stream: &mut std::net::TcpStream, reply: Reply) {
    let mut asked = BufReader::new(stream.try_clone().unwrap());
    let (mut line, mut length) = (String::new(), 0);
    while asked.read_line(&mut line).is_ok_and(|count| count > 2) {
        if let Some(count) = line.to_lowercase().strip_prefix("content-length:") {
            length = count.trim().parse().unwrap();
        }
        line.clear();
    }
    let _ = asked.read_exact(&mut vec![0; length]);
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
    let _ = stream.write_all((head.to_string() + &reply.head).as_bytes());
    if let Some((wait, rest)) = reply.tail {
        let _ = wait.recv_timeout(LIMIT * 2);
        let _ = stream.write_all(rest.as_bytes());
    }
}

pub fn runs(command: &str) -> Reply {
    terminal(json!({"command": command}))
}

pub fn in_background(session: u64, command: &str) -> Reply {
    terminal(json!({"command": command, "background": true, "session": session}))
}

pub fn terminal(arguments: Value) -> Reply {
    let arguments = arguments.to_string();
    at_once(chat_tool_calls(&[("c1", "terminal", &arguments)]).body)
}

// ---- a link ----

/// `waja --keeper-link`, as the app has it.
pub struct Link {
    pub child: Child,
    pub input: Option<ChildStdin>,
    pub lines: mpsc::Receiver<String>,
}

impl Link {
    pub fn start(home: &Home) -> Link {
        Link::with(home, KEY, json!({}))
    }

    /// With this in the first line, beside what is always there.
    pub fn with(home: &Home, key: &str, more: Value) -> Link {
        let root = home.machine.root().display().to_string();
        let mut first = json!({
            "key": key,
            "env": [["HOME", root], ["PATH", "/usr/bin:/bin"], ["CUSTOM_API_KEY", "test"], ["WAJA_APP_BROWSER", "1"]],
            "app": null,
            "settings": {"minutes": 60, "tokens": 1_000_000, "awake": false},
            "only_start": false,
        });
        for (name, value) in more.as_object().unwrap() {
            first[name] = value.clone();
        }
        Link::of(home, "--keeper-link", &first)
    }

    /// `waja --rooms`, as an app without a keeper has it.
    pub fn rooms(home: &Home, more: Value) -> Link {
        let root = home.machine.root().display().to_string();
        let mut first = json!({
            "env": [["HOME", root], ["PATH", "/usr/bin:/bin"], ["CUSTOM_API_KEY", "test"], ["WAJA_APP_BROWSER", "1"]],
            "settings": {"minutes": 60, "tokens": 1_000_000, "awake": false},
        });
        for (name, value) in more.as_object().unwrap() {
            first[name] = value.clone();
        }
        Link::of(home, "--rooms", &first)
    }

    fn of(home: &Home, what: &'static str, first: &Value) -> Link {
        let mut child = home.machine.waja(&os(&[what])).stdin(Stdio::piped()).spawn().unwrap();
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
        let mut link = Link {
            input: child.stdin.take(),
            child,
            lines,
        };
        link.write(&first.to_string());
        link
    }

    pub fn write(&mut self, line: &str) {
        let input = self.input.as_mut().expect("the input is open");
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .expect("write to the link");
    }

    pub fn say(&mut self, line: &ToKeeper) {
        self.write(&encode_to_keeper(line));
    }

    pub fn chat(&mut self, number: u64, line: Value) {
        self.write(&json!({"chat": {"number": number, "line": line}}).to_string());
    }

    pub fn message(&mut self, number: u64, id: u64, text: &str) {
        self.chat(number, json!({"message": {"id": id, "text": text}}));
    }

    pub fn open(&mut self, home: &Home, number: u64, permissions: Permissions) {
        self.say(&ToKeeper::Open(OpenChat {
            number,
            chat: None,
            agent: None,
            cwd: home.machine.root().display().to_string(),
            every: false,
            permissions,
        }));
    }

    pub fn open_saved(&mut self, home: &Home, number: u64, chat: &str, permissions: Permissions) {
        self.say(&ToKeeper::Open(OpenChat {
            number,
            chat: Some(chat.into()),
            agent: None,
            cwd: home.machine.root().display().to_string(),
            every: false,
            permissions,
        }));
    }

    /// The next line; `None` once the link has ended.
    pub fn next(&mut self) -> Option<FromKeeper> {
        self.next_behind(&[])
    }

    pub fn next_behind(&mut self, said: &[FromWaja]) -> Option<FromKeeper> {
        match self.lines.recv_timeout(LIMIT) {
            Ok(line) => Some(decode_from_keeper(&line).unwrap_or_else(|error| panic!("{error}: {line}"))),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let said = said.iter().filter(|line| !matches!(line, FromWaja::Usage(_)));
                panic!("no line within {LIMIT:?} behind {:?}", said.collect::<Vec<_>>())
            }
        }
    }

    pub fn welcome(&mut self) -> Vec<Held> {
        match self.next() {
            Some(FromKeeper::Welcome { chats, .. }) => chats,
            other => panic!("no welcome: {other:?}"),
        }
    }

    /// What a chat says until one of its lines is the one that is looked for, which comes last.
    pub fn hear(&mut self, number: u64, last: impl Fn(&FromWaja) -> bool) -> Vec<FromWaja> {
        let mut said = Vec::new();
        loop {
            match self.next_behind(&said) {
                Some(FromKeeper::Chat { number: from, line }) if from == number => {
                    said.push(line);
                    if last(said.last().unwrap()) {
                        return said;
                    }
                }
                Some(FromKeeper::Chat { .. }) => {}
                other => panic!("{other:?} behind {said:?}"),
            }
        }
    }

    /// All that comes until the last of what an attach gives.
    pub fn caught(&mut self, number: u64) -> (Vec<ToWaja>, Vec<FromWaja>) {
        let (mut sent, mut said) = (Vec::new(), Vec::new());
        loop {
            match self.next() {
                Some(FromKeeper::Chat { line, .. }) => said.push(line),
                Some(FromKeeper::Sent { line, .. }) => sent.push(line),
                Some(FromKeeper::Caught { number: at, worked }) => {
                    assert_eq!(at, number);
                    let turn = said.iter().any(|line| matches!(line, FromWaja::Turn { .. }));
                    assert_eq!(worked.is_some(), turn);
                    return (sent, said);
                }
                other => panic!("{other:?} behind {said:?}"),
            }
        }
    }

    /// Attaches to the only chat that is held.
    pub fn attach(&mut self, number: u64, held: &Held) {
        self.say(&ToKeeper::Attach {
            number,
            key: held.key,
            at: held.at,
        });
    }

    /// Waits for a question of a chat and allows what it asks for.
    pub fn allow(&mut self, number: u64) {
        let said = self.hear(number, is_ask);
        self.chat(number, json!({"answer": {"id": asked(&said), "allow": "once"}}));
    }

    /// Closes the input, which hangs up, and waits for the end.
    pub fn leave(mut self) {
        drop(self.input.take());
        while self.next().is_some() {}
        assert_eq!(self.child.wait().unwrap().code(), Some(0));
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn is_ask(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Ask(_))
}

pub fn is_done(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Done {})
}

pub fn is_session(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Session { .. })
}

pub fn is_delta(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Delta { .. })
}

pub fn asked(said: &[FromWaja]) -> u64 {
    match said.last() {
        Some(FromWaja::Ask(ask)) => ask.id,
        other => panic!("{other:?}"),
    }
}

/// What does not differ between two runs of the same: no times and ids, the pieces of a text put together,
/// and no question that has been answered.
pub fn same(said: Vec<FromWaja>) -> Vec<Value> {
    let mut lines: Vec<Value> = Vec::new();
    let mut open: Vec<u64> = Vec::new();
    for line in &said {
        if let FromWaja::Asked { id, .. } = line {
            open.push(*id);
        }
    }
    for mut line in said {
        match &mut line {
            FromWaja::Session { id, .. } => id.clear(),
            FromWaja::Step(step) => step.took = None,
            FromWaja::Ask(ask) if open.contains(&ask.id) => continue,
            FromWaja::Asked { .. } | FromWaja::Usage(_) => continue,
            _ => {}
        }
        let line: Value = serde_json::from_str(&waja_protocol::encode_from(&line)).unwrap();
        if let (Some(last), Some(more)) = (lines.last_mut(), line["delta"].as_str())
            && let Some(text) = last["delta"].as_str()
        {
            let whole = text.to_string() + more;
            last["delta"] = whole.into();
            continue;
        }
        lines.push(line);
    }
    lines
}

// ---- what a chat may do, and what it costs ----

/// Asks before a command that changes something.
pub fn asks() -> Permissions {
    Permissions {
        mode: PermissionMode::Manual,
        ..Default::default()
    }
}

pub fn everything() -> Permissions {
    Permissions {
        mode: PermissionMode::Bypass,
        ..Default::default()
    }
}

pub fn costs(body: &str, input: u64, output: u64) -> String {
    let usage = json!({"prompt_tokens": input, "completion_tokens": output, "total_tokens": input + output});
    let last = json!({"choices": [], "usage": usage});
    assert!(body.contains("data: [DONE]"));
    body.replace("data: [DONE]", &format!("data: {last}\n\ndata: [DONE]"))
}

/// With these settings, and with times that are over soon.
pub fn soon(settings: Value) -> Value {
    json!({"settings": settings, "test": {"idle": SOON, "notes": 50}})
}
