//! The way to `waja` as child programs: one for each open chat, and one for each short command.
//!
//! What a child reads and writes goes over sockets, not pipes. A wait on a socket can have a limit,
//! and ends when the socket is shut, also while something that the child started holds the other end
//! and goes on. So no thread here waits for anything but the child itself, and none stays behind it.

use std::collections::{BTreeMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use waja_app::port::{
    AgentOrder, Call, ConnectApp, Done, Incoming, Link, Open, Port, RoomEdit, ScheduleOrder, Secret, Sink,
};
use waja_app::views::unfit::Unfit;
use waja_app::words;
use waja_protocol::{AgentNote, ToWaja, decode_from, encode_to};

/// What `waja` answers to `pipe --check`: the protocol this app speaks.
const SPEAKS: &str = "waja pipe 2";

/// How long the program of a chat has to end once its input is closed.
pub(crate) const GRACE: Duration = Duration::from_secs(3);
/// How long a short command may take: `query models` waits for the provider.
const CALL: Duration = Duration::from_secs(60);
/// How long the source of a package may take: a repository is read, and it may be far away.
const FAR: Duration = Duration::from_secs(120);
/// How long an app may take to be connected. `waja` itself waits three minutes for the user to sign in.
const SIGN_IN: Duration = Duration::from_secs(300);
/// The same for a provider that the user signs in to, where `waja` waits for fifteen.
const SIGN_IN_TO_PROVIDER: Duration = Duration::from_secs(16 * 60);
/// How long to wait before a `waja` that did not start is started again.
const AGAIN: Duration = Duration::from_secs(1);

/// How often a program that says nothing is looked at: whether it has ended, or is to be ended.
const GLANCE: Duration = Duration::from_millis(500);
/// What is still read of an ended program: it is in the socket already, ahead of what something else
/// may write there. So many bytes are more than a socket holds, and so long is more than it takes to
/// read them. The time that a sink takes does not count.
const HELD: usize = 4 * 1024 * 1024;
const LEFT: Duration = Duration::from_secs(1);

/// The most bytes of one line of a chat, and of the output of a short command.
pub(crate) const MOST: usize = 64 * 1024 * 1024;
/// The most bytes of a line on stderr that is looked at.
const MOST_SAID: usize = 64 * 1024;

/// Starts `waja` at `program` with the variables of `env` and no others.
#[derive(Clone)]
pub struct Processes {
    program: PathBuf,
    env: Vec<(String, String)>,
    changes: Arc<Mutex<Changes>>,
}

/// A short command, its folder and who gets the answer.
type Work = (Call, String, Done);

/// The commands that change something. They run one after another, in the order they were called:
/// two of them would write the same files, and the last one called is to count.
#[derive(Default)]
struct Changes {
    waiting: VecDeque<Work>,
    /// Whether a thread runs them.
    runs: bool,
}

impl Port for Processes {
    fn may_have_keeper(&self) -> bool {
        false
    }

    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String> {
        let mut args = vec!["--isolated"];
        if let Some(id) = &open.chat {
            args.extend(["resume", id]);
        }
        let mut permissions = open.permissions;
        permissions.always_ask |= open.every;
        let policy = permissions.argument();
        let agent = open.agent.map(|id| format!("agent={id}"));
        args.extend(["pipe", "2"]);
        args.extend(agent.as_deref());
        args.push(&policy);
        let program = Program::start(&self.program, &args, &self.env, Path::new(&open.cwd))?;
        let (lines, queue) = mpsc::channel();
        let closing = Closing::default();
        let (input, closes) = (program.input.clone(), closing.clone());
        let writer = spawn(move || write(&input, queue, &closes)).map_err(not_started)?;
        let (wakes, closes) = (lines.clone(), closing.clone());
        spawn(move || {
            let said = read(program, &closes, &sink);
            let _ = wakes.send(None);
            let _ = writer.join();
            sink(Incoming::Gone { said }); // nothing is left of the program but this
        })
        .map_err(not_started)?;
        Ok(Box::new(Chat { lines, closing }))
    }

    fn call(&self, call: Call, cwd: &str, done: Done) {
        let work = (call, cwd.to_string(), done);
        // a server may take its time, and nothing that was set waits for it
        let back = if work.0.only_asks() {
            self.run_beside(work)
        } else {
            self.run_in_turn(work)
        };
        if let Err((done, error)) = back {
            done(Err(not_started(error)));
        }
    }

    fn connect_app(
        &self,
        order: ConnectApp,
        cwd: &str,
        visit: Box<dyn FnOnce(String) + Send>,
        done: Done,
    ) -> Option<Box<dyn Send>> {
        let (processes, cwd) = (self.clone(), cwd.to_owned());
        let gives_up = Closing::default();
        let given_up = gives_up.clone();
        // a thread that does not start drops what it was given, so it is told whom to answer once it runs
        let (sends, answers) = mpsc::channel::<Done>();
        let started = spawn(move || {
            if let Ok(done) = answers.recv() {
                done(processes.connect(order, &cwd, visit, &given_up));
            }
        });
        match started {
            Ok(_) => drop(sends.send(done)),
            Err(error) => done(Err(not_started(error))),
        }
        Some(Box::new(Connection(gives_up)))
    }

    fn follow_up(&self, cwd: &str, user: &str, answer: &str, done: Done) -> bool {
        self.predict(
            "follow-up",
            &serde_json::json!({"user": user, "answer": answer}),
            cwd,
            done,
        )
    }

    fn title(&self, cwd: &str, user: &str, done: Done) -> bool {
        self.predict("title", &serde_json::json!({"user": user}), cwd, done)
    }

    fn draft_agent(&self, cwd: &str, name: &str, job: &str, done: Done) -> bool {
        let input = serde_json::json!({"name": name, "job": job});
        self.predict("draft-agent", &input, cwd, done)
    }
}

impl Processes {
    pub fn new(program: PathBuf, env: Vec<(String, String)>) -> Processes {
        let changes = Arc::default();
        Processes { program, env, changes }
    }

    /// Asks the model something small in a process of its own, which knows no chat and has no tools.
    fn predict(&self, what: &'static str, input: &serde_json::Value, cwd: &str, done: Done) -> bool {
        let processes = self.clone();
        let cwd = cwd.to_owned();
        let input = input.to_string();
        spawn(move || {
            let result = processes.run_command(&["query", what], Some(&input), &cwd, false, Duration::from_secs(25));
            done(result);
        })
        .is_ok()
    }

    fn work(&self, (call, cwd, done): Work) {
        done(self.run(&call, &cwd, if call.goes_far() { FAR } else { CALL }));
    }

    /// Runs a command on a thread of its own. Without one, who gets the answer comes back.
    fn run_beside(&self, work: Work) -> Result<(), (Done, std::io::Error)> {
        let processes = self.clone();
        // a thread that does not start drops what it was given, so it is given the work once it runs
        let (sends, given) = mpsc::channel::<Work>();
        let started = spawn(move || {
            if let Ok(work) = given.recv() {
                processes.work(work);
            }
        });
        match started {
            Ok(_) => {
                let _ = sends.send(work);
                Ok(())
            }
            Err(error) => Err((work.2, error)),
        }
    }

    /// Runs a command behind those that were called before it.
    fn run_in_turn(&self, work: Work) -> Result<(), (Done, std::io::Error)> {
        let mut changes = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        if !changes.runs {
            let processes = self.clone();
            let started = spawn(move || {
                while let Some(work) = processes.next_change() {
                    // who gets an answer may fail with it: the others behind it still run
                    let _ = catch_unwind(AssertUnwindSafe(|| processes.work(work)));
                }
            });
            if let Err(error) = started {
                return Err((work.2, error));
            }
            changes.runs = true;
        }
        changes.waiting.push_back(work);
        Ok(())
    }

    /// The next command that changes something. Without one the thread that asks is done.
    fn next_change(&self) -> Option<Work> {
        let mut changes = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        let next = changes.waiting.pop_front();
        changes.runs = next.is_some();
        next
    }

    /// Connects an app, in a program of its own. It tells first where the user signs in, if they have to,
    /// and at last what the app is now.
    fn connect(
        &self,
        order: ConnectApp,
        cwd: &str,
        visit: Box<dyn FnOnce(String) + Send>,
        given_up: &Closing,
    ) -> Result<String, String> {
        let late = Instant::now()
            + match order.provider {
                Some(_) => SIGN_IN_TO_PROVIDER,
                None => SIGN_IN,
            };
        let until = || given_up.get().copied().unwrap_or(late);
        // the key is on the input alone, and with it what the user wrote
        let key = order.key.as_ref().map(|key| key.reveal());
        let given = [
            ("key", key),
            ("url", order.url.as_deref()),
            ("title", order.title.as_deref()),
        ];
        let given: BTreeMap<&str, &str> = given
            .into_iter()
            .filter_map(|(name, text)| Some((name, text?)))
            .collect();
        let given = Secret::new(serde_json::to_string(&given).map_err(|error| error.to_string())?);
        let args: Vec<&str> = match &order.provider {
            Some(provider) => vec!["account", "connect", provider],
            None => ["app", "connect"].into_iter().chain(order.id.as_deref()).collect(),
        };
        let mut program = self.start_in(&args, Path::new(cwd))?;
        let given_to_it = order.provider.is_none().then(|| given.reveal());
        program.tell(given_to_it, late);
        drop((order, given));
        let (mut visit, mut last) = (Some(visit), Vec::new());
        let mut heard = |line: &[u8]| {
            let told: serde_json::Value = serde_json::from_slice(line).unwrap_or_default();
            match told["visit"]["url"].as_str() {
                Some(url) => {
                    if let Some(visit) = visit.take() {
                        visit(url.to_owned());
                    }
                }
                None if line.is_empty() => {}
                None => last = line.to_vec(),
            }
        };
        let mut lines = Lines::new(MOST);
        program.listen(|| Some(until()), |bytes| lines.take(bytes, &mut heard));
        lines.end(&mut heard);
        program.ended(until(), &last)
    }

    /// Starts a program in this folder, or in the home when it cannot be entered.
    fn start_in(&self, args: &[&str], cwd: &Path) -> Result<Program, String> {
        let start = |there: &Path| Program::start(&self.program, args, &self.env, there);
        // the system says whether it can be entered, by not starting the program
        start(cwd).or_else(|error| self.home().map_or(Err(error), start))
    }

    /// The program and all that it gets as its environment.
    pub(crate) fn starts(&self) -> (&Path, &[(String, String)]) {
        (&self.program, &self.env)
    }

    /// The home the programs get.
    fn home(&self) -> Option<&Path> {
        let home = self.env.iter().find(|(name, _)| name == "HOME");
        home.map(|(_, path)| Path::new(path)).filter(|home| home.is_dir())
    }

    /// Runs a short command in the folder `cwd`, or in the home when it cannot be entered, as before the
    /// first use, and gives what it printed, or why it failed. It
    /// blocks until the command has ended, for up to `limit`: then the command is ended.
    /// [`Port::call`] does the same on a thread of its own.
    pub fn run(&self, call: &Call, cwd: &str, limit: Duration) -> Result<String, String> {
        // what the user wrote goes on the input, as one line of JSON
        let json = match call {
            Call::SaveAgent { save, .. } => Some(save.value().to_string()),
            Call::Agent {
                what: AgentOrder::Remember(value),
                ..
            } => Some(serde_json::json!({"value": value}).to_string()),
            Call::Agent {
                what: AgentOrder::Keep(note) | AgentOrder::Forget(note),
                ..
            } => Some(as_read(note)),
            Call::Schedule { order, .. } => {
                let (what, when, text) = changed(order);
                Some(serde_json::json!({what: {"when": when, "text": text}}).to_string())
            }
            Call::ScheduleAgent { order, .. } => {
                let (cwd, when, text) = (&order.cwd, &order.when, &order.text);
                Some(serde_json::json!({"cwd": cwd, "when": when, "text": text}).to_string())
            }
            Call::Rules { sent } => Some(sent.json().to_string()),
            Call::SetApp { set, .. } => Some(set.value().to_string()),
            Call::CheckPackage { source } => Some(serde_json::json!({"source": source}).to_string()),
            Call::CheckUpdate { id } => Some(serde_json::json!({"id": id}).to_string()),
            Call::AddPackage { add, .. } => Some(add.value().to_string()),
            Call::SaveSkill { save, .. } => Some(save.value().to_string()),
            Call::SaveRoom { save, .. } => Some(save.value().to_string()),
            Call::EditRoom { what, .. } => Some(match what {
                RoomEdit::Keep(note) | RoomEdit::Forget(note) => as_read(note),
                RoomEdit::Remember(value) => serde_json::json!({"value": value}).to_string(),
                RoomEdit::Schedule { order, to } => {
                    let (what, when, text) = changed(order);
                    serde_json::json!({what: {"when": when, "text": text, "to": to}}).to_string()
                }
            }),
            _ => None,
        };
        let (args, input): (Vec<&str>, Option<&str>) = match call {
            Call::Query { what } => (["query"].into_iter().chain(what.split_whitespace()).collect(), None),
            Call::Rules { .. } => {
                let sent = json.as_deref().unwrap_or("{}");
                (vec!["query", "permissions", sent], None)
            }
            Call::Provider { name, url } if url.is_empty() => (vec!["provider", name], None),
            Call::Provider { name, url } => (vec!["provider", name, url], None),
            Call::Model { id } => (vec!["model", id], None),
            Call::Key { provider, key } => (vec!["key", "set", provider], Some(key.reveal())),
            Call::Trust { folder, on: true } => (vec!["trust", "only", folder], None),
            Call::Trust { folder, on: false } => (vec!["trust", "off", "only", folder], None),
            Call::Rename { chat, title } => (vec!["chat", "rename", chat], Some(title)),
            Call::Move { chat } => (vec!["chat", "move", chat], None),
            Call::Delete { chat } => (vec!["chat", "delete", chat], None),
            Call::SaveAgent { id, .. } => {
                let mut args = vec!["agent", "save"];
                args.extend(id.as_deref());
                (args, json.as_deref())
            }
            Call::Agent { id, what } => {
                let args = match what {
                    AgentOrder::Delete => vec!["agent", "delete", id],
                    AgentOrder::Reset => vec!["agent", "reset", id],
                    AgentOrder::Hide => vec!["agent", "hide", id],
                    AgentOrder::Show => vec!["agent", "show", id],
                    AgentOrder::Keep(note) => vec!["agent", "keep", id, &note.key],
                    AgentOrder::Forget(note) => vec!["agent", "forget", id, &note.key],
                    AgentOrder::Remember(_) => vec!["agent", "remember", id],
                };
                (args, json.as_deref())
            }
            Call::Release { chat } => (vec!["chat", "release", chat], None),
            Call::Schedule { chat, .. } => (vec!["chat", "schedule", chat], json.as_deref()),
            Call::ScheduleAgent { id, .. } => (vec!["agent", "schedule", id], json.as_deref()),
            Call::SetApp { id, .. } => (vec!["app", "set", id], json.as_deref()),
            Call::DisconnectApp { id } => (vec!["app", "disconnect", id], None),
            Call::SignOut { provider } => (vec!["account", "disconnect", provider], None),
            Call::LetClaude { on } => (vec!["claude", if *on { "on" } else { "off" }], None),
            Call::RefreshApp { id } => (vec!["app", "refresh", id], None),
            Call::CheckPackage { .. } | Call::CheckUpdate { .. } => (vec!["library", "check"], json.as_deref()),
            Call::News => (vec!["library", "news"], None),
            Call::AddPackage { number, .. } => (vec!["library", "add", number], json.as_deref()),
            Call::RemovePackage { id } => (vec!["library", "remove", id], None),
            Call::SaveSkill { name, .. } => {
                let mut args = vec!["skill", "save"];
                args.extend(name.as_deref());
                (args, json.as_deref())
            }
            Call::DeleteSkill { name } => (vec!["skill", "delete", name], None),
            Call::SaveRoom { id, .. } => {
                let mut args = vec!["room", "save"];
                args.extend(id.as_deref());
                (args, json.as_deref())
            }
            Call::DeleteRoom { id } => (vec!["room", "delete", id], None),
            Call::EditRoom { id, what } => {
                let args = match what {
                    RoomEdit::Keep(note) => vec!["room", "keep", id, &note.key],
                    RoomEdit::Forget(note) => vec!["room", "forget", id, &note.key],
                    RoomEdit::Remember(_) => vec!["room", "note", id],
                    RoomEdit::Schedule { .. } => vec!["room", "schedule", id],
                };
                (args, json.as_deref())
            }
        };
        self.run_command(&args, input, cwd, matches!(call, Call::Move { .. }), limit)
    }

    pub(crate) fn run_command(
        &self,
        args: &[&str],
        input: Option<&str>,
        cwd: &str,
        moving: bool,
        limit: Duration,
    ) -> Result<String, String> {
        let until = Instant::now() + limit;
        let input = input.map(one_line).transpose()?;
        let cwd = Path::new(cwd);
        // For a move the working directory *is* the destination, never fall back to HOME.
        let program = if moving {
            Program::start(&self.program, args, &self.env, cwd)?
        } else {
            self.start_in(args, cwd)?
        };
        program.answer(input, until)
    }
}

/// The text without the line end behind it. `waja` reads one line of input, and would take only the
/// first of several without a word.
fn one_line(text: &str) -> Result<&str, String> {
    let line = text.strip_suffix('\n').unwrap_or(text);
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.contains('\n') {
        Err(words::ONE_LINE.into()) // it may be a key, so it is not repeated
    } else {
        Ok(line)
    }
}

/// Whether the program is a `waja` that speaks with this app. A Mac that is busy, or that looks at a
/// program for the first time, may need some time to start it, so one that does not start is tried again
/// until `limit` is over. What is missing or of another version stays so.
pub fn check(program: &Path, limit: Duration) -> Result<(), Unfit> {
    let until = Instant::now() + limit;
    loop {
        if !program.is_file() {
            return Err(Unfit::Files);
        }
        let why = match speaks(program, until) {
            Ok(true) => return Ok(()),
            Ok(false) => return Err(Unfit::Files),
            Err(why) => why,
        };
        if left(until) <= AGAIN {
            return Err(Unfit::Start(why));
        }
        thread::sleep(AGAIN);
    }
}

/// Whether the program speaks the protocol of this app. It is asked in an empty home of its own: the
/// answer is about the program, not about the settings of the user.
fn speaks(program: &Path, until: Instant) -> Result<bool, String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let home = std::env::temp_dir().join(format!("waja-check-{}-{}", std::process::id(), now.as_nanos()));
    std::fs::create_dir(&home).map_err(not_started)?;
    let env = [("WAJA_HOME".to_string(), home.display().to_string())];
    let answer =
        Program::start(program, &["pipe", "--check"], &env, &home).and_then(|program| program.answer(None, until));
    let _ = std::fs::remove_dir_all(&home);
    Ok(answer?.lines().last() == Some(SPEAKS))
}

