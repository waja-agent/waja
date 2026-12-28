//! The terminal tool: shell commands in a bash that stays between calls, in a pseudo-terminal of
//! its own. A command that runs long or asks something does not hang the agent: control goes back
//! with what was printed so far, and the agent waits on, types an answer or resets the session.

mod checkpoint;
pub mod host;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::time::Instant;
use waja_core::commands::{self, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, kernel, ui};
use waja_pty::{Followed, RUN, Shell, Spawn, Timers, WAIT, close_all, follow, marker};
use waja_util::{Cancel, Error, Result};

use crate::progress::span;
use crate::tools::{self, Tool, ToolResult};
use crate::{agent, chat, gate, input};

/// How long a background command is followed, so one that ends or fails at once is answered at once.
pub const GRACE: Duration = Duration::from_secs(1);
/// The longest that a call may ask to stay, in seconds. A call of Code Mode ends after 600.
const STAY: i64 = 540;
/// Characters of a command in the list of sessions.
pub const SHOWN: usize = 100;
/// The head of that list.
pub const HEAD: &str = "#   BG  Time      Command";

const STILL: &str = "[A command is still running in this session: answer it with `input` alone, wait for it by calling without arguments, or reset.]";
/// Set only by the permission gate for a reconstructed storage command.
pub(crate) const STORAGE_SCAN: &str = "_waja_storage_scan";
const MOVED: &str = "[Running in the background. A message comes when it ends.]";
const RESET: &str = "[The session was reset.]";
const NOTHING: &str = "[Nothing is running in this session.]";
const NO_SESSION: &str = "Give a session that runs a command: terminals kill <session>|all";

pub const PLUGIN: Plugin = Plugin { id: "terminal", setup };

/// A shell and what is kept beside it.
pub(crate) struct Session {
    pub(crate) shell: Shell,
    capture: Option<checkpoint::Capture>,
    /// Calls to one shell take turns, in the order they came.
    pub(crate) turn: Mutex<()>,
    /// Whether its first prompt was waited for.
    pub(crate) started: Cell<bool>,
    /// A foreground command yielded control and its final status is still due.
    waiting: Cell<bool>,
    dialog: Cell<bool>,
    /// Survives waits, including an exact repeat delivered as a wait.
    storage_scan: Cell<bool>,
    /// Whether the agent was promised a message when what runs here ends.
    pub(crate) background: Cell<bool>,
    /// Whether a call that waited has handed over something of what runs here.
    looked: Cell<bool>,
    pub(crate) job_id: RefCell<String>,
    /// What was last run here, and when it started.
    command: RefCell<String>,
    since: Cell<Instant>,
    /// What held when it was begun, see [`gate::standing`].
    policy: String,
}

struct State {
    /// By session number.
    sessions: RefCell<BTreeMap<i64, Rc<Session>>>,
    /// For a command or input, and for waiting on what runs.
    times: Cell<(Timers, Timers)>,
}

impl Session {
    fn result_due(&self) -> bool {
        self.waiting.get() || self.background.get()
    }
}

impl Default for State {
    fn default() -> Self {
        State {
            sessions: RefCell::default(),
            times: Cell::new((RUN, WAIT)),
        }
    }
}

fn setup(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |app| {
        Ok(Tool {
            name: "terminal".into(),
            description: config::prompt(app, "terminal")?,
            parameters: parameters(),
            run,
        })
    });
    setup.after(&tools::TITLE, 0, |_, call| {
        let (name, args) = &call.args;
        let given = |key: &str| args.get(key).is_some_and(truthy);
        if name == "terminal" && !given("command") && !given("input") {
            let action = if given("reset") {
                "Reset"
            } else if given("background") {
                "Background"
            } else {
                "Waiting for"
            };
            let number = args.get("session").map_or_else(|| "0".to_string(), text_of);
            call.result = Some(format!("{action} session {number}"));
        }
        Ok(())
    });
    commands::register(
        setup,
        Command {
            name: "terminals",
            description: "List the terminal sessions that run a command",
            run: terminals,
            aliases: &["terminal"],
            options: &[("kill", "End one or all of them: kill <session>|all")],
        },
    );
    setup.after(&chat::END, 0, |app, _| {
        // shells end with the chat they belong to, and with the process
        let all = std::mem::take(&mut *app.state::<State>().sessions.borrow_mut());
        close_all(all.values().map(|session| &session.shell));
        Ok(())
    });
    Ok(())
}

