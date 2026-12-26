//! The keeper and its link as real processes, with a model on localhost. Each machine has a home and so a
//! keeper of its own; what is left of it is ended when the test is over.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use waja_ai_replay::{chat_text, chat_tool_calls};
use waja_plugins::keeper::wire::{self, Hello, Key, Session, Side};
use waja_protocol::keeper::{
    Ceiling, FromKeeper, Held, KeeperSettings, OpenChat, Rights, ToKeeper, decode_from_keeper, decode_to_keeper,
    encode_from_keeper, encode_to_keeper,
};
use waja_protocol::{FromWaja, PermissionMode, Permissions, Query, ToWaja, Why, decode_query};

use crate::machine::{LIMIT, Machine, alive, configure, kill, os, terminal_monitor, text, written};

const KEY: &str = "0101010101010101010101010101010101010101010101010101010101010101";
const OTHER_KEY: &str = "0202020202020202020202020202020202020202020202020202020202020202";
/// What the tests shorten the minutes of the keeper to.
const SOON: u64 = 300;

// ---- a machine with a keeper ----

/// Ends the keeper of a machine with all its chats when the test is over, however it ends.
struct Home {
    machine: Machine,
}

impl Home {
    /// With a model that answers in this order, and then `ok` for ever.
    fn new(replies: Vec<Reply>) -> Home {
        let home = Home {
            machine: Machine::new(),
        };
        std::fs::create_dir_all(home.machine.home()).unwrap();
        configure(&home.machine, &model(replies));
        home
    }

    fn socket(&self) -> PathBuf {
        self.folder().join("keeper")
    }

    fn folder(&self) -> PathBuf {
        wire::folder(&self.machine.home()).unwrap()
    }

    /// The process that listens at the socket.
    fn pid(&self) -> String {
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
    fn keeper(&self, what: &'static str) -> (Option<i32>, String) {
        let output = self.machine.waja(&os(&["keeper", what])).output().unwrap();
        (output.status.code(), text(&output.stdout) + &text(&output.stderr))
    }

    fn chats(&self) -> Vec<waja_protocol::ChatItem> {
        match self.query("chats") {
            Query::Chats(chats) => chats,
            other => panic!("{other:?}"),
        }
    }

    fn query(&self, what: &str) -> Query {
        let query = self
            .machine
            .waja(&os(&["query"]))
            .args(what.split_whitespace())
            .output()
            .unwrap();
        decode_query(text(&query.stdout).trim_end()).unwrap()
    }

    /// Waits until something is so.
    fn until(&self, what: &str, so: impl Fn(&Home) -> bool) {
        within(LIMIT, what, || so(self));
    }

    fn is_gone(&self) -> bool {
        !self.folder().exists()
    }
}

fn within(limit: Duration, what: &str, so: impl Fn() -> bool) {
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
struct Reply {
    head: String,
    tail: Option<(mpsc::Receiver<()>, String)>,
}

fn at_once(body: String) -> Reply {
    Reply { head: body, tail: None }
}

/// A text of which the second half comes when the test says so.
fn in_two(first: &str, second: &str) -> (Reply, mpsc::Sender<()>) {
    let (go, wait) = mpsc::channel();
    let whole = chat_text(first).body;
    let begin = whole.split_once("\n\n").unwrap().0.to_string() + "\n\n";
    let tail = Some((wait, chat_text(second).body));
    (Reply { head: begin, tail }, go)
}

fn model(replies: Vec<Reply>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listen on localhost");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let reply = replies.next().unwrap_or_else(|| at_once(chat_text("ok").body));
            std::thread::spawn(move || answer(&mut stream, reply));
        }
    });
    url
}