pub(crate) fn not_started(error: std::io::Error) -> String {
    format!("{}: {error}", words::WAJA_NOT_STARTED)
}

// ---- threads ----

static THREADS: AtomicUsize = AtomicUsize::new(0);

/// How many threads of this module run now, for the tests.
#[doc(hidden)]
pub fn threads() -> usize {
    THREADS.load(Ordering::SeqCst)
}

/// Starts a thread. The system may have none to give: then `work` is dropped with all it holds.
pub(crate) fn spawn(work: impl FnOnce() + Send + 'static) -> std::io::Result<JoinHandle<()>> {
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            THREADS.fetch_sub(1, Ordering::SeqCst);
        }
    }
    THREADS.fetch_add(1, Ordering::SeqCst);
    let running = Running;
    thread::Builder::new().spawn(move || {
        let _running = running;
        work();
    })
}

// ---- an open chat ----

/// When the chat was told to end, by the app or by itself. Its program has [`GRACE`] from then on.
pub(crate) type Closing = Arc<OnceLock<Instant>>;

struct Chat {
    /// The way to the thread that writes; `None` is the end of the input.
    lines: Sender<Option<String>>,
    closing: Closing,
}

impl Link for Chat {
    fn send(&self, message: &ToWaja) {
        if self.closing.get().is_none() {
            let _ = self.lines.send(Some(encode_to(message) + "\n"));
        }
    }