/// The JSON schema of the tool's arguments.
pub fn parameters() -> Value {
    json!({
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "Shell command or script, any length"},
            "input": {"type": "string", "description": "Text typed into running program, Enter added; \"\\n\" is Enter alone"},
            "reset": {"type": "boolean", "description": "End session and all in it first"},
            "session": {"type": "integer", "description": "Session number, default 0; other number is other shell"},
            "background": {"type": "boolean", "description": "Run command in background, or move running session to background without command"},
            "wait_seconds": {"type": "integer", "minimum": 1, "maximum": STAY, "description": "Stay until command, or what runs in session, has ended, at most this long. Set it for a job of minutes. The first long wait comes back once after 60 with what was printed so far"},
        },
    })
}

/// How long control stays with a command or input (`run`), and with a call that waits (`wait`).
pub fn set_times(app: &App, run: Timers, wait: Timers) {
    app.state::<State>().times.set((run, wait));
}

/// The folder in which a call with these arguments would run its command now, or that its input goes
/// to: the one that what is in front in its session is in, the shell or a program, or that a new
/// session starts in. `None` when nobody can tell.
pub(crate) fn folder(app: &App, args: &Settings) -> Option<PathBuf> {
    if !flag(args, "reset") && host::enabled(app).ok()? {
        return host::folder(app, number(args).ok()?);
    }
    folder_local(app, args)
}
fn folder_local(app: &App, args: &Settings) -> Option<PathBuf> {
    let state = app.state::<State>();
    let found = number(args)
        .ok()
        .and_then(|number| state.sessions.borrow().get(&number).cloned());
    match found {
        Some(session) if !flag(args, "reset") => place(app, &session),
        _ => Some(app.cwd()),
    }
}
/// The folder that the next command or input of a session is for. An idle shell whose folder is gone goes
/// back to the app's with its next command, see [`call`]. Of a program in such a folder nobody can tell.
fn place(app: &App, session: &Session) -> Option<PathBuf> {
    let shell = &session.shell;
    if shell.exited().is_some() {
        return Some(app.cwd());
    }
    shell.folder().or_else(|| (!shell.busy()).then(|| app.cwd()))
}

/// The sessions, by number.
pub(crate) fn sessions(app: &App) -> Vec<(i64, Rc<Session>)> {
    let state = app.state::<State>();
    let sessions = state.sessions.borrow();
    sessions
        .iter()
        .map(|(number, session)| (*number, session.clone()))
        .collect()
}

/// The timers of a command or input.
pub(crate) fn run_times(app: &App) -> Timers {
    app.state::<State>().times.get().0
}

/// The sessions in which a command runs.
pub fn running(app: &App) -> Vec<i64> {
    let all = sessions(app);
    for (_, session) in &all {
        session.shell.absorb(); // one that ended since it was last looked at no longer runs
    }
    all.into_iter()
        .filter(|(_, session)| session.started.get() && session.shell.busy() && session.shell.exited().is_none())
        .map(|(number, _)| number)
        .chain(host::sessions(app).into_iter().filter(|s| s.running).map(|s| s.number))
        .collect()
}

/// The sessions whose end the agent was promised a message of.
pub fn background(app: &App) -> Vec<i64> {
    sessions(app)
        .into_iter()
        .filter(|(_, session)| session.background.get())
        .map(|(number, _)| number)
        .chain(
            host::sessions(app)
                .into_iter()
                .filter(|s| s.background)
                .map(|s| s.number),
        )
        .collect()
}