fn answer(stream: &mut std::net::TcpStream, reply: Reply) {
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

fn runs(command: &str) -> Reply {
    terminal(json!({"command": command}))
}

fn in_background(session: u64, command: &str) -> Reply {
    terminal(json!({"command": command, "background": true, "session": session}))
}

fn terminal(arguments: Value) -> Reply {
    let arguments = arguments.to_string();
    at_once(chat_tool_calls(&[("c1", "terminal", &arguments)]).body)
}

// ---- a link ----

/// `waja --keeper-link`, as the app has it.
struct Link {
    child: Child,
    input: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
}

impl Link {
    fn start(home: &Home) -> Link {
        Link::with(home, KEY, json!({}))
    }

    /// With this in the first line, beside what is always there.
    fn with(home: &Home, key: &str, more: Value) -> Link {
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
        let mut child = home
            .machine
            .waja(&os(&["--keeper-link"]))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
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

    fn write(&mut self, line: &str) {
        let input = self.input.as_mut().expect("the input is open");
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .expect("write to the link");
    }

    fn say(&mut self, line: &ToKeeper) {
        self.write(&encode_to_keeper(line));
    }

    fn chat(&mut self, number: u64, line: Value) {
        self.write(&json!({"chat": {"number": number, "line": line}}).to_string());
    }

    fn message(&mut self, number: u64, id: u64, text: &str) {
        self.chat(number, json!({"message": {"id": id, "text": text}}));
    }

    fn open(&mut self, home: &Home, number: u64, permissions: Permissions) {
        self.say(&ToKeeper::Open(OpenChat {
            number,
            chat: None,
            agent: None,
            cwd: home.machine.root().display().to_string(),
            every: false,
            permissions,
        }));
    }

    fn open_saved(&mut self, home: &Home, number: u64, chat: &str, permissions: Permissions) {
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
    fn next(&mut self) -> Option<FromKeeper> {
        self.next_behind(&[])
    }

    fn next_behind(&mut self, said: &[FromWaja]) -> Option<FromKeeper> {
        match self.lines.recv_timeout(LIMIT) {
            Ok(line) => Some(decode_from_keeper(&line).unwrap_or_else(|error| panic!("{error}: {line}"))),
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let said = said.iter().filter(|line| !matches!(line, FromWaja::Usage(_)));
                panic!("no line within {LIMIT:?} behind {:?}", said.collect::<Vec<_>>())
            }
        }
    }

    fn welcome(&mut self) -> Vec<Held> {
        match self.next() {
            Some(FromKeeper::Welcome { chats, .. }) => chats,
            other => panic!("no welcome: {other:?}"),
        }
    }

    /// What a chat says until one of its lines is the one that is looked for, which comes last.
    fn hear(&mut self, number: u64, last: impl Fn(&FromWaja) -> bool) -> Vec<FromWaja> {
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
    fn caught(&mut self, number: u64) -> (Vec<ToWaja>, Vec<FromWaja>) {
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
    fn attach(&mut self, number: u64, held: &Held) {
        self.say(&ToKeeper::Attach {
            number,
            key: held.key,
            at: held.at,
        });
    }

    /// Waits for a question of a chat and allows what it asks for.
    fn allow(&mut self, number: u64) {
        let said = self.hear(number, is_ask);
        self.chat(number, json!({"answer": {"id": asked(&said), "allow": "once"}}));
    }

    /// Closes the input, which hangs up, and waits for the end.
    fn leave(mut self) {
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

fn is_ask(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Ask(_))
}

fn is_done(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Done {})
}

fn is_session(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Session { .. })
}

fn is_delta(line: &FromWaja) -> bool {
    matches!(line, FromWaja::Delta { .. })
}

fn asked(said: &[FromWaja]) -> u64 {
    match said.last() {
        Some(FromWaja::Ask(ask)) => ask.id,
        other => panic!("{other:?}"),
    }
}

/// What does not differ between two runs of the same: no times and ids, the pieces of a text put together,
/// and no question that has been answered.
fn same(said: Vec<FromWaja>) -> Vec<Value> {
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

// ---- the tests ----

/// The work of these two tests: a command that is asked for, then an answer in two halves.
fn work() -> (Home, mpsc::Sender<()>) {
    let (halves, go) = in_two("one ", "two");
    (Home::new(vec![runs("echo made > made"), halves]), go)
}

#[test]
fn an_app_that_comes_back_in_a_turn_misses_and_repeats_nothing() {
    // an app that stays
    let (home, go) = work();
    let mut link = Link::start(&home);
    assert_eq!(link.welcome(), []);
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    let mut stayed = link.hear(1, is_ask);
    link.chat(1, json!({"answer": {"id": asked(&stayed), "allow": "once"}}));
    stayed.extend(link.hear(1, is_delta));
    go.send(()).unwrap();
    stayed.extend(link.hear(1, is_done));
    link.leave();

    // one that leaves twice
    let (home, go) = work();
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_ask);
    link.leave();
    assert_eq!(home.keeper("status").1.trim_end(), counts(1, 1));

    let mut link = Link::start(&home);
    let held = link.welcome();
    assert_eq!(held.len(), 1);
    assert_eq!((held[0].at, held[0].last_id, held[0].generation), (Some(0), 1, 0));
    assert_eq!((held[0].working, held[0].waiting), (true, 1));
    link.attach(7, &held[0]);
    let (sent, said) = link.caught(7);
    assert!(
        matches!(&sent[..], [ToWaja::Message { id: 1, text, .. }] if text == "go"),
        "{sent:?}"
    );
    assert!(is_session(&said[0]) && is_ask(said.last().unwrap()));
    let question = json!({"answer": {"id": asked(&said), "allow": "once"}});
    link.chat(7, question.clone());
    link.chat(7, question); // of which nothing is heard
    let live = link.hear(7, is_delta);
    assert!(
        !live.iter().any(|line| matches!(line, FromWaja::Bad { .. })),
        "{live:?}"
    );
    link.child.kill().unwrap(); // the app dies
    drop(link);

    let mut link = Link::start(&home);
    let held = link.welcome();
    assert_eq!((held[0].working, held[0].waiting), (true, 0));
    link.attach(2, &held[0]);
    let (_, mut back) = link.caught(2);
    go.send(()).unwrap();
    back.extend(link.hear(2, is_done));
    assert_eq!(same(back), same(stayed));
    assert_eq!(
        std::fs::read_to_string(home.machine.root().join("made")).unwrap(),
        "made\n"
    );
    link.leave();
}

fn counts(working: u64, waiting: u64) -> String {
    let version = env!("CARGO_PKG_VERSION");
    format!("Waja keeper {version}: {working} working, {waiting} waiting")
}

#[test]
fn a_turn_that_begins_before_the_attach_is_told_as_moved() {
    let (second, end) = in_two("three ", "four");
    let home = Home::new(vec![at_once(chat_text("one two").body), second]);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_done);
    link.say(&ToKeeper::List {});
    let Some(FromKeeper::Chats(mut held)) = link.next() else {
        panic!("no list")
    };
    let old = held.remove(0);
    assert_eq!((old.at, old.working, old.last_id), (Some(0), false, 1));
    link.message(1, 2, "and on");
    link.hear(1, is_delta);

    // the app has read the past up to the turn before
    link.attach(3, &old);
    let Some(FromKeeper::Moved {
        number: 3,
        at: Some(at),
    }) = link.next()
    else {
        panic!("it was taken over")
    };
    assert!(at > 1);
    link.message(3, 9, "lost"); // nothing was taken over
    link.attach(3, &Held { at: Some(at), ..old });
    let (sent, said) = link.caught(3);
    assert!(matches!(&sent[..], [ToWaja::Message { id: 2, .. }]), "{sent:?}");
    assert!(is_session(&said[0]) && is_delta(said.last().unwrap()), "{said:?}");
    let id = home.chats()[0].id.clone();
    let Query::Chat(past) = home.query(&format!("chat {id} until={at}")) else {
        panic!("no past")
    };
    assert_eq!(past.items.len(), 2, "{:?}", past.items);
    end.send(()).unwrap();
    link.hear(3, is_done);
    link.leave();
}

/// A connection of the test's own.
struct Raw(BufReader<UnixStream>);

impl Raw {
    fn new(home: &Home) -> Raw {
        let stream = UnixStream::connect(home.socket()).unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        Raw(BufReader::new(stream))
    }

    fn write(&mut self, line: &str) {
        let _ = self.0.get_mut().write_all(format!("{line}\n").as_bytes()); // it may be closed by now
    }

    /// The next line; `None` when the keeper has closed the connection.
    fn line(&mut self) -> Option<String> {
        let mut line = String::new();
        match self.0.read_line(&mut line) {
            Ok(0) => None,
            Ok(_) => Some(line.trim_end().to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => None,
            Err(error) => panic!("{error}"),
        }
    }

    /// Says hello and gives what the keeper answers.
    fn hello(&mut self, hello: &Hello) -> (Hello, String) {
        self.write(&encode_to_keeper(&ToKeeper::Hello {
            version: hello.version.clone(),
            nonce: hello.nonce.clone(),
        }));
        match decode_from_keeper(&self.line().unwrap()).unwrap() {
            FromKeeper::Hello { version, nonce, mac } => (Hello { version, nonce }, mac),
            other => panic!("{other:?}"),
        }
    }

    fn proof(&mut self, mac: String) -> Option<String> {
        self.write(&encode_to_keeper(&ToKeeper::Proof { mac }));
        self.line()
    }
}

/// A keeper of the test's own, at the door of a home that has no other. Its folder goes with it.
struct Door(UnixListener, PathBuf);

impl Drop for Door {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

impl Door {
    fn new(home: &Home) -> Door {
        std::fs::create_dir(home.folder()).unwrap();
        std::fs::set_permissions(home.folder(), std::fs::Permissions::from_mode(0o700)).unwrap();
        Door(UnixListener::bind(home.socket()).unwrap(), home.folder())
    }

    /// Says hello to the next link, with this key.
    fn hello(&self, key: &str) -> Served {
        let (stream, _) = self.0.accept().unwrap();
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        let mut raw = Raw(BufReader::new(stream));
        let theirs = match decode_to_keeper(&raw.line().unwrap()).unwrap() {
            ToKeeper::Hello { version, nonce } => Hello { version, nonce },
            other => panic!("{other:?}"),
        };
        let mine = Hello::new(env!("CARGO_PKG_VERSION"));
        let session = Session::new(&Key::from_hex(key).unwrap(), &theirs, &mine, Side::Keeper);
        raw.write(&encode_from_keeper(&FromKeeper::Hello {
            version: mine.version,
            nonce: mine.nonce,
            mac: session.proof(),
        }));
        Served { raw, session }
    }

    /// The next link, which has proved the key.
    fn proved(&self) -> Served {
        let mut served = self.hello(KEY);
        let ToKeeper::Proof { mac } = decode_to_keeper(&served.raw.line().unwrap()).unwrap() else {
            panic!("no proof")
        };
        assert!(served.session.proves(&mac));
        served
    }
}

struct Served {
    raw: Raw,
    session: Session,
}

impl Served {
    /// Says all of this at once.
    fn say(&mut self, lines: &[FromKeeper]) {
        let sealed = lines.iter().map(|line| self.session.seal(&encode_from_keeper(line)));
        let sealed: Vec<String> = sealed.collect();
        self.raw.write(&sealed.join("\n"));
    }

    fn welcome(&mut self, more: &[FromKeeper]) {
        let version = env!("CARGO_PKG_VERSION").into();
        let chats = vec![];
        let rooms = false;
        self.say(&[&[FromKeeper::Welcome { version, chats, rooms }], more].concat());
    }

    fn hear(&mut self) -> ToKeeper {
        let line = self.raw.line().expect("a line");
        decode_to_keeper(self.session.open(&line).unwrap()).unwrap()
    }
}

/// A chat that waits for the user to allow a command.
fn with_a_question() -> (Home, Link) {
    with_a_question_and(json!({}))
}

fn with_a_question_and(more: Value) -> (Home, Link) {
    let home = Home::new(vec![runs("echo made > made")]);
    let mut link = Link::with(&home, KEY, more);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "secret words");
    link.hear(1, is_ask);
    (home, link)
}

#[test]
fn without_the_key_only_two_things_are_done() {
    let (home, link) = with_a_question();
    let allow = json!({"chat": {"number": 1, "line": {"answer": {"id": 1, "allow": "once"}}}}).to_string();

    // how much there is, never what
    let mut raw = Raw::new(&home);
    raw.write(r#"{"status":{}}"#);
    let status = raw.line().unwrap();
    assert!(!status.contains("secret") && !status.contains("home"), "{status}");
    let version = env!("CARGO_PKG_VERSION").to_string();
    let (working, waiting) = (1, 1);
    let told = FromKeeper::Status {
        version: version.clone(),
        working,
        waiting,
    };
    assert_eq!(decode_from_keeper(&status).unwrap(), told);

    // anything else before the proof ends it
    for line in [
        allow.as_str(),
        r#"{"list":{}}"#,
        r#"{"end":{}}"#,
        r#"{"detach":{}}"#,
        "what",
        "",
    ] {
        let mut raw = Raw::new(&home);
        raw.write(line);
        assert_eq!(raw.line(), None, "{line}");
    }
    let mut raw = Raw::new(&home);
    raw.write(&"x".repeat(10_000));
    assert_eq!(raw.line(), None, "a long line");

    // another key
    let refused = FromKeeper::Refused {
        version: version.clone(),
        working,
        waiting,
    };
    let mine = Hello::new(&version);
    let mut raw = Raw::new(&home);
    let (theirs, mac) = raw.hello(&mine);
    let wrong = Session::new(&Key::from_hex(OTHER_KEY).unwrap(), &mine, &theirs, Side::App);
    assert!(!wrong.proves(&mac));
    assert_eq!(decode_from_keeper(&raw.proof(wrong.proof()).unwrap()).unwrap(), refused);
    raw.write(&allow);
    assert_eq!(raw.line(), None);

    // a proof that was good once
    let key = Key::from_hex(KEY).unwrap();
    let mut raw = Raw::new(&home);
    let (theirs, mac) = raw.hello(&mine);
    let good = Session::new(&key, &mine, &theirs, Side::App);
    assert!(good.proves(&mac));
    let old = good.proof();
    drop(raw); // before it is used, so that the link stays
    let mut raw = Raw::new(&home);
    raw.hello(&mine);
    assert_eq!(decode_from_keeper(&raw.proof(old).unwrap()).unwrap(), refused);

    // a hello that reads in two ways
    let mut raw = Raw::new(&home);
    raw.write(&json!({"hello": {"version": "1\n2", "nonce": mine.nonce}}).to_string());
    assert_eq!(raw.line(), None);

    // lines that are not signed, behind a good proof
    drop(link);
    for forged in [allow.clone(), format!("{} {allow}", "0".repeat(64))] {
        let mut raw = Raw::new(&home);
        let (theirs, _) = raw.hello(&mine);
        let mut good = Session::new(&key, &mine, &theirs, Side::App);
        let welcome = raw.proof(good.proof()).unwrap();
        assert!(matches!(
            decode_from_keeper(good.open(&welcome).unwrap()).unwrap(),
            FromKeeper::Welcome { .. }
        ));
        raw.write(&forged);
        assert_eq!(raw.line(), None);
    }
    std::thread::sleep(Duration::from_millis(200));
    assert!(!home.machine.root().join("made").exists());
    assert_eq!(home.keeper("status"), (Some(0), counts(1, 1) + "\n"));
}

/// Somebody moves the folder of the socket away, stands between the app and the keeper, and passes on all
/// that they say, the proofs too. A line of its own is not taken by either.
#[test]
fn who_stands_between_the_two_cannot_answer_for_the_user() {
    let (home, link) = with_a_question();
    link.leave();
    let folder = home.folder();
    let moved = PathBuf::from(format!("{}-moved", folder.display()));
    std::fs::rename(&folder, &moved).unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let listener = UnixListener::bind(home.socket()).unwrap();
    let there = moved.join("keeper");
    let (inject, forged) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        let (app, _) = listener.accept().unwrap();
        let keeper = UnixStream::connect(there).unwrap();
        let mut back = (keeper.try_clone().unwrap(), app.try_clone().unwrap());
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut back.0, &mut back.1);
            let _ = back.1.shutdown(std::net::Shutdown::Both);
        });
        let (mut from, mut to) = (app, keeper.try_clone().unwrap());
        std::thread::spawn(move || std::io::copy(&mut from, &mut to));
        for line in forged {
            let _ = (&keeper).write_all(line.as_bytes());
        }
    });
    let mut link = Link::start(&home);
    let held = link.welcome();
    link.attach(1, &held[0]);
    let (_, said) = link.caught(1);
    let allow = json!({"chat": {"number": 1, "line": {"answer": {"id": asked(&said), "allow": "once"}}}});
    inject.send(format!("{allow}\n")).unwrap();
    // the keeper hangs up, and the link says so
    let mut rest = Vec::new();
    while let Some(line) = link.next() {
        rest.push(line);
    }
    assert!(matches!(rest.last(), Some(FromKeeper::Failed { .. })), "{rest:?}");
    assert!(!home.machine.root().join("made").exists());
    std::fs::remove_dir_all(&folder).unwrap();
    std::fs::rename(&moved, &folder).unwrap();
    assert_eq!(home.keeper("status").1.trim_end(), counts(1, 1));
}