    fn close(&self) {
        self.closing.get_or_init(Instant::now);
        let _ = self.lines.send(None); // nobody takes it once the program is gone
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.close();
    }
}

/// Holds the connection of an app. It is given up when nobody holds it any more.
struct Connection(Closing);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.get_or_init(Instant::now);
    }
}

/// Writes the lines of a chat and then closes its input. A program that does not take them any more
/// cannot be talked to, so it is to end.
pub(crate) fn write(mut input: &UnixStream, lines: Receiver<Option<String>>, closing: &Closing) {
    while let Ok(Some(line)) = lines.recv() {
        if input.write_all(line.as_bytes()).is_err() {
            closing.get_or_init(Instant::now);
            break;
        }
    }
    let _ = input.shutdown(Shutdown::Write);
}

/// Hands on what a chat says until its program is gone, and gives the reason it told.
fn read(mut program: Program, closing: &Closing, sink: &Sink) -> Option<String> {
    let message = |line: &[u8]| {
        let line = str::from_utf8(line).ok();
        if let Some(message) = line.and_then(|line| decode_from(line).ok()) {
            sink(Incoming::Message(message));
        }
    };
    let mut lines = Lines::new(MOST);
    program.listen(
        || closing.get().map(|since| *since + GRACE),
        |bytes| lines.take(bytes, message),
    );
    lines.end(message);
    // Nothing can come from it any more, so it is to end also when nobody closed it.
    let since = *closing.get_or_init(Instant::now);
    let _ = program.input.shutdown(Shutdown::Both); // and nobody waits to write to it
    program.end(since + GRACE);
    program.said()
}