/// The sessions in which a command runs as a table under [`HEAD`]: the number, `Y` when in the
/// background, how long it has run, and the command on one line, its first [`SHOWN`] characters.
pub fn listing(app: &App) -> Vec<String> {
    let numbers = running(app);
    let all: BTreeMap<i64, Rc<Session>> = sessions(app).into_iter().collect();
    let mut rows = Vec::new();
    for number in numbers {
        let Some(session) = all.get(&number) else {
            continue;
        };
        let flag = if session.background.get() { "Y" } else { "N" };
        let took = span(session.since.get().elapsed().as_secs_f64());
        let text = tools::flat(&session.command.borrow());
        let command = if text.chars().count() <= SHOWN {
            text
        } else {
            text.chars().take(SHOWN).collect::<String>() + "…"
        };
        rows.push(format!("{number:<3} {flag:<3} {took:<9} {command}"));
    }
    for s in host::sessions(app)
        .into_iter()
        .filter(|s| s.running || s.waiting || s.background)
    {
        let flag = if s.background { "Y" } else { "N" };
        let took = span((app.now() - s.since).max(0) as f64);
        rows.push(format!("{:<3} {flag:<3} {took:<9} [interactive terminal]", s.number));
    }
    for s in host::checkpoints(app) {
        let state = s.checkpoint_label();
        rows.push(format!("{:<3} N   -         [{state}]", s.number));
    }
    if !rows.is_empty() {
        rows.insert(0, HEAD.to_string());
    }
    rows
}

/// Whether a value counts as given, as Python's truth.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(on) => *on,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// A value as text: a string's content, else its JSON text.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A text argument: nothing when it is missing or null.
pub(crate) fn string(args: &Settings, key: &str) -> String {
    match args.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(value) => text_of(value),
    }
}

pub(crate) fn flag(args: &Settings, key: &str) -> bool {
    args.get(key)
        .is_some_and(|value| text_of(value).to_lowercase() == "true")
}

/// What is typed ahead of Enter: `\n` is Enter alone, also when a model writes the two characters.
fn without_enter(input: &str) -> &str {
    let typed = input.strip_suffix("\\n").unwrap_or(input);
    typed.strip_suffix('\n').unwrap_or(typed)
}

/// The line that a program gets when this is typed: the terminal takes back what a control character erases.
pub(crate) fn line(input: &str) -> String {
    let mut line = String::new();
    for c in without_enter(input).chars() {
        let from = match c {
            '\u{7f}' => line
                .char_indices()
                .next_back()
                .filter(|(_, c)| *c != '\n')
                .map(|(at, _)| at),
            // the whole line, and the last word of it
            '\u{15}' => Some(line.rfind('\n').map_or(0, |at| at + 1)),
            '\u{17}' => {
                let kept = line.trim_end_matches([' ', '\t']);
                Some(kept.rfind([' ', '\t', '\n']).map_or(0, |at| at + 1))
            }
            c if c.is_control() && !matches!(c, '\n' | '\r' | '\t') => None,
            c => {
                line.push(if c == '\r' { '\n' } else { c });
                None
            }
        };
        if let Some(from) = from {
            line.truncate(from);
        }
    }
    line
}

pub(crate) fn number(args: &Settings) -> Result<i64> {
    let Some(value) = args.get("session") else {
        return Ok(0);
    };
    let text = text_of(value);
    text.trim()
        .parse()
        .map_err(|_| Error::Runtime(format!("Invalid session number '{text}'")))
}

/// How long the call asked to stay with what runs, however silent that is.
fn stay(args: &Settings) -> Result<Option<f64>> {
    let Some(value) = args.get("wait_seconds").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    match text_of(value).trim().parse::<i64>() {
        Ok(seconds) if (1..=STAY).contains(&seconds) => Ok(Some(seconds as f64)),
        _ => Err(Error::Runtime(format!(
            "wait_seconds is a whole number from 1 to {STAY}"
        ))),
    }
}

fn run(app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(terminal(app, args, false))
}