#[test]
fn who_proves_nothing_is_sent_away_and_cannot_keep_others_out() {
    let home = Home::new(vec![]);
    let test = json!({"test": {"proof": SOON}});
    let mut link = Link::with(&home, KEY, test);
    link.welcome();
    let mut many: Vec<Raw> = (0..8).map(|_| Raw::new(&home)).collect();
    std::thread::sleep(Duration::from_millis(50)); // they are seen by now
    assert_eq!(Raw::new(&home).line(), None, "the ninth at once");
    for raw in &mut many {
        assert_eq!(raw.line(), None, "and the others soon");
    }
    let mut raw = Raw::new(&home);
    raw.write(r#"{"status":{}}"#);
    assert!(raw.line().is_some());
}

#[test]
fn who_asks_and_never_listens_is_sent_away_too() {
    let home = Home::new(vec![]);
    let mut link = Link::with(&home, KEY, json!({"test": {"proof": SOON}}));
    link.welcome();
    let many: Vec<UnixStream> = (0..8).map(|_| UnixStream::connect(home.socket()).unwrap()).collect();
    for mut stream in &many {
        stream.set_nonblocking(true).unwrap();
        // far more than what the answers have room for
        while stream.write_all("{\"status\":{}}\n".repeat(100).as_bytes()).is_ok() {}
    }
    home.until("there is room for others", |home| {
        let mut raw = Raw::new(home);
        raw.write(r#"{"status":{}}"#);
        raw.line().is_some()
    });
    drop(many);
}

/// Who started it may be gone by the time it listens.
#[test]
fn a_keeper_that_nobody_comes_to_ends() {
    let home = Home::new(vec![]);
    let folder = home.folder().display().to_string();
    let scope = folder.rsplit('-').next().unwrap();
    let mut keeper = home.machine.waja(&os(&["--keeper"]));
    let mut keeper = keeper.arg(scope).stdin(Stdio::piped()).spawn().unwrap();
    let first =
        json!({"key": KEY, "env": [], "app": null, "settings": {}, "only_start": false, "test": {"idle": SOON}});
    writeln!(keeper.stdin.take().unwrap(), "{first}").unwrap();
    home.until("it listens", |home| home.socket().exists());
    home.until("it ends", Home::is_gone);
    assert_eq!(keeper.wait().unwrap().code(), Some(0));
}

/// Nobody finds the way to it any more, so it must not hold its chats for ever. The folder that is there
/// by then is the one of another keeper.
#[test]
fn a_keeper_whose_folder_is_gone_ends_and_leaves_the_next_one_alone() {
    let (home, link) = with_a_question_and(json!({"test": {"idle": SOON}}));
    let first = home.pid();
    link.leave();
    let moved = PathBuf::from(format!("{}-moved", home.folder().display()));
    std::fs::rename(home.folder(), &moved).unwrap();
    let mut link = Link::start(&home);
    link.welcome();
    let second = home.pid();
    assert_ne!(first, second);
    within(LIMIT, "the first one ends", || !alive(&first));
    assert_eq!(home.pid(), second);
    assert!(!home.chats()[0].open, "its chat is free");
    link.say(&ToKeeper::List {});
    assert_eq!(link.next(), Some(FromKeeper::Chats(vec![])));
    std::fs::remove_dir_all(moved).unwrap();
}

#[test]
fn a_keeper_that_cannot_prove_the_key_gets_no_proof() {
    let home = Home::new(vec![]);
    let door = Door::new(&home);
    let mut link = Link::start(&home);
    let mut served = door.hello(OTHER_KEY);
    assert_eq!(served.raw.line(), None);
    // it is asked how much it does, as one that has another key
    let mut raw = Raw(BufReader::new(door.0.accept().unwrap().0));
    assert_eq!(raw.line().as_deref(), Some(r#"{"status":{}}"#));
    raw.write(r#"{"status":{"version":"9","working":2,"waiting":1}}"#);
    let refused = FromKeeper::Refused {
        version: "9".into(),
        working: 2,
        waiting: 1,
    };
    assert_eq!(link.next(), Some(refused));
}

/// The last chat has ended, and the app opens another one that this keeper does not hear of.
#[test]
fn chats_that_were_opened_as_a_keeper_retired_are_told_as_gone() {
    let home = Home::new(vec![]);
    let door = Door::new(&home);
    let mut link = Link::start(&home);
    let mut old = door.proved();
    old.welcome(&[]);
    link.welcome();
    link.open(&home, 5, asks());
    assert!(matches!(old.hear(), ToKeeper::Open(open) if open.number == 5));
    old.say(&[FromKeeper::Retired {}]);
    drop(old);
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 5, said: None }));
    assert_eq!(link.next(), Some(FromKeeper::Retired {}));
    let mut new = door.proved();
    new.welcome(&[]);
    assert_eq!(link.welcome(), []);
    // the number is free again
    link.open(&home, 5, asks());
    assert!(matches!(new.hear(), ToKeeper::Open(open) if open.number == 5));
}

#[test]
fn why_a_keeper_hangs_up_is_told_though_the_app_still_talks() {
    let home = Home::new(vec![]);
    let door = Door::new(&home);
    let list = encode_to_keeper(&ToKeeper::List {});
    for round in 0..8 {
        let mut link = Link::start(&home);
        link.write(&vec![list.as_str(); 1000].join("\n"));
        let mut keeper = door.proved();
        keeper.welcome(&[]);
        assert_eq!(keeper.hear(), ToKeeper::List {});
        keeper.say(&[FromKeeper::Replaced {}]);
        drop(keeper);
        link.welcome();
        assert_eq!(link.next(), Some(FromKeeper::Replaced {}), "round {round}");
        assert_eq!(link.next(), None);
    }
}

#[test]
fn a_killed_keeper_leaves_no_chat_after_four_seconds() {
    let (reply, _go) = in_two("one ", "two");
    let home = Home::new(vec![reply]);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    assert_eq!(home.chats()[0].holder.as_deref(), Some("keeper"));
    kill(home.pid().parse().unwrap(), "-KILL");
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 1, said: None }));
    assert!(matches!(link.next(), Some(FromKeeper::Failed { .. })));
    assert_eq!(link.next(), None);
    within(Duration::from_secs(4), "the chat ends", || !home.chats()[0].open);
    assert_eq!(home.keeper("status"), (Some(0), "The keeper is not running\n".into()));
    // what it left behind is in nobody's way
    let mut link = Link::start(&home);
    assert_eq!(link.welcome(), []);
}