// ---- a program ----

/// A child, and the ends of its streams that are on this side.
pub(crate) struct Program {
    child: Child,
    pub(crate) input: Arc<UnixStream>,
    output: UnixStream,
    errors: Arc<UnixStream>,
    /// Gives the reason on stderr, once that has ended.
    reason: Receiver<Option<String>>,
    /// Whether its time was over before it ended.
    late: bool,
}

/// A new socket is kept from the children of the app only a moment after it was made. A child that starts in
/// that moment holds it too, and hands it on to what an agent runs: a way to another chat, or to all of them.
/// So no socket is made while a program starts.
static STARTS: Mutex<()> = Mutex::new(());

/// A stream of a child: this side, and the one the child gets.
pub(crate) fn stream() -> std::io::Result<(UnixStream, Stdio)> {
    let _alone = STARTS.lock().unwrap_or_else(PoisonError::into_inner);
    let (here, there) = UnixStream::pair()?;
    Ok((here, OwnedFd::from(there).into()))
}

/// Makes a door for others, in the same way.
pub(crate) fn listen(at: (Ipv4Addr, u16)) -> std::io::Result<TcpListener> {
    let _alone = STARTS.lock().unwrap_or_else(PoisonError::into_inner);
    TcpListener::bind(at)
}

/// Starts a program. Every one that the app needs is started here.
pub(crate) fn start(command: &mut Command) -> std::io::Result<Child> {
    let _alone = STARTS.lock().unwrap_or_else(PoisonError::into_inner);
    command.spawn()
}