/// A new session: a bash in this folder with the App's environment.
fn create(app: &App, folder: PathBuf, policy: String) -> Result<Session> {
    let mut spawn = Spawn {
        argv: ["bash", "--noprofile", "--norc", "--noediting"]
            .map(String::from)
            .to_vec(),
        env: app.envs(),
        cwd: folder,
    };
    let capture = checkpoint::Capture::install(app, &mut spawn)?;
    Ok(Session {
        capture,
        shell: Shell::spawn(spawn, &marker())?,
        turn: Mutex::new(()),
        started: Cell::new(false),
        waiting: Cell::new(false),
        dialog: Cell::new(false),
        storage_scan: Cell::new(false),
        background: Cell::new(false),
        job_id: RefCell::new(String::new()),
        command: RefCell::new(String::new()),
        since: Cell::new(Instant::now()),
        looked: Cell::default(),
        policy,
    })
}

/// Only a self-contained command may be moved to its own job process.
/// Existing PTYs, interactive input and explicit PTY lifecycle calls stay local.
pub(crate) fn standalone(app: &App, args: &Settings) -> bool {
    !string(args, "command").is_empty()
        && string(args, "input").is_empty()
        && !flag(args, "background")
        && !flag(args, "reset")
        && number(args).is_ok_and(|n| !app.state::<State>().sessions.borrow().contains_key(&n))
}

tokio::task_local! {
    pub(crate) static JOB_INFO:(String,PathBuf);
}
pub(crate) async fn job_command(app: &App, args: Settings) -> Result<ToolResult> {
    if !standalone(app, &args) {
        return Err(Error::Runtime("Expected a standalone shell command".into()));
    }
    let timers = Timers {
        first: 600.0,
        between: 600.0,
        total: 600.0,
        dialog: 600.0,
        look: f64::INFINITY,
    };
    set_times(app, timers, timers);
    terminal(app, args, false).await
}
async fn terminal(app: &App, args: Settings, hosted: bool) -> Result<ToolResult> {
    let number = number(&args)?;
    stay(&args)?; // before anything runs
    let reset = flag(&args, "reset");
    let background = flag(&args, "background");
    let (command, input) = (string(&args, "command"), string(&args, "input"));
    let state = app.state::<State>();
    let found = state.sessions.borrow().get(&number).cloned();
    // Some providers repeat the original command instead of sending a wait.
    // An exact repeat may collect an outstanding foreground result once.
    // Check before replacing a dead shell, including a silent nonzero exit.
    let repeated = !reset
        && !background
        && !command.is_empty()
        && input.is_empty()
        && found
            .as_ref()
            .is_some_and(|s| s.waiting.get() && *s.command.borrow() == command);
    let waiting = repeated || command.is_empty() && input.is_empty();
    let found = match found {
        // An exited shell can still owe the caller its final output and exit code.
        Some(session) if reset || session.shell.exited().is_some() && !(waiting && session.result_due()) => {
            session.shell.close();
            state.sessions.borrow_mut().remove(&number);
            None
        }
        found => found,
    };
    // One that a host keeps was looked at there.
    let policy = if hosted { String::new() } else { gate::standing(app) };
    let mut folder = app.cwd();
    let found = match found {
        // Its aliases and functions were let through by other rules, so an idle shell is replaced in its folder.
        // What still runs there gets no answer, but its output can be read.
        Some(session) if !waiting && session.policy != policy => {
            session.shell.absorb();
            if session.shell.busy() || command.is_empty() {
                return Err(Error::Runtime(format!(
                    "The permission rules have changed since session {number} began. Use another session number, or reset it to end what it runs."
                )));
            }
            folder = session.shell.folder().unwrap_or(folder);
            session.shell.close();
            state.sessions.borrow_mut().remove(&number);
            None
        }
        found => found,
    };
    let session = match found {
        Some(session) => session,
        None => {
            let session = Rc::new(create(app, folder, policy)?);
            state.sessions.borrow_mut().insert(number, session.clone());
            session
        }
    };
    let cancel = kernel::cancel(app);
    let _turn = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        turn = session.turn.lock() => turn,
    };
    if cancel.is_cancelled() {
        return Err(Error::Interrupted { partial: None }); // nothing is run or typed after Ctrl+C
    }
    let command = if repeated { String::new() } else { command };
    let mut result = call(app, &session, command, &input, &args, &cancel).await?;
    if repeated {
        result
            .text
            .push_str("\n[Waited for the previous command. It was not started again.]");
    }
    if hosted && session.dialog.get() && result.ok.is_none() {
        result.text.push_str(&format!("\n[Session {number} is awaiting input. Report the prompt and stop unless the user supplied an answer. Use only session and input to answer it.]"));
    } else if result.ok.is_none() && session.waiting.get() {
        result.text.push_str(&format!(
            "\n[To wait without restarting this command, call terminal with {{\"session\":{number}}} only.]"
        ));
    }
    if hosted && result.ok.is_none() && session.background.get() {
        result.text.push_str(&format!("\n[Terminal session {number} started. Report the launch now. To wait for its end use tools.terminal({{session:{number}, wait_seconds:{STAY}}}), not repeated checks. It comes back once early with what was printed: end a job that goes wrong. No Code Mode job ID or read_output ID was issued.]"));
    }
    // The connected client owns output storage and the read_output ID.
    if !hosted && tools::step().is_none() {
        result.text = tools::store::display(app, result.text);
    }
    Ok(result)
}