fn with_snapshots(home: &Home) {
    let file = home.machine.home().join("config/.waja/config.json");
    let mut config: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    config["code_mode"] = json!({"full": true, "snapshots": true});
    std::fs::write(&file, config.to_string()).unwrap();
}

/// Asks before a command that changes something.
fn asks() -> Permissions {
    Permissions {
        mode: PermissionMode::Manual,
        ..Default::default()
    }
}

fn everything() -> Permissions {
    Permissions {
        mode: PermissionMode::Bypass,
        ..Default::default()
    }
}

#[test]
fn stop_all_ends_the_terminals_with_an_owner_of_their_own() {
    let home = Home::new(vec![runs("echo $$ > pid; sleep 300")]);
    with_snapshots(&home);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, everything());
    link.message(1, 1, "go");
    link.allow(1);
    let shell = written(&home.machine.root().join("pid"));
    assert!(alive(&shell));
    link.leave();
    assert_eq!(home.keeper("stop"), (Some(0), "The keeper has ended\n".into()));
    assert!(home.is_gone());
    within(LIMIT, "the shell ends", || !alive(&shell));
    assert!(!home.chats()[0].open);
    assert_eq!(home.keeper("stop"), (Some(0), "The keeper is not running\n".into()));
}

/// A message waits behind the turn that is stopped, and gets its own while a terminal that does not listen
/// is being ended.
#[test]
fn what_waits_behind_a_stopped_turn_is_stopped_too() {
    let (reply, _go) = in_two("one ", "two");
    let stubborn = "trap '' HUP INT TERM; echo $$ > pid; while :; do sleep 0.2; done";
    let home = Home::new(vec![
        in_background(1, stubborn),
        reply,
        in_background(2, "echo made > made"),
    ]);
    with_snapshots(&home);
    let mut link = Link::start(&home);
    link.welcome();
    let unasked = Permissions {
        allow_all_commands: true,
        ..everything()
    };
    link.open(&home, 1, unasked);
    link.message(1, 1, "go");
    let shell = written(&home.machine.root().join("pid"));
    link.hear(1, is_delta);
    link.message(1, 2, "next");
    link.hear(1, |line| matches!(line, FromWaja::Queued { .. }));
    link.say(&ToKeeper::StopAll {});
    while link.next().is_some() {}
    assert!(home.is_gone() && !alive(&shell));
    assert!(!home.machine.root().join("made").exists(), "it did its work");
}

#[test]
fn an_app_ends_all_and_hears_when_it_is_done() {
    for (line, name) in [(ToKeeper::StopAll {}, "stop_all"), (ToKeeper::End {}, "end")] {
        let (reply, _go) = in_two("one ", "two");
        let home = Home::new(vec![reply]);
        let mut link = Link::start(&home);
        link.welcome();
        link.open(&home, 1, asks());
        link.message(1, 1, "go");
        link.hear(1, is_delta);
        link.say(&line);
        let mut rest = Vec::new();
        while let Some(line) = link.next() {
            rest.push(line);
        }
        assert_eq!(rest.pop(), Some(FromKeeper::Stopped {}), "{name}");
        assert!(
            rest.contains(&FromKeeper::Gone { number: 1, said: None }),
            "{name}: {rest:?}"
        );
        assert!(home.is_gone() && !home.chats()[0].open, "{name}");
        assert_eq!(link.child.wait().unwrap().code(), Some(0), "{name}");
    }
}

#[test]
fn the_second_app_takes_the_place_of_the_first() {
    let (home, mut first) = with_a_question();
    let mut second = Link::start(&home);
    let held = second.welcome();
    assert_eq!(first.next(), Some(FromKeeper::Replaced {}));
    // what the first one still says is for nobody, though it uses the same number
    let answer = json!({"chat": {"number": 1, "line": {"answer": {"id": 1, "allow": "once"}}}});
    let _ = writeln!(first.input.as_mut().unwrap(), "{answer}");
    assert_eq!(first.next(), None);
    second.attach(1, &held[0]);
    let (_, said) = second.caught(1);
    assert!(is_ask(said.last().unwrap()));
    assert_eq!(home.keeper("status").1.trim_end(), counts(1, 1));
    assert!(!home.machine.root().join("made").exists());
}

/// The link of an app hangs up when another one has come. One that does not is not heard either, though it
/// has the key.
#[test]
fn an_app_that_stays_when_another_one_came_is_not_heard() {
    let (home, link) = with_a_question();
    link.leave();
    let mine = Hello::new(env!("CARGO_PKG_VERSION"));
    let mut raw = Raw::new(&home);
    let (theirs, _) = raw.hello(&mine);
    let mut first = Session::new(&Key::from_hex(KEY).unwrap(), &mine, &theirs, Side::App);
    let welcome = raw.proof(first.proof()).unwrap();
    let FromKeeper::Welcome { chats, .. } = decode_from_keeper(first.open(&welcome).unwrap()).unwrap() else {
        panic!("{welcome}")
    };
    let attach = json!({"attach": {"number": 1, "key": chats[0].key, "at": chats[0].at}}).to_string();
    raw.write(&first.seal(&attach));
    let mut second = Link::start(&home);
    let held = second.welcome();
    second.attach(1, &held[0]);
    let (_, said) = second.caught(1);
    let allow = json!({"chat": {"number": 1, "line": {"answer": {"id": asked(&said), "allow": "once"}}}});
    raw.write(&first.seal(&allow.to_string()));
    second.say(&ToKeeper::Status {});
    assert!(matches!(second.next(), Some(FromKeeper::Status { waiting: 1, .. })));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!home.machine.root().join("made").exists());
}

#[test]
fn a_keeper_with_nothing_to_do_ends() {
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![reply]);
    let mut link = Link::with(&home, KEY, json!({"test": {"idle": SOON}}));
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    std::thread::sleep(Duration::from_millis(SOON * 2));
    link.leave();
    std::thread::sleep(Duration::from_millis(SOON * 2));
    assert!(!home.is_gone(), "it has work");
    go.send(()).unwrap();
    home.until("the keeper ends", Home::is_gone);
    let Query::Chat(chat) = home.query(&format!("chat {}", home.chats()[0].id)) else {
        panic!("no chat")
    };
    assert_eq!(chat.items.len(), 2, "the answer is there: {:?}", chat.items);
}