/// Runs a program to its end, with nothing to read, and gives what it printed.
pub(crate) fn output(command: &mut Command) -> std::io::Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    start(command)?.wait_with_output()
}

impl Program {
    pub(crate) fn start(
        program: &Path,
        args: &[&str],
        env: &[(String, String)],
        cwd: &Path,
    ) -> Result<Program, String> {
        let (input, stdin) = stream().map_err(not_started)?;
        let (output, stdout) = stream().map_err(not_started)?;
        let (errors, stderr) = stream().map_err(not_started)?;
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .envs(env.iter().map(|(name, value)| (name, value)))
            .current_dir(cwd)
            .stdin(stdin)
            .stdout(stdout)
            .stderr(stderr);
        let child = start(&mut command).map_err(|error| match cwd.is_dir() {
            true => not_started(error),
            false => words::FOLDER_NOT_THERE.to_string(),
        })?;
        drop(command); // it holds the ends that are the child's
        let errors = Arc::new(errors);
        let (sent, reason) = mpsc::channel();
        let from = errors.clone();
        let program = Program {
            child,
            input: Arc::new(input),
            output,
            errors,
            reason,
            late: false,
        };
        let reads = spawn(move || {
            let _ = sent.send(last_error(&from));
        });
        reads.map_err(not_started)?; // the program is dropped then, which ends it
        Ok(program)
    }