/// One call in a session that no other call is using.
async fn call(
    app: &App,
    session: &Session,
    mut command: String,
    input: &str,
    args: &Settings,
    cancel: &Cancel,
) -> Result<ToolResult> {
    let reset = flag(args, "reset");
    let background = flag(args, "background");
    let times = app.state::<State>().times.get();
    // Only a call that asks to stay long is shown early what there is.
    let never = f64::INFINITY;
    let run = Timers { look: never, ..times.0 };
    let wait = Timers { look: never, ..times.1 };
    let shell = &session.shell;
    if !session.started.get() {
        if follow(shell, run, cancel).await.is_none() {
            return Err(Error::Interrupted { partial: None }); // until its first prompt
        }
        session.started.set(true);
    }
    shell.absorb(); // a command left running may have ended since
    if shell.busy() && !input.is_empty() {
        command.clear(); // what runs is answered, whatever else the call names
    }
    if !command.is_empty() && shell.busy() {
        return Ok(ToolResult::skipped(STILL));
    }
    if (!command.is_empty() || !input.is_empty())
        && let Some(moved) = gate::moved(place(app, session))
    {
        return Ok(ToolResult::blocked(moved));
    }
    let mut home = None;
    if !command.is_empty() {
        let info = JOB_INFO.try_with(Clone::clone).ok();
        let mut script = command.clone();
        if shell.folder().is_none() {
            let cwd = app.cwd().to_string_lossy().into_owned();
            // on the line of the command, so that an error still names the right line of it
            script = format!("builtin cd -- {} || return; {command}", checkpoint::quoted(&cwd));
            home = Some(cwd);
        }
        shell.run_tracked(&script, info.as_ref().map(|(id, path)| (id.as_str(), path.as_path())))?;
        session.job_id.replace(waja_util::id::random_hex(8));
        session.storage_scan.set(flag(args, STORAGE_SCAN));
    } else if !input.is_empty() {
        shell.send(&format!("{}\n", without_enter(input)))?;
    } else if !shell.busy() && !shell.buffered() && !session.result_due() {
        // Even a silent command that ended between calls has a status to deliver.
        return Ok(ToolResult::text(if reset { RESET } else { NOTHING }));
    }
    let given = !command.is_empty() || !input.is_empty();
    if !shell.busy() && given {
        // it starts now
        shell.set_busy();
        *session.command.borrow_mut() = if command.is_empty() { input.to_string() } else { command };
        session.since.set(Instant::now());
        session.looked.set(false);
    }
    session
        .background
        .set(session.background.get() || background && shell.busy());
    let followed = if background {
        // its output stays in the shell, for the message that comes when it ends
        match tokio::time::timeout(GRACE, follow(shell, run, cancel)).await {
            Ok(followed) => followed.map(|f| told(session, f)),
            Err(_) => Some(result(MOVED, None)),
        }
    } else {
        let usual = if given { run } else { wait };
        // At a question that nobody has answered, a long wait would only hold up the answer.
        let timers = match stay(args)?.filter(|_| given || !session.dialog.get()) {
            // A job that goes wrong often says so early. Whoever waits to its end reads that minutes later.
            Some(seconds) => Timers {
                first: seconds,
                between: seconds,
                total: seconds,
                look: match session.looked.replace(true) {
                    true => never,
                    false => times.0.look,
                },
                ..usual
            },
            None => usual,
        };
        follow(shell, timers, cancel).await.map(|f| told(session, f))
    };
    let ended = match followed {
        Some(result) => Ok(result),
        None => {
            session.storage_scan.set(false);
            interrupted(shell).await
        }
    };
    // what ended in a call was handed over there, and needs no message
    let open = ended.as_ref().is_ok_and(|result| result.ok.is_none());
    session.waiting.set(open && !session.background.get());
    session.background.set(open && session.background.get());
    ended.map(|mut result| {
        if let Some(cwd) = home {
            result.text = format!(
                "[The folder of this session is gone, so this ran in {cwd}.]\n{}",
                result.text
            );
        }
        result
    })
}