#[test]
fn a_command_that_runs_on_keeps_its_chat() {
    let command = "echo $$ > pid; while [ ! -e go ]; do sleep 0.05; done";
    let arguments = json!({"command": command, "background": true}).to_string();
    let call = chat_tool_calls(&[("c1", "terminal", &arguments)]).body;
    let home = Home::new(vec![at_once(call)]);
    let mut link = Link::with(&home, KEY, json!({"test": {"idle": SOON}}));
    link.welcome();
    link.open(&home, 1, everything());
    link.message(1, 1, "go");
    link.allow(1);
    link.hear(1, is_done);
    let shell = written(&home.machine.root().join("pid"));
    link.leave();
    std::thread::sleep(Duration::from_millis(SOON * 3));
    assert!(home.chats()[0].open && alive(&shell));
    assert_eq!(home.keeper("status").1.trim_end(), counts(1, 0));
    std::fs::write(home.machine.root().join("go"), "").unwrap();
    home.until("the keeper ends", Home::is_gone);
    assert!(!home.chats()[0].open);
}

/// Without an app there is no browser. The turn hears it at once, and a later app does not do it after all.
#[test]
fn a_browser_step_is_answered_when_there_is_no_app() {
    let step = json!({"action": "read", "target": 0, "text": "", "description": "Read the page"}).to_string();
    let home = Home::new(vec![
        runs("while [ ! -e go ]; do sleep 0.02; done"),
        at_once(chat_tool_calls(&[("c2", "browser", &step)]).body),
    ]);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, everything());
    link.message(1, 1, "go");
    link.allow(1);
    link.leave();
    std::fs::write(home.machine.root().join("go"), "").unwrap();
    home.until("the turn ends", |home| {
        home.keeper("status").1.trim_end() != counts(1, 0)
    });
    let Query::Chat(chat) = home.query(&format!("chat {}", home.chats()[0].id)) else {
        panic!("no chat")
    };
    let said = format!("{:?}", chat.items);
    assert!(said.contains("Waja is closed"), "{said}");
}

#[test]
fn a_saved_prompt_does_not_keep_a_chat_open() {
    let home = Home::new(vec![runs("echo $PPID > owner")]);
    with_snapshots(&home);
    let mut link = Link::with(&home, KEY, json!({"test": {"idle": SOON}}));
    link.welcome();
    link.open(&home, 1, everything());
    link.message(1, 1, "go");
    link.allow(1);
    link.hear(1, is_done);
    // its owner is lost, and the prompt is kept for the next command
    let owner = written(&home.machine.root().join("owner"));
    kill(terminal_monitor(&owner), "-KILL");
    kill(owner.parse().unwrap(), "-KILL");
    within(LIMIT, "the owner ends", || !alive(&owner));
    link.chat(1, json!({"command": {"id": 2, "line": "terminals"}}));
    let said = link.hear(1, |line| matches!(line, FromWaja::Reply { .. }));
    let Some(FromWaja::Reply { output, .. }) = said.last() else {
        panic!("no reply")
    };
    assert!(output.contains("[saved prompt"), "{output:?}");
    link.leave();
    home.until("the keeper ends", Home::is_gone);
}

#[test]
fn an_older_keeper_retires_once_it_has_no_work() {
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![reply]);
    let old = json!({"test": {"version": "0.0.1"}});
    let mut link = Link::with(&home, KEY, old);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    link.leave();
    let before = home.pid();

    let mut link = Link::start(&home);
    let held = match link.next() {
        Some(FromKeeper::Welcome { version, chats, .. }) => {
            assert_eq!(version, "0.0.1");
            chats
        }
        other => panic!("{other:?}"),
    };
    link.attach(1, &held[0]);
    link.caught(1);
    go.send(()).unwrap();
    link.hear(1, is_done);
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 1, said: None }));
    assert_eq!(link.next(), Some(FromKeeper::Retired {}));
    match link.next() {
        Some(FromKeeper::Welcome { version, chats, .. }) => {
            assert_eq!((version.as_str(), chats.len()), (env!("CARGO_PKG_VERSION"), 0));
        }
        other => panic!("{other:?}"),
    }
    assert_ne!(home.pid(), before);
    // and the new one takes chats
    link.open(&home, 1, asks());
    link.hear(1, is_session);
    link.leave();
}

/// A chat that waits for an answer may keep an old one there for days.
#[test]
fn an_older_keeper_sends_rounds_as_long_as_it_has_to_stay() {
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![reply]);
    let old = json!({"test": {"version": "0.0.1", "idle": SOON}});
    let mut link = Link::with(&home, KEY, old);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    link.leave();
    let before = home.pid();
    let mut link = Link::start(&home);
    link.welcome();
    sends(&home, "a1", "every 30m", "look", 0);
    link.say(&ToKeeper::Schedules {});
    home.until("the round goes out", |home| home.said("a1").len() == 2);
    assert_eq!(home.pid(), before);
    go.send(()).unwrap();
    home.until("the next one is there", |home| {
        home.socket().exists() && home.keeper("status").1.contains(env!("CARGO_PKG_VERSION"))
    });
}

#[test]
fn an_older_keeper_does_not_stay_for_a_round_that_is_to_come() {
    let home = Home::new(vec![]);
    sends(&home, "a1", "every 30m", "look", 25);
    let mut link = Link::with(&home, KEY, json!({"test": {"version": "0.0.1", "idle": SOON}}));
    link.welcome();
    home.until("the keeper has it", Home::is_open);
    link.leave();
    let link = Link::start(&home);
    home.until("the next one is there", |home| {
        home.socket().exists() && home.keeper("status").1.contains(env!("CARGO_PKG_VERSION"))
    });
    home.until("and it has the chat", Home::is_open);
    link.leave();
}

#[test]
fn two_links_at_once_start_one_keeper() {
    let home = Home::new(vec![]);
    let mut links = [Link::start(&home), Link::start(&home), Link::start(&home)];
    for link in &mut links {
        link.welcome();
    }
    let pid = home.pid();
    let mut there = 0;
    for link in &mut links {
        let _ = writeln!(link.input.as_mut().unwrap(), "{}", encode_to_keeper(&ToKeeper::List {}));
        there += usize::from(matches!(link.next(), Some(FromKeeper::Chats(_))));
    }
    assert_eq!(there, 1, "one app at a time");
    assert_eq!(home.pid(), pid);
    std::thread::sleep(Duration::from_millis(1100)); // those that lost look for a second whether it ends
}

#[test]
fn a_link_that_only_starts_the_keeper_ends_at_once() {
    let home = Home::new(vec![]);
    let mut link = Link::with(&home, KEY, json!({"only_start": true}));
    assert!(matches!(link.next(), Some(FromKeeper::Status { .. })));
    assert_eq!(link.next(), None);
    assert_eq!(link.child.wait().unwrap().code(), Some(0));
    assert_eq!(home.keeper("status").1.trim_end(), counts(0, 0));
    // and when there is one, nobody else loses it
    let mut app = Link::start(&home);
    app.welcome();
    let mut link = Link::with(&home, KEY, json!({"only_start": true}));
    assert!(matches!(link.next(), Some(FromKeeper::Status { .. })));
    assert_eq!(link.next(), None);
    app.say(&ToKeeper::List {});
    assert_eq!(app.next(), Some(FromKeeper::Chats(vec![])));
}

#[test]
fn an_app_with_another_key_hears_how_much_there_is_and_may_stop_it() {
    let (home, link) = with_a_question();
    link.leave();
    let mut link = Link::with(&home, OTHER_KEY, json!({}));
    let version = env!("CARGO_PKG_VERSION").to_string();
    assert_eq!(
        link.next(),
        Some(FromKeeper::Refused {
            version: version.clone(),
            working: 1,
            waiting: 1
        })
    );
    link.say(&ToKeeper::List {}); // of which it hears nothing
    link.say(&ToKeeper::Status {});
    assert_eq!(
        link.next(),
        Some(FromKeeper::Status {
            version,
            working: 1,
            waiting: 1
        })
    );
    link.say(&ToKeeper::StopAll {});
    assert_eq!(link.next(), Some(FromKeeper::Stopped {}));
    assert_eq!(link.next(), None);
    assert!(home.is_gone() && !home.machine.root().join("made").exists());
    let mut link = Link::with(&home, OTHER_KEY, json!({}));
    assert_eq!(link.welcome(), []);
}