    /// Hands on the output until it ends, or the program has ended and all that it wrote is read.
    /// When the time that `until` gives is over, the program is ended.
    pub(crate) fn listen(&mut self, until: impl Fn() -> Option<Instant>, mut heard: impl FnMut(&[u8])) {
        let mut buffer = vec![0; 64 * 1024];
        let mut ended = false;
        let (mut bytes, mut time) = (HELD, LEFT);
        while bytes > 0 && !time.is_zero() {
            ended = ended || !matches!(self.child.try_wait(), Ok(None));
            let wait = match until().map(left) {
                _ if ended => Duration::ZERO,
                Some(left) if left.is_zero() => {
                    self.kill();
                    left
                }
                left => left.map_or(GLANCE, |left| left.min(GLANCE)),
            };
            // This fails only when the other end is closed, and then no read waits.
            let _ = self.output.set_read_timeout(Some(wait.max(Duration::from_millis(1))));
            let asked = Instant::now();
            let read = self.output.read(&mut buffer);
            if ended {
                time = time.saturating_sub(asked.elapsed());
                bytes = bytes.saturating_sub(*read.as_ref().unwrap_or(&0));
            }
            match read {
                Ok(0) => return,
                Ok(count) => heard(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if waited(&error) && !ended => {}
                Err(_) => return,
            }
        }
    }

    /// Waits for the program to end, until its time is over; then it is ended.
    pub(crate) fn end(&mut self, until: Instant) -> Option<ExitStatus> {
        loop {
            match self.child.try_wait() {
                Ok(None) if !left(until).is_zero() => thread::sleep(Duration::from_millis(5)),
                Ok(None) => {
                    self.kill();
                    return self.child.wait().ok();
                }
                Ok(status) => return status,
                Err(_) => return None,
            }
        }
    }

    fn kill(&mut self) {
        self.late = true;
        let _ = self.child.kill();
    }

    /// The last error the program told, once it has ended.
    fn said(&self) -> Option<String> {
        self.reason.recv_timeout(LEFT).unwrap_or_else(|_| {
            // Something that it started still holds its stderr.
            let _ = self.errors.shutdown(Shutdown::Both);
            self.reason.recv().ok().flatten()
        })
    }

    /// Gives the program a line of input, if there is one, and no more.
    fn tell(&self, input: Option<&str>, until: Instant) {
        if let Some(line) = input {
            let mut stdin = &*self.input;
            let _ = stdin.set_write_timeout(Some(left(until).max(Duration::from_millis(1))));
            // A program that does not take it says why, or is late.
            let _ = stdin.write_all(line.as_bytes()).and_then(|()| stdin.write_all(b"\n"));
        }
        let _ = self.input.shutdown(Shutdown::Both);
    }

    /// Gives the program a line of input, if there is one, and takes its answer.
    fn answer(mut self, input: Option<&str>, until: Instant) -> Result<String, String> {
        self.tell(input, until);
        let mut output = Vec::new();
        self.listen(
            || Some(until),
            |bytes| {
                if output.len() <= MOST {
                    output.extend_from_slice(bytes);
                }
            },
        );
        self.ended(until, &output)
    }

    /// What it has printed, once it has ended, or why it failed.
    fn ended(mut self, until: Instant, output: &[u8]) -> Result<String, String> {
        let status = self.end(until);
        let said = self.said();
        if self.late {
            Err(words::WAJA_TOO_SLOW.into())
        } else if status.is_some_and(|status| status.success()) && output.len() <= MOST {
            let text = String::from_utf8_lossy(output);
            Ok(text.strip_suffix('\n').unwrap_or(&text).to_string())
        } else {
            Err(said.unwrap_or_else(|| words::WAJA_SAID_NOTHING.into()))
        }
    }
}

/// A program that nobody looks after any more does not stay, also when a thread here breaks off.
impl Drop for Program {
    fn drop(&mut self) {
        self.kill();
        let _ = self.child.wait();
        let _ = self.errors.shutdown(Shutdown::Both);
    }
}

/// The time up to `until`; none when it is over.
fn left(until: Instant) -> Duration {
    until.saturating_duration_since(Instant::now())
}

/// Whether a read ended because its time was over.
fn waited(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

/// Reads stderr until its end and gives the last line that begins with `Error: `, without that. The
/// other lines are for nobody.
fn last_error(mut errors: &UnixStream) -> Option<String> {
    let mut said = None;
    let mut line = |line: &[u8]| {
        if let Some(text) = line.strip_prefix(b"Error: ") {
            said = Some(String::from_utf8_lossy(text).into_owned());
        }
    };
    let mut lines = Lines::new(MOST_SAID);
    let mut buffer = vec![0; 16 * 1024];
    loop {
        match errors.read(&mut buffer) {
            Ok(count) if count > 0 => lines.take(&buffer[..count], &mut line),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            _ => break,
        }
    }
    lines.end(&mut line);
    said.filter(|said| !said.is_empty())
}

/// Puts lines together from what is read piece by piece. One that is longer than `most` is dropped.
pub(crate) struct Lines {
    line: Vec<u8>,
    most: usize,
    dropped: bool,
}

impl Lines {
    pub(crate) fn new(most: usize) -> Lines {
        Lines {
            line: Vec::new(),
            most,
            dropped: false,
        }
    }

    /// Takes the next piece and gives each line that is whole with it, without its line feed.
    pub(crate) fn take(&mut self, bytes: &[u8], mut whole: impl FnMut(&[u8])) {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            let (text, ends) = match piece.strip_suffix(b"\n") {
                Some(text) => (text, true),
                None => (piece, false),
            };
            self.dropped |= self.line.len() + text.len() > self.most;
            if self.dropped {
                self.line = Vec::new();
            } else {
                self.line.extend_from_slice(text);
            }
            if ends {
                self.end(&mut whole);
            }
        }
    }

    /// Gives the line that has no line feed behind it.
    pub(crate) fn end(&mut self, mut whole: impl FnMut(&[u8])) {
        if !self.dropped {
            whole(&self.line);
        }
        self.line.clear();
        self.dropped = false;
    }
}

/// A note as the user read it, which it still has to be.
fn as_read(note: &AgentNote) -> String {
    serde_json::json!({"value": note.value, "waiting": note.waiting}).to_string()
}

/// What becomes of a message that is sent by itself, when it is sent, and what it says.
fn changed(order: &ScheduleOrder) -> (&'static str, &str, &str) {
    match order {
        ScheduleOrder::Add { when, text } => ("add", when, text),
        ScheduleOrder::Remove { when, text } => ("remove", when, text),
    }
}