/// The user interrupted the turn: Ctrl+C for all that runs, and its output so far is kept.
async fn interrupted(shell: &Shell) -> Result<ToolResult> {
    shell.interrupt().await?;
    shell.absorb();
    let text = shell.take();
    let partial = if text.is_empty() {
        None
    } else {
        Some(Value::String(text))
    };
    Err(Error::Interrupted { partial })
}

/// Both foreground waits and background notifications consume the same status.
/// Trust the prompt exit code only for the gate's validated storage wrapper.
pub(crate) fn told(session: &Session, followed: Followed) -> ToolResult {
    session.dialog.set(followed.dialog);
    let mut text = followed.text;
    if session.storage_scan.get() {
        gate::hide_protected_totals(&mut text);
    }
    let partial = followed.ok.is_some()
        && session.storage_scan.replace(false)
        && followed.ok == Some(false)
        && session.shell.status() == "79";
    if partial && let Some(body) = text.strip_suffix("[exit code 79]") {
        text.truncate(body.trim_end().len());
        if text.is_empty() {
            text.push_str("[Disk check incomplete. Use the measurements returned earlier.]");
        }
    }
    ToolResult {
        text,
        ok: followed.ok,
        partial,
        ..ToolResult::default()
    }
}

fn result(text: &str, ok: Option<bool>) -> ToolResult {
    ToolResult {
        text: text.to_string(),
        ok,
        ..ToolResult::default()
    }
}

fn terminals(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args.is_empty() {
            let lines = listing(app);
            let text = if lines.is_empty() {
                "No running terminals".to_string()
            } else {
                lines.join("\n")
            };
            return ui::write(app, &text);
        }
        let (verb, which) = args.split_once(' ').unwrap_or((&args, ""));
        let which = which.trim();
        let mut remote = host::sessions(app);
        remote.extend(host::checkpoints(app));
        let mut ended: Vec<i64> = running(app)
            .into_iter()
            .chain(remote.iter().map(|s| s.number))
            .filter(|number| which == "all" || which == number.to_string())
            .collect();
        ended.sort();
        ended.dedup();
        if verb == "kill" && which == "all" && ended.is_empty() {
            return ui::write(app, "No running terminals");
        }
        if verb != "kill" || ended.is_empty() {
            return Err(Error::Runtime(NO_SESSION.into()));
        }
        let state = app.state::<State>();
        for s in remote.into_iter().filter(|s| ended.contains(&s.number)) {
            host::kill(app, s.number).await?;
        }
        let closing: Vec<Rc<Session>> = {
            let mut sessions = state.sessions.borrow_mut();
            ended.iter().filter_map(|number| sessions.remove(number)).collect()
        };
        close_all(closing.iter().map(|session| &session.shell));
        let numbers: Vec<String> = ended.iter().map(i64::to_string).collect();
        let plural = if ended.len() > 1 { "s" } else { "" };
        agent::note(
            app,
            &format!("/terminals {args}"),
            &format!("Ended terminal session{plural} {}", numbers.join(", ")),
        )?;
        input::refresh(app)
    })
}