#[test]
fn a_chat_that_cannot_begin_says_why() {
    let home = Home::new(vec![]);
    let mut link = Link::start(&home);
    link.welcome();
    let open = |chat: Option<&str>, cwd: PathBuf| {
        ToKeeper::Open(OpenChat {
            number: 4,
            chat: chat.map(str::to_string),
            agent: None,
            cwd: cwd.display().to_string(),
            every: false,
            permissions: asks(),
        })
    };
    link.say(&open(None, home.machine.root().join("nowhere")));
    match link.next() {
        Some(FromKeeper::Gone { number: 4, said }) => assert!(said.unwrap().contains("nowhere")),
        other => panic!("{other:?}"),
    }
    link.say(&open(Some("nochat"), home.machine.root()));
    match link.next() {
        Some(FromKeeper::Gone { number: 4, said }) => assert!(said.unwrap().contains("nochat")),
        other => panic!("{other:?}"),
    }
    // the same number is free again, and a chat that is closed can be opened at once
    link.say(&open(None, home.machine.root()));
    let said = link.hear(4, is_session);
    let Some(FromWaja::Session { id, .. }) = said.first() else {
        panic!("{said:?}")
    };
    link.message(4, 1, "go");
    link.hear(4, is_done);
    link.say(&ToKeeper::Close { number: 4 });
    link.say(&ToKeeper::Open(OpenChat {
        number: 5,
        chat: Some(id.clone()),
        agent: None,
        cwd: home.machine.root().display().to_string(),
        every: false,
        permissions: asks(),
    }));
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 4, said: None }));
    link.hear(5, is_session);
}

/// What the app asks for is not kept in a file, an argument or the environment of a chat.
#[test]
fn the_key_stays_in_the_pipes() {
    let home = Home::new(vec![runs("env > seen; ps -ww -o args= -p $PPID >> seen")]);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, everything());
    link.message(1, 1, "go");
    link.allow(1); // the environment is secret in every mode
    link.hear(1, is_done);
    let seen = std::fs::read_to_string(home.machine.root().join("seen")).unwrap();
    assert!(seen.contains("pipe 2 keeper"), "{}", seen.len());
    assert!(!seen.contains(KEY));
    let mut folders = vec![home.machine.root(), home.folder()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                folders.push(entry.path());
            } else if kind.is_file() {
                let text = std::fs::read(entry.path()).unwrap();
                assert!(
                    !String::from_utf8_lossy(&text).contains(KEY),
                    "{}",
                    entry.path().display()
                );
            }
        }
    }
}

// ---- rounds ----

/// Seconds from now, as a schedule has them.
fn seconds(more: i64) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    now.as_secs() as i64 + more
}

/// A saved chat that sends this at that time, given in seconds from now. Its folder is that of the user.
fn sends(home: &Home, id: &str, when: &str, text: &str, more: i64) {
    let folder = home.machine.home().join("chats").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    let cwd = home.machine.root().display().to_string();
    let entry = json!({"when": when, "text": text, "next": seconds(more)});
    let meta = json!({"id": id, "created": "2026-12-26 10:00:00", "cwd": cwd, "schedules": [entry]});
    for (name, text) in [
        ("meta.json", meta.to_string()),
        ("inputs.json", "[]".into()),
        ("scrollback.jsonl", String::new()),
        ("messages.jsonl", String::new()),
    ] {
        std::fs::write(folder.join(name), text).unwrap();
    }
}

impl Home {
    fn schedules(&self) -> Vec<waja_protocol::ScheduleItem> {
        match self.query("schedules") {
            Query::Schedules(items) => items,
            other => panic!("{other:?}"),
        }
    }

    /// The only one of a chat.
    fn schedule(&self, chat: &str) -> waja_protocol::ScheduleItem {
        let mut items = self.schedules().into_iter().filter(|item| item.chat == chat);
        items.next().unwrap_or_else(|| panic!("{chat} has none"))
    }

    /// What a chat said, as `role: text`.
    fn said(&self, chat: &str) -> Vec<String> {
        let Query::Chat(chat) = self.query(&format!("chat {chat}")) else {
            panic!("no chat")
        };
        let text = |item: &waja_protocol::Item| match item {
            waja_protocol::Item::User { text } => format!("user: {text}"),
            waja_protocol::Item::Assistant { text, .. } => format!("model: {text}"),
            other => format!("{other:?}"),
        };
        chat.items.iter().map(text).collect()
    }

    /// Starts a keeper and hangs up.
    fn with_keeper(self) -> Home {
        let mut link = Link::with(&self, KEY, json!({"test": {"idle": SOON}}));
        link.welcome();
        link.leave();
        self
    }
}

#[test]
fn a_schedule_goes_out_with_no_app() {
    let home = Home::new(vec![at_once(chat_text("รายงาน").body)]);
    sends(&home, "a1", "daily 09:00", "สรุปงาน", 2);
    let home = home.with_keeper();
    // it is open a moment before it says for whom
    home.until("the chat is opened ahead of its time", |home| {
        let item = home.chats().remove(0);
        item.open && item.holder.as_deref() == Some("keeper")
    });
    home.until("it has its answer", |home| home.said("a1").len() == 2);
    assert_eq!(home.said("a1"), ["user: สรุปงาน", "model: รายงาน"]);
    home.until("the chat is closed", |home| !home.chats()[0].open);
    let item = home.schedule("a1");
    assert!(item.next > seconds(0), "it waits for the next day");
    assert!(item.last.is_some() && item.missed.is_none(), "{item:?}");
    // it stays for the next day, until there is none
    std::thread::sleep(Duration::from_millis(SOON * 2));
    assert!(!home.is_gone());
    let mut link = Link::start(&home);
    assert_eq!(link.welcome(), []);
    let meta = home.machine.home().join("chats/a1/meta.json");
    let mut value: Value = serde_json::from_str(&std::fs::read_to_string(&meta).unwrap()).unwrap();
    value.as_object_mut().unwrap().shift_remove("schedules");
    std::fs::write(meta, value.to_string()).unwrap();
    link.say(&ToKeeper::Schedules {});
    link.leave();
    home.until("the keeper ends", Home::is_gone);
}

/// The one that the app opened last with every right may do its work. The other one, of which nobody has
/// said anything, asks.
#[test]
fn a_scheduled_round_has_the_permissions_of_the_last_use() {
    let made = |name: &str| runs(&format!("echo made > {name}"));
    let home = Home::new(vec![made("first"), at_once(chat_text("ok").body), made("second")]);
    let mut link = Link::with(&home, KEY, json!({"test": {"idle": SOON}}));
    link.welcome();
    let unasked = Permissions {
        allow_all_commands: true,
        ..everything()
    };
    sends(&home, "free", "every 30m", "go", 1000);
    sends(&home, "new", "every 30m", "go", 1000);
    link.say(&ToKeeper::Open(OpenChat {
        number: 1,
        chat: Some("free".into()),
        agent: None,
        cwd: home.machine.root().display().to_string(),
        every: false,
        permissions: unasked,
    }));
    link.hear(1, is_session);
    link.say(&ToKeeper::Close { number: 1 });
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 1, said: None }));
    sends(&home, "free", "every 30m", "go", 0);
    link.say(&ToKeeper::Schedules {});
    link.leave();
    let root = home.machine.root();
    home.until("it does its work", |_| root.join("first").exists());
    home.until("its chat is closed", |home| home.chats().iter().all(|chat| !chat.open));
    sends(&home, "new", "every 30m", "go", 0);
    let mut link = Link::start(&home);
    link.welcome();
    link.say(&ToKeeper::Schedules {});
    link.leave();
    home.until("it asks", |home| home.keeper("status").1.trim_end() == counts(1, 1));
    assert!(!root.join("second").exists());
}

/// What the app does not know by itself: a chat works, and it did not open it.
#[test]
fn an_app_is_told_of_the_chats_that_the_keeper_opens() {
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![reply]);
    sends(&home, "a1", "at 09:00", "go", 1);
    let mut link = Link::start(&home);
    link.welcome(); // which may have it already
    let mut told = |so: &dyn Fn(&[Held]) -> bool| loop {
        match link.next() {
            Some(FromKeeper::Chats(chats)) if so(&chats) => return chats,
            Some(FromKeeper::Chats(_)) => {}
            other => panic!("{other:?}"),
        }
    };
    let chats = told(&|chats| chats.iter().any(|chat| chat.working && chat.at.is_some()));
    assert_eq!((chats.len(), chats[0].chat.as_deref()), (1, Some("a1")));
    go.send(()).unwrap();
    told(&|chats| chats.iter().all(|chat| !chat.working));
    assert_eq!(home.schedules(), [], "it comes once");
}

/// The keeper opens the chat half a minute before its time. The user may want it just then.
#[test]
fn a_chat_that_waits_for_its_round_is_free_for_the_app() {
    let home = Home::new(vec![at_once(chat_text("done").body)]);
    sends(&home, "soon", "at 09:00", "go", 4);
    let mut link = Link::start(&home);
    assert_eq!(link.welcome(), []);
    home.until("the keeper has it", Home::is_open);
    link.say(&ToKeeper::List {});
    assert_eq!(link.next(), Some(FromKeeper::Chats(vec![])), "nothing goes on there");
    link.say(&ToKeeper::Open(OpenChat {
        number: 1,
        chat: Some("soon".into()),
        agent: None,
        cwd: home.machine.root().display().to_string(),
        every: false,
        permissions: asks(),
    }));
    let said = link.hear(1, is_done);
    assert!(is_session(&said[0]), "{said:?}");
    assert!(
        said.iter()
            .any(|line| matches!(line, FromWaja::Turn { why: Why::Schedule, .. })),
        "{said:?}"
    );
    assert_eq!(home.schedules(), [], "it comes once");
}

/// The keeper ends its own program of the chat first. What the user says until then has to wait.
#[test]
fn what_is_said_to_a_chat_that_waits_for_its_round_is_not_lost() {
    let home = Home::new(vec![at_once(chat_text("done").body)]);
    sends(&home, "soon", "at 09:00", "go", 25);
    let mut link = Link::start(&home);
    link.welcome();
    home.until("the keeper has it", Home::is_open);
    link.open_saved(&home, 1, "soon", asks());
    link.message(1, 1, "hello");
    let said = link.hear(1, is_done);
    assert!(
        said.iter()
            .any(|line| matches!(line, FromWaja::Turn { why: Why::Message, .. })),
        "{said:?}"
    );
    assert_eq!(home.said("soon"), ["user: hello", "model: done"]);
    link.say(&ToKeeper::Close { number: 1 });
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 1, said: None }));
    // and neither is that the chat is to be closed
    home.until("the keeper has it again", Home::is_open);
    link.open_saved(&home, 2, "soon", asks());
    link.say(&ToKeeper::Close { number: 2 });
    loop {
        match link.next() {
            Some(FromKeeper::Gone { number, said }) => break assert_eq!((number, said), (2, None)),
            Some(FromKeeper::Chat { .. }) => {}
            other => panic!("{other:?}"),
        }
    }
    link.leave();
}

/// The same when the user quits right after it, and another app comes with numbers of its own.
#[test]
fn what_is_said_just_before_the_app_goes_is_not_lost() {
    for comes_back in [false, true] {
        let home = Home::new(vec![at_once(chat_text("done").body)]);
        sends(&home, "soon", "at 09:00", "go", 25);
        let mut link = Link::start(&home);
        link.welcome();
        home.until("the keeper has it", Home::is_open);
        link.open_saved(&home, 1, "soon", asks());
        link.message(1, 1, "hello");
        link.leave();
        let other = comes_back.then(|| {
            let mut link = Link::start(&home);
            link.open(&home, 1, asks());
            link
        });
        home.until("it has its answer", |home| home.said("soon").len() >= 2);
        assert_eq!(home.said("soon")[..2], ["user: hello", "model: done"]);
        drop(other);
    }
}

/// The user has chosen a mode that asks, and has said nothing in the chat since.
#[test]
fn a_round_may_do_no_more_than_the_user_allows_by_now() {
    let home = Home::new(vec![runs("echo made > made"), runs("echo made > made")]);
    let mut link = Link::with(&home, KEY, json!({"test": {"idle": SOON}}));
    link.welcome();
    let unasked = Permissions {
        allow_all_commands: true,
        ..everything()
    };
    let rights = |permissions: &Permissions| {
        ToKeeper::Rights(Rights {
            every: false,
            permissions: permissions.clone(),
        })
    };
    sends(&home, "free", "every 30m", "go", 1000);
    link.say(&rights(&unasked));
    link.open_saved(&home, 1, "free", unasked.clone());
    link.hear(1, is_session);
    // its program is still there with the rights that it had: the round waits until that is gone
    link.say(&rights(&asks()));
    sends(&home, "free", "every 30m", "go", 0);
    link.say(&ToKeeper::Schedules {});
    std::thread::sleep(Duration::from_millis(1000));
    assert_eq!(home.keeper("status").1.trim_end(), counts(0, 0));
    link.say(&ToKeeper::Close { number: 1 });
    link.leave();
    home.until("it asks", |home| home.keeper("status").1.trim_end() == counts(1, 1));
    assert!(!home.machine.root().join("made").exists());
}

/// A chat that is open for its round when the user chooses is opened anew.
#[test]
fn a_chat_that_waits_for_its_round_gets_the_new_rights() {
    let home = Home::new(vec![runs("echo made > made")]);
    let mut link = Link::with(&home, KEY, json!({"test": {"idle": SOON}}));
    link.welcome();
    let unasked = Permissions {
        allow_all_commands: true,
        ..everything()
    };
    sends(&home, "free", "every 30m", "go", 1000);
    link.open_saved(&home, 1, "free", unasked);
    link.hear(1, is_session);
    link.say(&ToKeeper::Close { number: 1 });
    assert_eq!(link.next(), Some(FromKeeper::Gone { number: 1, said: None }));
    sends(&home, "free", "every 30m", "go", 5);
    link.say(&ToKeeper::Schedules {});
    home.until("the keeper has it", Home::is_open);
    link.say(&ToKeeper::Rights(Rights {
        every: false,
        permissions: asks(),
    }));
    link.leave();
    home.until("it asks", |home| home.keeper("status").1.trim_end() == counts(1, 1));
    assert!(!home.machine.root().join("made").exists());
}

#[test]
fn a_chat_that_cannot_be_opened_is_told_as_missed() {
    let home = Home::new(vec![]);
    sends(&home, "gone", "daily 09:00", "x", 0);
    sends(&home, "once", "at 09:00", "x", 0);
    sends(&home, "broken", "every 30m", "x", 0);
    for id in ["gone", "once"] {
        let file = home.machine.home().join(format!("chats/{id}/meta.json"));
        let text = std::fs::read_to_string(&file).unwrap();
        let there = home.machine.root().display().to_string();
        std::fs::write(&file, text.replace(&there, "/not/there")).unwrap();
    }
    std::fs::write(home.machine.home().join("chats/broken/messages.jsonl"), "no json\n").unwrap();
    let before = home.schedule("once").next;
    let home = home.with_keeper();
    home.until("all are missed, and wait for their next time", |home| {
        let told = |item: &waja_protocol::ScheduleItem| item.missed.is_some();
        let waits = |item: &waja_protocol::ScheduleItem| item.chat == "once" || item.next > seconds(60);
        home.schedules().iter().all(|item| told(item) && waits(item))
    });
    for (id, why) in [("gone", "/not/there"), ("once", "/not/there"), ("broken", "Invalid")] {
        let item = home.schedule(id);
        let missed = item.missed.unwrap();
        assert!(missed.why.contains(why), "{id}: {}", missed.why);
        if id == "once" {
            assert_eq!((item.next, missed.at), (before, before), "it stays for the user to see");
        }
    }
    home.until("no chat is open", |home| home.chats().iter().all(|chat| !chat.open));
}

#[test]
fn a_chat_that_a_terminal_has_is_left_alone() {
    let home = Home::new(vec![]);
    sends(&home, "a1", "daily 09:00", "x", 1);
    let locks = home.machine.home().join("locks");
    std::fs::create_dir_all(&locks).unwrap();
    let lock = waja_util::FileLock::try_exclusive(&locks.join("a1.lock"))
        .unwrap()
        .unwrap();
    let mut link = Link::start(&home);
    link.welcome();
    std::thread::sleep(Duration::from_millis(2500));
    link.say(&ToKeeper::Schedules {});
    link.say(&ToKeeper::List {});
    assert_eq!(link.next(), Some(FromKeeper::Chats(vec![])));
    assert_eq!(home.schedule("a1").missed, None, "the terminal may still send it");
    drop(lock);
    link.say(&ToKeeper::Schedules {});
    // that is written first, and then its next time
    home.until("it is missed", |home| {
        let item = home.schedule("a1");
        item.missed.is_some() && item.next > seconds(60)
    });
    assert_eq!(home.schedule("a1").missed.unwrap().why, "terminal");
    assert!(home.said("a1").is_empty());
}

// ---- when nobody watches ----

/// The same answer, which tells what the request took of the model.
fn costs(body: &str, input: u64, output: u64) -> String {
    let usage = json!({"prompt_tokens": input, "completion_tokens": output, "total_tokens": input + output});
    let last = json!({"choices": [], "usage": usage});
    assert!(body.contains("data: [DONE]"));
    body.replace("data: [DONE]", &format!("data: {last}\n\ndata: [DONE]"))
}

/// With these settings, and with times that are over soon.
fn soon(settings: Value) -> Value {
    json!({"settings": settings, "test": {"idle": SOON, "notes": 50}})
}

impl Home {
    fn limit(&self, chat: &str) -> Option<Ceiling> {
        match self.query(&format!("chat {chat}")) {
            Query::Chat(chat) => chat.limit,
            other => panic!("{other:?}"),
        }
    }

    /// A program in the place of Waja.app, which writes down how it was called.
    fn app(&self) -> PathBuf {
        let app = self.machine.root().join("App");
        std::fs::write(&app, "#!/bin/sh\necho \"$@\" >> \"$(dirname \"$0\")/called\"\n").unwrap();
        std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o700)).unwrap();
        app
    }

    fn called(&self) -> String {
        std::fs::read_to_string(self.machine.root().join("called")).unwrap_or_default()
    }

    fn is_open(&self) -> bool {
        self.chats().iter().any(|chat| chat.open)
    }
}

#[test]
fn a_turn_at_its_ceiling_stops_and_can_go_on() {
    let (mut first, go) = in_two("one ", "");
    let step = json!({"command": "echo made > made; sleep 300"}).to_string();
    let step = chat_tool_calls(&[("c1", "terminal", &step)]).body;
    first.tail = first.tail.map(|(wait, _)| (wait, costs(&step, 700, 400)));
    let home = Home::new(vec![first, at_once(costs(&chat_text("again").body, 5000, 5000))]);
    let mut link = Link::with(&home, KEY, soon(json!({"tokens": 1000, "awake": false})));
    link.welcome();
    let unasked = Permissions {
        allow_all_commands: true,
        ..everything()
    };
    link.open(&home, 1, unasked.clone());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    link.leave();
    let id = home.chats()[0].id.clone();
    assert_eq!(home.limit(&id), None);
    go.send(()).unwrap();
    home.until("it is stopped", |home| home.limit(&id) == Some(Ceiling::Tokens));
    home.until("its chat is closed", |home| !home.is_open());

    let mut link = Link::with(&home, KEY, soon(json!({"tokens": 1000, "awake": false})));
    link.welcome();
    link.say(&ToKeeper::Open(OpenChat {
        number: 2,
        chat: Some(id.clone()),
        agent: None,
        cwd: home.machine.root().display().to_string(),
        every: false,
        permissions: unasked,
    }));
    link.hear(2, is_session);
    link.chat(2, json!({"continue": {}}));
    // there is an app now, so it may take what it needs
    link.hear(2, is_done);
    assert_eq!(home.limit(&id), None);
    link.leave();
}

/// As at the end of a day: the turn does not go on by itself, and what was said is there.
#[test]
fn a_signal_to_end_closes_the_chats_as_usual() {
    let (reply, _go) = in_two("one ", "two");
    let home = Home::new(vec![runs("echo made > made"), reply]);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "first");
    link.hear(1, is_ask);
    link.open(&home, 2, asks());
    link.message(2, 1, "second");
    link.hear(2, is_delta);
    link.leave();
    kill(home.pid().parse().unwrap(), "-TERM");
    within(Duration::from_secs(4), "the keeper ends", || home.is_gone());
    assert!(!home.is_open());
    let mut said: Vec<Vec<String>> = home.chats().iter().map(|chat| home.said(&chat.id)).collect();
    said.sort();
    assert_eq!(
        (said[0][0].as_str(), said[1][0].as_str()),
        ("user: first", "user: second")
    );
    let mut link = Link::start(&home);
    assert_eq!(link.welcome(), []);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!home.is_open() && !home.machine.root().join("made").exists());
}

#[test]
fn the_app_is_told_a_count_and_no_words() {
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![runs("echo made > made"), reply, runs("echo made > made")]);
    let mut more = soon(json!({"awake": false}));
    more["app"] = home.app().display().to_string().into();
    let mut link = Link::with(&home, KEY, more.clone());
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "secret words");
    link.hear(1, is_ask);
    link.leave();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(home.called(), "", "the user saw this question before leaving");
    let mut link = Link::start(&home);
    let held = link.welcome();
    link.attach(1, &held[0]);
    let (_, said) = link.caught(1);
    link.chat(1, json!({"answer": {"id": asked(&said), "allow": "no"}}));
    link.hear(1, is_delta);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(home.called(), "", "the app is there");
    link.leave();
    go.send(()).unwrap();
    home.until("it is told", |home| !home.called().is_empty());
    assert_eq!(home.called(), "--notify waiting=0 done=1\n");
    let first = home.called();
    // a question that comes while nobody is there
    sends(&home, "later", "at 09:00", "secret", 0);
    let mut link = Link::with(&home, KEY, more);
    link.welcome();
    link.say(&ToKeeper::Schedules {});
    link.leave();
    home.until("it asks", |home| home.called() != first);
    assert_eq!(home.called(), first + "--notify waiting=1 done=0\n");
}

#[test]
fn chats_go_on_when_the_program_of_the_app_is_gone() {
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![reply]);
    let mut more = soon(json!({"awake": false}));
    more["app"] = "/not/there/Waja".into();
    let mut link = Link::with(&home, KEY, more);
    link.welcome();
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    link.leave();
    go.send(()).unwrap();
    home.until("the keeper ends by itself", Home::is_gone);
    let id = home.chats()[0].id.clone();
    assert_eq!(home.said(&id).len(), 2);
}

/// Where the system has a program for it.
#[test]
fn the_computer_stays_awake_only_while_there_is_work() {
    if !std::path::Path::new("/usr/bin/caffeinate").exists() {
        return;
    }
    let (reply, go) = in_two("one ", "two");
    let home = Home::new(vec![reply, runs("echo made > made")]);
    let mut link = Link::with(&home, KEY, soon(json!({"awake": true})));
    link.welcome();
    let keeper = home.pid();
    let awake = || {
        let found = std::process::Command::new("/usr/bin/pgrep")
            .args(["-P", &keeper, "-x", "caffeinate"])
            .output();
        found.unwrap().status.success()
    };
    assert!(!awake());
    link.open(&home, 1, asks());
    link.message(1, 1, "go");
    link.hear(1, is_delta);
    within(LIMIT, "it is awake", awake);
    link.say(&ToKeeper::Settings(KeeperSettings {
        awake: false,
        ..KeeperSettings::default()
    }));
    within(LIMIT, "it was switched off", || !awake());
    link.say(&ToKeeper::Settings(KeeperSettings::default()));
    within(LIMIT, "it is awake again", awake);
    go.send(()).unwrap();
    link.hear(1, is_done);
    within(LIMIT, "it may sleep", || !awake());
    link.message(1, 2, "ask me");
    link.hear(1, is_ask);
    within(LIMIT, "who waits for the user does not work", || !awake());
}

/// A line to a chat and its answer, there and back through the link and the keeper.
#[test]
fn a_message_passes_within_ten_milliseconds() {
    let home = Home::new(vec![]);
    let mut link = Link::start(&home);
    link.welcome();
    link.open(&home, 1, asks());
    link.hear(1, is_session);
    let mut took: Vec<Duration> = (1..=200)
        .map(|id| {
            let begun = Instant::now();
            link.chat(1, json!({"turn_access": {"id": id, "generation": 9, "enabled": true}}));
            link.hear(1, |line| matches!(line, FromWaja::Reply { id: of, .. } if *of == id));
            begun.elapsed()
        })
        .collect();
    took.sort();
    assert!(
        took[100] < Duration::from_millis(10),
        "{:?}, at most {:?}",
        took[100],
        took[199]
    );
}
