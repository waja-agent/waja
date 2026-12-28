//! The gate: apply the session policy before a tool call runs.
//!
//! It is off until [`set`] turns it on, so a session in a terminal never asks. It knows of no
//! front end: whoever can ask hooks [`ASK`]. Auto reports a blocked or skipped call
//! instead of waiting for approval unless the user explicitly requires a prompt.
//!
//! It sees what the text of a call shows, and of the disk where the command runs and the names there,
//! see [`Place`]: a script, a link or a name put together by the shell may still lead to a secret. It is no sandbox: what the user allowed may do all the user may, also
//! to the shell that the next command runs in.

mod disk;
pub(crate) use disk::hide_protected_totals;
mod fallback;
mod foreign;
pub use foreign::foreign;
mod modes;
mod own;
mod project_script;
mod routine;
mod rules;
pub(crate) use rules::Hidden;
use rules::Verdict;
pub(crate) use rules::standing;
pub use rules::{Kind, Source, find, inherit, limits, sources};
mod shell;
mod status;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;
use waja_protocol::{Level, PermissionEffect as Effect, PermissionMode, Permissions};

use regex_lite::{Captures, Regex};
use waja_core::config::Settings;
use waja_core::hooks::{AsyncPoint, Call, Plugin, Setup};
use waja_core::{App, kernel};
use waja_util::{Error, Result};

use crate::agent;
use crate::ground::Place;
use crate::terminal::{self, flag, string};
use crate::tools::integrations::AppCall;
use crate::tools::{self, ToolResult};

pub(crate) fn protected(name: &str) -> bool {
    shell::protected(name).is_some()
}

/// What is asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Approve {
    /// All but the known reads.
    Changes,
    /// Every call.
    All,
}

/// Why a call is asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reason {
    /// It is not a known read.
    Change,
    /// It names a file that holds keys, or is seen to sweep up or print secrets.
    Secret,
    /// A destructive, administrative or publishing operation, or one on what is Waja's own.
    Critical,
    /// A path outside the configured working folders.
    External,
    /// A command that requires explicit review, including opaque shell syntax.
    Review,
    /// A standalone inline Python script working on local text files.
    ProjectScript,
    /// It types into a program that runs.
    Input,
    /// Every call is, see [`Approve::All`].
    Every,
    /// The user has set that this tool of an app is asked for each time.
    App,
}

/// The user's answer.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Allow {
    /// This call.
    Once,
    /// This call and the rest of the turn, except protected operations.
    Turn,
    #[default]
    No,
}

/// The call that waits for an answer.
#[derive(Clone)]
pub struct Question {
    pub step: Option<u64>,
    pub tool: String,
    /// As the tool will get them.
    pub args: Settings,
    /// Where the call would run now: for the terminal the folder of what is in front in its session,
    /// the shell or a program that gets the input, else that of the app.
    /// Empty when nobody can tell.
    pub cwd: PathBuf,
    pub reason: Reason,
}

/// Asks the user. Nobody here: whoever can ask hooks it. The answer without a hook is `No`.
pub const ASK: AsyncPoint<Question, Allow> = AsyncPoint::new("extensions.gate.ask");
/// What the model gets for a call that was not allowed.
pub const REFUSED: &str = "The user did not allow this";

pub const PLUGIN: Plugin = Plugin { id: "gate", setup };

/// The folder that was in the question of a step which was allowed, among its extras.
const FOLDER: &str = "gate.folder";

/// What an app was let through for in a step, among its extras.
const APP: &str = "gate.app";

/// Where a question tells of the rule that has it asked, among its arguments.
const RULE: &str = "rule";
/// Under which an argument of that name is told that the agent has given: it may not pass for one.
const NO_RULE: &str = "given rule";

/// Where a landing tells the rules, and nobody else, the whole paths of the files it writes. Whoever adds the tool
/// sets it, never the model.
pub const PATHS: &str = "gate.paths";

/// A command that only reads, on macOS and on Linux.
struct Read {
    /// One word or two, as they have to be written.
    name: &'static str,
    /// Its options of one letter. Behind one that takes a value stands a `:`.
    letters: &'static str,
    /// Its other options: `x:` takes the next word as its value, `x*` is all that begins with `x`.
    long: &'static [&'static str],
    /// How many operands it may have: one more would be written to, or set something.
    most: usize,
    operands: Operands,
}

/// What the operands of a command are. That tells which patterns of the shell it may have, and whether
/// a hidden name counts.
#[derive(Clone, Copy, PartialEq)]
enum Operands {
    /// Words, and no files that it opens.
    Words,
    /// Files, of which it shows the name, the size and the like.
    Names,
    /// Files that it prints: a pattern has to tell their extension.
    Contents,
    /// Those that stand there. No pattern, as a file may be named `-delete`, or be one too many.
    Exact,
}
use Operands::{Contents, Exact, Names, Words};

/// Any number of operands.
const ANY: usize = usize::MAX;

const fn read(
    name: &'static str,
    letters: &'static str,
    long: &'static [&'static str],
    most: usize,
    operands: Operands,
) -> Read {
    Read {
        name,
        letters,
        long,
        most,
        operands,
    }
}

/// The known reads. Left out is also what prints files that nobody named, though it only reads:
/// `rg -t sh` comes to `.env`, `git log -p` to every file there was. See [`fits`] for the rest.
const READS: &[Read] = &[
    read("pwd", "", &[], ANY, Words),
    read("cd", "", &[], 1, Exact),
    read("echo", "", &["-*"], ANY, Words),
    read("true", "", &[], ANY, Words),
    read("sleep", "", &[], 1, Exact),
    read("date", "u", &[], 1, Exact),
    read("whoami", "", &[], 0, Exact),
    read("id", "uGgnr", &[], 0, Exact),
    read("uname", "amnoprsv", &[], 0, Exact),
    read("hostname", "", &[], 0, Exact),
    read("sw_vers", "", SYSTEM, 0, Exact),
    read("which", "a", &[], ANY, Words),
    read("type", "a", &[], ANY, Words),
    read("command -v", "", &[], ANY, Words),
    read("basename", "", &[], ANY, Words),
    read("dirname", "", &[], ANY, Words),
    read("realpath", "", &[], ANY, Names),
    read("readlink", "fn", &[], ANY, Names),
    read("ls", "aAlhtrSRFGdp1", &[], ANY, Names),
    read("stat", "x", &[], ANY, Names),
    read("file", "b", &[], ANY, Names),
    read("du", "shd:", &[], ANY, Names),
    read("df", "h", &[], ANY, Names),
    read("wc", "lwcm", &[], ANY, Names),
    read("find", "", FIND, ANY, Exact),
    read("cat", "nb", &[], ANY, Contents),
    read("head", "n:c:0123456789", &[], ANY, Contents),
    read("tail", "n:c:0123456789", &[], ANY, Contents),
    read("sed -n", "", &[], ANY, Contents),
    read("nl", "b:n:s:v:w:", &[], ANY, Contents),
    read("rev", "", &[], ANY, Contents),
    read("cut", "sb:c:d:f:", &[], ANY, Contents),
    read("tr", "cCds", &[], ANY, Words),
    read("column", "ts:", &[], ANY, Contents),
    read("sort", "bcdfghinrsuVk:t:", &[], ANY, Contents),
    read("uniq", "cdiuf:s:", &[], 1, Exact),
    read("comm", "123", &[], ANY, Contents),
    read("cmp", "ls", &[], ANY, Contents),
    read("diff", "bBiquwyU:", &[], ANY, Contents),
    read("grep", "nilvEFwochHrsqIA:B:C:e:m:", GREP, ANY, Contents),
    read("rg", "nilvFwocSg:A:B:C:", &["--files"], ANY, Contents),
    read("git status", "sb", STATUS, ANY, Exact),
    read("git log", "n:0123456789", LOG, ANY, Exact),
    read("git show", "", &[], ANY, Exact),
    read("git diff", "", DIFF, ANY, Exact),
    read("git ls-files", "", &[], ANY, Exact),
    read("git rev-parse", "", PARSE, ANY, Exact),
];
const SYSTEM: &[&str] = &["-productName", "-productVersion", "-buildVersion"];
const GREP: &[&str] = &["--include=*", "--exclude-dir=*"];
const STATUS: &[&str] = &["--short", "--branch", "--porcelain"];
const LOG: &[&str] = &["--oneline", "--stat", "--graph", "--all", "--decorate", "--name-only"];
const DIFF: &[&str] = &["--stat", "--cached", "--staged", "--name-only"];
const PARSE: &[&str] = &["--show-toplevel", "--abbrev-ref", "--short"];
/// Nothing that runs, deletes or writes: `-exec`, `-ok`, `-delete`, `-fprint`, `-fls` and their like.
#[rustfmt::skip]
const FIND: &[&str] = &[
    "-name:", "-iname:", "-path:", "-ipath:", "-type:", "-maxdepth:", "-mindepth:", "-size:", "-mtime:",
    "-mmin:", "-newer:", "-empty", "-not", "-a", "-and", "-o", "-or", "-prune", "-print",
];

/// The names of files that hold keys, in lower case. Those that begin with a dot are whole endings:
/// `.env` and `.env.local`, not `os.environ`; `server.key`, not `d.keys()`.
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"\.(env|envrc|key|pem|p12|pfx|aws|ssh|gnupg|netrc)([^a-z0-9]|$)",
        r"|id_rsa|id_ed25519|id_ecdsa|id_dsa|keychains|credentials|/environ",
    ))
});
/// A variable that is named like a secret: `$NAME` or `${NAME...}`.
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\$\{?[!#]?\w*(key|token|secret|password)"));
/// A character behind a backslash, or a quoted text on one line.
static PAIR: LazyLock<Regex> = LazyLock::new(|| regex(r#"\\.|"(\\.|[^"\\\n])*"|'[^'\n]*'"#));
/// What is not plain in a text in `"..."`: a command, or a backslash ahead of a special character,
/// which is the closing quote when it stands at the end.
static LIVE: LazyLock<Regex> = LazyLock::new(|| regex(r"\$\(|`|\\([\\$]|$)"));

/// What may stand ahead of the name of a command.
const AHEAD: &[&str] = &[
    "sudo", "exec", "command", "time", "nohup", "xargs", "sh", "bash", "zsh", "if", "then", "else", "while", "do", "{",
    "!",
];
/// Redirections that write to no file.
const QUIET: &[&str] = &["2>/dev/null", ">/dev/null", "&>/dev/null", "2>&1"];
/// What the shell takes off a text.
const QUOTES: [char; 3] = ['\'', '"', '\\'];
/// The letters of grep's options that take a value.
const VALUED: &str = "ABCDdefm";

#[derive(Default)]
struct State {
    approve: Cell<Option<Approve>>,
    /// The policy as the host set it; `None` for one that knows of [`Approve`] alone.
    host: RefCell<Option<Permissions>>,
    /// The modes that decide along with that of the host, see [`narrow`].
    modes: RefCell<Vec<PermissionMode>>,
    /// The policy that counts: that of the host in the strictest of these modes.
    permissions: RefCell<Option<Permissions>>,
    task: RefCell<String>,
    /// Which turn it is: another one may stand on the same words.
    turn: Cell<u64>,
    /// Whether the user allowed the rest of the turn.
    allowed: Cell<bool>,
    /// An ordinary tool grant alone never opts the user into inline scripts.
    project_scripts: Cell<bool>,
    /// An explicit host grant for this Auto task. Never part of the worker policy.
    turn_access: Cell<bool>,
    access_granted: tokio::sync::Notify,
    /// The paths outside the project that a file tool was let through to in this task. Each call is
    /// still looked at on its own.
    outside: RefCell<BTreeSet<PathBuf>>,
    /// What was typed into each terminal session since what runs there began, for the rules alone.
    typed: RefCell<BTreeMap<i64, String>>,
}

/// Whether a file tool may work on what lies outside the project: everything is open, or this path was
/// let through in this task. Only the gate decides that, never the arguments of a call.
pub(crate) fn lets(app: &App, path: &std::path::Path) -> bool {
    let state = app.state::<State>();
    let permissions = state.permissions.borrow();
    permissions.as_ref().is_some_and(|p| open(app, &state, p)) || state.outside.borrow().contains(path)
}

/// Whether everything runs without a question: the permissions of the session say so, or the user gave
/// this task Full access while it ran. A job of an earlier task has no part in the latter.
fn open(app: &App, state: &State, p: &Permissions) -> bool {
    p.unrestricted() || state.turn_access.get() && p.can_allow_all_commands() && !of_another_turn(app)
}

/// Where a path leads once its links are followed. Its last parts may not exist yet.
pub(crate) fn real(path: &std::path::Path) -> Option<PathBuf> {
    shell::resolve(path)
}

// Fixed, read-only alternatives for both ways of starting a low-interruption task.
// Never advertise or run them around a user-defined shell policy.
fn automatic_tools(app: &App) -> bool {
    app.state::<State>().permissions.borrow().as_ref().is_some_and(|p| {
        matches!(p.mode, PermissionMode::Auto | PermissionMode::Bypass) && !p.always_ask && p.rules.is_empty()
    })
}

pub fn planning(app: &App) -> bool {
    app.state::<State>()
        .permissions
        .borrow()
        .as_ref()
        .is_some_and(|p| p.mode == PermissionMode::Plan)
}

pub(crate) fn auto_notes(app: &App) -> bool {
    app.state::<State>()
        .permissions
        .borrow()
        .as_ref()
        .is_some_and(|p| p.mode == PermissionMode::Auto && !p.always_ask)
}

fn setup(setup: &mut Setup) -> Result<()> {
    status::setup(setup);
    setup.before(&kernel::MESSAGE, -2, |app, call| {
        let state = app.state::<State>();
        state.turn.set(state.turn.get() + 1);
        // by the host alone: the agent of this message is known only once its turn begins
        if state
            .host
            .borrow()
            .as_ref()
            .is_some_and(|p| p.mode == PermissionMode::Auto && !p.unrestricted())
        {
            state.task.replace(call.args.clone());
        }
        forget(app);
        Ok(())
    });
    setup.after(&agent::SECTIONS, 0, |app, call| {
        let state = app.state::<State>();
        let policy = state.permissions.borrow();
        if let Some(p) = policy.as_ref()
            && let Some(sections) = call.result.as_mut() {
            agent::put(sections, "tool_scope",
                "Permission to run a tool does not expand the user request. Finish routine steps without asking for confirmation. Make reversible, low-risk choices yourself. Ask only for a requested choice or a missing decision that materially affects the result, safety or irreversible scope. Combine related questions and never repeat an answered or refused request. Leave tool approvals to Waja. Respect explicit limits on commands and call counts. When only one command is requested, use its exit status and output, then answer immediately. Do not run extra checks or cleanup. Do not remove user-requested results, including test files. When blocked, do not retry the refused operation or work around permissions. Choose a permitted alternative that answers the question with less access, or finish the independent parts and explain what remains unknown.");
            agent::put(sections, "language", "Use the user's preferred language for progress and final answers, including Thai, English or a mix. Preserve literal filenames, commands and API identifiers. Apply the same permission boundaries in every language.");
            if !can_prompt(app) {
                agent::put(sections, "unattended", "This job is unattended. Do not request an answer, approval or permission change. Choose reversible defaults within scope. If a step needs authorization or missing input, leave that step undone and finish independent work. Verify results and report unresolved items in the user's language. Never imply that a skipped step succeeded.");
            }
            if automatic_tools(app) {
                agent::put(sections, "storage", disk::GUIDE);
                agent::put(sections, "tool_availability", fallback::GUIDE);
                agent::put(sections, "presence", "For a required environment setting use env_status with one exact variable name. Never dump the environment or read credentials to check availability.");
            }
            if !p.always_ask {
                let policy = match p.mode {
                    _ if p.unrestricted() => "The user authorized unattended commands and file access in this profile, including outside the project. Complete the requested work without asking for approval. This does not authorize unrelated actions. Respect OS protections and report actual errors. An inspection is read-only unless the user requests changes.",
                    PermissionMode::Auto => "Auto runs ordinary work without asking, inside and outside the project. Waja itself asks the user before a command that deletes, needs privileges, publishes or may expose secrets. If a step is refused, blocked or skipped, it did not run. Continue with permitted work without asking for a mode change.",
                    PermissionMode::Bypass => "Full access covers ordinary work in scope. Prefer read-only tools for inspection. Avoid unrelated external paths, sensitive data, destructive changes and opaque scripts. Do not ask the user to approve routine work.",
                    PermissionMode::Manual => "Use known local reads first. Present only necessary changes through the permission system.",
                    PermissionMode::AcceptEdits => "Use simple local edits with literal paths inside working folders. Keep unrelated operations separate.",
                    PermissionMode::Plan => "Inspect with permitted read-only commands. Return a plan without attempting edits.",
                    PermissionMode::DontAsk => "Use known reads and pre-approved operations. Work without user prompts, and state any remaining limitations.",
                };
                agent::put(sections, "permission_mode", policy);
            }
            if matches!(p.mode, PermissionMode::Auto | PermissionMode::Bypass) && !p.always_ask {
                agent::put(sections, "terminal_sessions", TERMINAL_SESSIONS);
                agent::put(sections, "routine_work", "For local inspection prefer git status --short, git diff --name-status, git branch --show-current, rg, grep, test -f and wc. Use the project's documented build and test tools for its language. Read a nonzero exit status in context. If there is a fix in scope, apply it and verify. Do not repeat the same failed action without new evidence. Continue to completion unless cancelled or no permitted progress remains.");
                if !p.unrestricted() {
                    agent::put(sections, "auto_permissions", "Use a separate tool call for each independent operation. Check installed packages via the package manager. For inline Python text edits use literal project paths and a standalone quoted here-document or one quoted python3 -c argument. End the call at the delimiter. Verify the result in a separate call. Never append cat or a pipeline to an edit.");
                }
            }
        }
        Ok(())
    });
    // behind all others, so the arguments are judged as the tool will get them
    setup.before_async(&tools::INVOKE, 1000, |app, call| Box::pin(hook(app, call)));
    Ok(())
}

/// Turns the gate on, or off with `None`, which is how an app starts. What was allowed until the
/// end of the turn is taken back.
pub fn set(app: &App, approve: Option<Approve>) {
    host(app, approve, None);
}

/// Start a front-end session with a trusted host policy.
pub fn configure(app: &App, mut policy: Permissions) {
    if !policy.enabled(policy.mode) {
        policy.mode = PermissionMode::Manual;
    }
    host(app, Some(Approve::Changes), Some(policy));
}

fn host(app: &App, approve: Option<Approve>, policy: Option<Permissions>) {
    let state = app.state::<State>();
    state.approve.set(approve);
    state.host.replace(policy);
    state.task.take();
    forget(app);
    settle(&state);
}

/// Has these modes decide along with that of the host: the strictest counts, and with none it is the
/// host's alone. They stay when the host changes its policy, and until the next call of this, as a script or
/// a terminal may outlive the turn of the agent they come from.
pub(crate) fn narrow(app: &App, modes: &[PermissionMode]) {
    let state = app.state::<State>();
    state.modes.replace(modes.to_vec());
    settle(&state);
}

/// Makes the policy that counts out of that of the host and the modes beside it.
fn settle(state: &State) {
    let modes = state.modes.borrow();
    let host = state.host.borrow().clone();
    let policy = match state.approve.get() {
        None => None, // the gate is off
        Some(_) if modes.is_empty() => host,
        Some(approve) => {
            let mut policy = host.unwrap_or_else(|| Permissions {
                mode: PermissionMode::Manual,
                always_ask: approve == Approve::All,
                ..Default::default()
            });
            let silent = policy.mode == PermissionMode::DontAsk || modes.contains(&PermissionMode::DontAsk);
            policy.mode = modes.iter().copied().fold(policy.mode, PermissionMode::stricter);
            // Plan asks for a read when every call is asked for, which a mode that never asks refuses
            policy.deny_prompts |= silent && policy.mode != PermissionMode::DontAsk;
            Some(policy)
        }
    };
    if !policy.as_ref().is_some_and(may_open) {
        state.turn_access.set(false);
    }
    state.permissions.replace(policy);
}

/// Whether the user may give a task Full access while it runs.
fn may_open(p: &Permissions) -> bool {
    p.mode == PermissionMode::Auto && !p.disable_bypass && !p.always_ask && !p.deny_prompts && !p.unrestricted()
}

/// The policy that counts now, for a worker. It receives no per-turn approvals or parent transcript.
pub fn argument(app: &App) -> String {
    if let Some(p) = app.state::<State>().permissions.borrow().as_ref() {
        return p.argument();
    }
    match policy(app) {
        Some(Approve::Changes) => "approve=changes",
        _ => "approve=all",
    }
    .into()
}

// Detached programs are judged against their initiating request, including
// when the user has already moved to another turn.
tokio::task_local! {pub(crate) static JOB_TASK:JobTask;}

/// What a detached program was begun for.
pub(crate) struct JobTask {
    pub task: String,
    /// The turn that began it. `None` when that was in a program that is gone.
    pub turn: Option<u64>,
}

/// What the user asked for with the message of this turn, when calls are judged by it.
pub fn task(app: &App) -> String {
    app.state::<State>().task.borrow().clone()
}

pub(crate) fn turn(app: &App) -> u64 {
    app.state::<State>().turn.get()
}

/// Whether this is a detached program that another turn began. What the user gave this turn is not for it.
fn of_another_turn(app: &App) -> bool {
    JOB_TASK.try_with(|job| job.turn != Some(turn(app))).unwrap_or(false)
}

/// What the user asked for, when the message of the turn that has begun is not in their words. It counts until
/// the next message. With an empty one every call that would be judged by it is asked for.
pub fn asked_for(app: &App, request: &str) {
    app.state::<State>().task.replace(request.to_string());
}

/// Child sessions inherit the policy, never a grant for this turn.
pub fn policy(app: &App) -> Option<Approve> {
    app.state::<State>().approve.get()
}

/// Grant or revoke Full access for the current Auto task. The trusted host
/// verifies which task is active. This never answers a pending user prompt.
pub fn set_turn_access(app: &App, enabled: bool) -> bool {
    let state = app.state::<State>();
    if enabled && !state.permissions.borrow().as_ref().is_some_and(may_open) {
        return false;
    }
    state.turn_access.set(enabled);
    if enabled {
        state.access_granted.notify_waiters();
    }
    true
}

/// Takes back what was allowed until the end of the turn.
pub fn forget(app: &App) {
    modes::forget(app);
    let state = app.state::<State>();
    state.allowed.set(false);
    state.project_scripts.set(false);
    state.turn_access.set(false);
    state.outside.borrow_mut().clear();
}

/// Whether the current session permits asking the user for input.
pub fn can_prompt(app: &App) -> bool {
    app.state::<State>()
        .permissions
        .borrow()
        .as_ref()
        .is_none_or(|p| p.mode != PermissionMode::DontAsk && !p.deny_prompts)
}

const TERMINAL_SESSIONS: &str = "Start a new terminal task with command. Only wait after a tool result explicitly says a command is still running. Then call terminal with that session number and wait_seconds until the actual exit status arrives. For a job of minutes set wait_seconds, at most 540, on the call that starts it. The first long wait comes back once after a minute with what was printed so far: read it, end a job that goes wrong with reset, else wait on. One long wait takes the place of many short checks: do not look at a running job again and again with ps, tail, date or sleep. Never poll idle sessions, restart a pending command or infer success from silence. Use a separate terminal session with background=true for a persistent service or independent work and check its result before claiming completion. Never detach a process with nohup or a trailing &. For a local preview, serve only an authorized public subdirectory with python3 -I -m http.server PORT --bind 127.0.0.1 --directory SUBDIR in that session. Check the loopback URL in a separate call from another session. Do not change to a parent folder or expose the project root.";

/// An unsupported detached launch can be declined without pausing the chat.
/// This hint can only reject a call. Never rewrite or execute any part of it.
fn detached(command: &str) -> bool {
    if let Some(parts) = commands(command) {
        return parts.iter().any(|part| {
            part.end == "&"
                || part
                    .words
                    .first()
                    .is_some_and(|w| w.text.rsplit('/').next() == Some("nohup"))
        });
    }
    // Redirects can make the whole command opaque.
    command.trim_end().strip_suffix('&').is_some_and(|s| !s.ends_with('&'))
        || command
            .split(|c: char| c.is_whitespace() || "()|;".contains(c))
            .any(|part| part == "&" || part.rsplit('/').next() == Some("nohup"))
}

/// A call that the gate judges.
struct Case {
    args: (String, Settings),
    /// What the model gets in place of the tool.
    result: Option<ToolResult>,
    /// Whether another program does it, as it stands.
    foreign: bool,
}

async fn hook(app: &App, call: &mut Call<'_, (String, Settings), ToolResult>) -> Result<()> {
    if call.result.is_some() || call.error.is_some() {
        return Ok(()); // the tool does not run
    }
    let mut case = Case {
        args: std::mem::take(&mut call.args),
        result: None,
        foreign: false,
    };
    let checked = check(app, &mut case).await;
    (call.args, call.result) = (case.args, case.result);
    checked
}

/// Asks for a call that has to be asked for, and answers in place of the tool when it is refused. What the rules
/// of the user say comes ahead of all else, also where the gate is off or everything is allowed.
async fn check(app: &App, call: &mut Case) -> Result<()> {
    // Only this gate can label a validated storage scan. Never accept the
    // internal flag from model arguments, even when approvals are disabled.
    if call.args.0 == "terminal" {
        call.args.1.remove(terminal::STORAGE_SCAN);
    }
    let (tool, args) = &call.args;
    let verdict = rules::verdict(app, tool, args, call.foreign)?;
    if let Some(denied) = verdict.as_ref().filter(|verdict| verdict.effect == Effect::Deny) {
        call.result = Some(ToolResult::blocked(denied.refusal()));
        return Ok(());
    }
    if call.foreign
        && let Some(why) = foreign::meets_kept(app, tool, args)?
    {
        call.result = Some(ToolResult::blocked(why));
        return Ok(());
    }
    let Some(verdict) = verdict else {
        return judge_call(app, call, None).await.map(|_| ());
    };
    // what is judged may put another command in the place of this one
    let asked_for = call.args.clone();
    if judge_call(app, call, Some(&verdict)).await? || call.result.is_some() {
        return Ok(());
    }
    if !answers(app) {
        call.result = Some(ToolResult::blocked(verdict.refusal()));
        return Ok(());
    }
    let (tool, mut args) = asked_for;
    let folder = match tool.as_str() {
        "terminal" if !call.foreign => terminal::folder(app, &args).unwrap_or_default(),
        _ => app.cwd(),
    };
    if tool == "mcp" {
        args = tools::integrations::sent(&args);
    }
    let outside = if call.foreign && foreign::is_file_tool(&tool) {
        foreign::leads(app, &tool, &args)?
    } else if tool != "terminal" && tools::native(app, &tool)? {
        tools::outside(app, &tool, &args)?
    } else {
        Vec::new()
    };
    if tool == "memory" || tool == "revert" && !flag(&args, "preview") {
        tell_changes(app, &tool, &mut args)?;
    }
    tell_places(&tool, &mut args, &outside)?;
    tell_rule(&mut args, Some(&verdict));
    let is_command = tool == "terminal";
    args.remove(PATHS);
    let question = Question {
        step: tools::step().map(|step| step.id),
        tool,
        args,
        cwd: folder.clone(),
        reason: Reason::Review,
    };
    let cancel = kernel::cancel(app);
    let allow = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        allow = ASK.call(app, question, |_, _| Box::pin(async { Ok(Allow::No) })) => allow?,
    };
    match allow {
        Allow::No => refuse(call),
        // for this one call, whatever the answer was meant for
        Allow::Once | Allow::Turn if is_command => pin(&folder),
        Allow::Once | Allow::Turn => {}
    }
    Ok(())
}

/// Whether there is somebody to ask: the gate is on, and the session may ask.
fn answers(app: &App) -> bool {
    app.state::<State>().approve.get().is_some() && can_prompt(app)
}

/// Judges a call by the mode of the session, and tells whether the user was asked. With a rule that has the user
/// asked, nothing else answers a question here.
async fn judge_call(app: &App, call: &mut Case, ruled: Option<&Verdict>) -> Result<bool> {
    let state = app.state::<State>();
    let Some(approve) = state.approve.get() else {
        return Ok(false);
    };
    let (tool, args) = &call.args;
    if tool == status::NAME {
        // Only exact variable presence can be returned by this built-in.
        if !automatic_tools(app) {
            refuse(call);
        }
        return Ok(false);
    }
    if tool == "room" && crate::chat::meta(app).contains_key(crate::chat::ROOM) {
        // it touches nothing but the board and the notes that wait for the user, and who is asked has a gate of its own
        return Ok(false);
    }
    // This tool only collects a reply. Any later tool call still goes through the gate.
    if tool == "ask_user" {
        if !can_prompt(app) {
            refuse(call)
        }
        return Ok(false);
    }
    let folder = match tool.as_str() {
        "terminal" if !call.foreign => terminal::folder(app, args),
        _ => Some(app.cwd()),
    };
    // these put a command of their own in the place of one, or tell of tools that only Waja's agents have
    let automatic_tools = !call.foreign && automatic_tools(app);
    let place = Place::new(&app.cwd(), folder.clone(), app.env("HOME").map(PathBuf::from)).digging(call.foreign);
    let permissions = state.permissions.borrow().clone();
    // a policy tells by itself that every call is asked for
    let approve = permissions.as_ref().map_or(approve, |_| Approve::Changes);
    let unrestricted = permissions.as_ref().is_some_and(|p| open(app, &state, p));
    if matches!(tool.as_str(), "mcp" | "websearch")
        && tools::native(app, tool)?
        && let Some(wanted) = tools::integrations::app_call(app, tool, args)?
    {
        return app_tool(app, call, wanted, permissions.as_ref(), approve, ruled).await;
    }
    let cwd = folder.unwrap_or_default();
    let own = own::Own::new(app);
    let (mut steers, mut skill) = (false, false);
    if tool == "terminal" && !unrestricted {
        let known = !cwd.as_os_str().is_empty();
        let from = if known { cwd.clone() } else { app.cwd() };
        let (command, input) = (string(args, "command"), string(args, "input"));
        steers = [&command, &input].into_iter().any(|text| own.steers(text, &from));
        skill = steers && known && input.is_empty() && own.runs_skill(&command, &from);
        steers &= !skill;
    }
    let check = match &permissions {
        Some(p) if tool == "terminal" => {
            let command = string(args, "command");
            let grants = rules::allows_command(app, &cwd);
            shell::inspect(p, &app.cwd(), &cwd, &command, steers, skill.then_some(&own), &grants)
        }
        None if steers => shell::Check::Ask(Reason::Critical),
        _ => shell::Check::Normal,
    };
    let required = ruled.is_some() || matches!(check, shell::Check::Require(_));
    if tool == "terminal"
        && automatic_tools
        && matches!(
            check,
            shell::Check::Normal | shell::Check::Ask(Reason::External | Reason::Review)
        )
        && !cwd.as_os_str().is_empty()
        && string(args, "input").is_empty()
        && !flag(args, "reset")
        && !flag(args, "background")
    {
        let command = string(args, "command");
        if !unrestricted && disk::incompatible(&command) {
            call.result = Some(ToolResult::skipped(
                "Nothing ran. macOS du cannot combine -d with -a or -s. Use du -h -d 1 . or du -sh -- ~/* instead.",
            ));
            return Ok(false);
        }
        if let Some(script) = disk::read_only(
            &command,
            app.env("HOME").as_deref(),
            &cwd,
            matches!(check, shell::Check::Ask(_)),
        ) {
            if !unrestricted {
                pin(&cwd);
            }
            call.args.1.insert(terminal::STORAGE_SCAN.into(), true.into());
            call.args.1.insert("command".into(), script.into());
            return Ok(false);
        }
        if unrestricted && let Some(script) = fallback::prepare(&command) {
            call.args.1.insert("command".into(), script.into());
            return Ok(false);
        }
    }
    // Only a trusted host can authorize this path: with the policy of the session, or for the task that runs.
    // Commands outside the diagnostic helpers run as supplied, with normal
    // terminal scheduling, exit codes and cancellation. No per-cwd grant.
    if unrestricted {
        return Ok(false);
    }
    let automatic = permissions
        .as_ref()
        .is_some_and(|p| p.mode == PermissionMode::Auto && !p.always_ask)
        && !required;
    let file = call.foreign && foreign::is_file_tool(tool);
    let native = file || tool != "terminal" && tools::native(app, tool)?;
    if native && !file {
        // the file tools do not work in the home of Waja, so nobody is asked for it
        tools::refuse_own(app, tool, args, |name| own.reached(&app.cwd(), name))?;
    }
    let (outside, beyond) = match &permissions {
        _ if file => {
            let way = foreign::way(app, permissions.as_ref(), tool, args)?;
            (way.leads, way.reason)
        }
        Some(p) if native => {
            let outside = tools::outside(app, tool, args)?;
            let beyond = shell::beyond(p, &outside);
            (outside, beyond)
        }
        _ => (Vec::new(), None),
    };
    let let_through = || {
        if !file {
            state.outside.borrow_mut().extend(outside.iter().cloned());
        }
    };
    let assessment = if native {
        match tool.as_str() {
            // A Code Mode envelope has no authority. Its children are gated individually.
            "execute" | "wait" => return Ok(false),
            // What an agent notes itself waits for the user, so nobody is asked when it is noted. While
            // planning nothing is written, as with any note.
            "memory"
                if string(args, "scope") == "agent"
                    && string(args, "action") != "list"
                    && permissions.as_ref().is_none_or(|p| p.mode != PermissionMode::Plan) =>
            {
                return Ok(false);
            }
            // Only the built-ins may use their own note and snapshot checks directly in Auto.
            "memory" | "revert" if automatic && matches!(beyond, None | Some(Reason::External)) => {
                let_through();
                return Ok(false);
            }
            // It changes nothing but the plan shown in the chat.
            "todo" => None,
            "write" if string(args, "operation") == "delete" => Some(Reason::Critical),
            "skill" | "reference" | "review_diff" if approve == Approve::Changes => None,
            "memory" if args.get("action").and_then(|v| v.as_str()) != Some("list") => Some(Reason::Critical),
            "revert"
                if (args.contains_key("id") || args.contains_key("turn_id"))
                    && args.get("preview").and_then(serde_json::Value::as_bool) != Some(true) =>
            {
                Some(Reason::Critical)
            }
            "patch"
                if string(args, "patch")
                    .lines()
                    .any(|line| line.starts_with("*** Delete File:")) =>
            {
                Some(Reason::Critical)
            }
            "read" | "glob" | "grep" | "read_output" | "session_search" | "session_read" | "memory" | "revert"
                if approve == Approve::Changes =>
            {
                None
            }
            _ => judge(approve, tool, args, &place),
        }
    } else {
        judge(approve, tool, args, &place)
    };
    let assessment = match (beyond, assessment) {
        (Some(Reason::External | Reason::Review), Some(Reason::Critical)) | (None, _) => assessment,
        (beyond, _) => beyond,
    };
    let reason = match (check, assessment) {
        (shell::Check::Deny, _) => {
            refuse(call);
            return Ok(false);
        }
        (_, Some(Reason::Secret)) => Reason::Secret,
        // Only upgrade an unrecognized local read, never a secret, an
        // explicit rule, a dynamic command or an interactive/background job.
        (shell::Check::Normal, assessment @ (None | Some(Reason::Change)))
            if tool == "terminal"
                && automatic_tools
                && !flag(args, "background")
                && !flag(args, "reset")
                && string(args, "input").is_empty()
                && (assessment.is_none() || routine::reads(&string(args, "command"), &place)) =>
        {
            if let Some(script) = fallback::prepare(&string(args, "command")) {
                call.args.1.insert("command".into(), script.into());
            }
            pin(&cwd);
            return Ok(false);
        }
        (shell::Check::Ask(Reason::Review), Some(Reason::Change))
            if permissions.as_ref().is_some_and(|p| {
                !p.always_ask
                    && !flag(args, "reset")
                    && !flag(args, "background")
                    && string(args, "input").is_empty()
                    && project_script::edit(&string(args, "command"), &app.cwd(), &cwd, p)
            }) =>
        {
            Reason::ProjectScript
        }
        (shell::Check::Ask(reason) | shell::Check::Require(reason), _) => reason,
        // A saved rule cannot grant an interactive input or an entire background session.
        (shell::Check::Allow, Some(Reason::Change))
            if !flag(args, "background")
                && !flag(args, "reset")
                && permissions
                    .as_ref()
                    .is_some_and(|p| p.mode != PermissionMode::Plan && !p.always_ask) =>
        {
            pin(&cwd);
            return Ok(false);
        }
        (_, Some(reason)) => reason,
        (_, None)
            if permissions.as_ref().is_some_and(|p| p.always_ask)
                && (tool != "terminal" || !string(args, "command").is_empty()) =>
        {
            Reason::Every
        }
        (_, None) => {
            // A previous call in the same batch can move the shell outside the approved directory.
            if permissions.is_some() && tool == "terminal" {
                pin(&cwd);
            }
            let_through();
            return Ok(false);
        }
    };
    if permissions.is_none() && state.allowed.get() && !matches!(reason, Reason::Secret | Reason::Critical) {
        return Ok(false);
    }
    // a rule of the user answers for a plain change, and for a place outside the project
    if ruled.is_none()
        && matches!(reason, Reason::Change | Reason::External)
        && permissions
            .as_ref()
            .is_some_and(|p| p.mode != PermissionMode::Plan && !p.always_ask)
        && rules::allows(app, tool, args, call.foreign)?
    {
        let_through();
        return Ok(false);
    }
    let review =
        native && (reason == Reason::Critical || beyond.is_some()) && matches!(tool.as_str(), "memory" | "revert");
    let active_mode = || {
        if automatic && !state.turn_access.get() {
            "Auto"
        } else {
            "Full access"
        }
    };
    // A broad read can look like a secret sweep. Never grant the shell based
    // on these hints or execute part of a pipeline. Hand the agent a narrower
    // alternative before a prompt can be created.
    if tool == "terminal"
        && automatic_tools
        && matches!(reason, Reason::Secret | Reason::External | Reason::Review)
        && string(args, "input").is_empty()
        && !flag(args, "reset")
        && status::probe(&string(args, "command"))
    {
        let mode = active_mode();
        call.result = Some(ToolResult::blocked(format!(
            "{mode} blocked an environment probe. Nothing ran. Use env_status for one required variable name at a time. Never print the value or ask for credentials."
        )));
        return Ok(false);
    }
    if reason == Reason::Review && automatic_tools && detached(&string(args, "command")) {
        let mode = active_mode();
        call.result = Some(ToolResult::skipped(format!(
            "{mode} skipped an unsupported detached command. Nothing ran. {TERMINAL_SESSIONS} Continue only within the requested scope. If the site is outside the allowed folders, report the missing access."
        )));
        return Ok(false);
    }
    let mut question = Question {
        step: tools::step().map(|step| step.id),
        tool: tool.clone(),
        args: args.clone(),
        cwd: cwd.clone(),
        reason,
    };
    question.args.remove(PATHS);
    tell_rule(&mut question.args, ruled);
    if review && can_prompt(app) && permissions.as_ref().is_none_or(|p| p.mode != PermissionMode::Plan) {
        tell_changes(app, tool, &mut question.args)?;
    }
    tell_places(tool, &mut question.args, &outside)?;
    let cancel = kernel::cancel(app);
    let allow = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        allow = modes::decide(app, question, permissions.as_ref(), automatic, required) => allow?,
    };
    if allow != Allow::No {
        let_through();
    }
    match (allow, ruled) {
        (Allow::No, Some(rule)) if !answers(app) => {
            call.result = Some(ToolResult::blocked(rule.refusal()));
            return Ok(true);
        }
        _ => {}
    }
    match allow {
        Allow::Once => pin(&cwd),
        Allow::Turn if review => pin(&cwd),
        Allow::Turn => {
            if reason == Reason::ProjectScript {
                state.project_scripts.set(true);
            }
            state.allowed.set(true);
            if permissions.is_some() {
                pin(&cwd);
            }
        }
        Allow::No if automatic && !can_prompt(app) => {
            let why = match reason {
                Reason::Secret if automatic_tools => {
                    "This could expose credentials or environment values. Use env_status with one exact variable name if only presence matters."
                }
                Reason::Secret => "This could expose credentials or environment values.",
                Reason::Critical => "Destructive, privileged and publishing actions require explicit review.",
                Reason::Review => {
                    "The command could not be safely inspected. Keep independent checks in separate calls. Submit one change at a time and verify it in another call."
                }
                Reason::Input => "Interactive input requires explicit review.",
                _ => "The action could not be confirmed as low risk and in scope for this request.",
            };
            let blocked = matches!(reason, Reason::Critical | Reason::Secret | Reason::Input);
            let mode = active_mode();
            let verdict = if blocked { "blocked" } else { "skipped" };
            let next = if automatic_tools && tool == "terminal" && disk::requested(&string(args, "command")) {
                "For storage checks run df -h / or du -sh -- ~/* alone. Do not combine a disk check with other operations."
            } else {
                "Use a permitted, narrower source or complete the independent parts of the task."
            };
            let text = format!(
                "{mode} {verdict} this call. Nothing ran. {why} {next} Do not retry the blocked operation or wait for approval."
            );
            call.result = Some(if blocked {
                ToolResult::blocked(text)
            } else {
                ToolResult::skipped(text)
            });
        }
        Allow::No if permissions.as_ref().is_some_and(|p| p.deny_prompts) => {
            call.result = Some(ToolResult::blocked(UNATTENDED));
        }
        Allow::No => refuse(call),
    }
    Ok(true)
}

const UNATTENDED: &str = "This step requires permission or is restricted. Nothing ran. This job runs without prompts. Do not retry this step or run extra checks just to prove it never ran. Finish independent work and report the limitation.";

/// Tells in a question what a note or a restoring changes.
fn tell_changes(app: &App, tool: &str, args: &mut Settings) -> Result<()> {
    if tool == "revert" {
        return tools::describe_revert(app, args);
    }
    args.entry("scope").or_insert_with(|| "project".into());
    Ok(())
}

/// Neither a link nor `~` tells where it leads, so the question does. `outside` is where the files of the call are
/// that are not in the project.
fn tell_places(tool: &str, args: &mut Settings, outside: &[PathBuf]) -> Result<()> {
    let (path, patch) = (string(args, "path"), string(args, "patch"));
    let headers = patch
        .lines()
        .filter_map(|line| line.strip_prefix("*** ")?.split_once(": "));
    let names: Vec<&str> = headers.map(|(_, name)| name).chain([path.as_str()]).collect();
    let named = |path: &PathBuf| names.iter().any(|name| std::path::Path::new(name) == path);
    if tool != "revert" && outside.iter().any(|path| !named(path)) {
        args.insert("leads_to".into(), serde_json::to_value(outside)?);
    }
    Ok(())
}

/// Tells in a question which rule has it asked.
fn tell_rule(args: &mut Settings, verdict: Option<&Verdict>) {
    if let Some(given) = args.remove(RULE) {
        args.insert(NO_RULE.into(), given);
    }
    if let Some(verdict) = verdict {
        args.insert(RULE.into(), verdict.told());
    }
}

/// What the user has set for a tool of an app decides about it. Full access does not loosen that, no model
/// judges it, and no answer holds for a second call. A command in the terminal can change what is set, or
/// speak to the server by itself: it is asked for like any other, and Full access for everything lets it
/// through.
async fn app_tool(
    app: &App,
    call: &mut Case,
    wanted: AppCall,
    permissions: Option<&Permissions>,
    approve: Approve,
    ruled: Option<&Verdict>,
) -> Result<bool> {
    let state = app.state::<State>();
    let planning = permissions.is_some_and(|p| p.mode == PermissionMode::Plan);
    let every = permissions.map_or(approve == Approve::All && !state.allowed.get(), |p| p.always_ask);
    let reason = match wanted.level {
        Level::Off => {
            call.result = Some(ToolResult::blocked(format!(
                "The user has switched off {} of the app {}. Nothing ran. Do not try another way to it. Finish independent work and say what is missing.",
                wanted.what(),
                wanted.server
            )));
            return Ok(false);
        }
        Level::Allow if planning && !wanted.reads => {
            refuse(call);
            return Ok(false);
        }
        Level::Allow if every => Reason::Every,
        Level::Allow => return Ok(false),
        Level::Ask => Reason::App,
    };
    let mut args = match call.args.0.as_str() {
        "mcp" => tools::integrations::sent(&call.args.1),
        _ => call.args.1.clone(),
    };
    args.insert("server".into(), wanted.server.as_str().into());
    if let Some(tool) = &wanted.tool {
        args.insert("name".into(), tool.as_str().into());
    }
    tell_rule(&mut args, ruled);
    let question = Question {
        step: tools::step().map(|step| step.id),
        tool: call.args.0.clone(),
        args,
        cwd: app.cwd(),
        reason,
    };
    let cancel = kernel::cancel(app);
    let allow = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        allow = modes::decide(app, question, permissions, false, ruled.is_some()) => allow?,
    };
    match allow {
        Allow::No
            if !answers(app)
                && let Some(rule) = ruled =>
        {
            call.result = Some(ToolResult::blocked(rule.refusal()));
            return Ok(true);
        }
        Allow::No if permissions.is_some_and(|p| p.deny_prompts) => {
            call.result = Some(ToolResult::blocked(UNATTENDED));
            return Ok(true);
        }
        Allow::No => {
            refuse(call);
            return Ok(true);
        }
        Allow::Turn if reason == Reason::Every && ruled.is_none() => state.allowed.set(true),
        Allow::Turn | Allow::Once => {}
    }
    if let Some(step) = tools::step() {
        step.extras.borrow_mut().insert(APP.into(), wanted.mark().into());
    }
    Ok(true)
}

/// Whether the step that runs was let through for this call. It holds for one.
pub(crate) fn passed(call: &AppCall) -> bool {
    let mark = tools::step().and_then(|step| step.extras.borrow_mut().remove(APP));
    mark.is_some_and(|mark| mark == call.mark())
}

fn pin(cwd: &std::path::Path) {
    if let Some(step) = tools::step() {
        step.extras
            .borrow_mut()
            .insert(FOLDER.into(), cwd.to_string_lossy().into_owned().into());
    }
}

fn refuse(call: &mut Case) {
    call.result = Some(ToolResult::blocked(REFUSED));
}

/// What the model gets for a command or an input when its session is not in the folder any more that
/// the user was asked for: the calls of one answer are asked for together and run one after another,
/// so one of them may have moved the shell since. `None` when it is there, or no folder was asked for.
pub(crate) fn moved(now: Option<PathBuf>) -> Option<String> {
    let step = tools::step()?;
    let asked = step.extras.borrow().get(FOLDER)?.as_str()?.to_string();
    let now = now.unwrap_or_default().to_string_lossy().into_owned();
    // a new session is asked for by the app's folder, which may be named through a link
    let real = std::fs::canonicalize(&asked);
    if now == asked || real.is_ok_and(|real| real.to_string_lossy() == now) {
        return None;
    }
    let [asked, now] = [asked, now].map(|folder| {
        if folder.is_empty() {
            "an unknown folder".to_string()
        } else {
            folder
        }
    });
    Some(format!(
        "[Nothing was done. The user allowed it in {asked}, and this session is in {now} by now: call again.]"
    ))
}

/// Why a call has to be asked for; `None`: it runs at once. What its text allows may still be asked for
/// because of where it runs.
pub fn judge(approve: Approve, tool: &str, args: &Settings, place: &Place) -> Option<Reason> {
    let command = string(args, "command");
    // a `cd` to where the chat is anyway changes nothing: the rest is judged as if it stood alone
    let (rest, place) = enter(&command, place);
    let mut args = args.clone();
    if rest.len() < command.len() {
        args.insert("command".into(), rest.into());
    }
    let reason = reason(approve, tool, &args);
    if tool != "terminal" || command.is_empty() && string(&args, "input").is_empty() {
        return reason;
    }
    match ground(rest, &place) {
        Some(Reason::Secret) => Some(Reason::Secret),
        found => reason.or(found),
    }
}

/// A command without a `cd` ahead of it that leads to the folder of the chat or one below it, and where
/// it runs then.
fn enter<'a>(text: &'a str, place: &Place) -> (&'a str, Place) {
    let commands = commands(text).unwrap_or_default();
    if let Some(Command { words, end, behind }) = commands.first()
        && let [cd, folder] = words.as_slice()
        && cd.bare() == "cd"
        && cd.text == "cd"
        && matches!(*end, "&&" | ";" | "\n")
        && !folder.bare().contains(['$', '*', '?', '[', '{'])
    {
        let there = place.moved(Some(&folder.text), folder.quoted > 0);
        if there.is_the_chats() {
            return (&text[*behind..], there);
        }
    }
    (text, place.clone())
}

/// Why a command has to be asked for because of where it runs, if its text allows it.
fn ground(text: &str, place: &Place) -> Option<Reason> {
    if let Some(reason) = of_folder(place) {
        return Some(reason);
    }
    let commands = commands(text)?;
    let (mut place, mut left) = (place.clone(), MOST);
    for (at, command) in commands.iter().enumerate() {
        let words = &command.words;
        if let Some(reason) = words.get(1..).and_then(|words| of_paths(words, &place, &mut left)) {
            return Some(reason);
        }
        let fine = match words.first().map(Word::bare) {
            Some("cd") => {
                let folder = words.get(1);
                place = if surely_runs(&commands, at) {
                    place.moved(
                        folder.map(|word| word.text.as_str()),
                        folder.is_none_or(|word| word.quoted > 0),
                    )
                } else {
                    place.lost()
                };
                if let Some(reason) = of_folder(&place) {
                    return Some(reason);
                }
                true
            }
            // the settings and hooks of another repository may name programs of their own
            Some("git") => place.is_the_chats(),
            Some("grep") if words.iter().any(|word| roams(&word.text)) || place.digs(&named(&words[1..])) => {
                finds_no_secret(&words[1..], &place, &mut left)
            }
            _ => true,
        };
        if !fine {
            return Some(Reason::Change);
        }
    }
    None
}

/// Why a folder makes all that is read there worth a question: keys may lie in it under any name.
fn of_folder(place: &Place) -> Option<Reason> {
    place.way().map_or(Some(Reason::Change), |way| of_way(&way))
}

fn of_way(way: &str) -> Option<Reason> {
    match secret(way) {
        true => Some(Reason::Secret),
        false => hidden(way).then_some(Reason::Change),
    }
}

/// Why one of the paths that a command names leads to what may hold keys, though its name tells
/// nothing: by a link. Of a pattern it is the folder that is looked at.
fn of_paths(words: &[Word], place: &Place, left: &mut usize) -> Option<Reason> {
    for word in words.iter().filter(|word| !word.text.starts_with('-')) {
        *left = left.saturating_sub(1);
        if *left == 0 {
            return Some(Reason::Change);
        }
        let folder = match word.bare().find(['*', '?']) {
            Some(at) => word.text[..at].rsplit_once('/').map_or(".", |(folder, _)| folder),
            None => &word.text,
        };
        let way = place.leads_to(folder, word.quoted > 0);
        if let Some(reason) = way.and_then(|way| of_way(&way)) {
            return Some(reason);
        }
    }
    None
}

/// Whether a `cd` among these commands has surely run when the ones behind it do: none ahead of it may
/// keep it from that, or all behind it wait for it. In a pipe it moves nothing.
fn surely_runs(commands: &[Command], at: usize) -> bool {
    let (ahead, behind) = commands.split_at(at);
    let pipes = |end: &str| matches!(end, "|" | "||" | "&");
    let first = |command: &Command| {
        matches!(command.end, ";" | "\n") || command.words.first().is_some_and(|word| word.text == "cd")
    };
    let last = |command: &Command| matches!(command.end, "&&" | "|" | "");
    !pipes(behind[0].end)
        && !ahead.last().is_some_and(|command| pipes(command.end))
        && (ahead.iter().all(first) || behind.iter().all(last))
}

/// Whether a search of `grep` through folders meets no file that may hold keys.
fn finds_no_secret(words: &[Word], place: &Place, left: &mut usize) -> bool {
    let values = |name: &'static str| words.iter().filter_map(move |word| word.text.strip_prefix(name));
    let mut only = values("--include=").peekable();
    if only.peek().is_some() && only.all(told) {
        return true;
    }
    let without: Vec<&str> = values("--exclude-dir=").collect();
    let paths = paths(words).unwrap_or_default();
    !paths.is_empty() && paths.iter().all(|path| place.is_harmless(path, &without, left))
}

/// How many names a question may look at.
const MOST: usize = 5_000;

/// Why a call has to be asked for by its text alone; `None`: that allows it.
pub fn reason(approve: Approve, tool: &str, args: &Settings) -> Option<Reason> {
    let other = match approve {
        Approve::Changes => Reason::Change,
        Approve::All => Reason::Every,
    };
    if tool != "terminal" {
        return Some(other);
    }
    // read as the terminal reads them; it types the input when something runs, and runs the
    // command when nothing does
    let (command, input) = (string(args, "command"), string(args, "input"));
    if [&command, &input].into_iter().any(|text| secret(text) || sweeps(text)) {
        Some(Reason::Secret)
    } else if [&command, &input].into_iter().any(|text| own::runs(text)) {
        Some(Reason::Critical)
    } else if !input.is_empty() {
        Some(Reason::Input)
    } else if command.is_empty() || approve == Approve::Changes && !flag(args, "background") && known_reads(&command) {
        None // without a command it waits, or resets the session
    } else {
        Some(other)
    }
}

/// Whether a text names a file that holds keys: as it stands, or without quotes, backslashes and
/// all that is not printed in ASCII, as `.e''nv` is `.env` to the shell.
pub(crate) fn secret(text: &str) -> bool {
    // macOS takes these letters for an `s` and `ss` in the name of a file
    let text = text.to_lowercase().replace('ſ', "s").replace('ß', "ss");
    let mut plain = text.replace("\\\n", "");
    plain.retain(|c| (c.is_ascii_graphic() || c.is_ascii_whitespace()) && !matches!(c, '\'' | '"' | '\\'));
    SECRET.is_match(&text) || SECRET.is_match(&plain)
}

/// Whether a text is seen to sweep up or print secrets without naming one. These are plain signs,
/// looked for in the whole of it, whatever stands around them.
fn sweeps(text: &str) -> bool {
    let text = text.replace("\\\n", ""); // a command that goes on on the next line
    let bare = text.replace(QUOTES, "");
    VARIABLE.is_match(&text)
        || bare.split(splits).any(environment)
        || leads(&patterns(&text).replace(QUOTES, ""))
        || searches(&text, &bare)
}

fn splits(c: char) -> bool {
    ";|&()`\n".contains(c)
}

/// Whether a pattern may match a hidden file, as it stands or in the folder that a `cd` ahead of it
/// goes to, or whether the `environ` of [`SECRET`] is behind a `cd`.
fn leads(text: &str) -> bool {
    let words = text.split(|c: char| splits(c) || c.is_whitespace());
    let (mut cd, mut moved, mut inside) = (false, false, false);
    words.filter(|word| !word.is_empty()).any(|word| {
        let pattern = word.contains(['*', '?', '[']) && (inside || dotted(word));
        let environ = moved && word.to_lowercase().starts_with("environ");
        moved |= cd;
        inside |= cd && dotted(word);
        cd = word == "cd" || cd && word.starts_with('-');
        pattern || environ
    })
}

/// Whether a search goes through files that nobody named. The options of a command count for that
/// command alone; where the commands are not sure, those in the whole text do. A quoted text may be
/// a command itself, so they are looked for without quotes; what grep takes for its pattern and its
/// paths is told by the words as they are. Behind a `cd` that may lead out of this folder no path is
/// known to be below it.
fn searches(text: &str, bare: &str) -> bool {
    let uncovered = |text: &str| tokens(text).any(|word| word == "rg") && tokens(text).any(uncovers);
    let roaming = |text: &str| tokens(text).any(grep) && tokens(text).any(roams);
    let Some(commands) = commands(text) else {
        return uncovered(bare) || roaming(bare);
    };
    let mut away = false;
    commands.iter().any(|Command { words, .. }| {
        let bare: Vec<String> = words.iter().map(|word| word.text.replace(QUOTES, "")).collect();
        let at = bare.iter().position(|word| tokens(word).any(grep)).unwrap_or_default();
        let sure = || !away && grep(&words[at].text) && stays(&words[at + 1..]);
        let found = uncovered(&bare.join(" ")) || roaming(&bare[at..].join(" ")) && !sure();
        if let Some(at) = bare.iter().position(|word| word == "cd") {
            let folder = bare[at + 1..]
                .iter()
                .find(|word| *word == "-" || !word.starts_with('-'));
            away |= folder.is_none_or(|folder| folder == "-" || outside(folder));
        }
        found
    })
}

/// The names and options in a text: what is made of letters, digits, `_`, `-`, `/` and `.`. A program
/// comes without the folder `bin` it is in.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && !"_-/.".contains(c))
        .filter_map(|token| token.rsplit("bin/").next())
}

fn grep(word: &str) -> bool {
    matches!(word, "grep" | "egrep" | "fgrep")
}

/// Whether an option has ripgrep read hidden or ignored files.
fn uncovers(word: &str) -> bool {
    let short = bundle(word, "ABCEMTdefgjmrt").is_some_and(|(flags, _)| flags.contains(['u', '.']));
    short || matches!(word, "--hidden" | "--unrestricted") || word.starts_with("--no-ignore")
}

/// Whether an option has grep go through folders: `-rn`, `--recursive`, `-d recurse`.
fn roams(word: &str) -> bool {
    let short = bundle(word, VALUED).is_some_and(|(flags, _)| flags.contains(['r', 'R']));
    short || word == "recurse" || word.starts_with('-') && word.contains("recurs")
}

/// Whether the words behind `grep` name paths, all of them below this folder.
fn stays(words: &[Word]) -> bool {
    // this folder, all that is in it, or what may be outside of it
    let wide = |path: &&str| outside(path) || path.split('/').all(|part| matches!(part, "" | "." | "*"));
    paths(words).is_some_and(|paths| !paths.is_empty() && !paths.iter().any(wide))
}

/// The paths among the words behind `grep`; `None` when an option may hold the pattern, or take the
/// next word.
fn paths(words: &[Word]) -> Option<Vec<&str>> {
    let mut pattern = false;
    let mut named = Vec::new();
    let mut words = words.iter().map(|word| word.text.as_str());
    while let Some(word) = words.next() {
        if let Some((_, value)) = bundle(word, VALUED) {
            pattern |= value.starts_with(['e', 'f']);
            if value.len() == 1 {
                words.next();
            }
        } else if !word.starts_with("--") {
            named.push(word);
        } else if word != "--recursive" && !word.starts_with("--include=") && !word.starts_with("--exclude-dir=") {
            return None;
        }
    }
    Some(named.split_off(named.len().min(usize::from(!pattern))))
}

/// The same, with every word that may be a path when nobody can tell.
fn named(words: &[Word]) -> Vec<&str> {
    paths(words).unwrap_or_else(|| words.iter().map(|word| word.text.as_str()).collect())
}

/// Whether a path may lead out of this folder.
fn outside(path: &str) -> bool {
    path.starts_with(['/', '~']) || path.contains("..") || path.contains(['$', '{'])
}

/// The flags of a bundle such as `-rn`, and behind them the one of `valued` with its value, if any.
fn bundle<'a>(word: &'a str, valued: &str) -> Option<(&'a str, &'a str)> {
    let letters = word.strip_prefix('-').filter(|letters| !letters.starts_with('-'))?;
    let at = letters.find(|c| valued.contains(c)).unwrap_or(letters.len());
    Some(letters.split_at(at))
}

/// A text without the `*`, `?` and `[` in quotes or behind a backslash, where they are no pattern.
/// It stays as it is when the quotes are not sure: one has no pair on its line, or a pair holds half
/// of a `$(...)`.
fn patterns(text: &str) -> String {
    let mut sure = !PAIR.replace_all(text, "").contains(['\'', '"']);
    let plain = PAIR.replace_all(text, |found: &Captures| {
        let part = &found[0];
        if part.starts_with('"') && (part.contains("$(") || part.contains('`')) {
            // a command in quotes has patterns and quotes of its own
            let count = |c: char| part.matches(c).count();
            sure &= count('(') == count(')') && count('`') % 2 == 0;
            return patterns(&part[1..part.len() - 1]);
        }
        part.replace(['*', '?', '['], "")
    });
    if sure { plain.into_owned() } else { text.to_string() }
}

/// Whether a command prints the environment.
fn environment(command: &str) -> bool {
    let ahead = |word: &&str| AHEAD.contains(word) || word.starts_with('-') || word.contains('=');
    let first = command.split_whitespace().find(|word| !ahead(word)).unwrap_or_default();
    let name = first.split(['<', '>']).next(); // `env>a`
    let program = name
        .filter(|name| !name.starts_with('#'))
        .and_then(|name| name.rsplit("bin/").next());
    matches!(program, Some("env" | "printenv"))
}

/// Whether a text is made of [`READS`] alone, joined by `|`, `&&`, `||`, `;` or line breaks.
fn known_reads(text: &str) -> bool {
    pipeline(text, known_read)
}

fn pipeline(text: &str, accepts: impl Fn(&[Word]) -> bool) -> bool {
    let odd = |c: char| "$`".contains(c) || c != '\n' && (c.is_control() || c.is_whitespace() && c != ' ');
    if text.contains(odd) || text.trim_end().ends_with(['|', '&']) {
        return false;
    }
    let commands = commands(text).unwrap_or_default();
    commands.iter().any(|command| !command.words.is_empty())
        && commands.iter().all(|Command { words, end, .. }| match *end {
            "" | "\n" => words.is_empty() || accepts(words),
            "|" | "&&" | "||" | ";" => accepts(words),
            _ => false,
        })
}

/// Whether a command is one of [`READS`], with no other options and operands than it may have.
fn known_read(words: &[Word]) -> bool {
    known_read_in(words, READS)
}

fn known_read_in(words: &[Word], reads: &[Read]) -> bool {
    match only_reads(words, reads) {
        Some(shows_hidden) => !shows_hidden,
        None => false,
    }
}

/// Whether one of `reads` shows a hidden file here; `None` for any other command.
fn only_reads(words: &[Word], reads: &[Read]) -> Option<bool> {
    // a quoted name is none of the table
    let named = |read: &&Read| {
        let mut names = read.name.split(' ').enumerate();
        names.all(|(at, name)| {
            words
                .get(at)
                .is_some_and(|word| word.bare() == name && word.text == name)
        })
    };
    let read = reads.iter().find(named)?;
    if !words.iter().all(|word| plain(read, word)) {
        return None;
    }
    let (mut operands, mut values) = (Vec::new(), Vec::new());
    let mut words = words
        .iter()
        .map(|word| word.text.as_str())
        .skip(read.name.split(' ').count());
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            operands.push(word);
            continue;
        }
        let option = option(read, word)?;
        // macOS takes an option behind an operand for an operand
        if read.most != ANY && !operands.is_empty() {
            return None;
        }
        match option {
            Takes::Nothing if word.starts_with("--exclude-dir=") => {}
            Takes::Nothing => values.push(word),
            Takes::This(value) => values.push(value),
            Takes::Next { pattern } => {
                let value = words.next().unwrap_or_default();
                // `-n -5`, but nothing that may be an option
                if value
                    .strip_prefix('-')
                    .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
                {
                    return None;
                }
                if !pattern {
                    values.push(value);
                }
            }
        }
    }
    let hides = read.operands != Words && operands.iter().chain(&values).any(|word| hidden(word));
    (operands.len() <= read.most && fits(read.name, &operands, &values)).then_some(hides)
}

/// What an option takes as its value.
enum Takes<'a> {
    Nothing,
    This(&'a str),
    /// The next word, which may be a pattern that the command compares names with.
    Next {
        pattern: bool,
    },
}

/// What an option of a command takes; `None` when it is not listed. A word may hold several options
/// of one letter, the last one with its value.
fn option<'a>(read: &Read, word: &'a str) -> Option<Takes<'a>> {
    for long in read.long {
        if long
            .strip_suffix('*')
            .map_or(*long == word, |long| word.starts_with(long))
        {
            return Some(Takes::Nothing);
        }
        if long.strip_suffix(':') == Some(word) {
            return Some(Takes::Next { pattern: true });
        }
    }
    let letters = word.strip_prefix('-').filter(|letters| !letters.is_empty())?;
    for (at, letter) in letters.char_indices() {
        let (_, behind) = read.letters.split_once(letter).filter(|_| letter != ':')?;
        if behind.starts_with(':') {
            let value = &letters[at + 1..];
            return Some(if value.is_empty() {
                Takes::Next { pattern: false }
            } else {
                Takes::This(value)
            });
        }
    }
    Some(Takes::Nothing)
}

/// Whether the shell takes a word of a known read as it stands, or makes no more of it than names of
/// files that the command may be given.
fn plain(read: &Read, word: &Word) -> bool {
    let bare = word.bare();
    let home = bare
        .strip_prefix('~')
        .is_none_or(|rest| rest.is_empty() || rest.starts_with('/'));
    if !home || bare.contains(['{', '}', '[', ']', '#']) || word.text.contains('\n') {
        return false;
    }
    if !bare.contains(['*', '?']) {
        return true;
    }
    // a file may be named like an option that writes or runs something
    let armed = matches!(read.name, "file" | "rg" | "sed -n" | "sort");
    match read.operands {
        _ if armed && bare.starts_with(['*', '?']) => false,
        Words | Names => true,
        Contents => told(bare),
        Exact => false,
    }
}

/// Whether a pattern tells the extension of the files it stands for, and is none of those that
/// look for [`KEPT`]. The extensions of [`SECRET`] are asked for before.
fn told(pattern: &str) -> bool {
    let name = pattern.rsplit('/').next().unwrap_or_default();
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let folders = pattern.split('/').rev().skip(1);
    // the usual name of a file with credentials is `credentials.json`
    let every = extension.eq_ignore_ascii_case("json") && stem.chars().all(|c| c == '*');
    !every
        && !extension.is_empty()
        && extension.chars().all(|c| c.is_ascii_alphanumeric())
        && !folders
            .chain([stem])
            .any(|part| part.contains(['*', '?']) && keeps(part))
}

/// The names of [`SECRET`] that hold keys with any extension.
const KEPT: &[&str] = &["id_rsa", "id_ed25519", "id_ecdsa", "id_dsa", "keychains", "credentials"];

/// Whether a pattern may stand for one of [`KEPT`], but for `*`, which stands for everything.
fn keeps(pattern: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let may = |name: &&str| {
        let mut parts = pattern.split(['*', '?']);
        let rest = name.strip_prefix(parts.next().unwrap_or_default());
        let rest = rest.and_then(|rest| parts.try_fold(rest, |rest, part| Some(rest.split_once(part)?.1)));
        rest.is_some()
    };
    pattern.contains(|c| c != '*') && KEPT.iter().any(may)
}

/// Whether the operands of a known read, and the values of its options, are such that it only reads
/// what it names.
fn fits(name: &str, operands: &[&str], values: &[&str]) -> bool {
    let digits = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    let seconds = |text: &str| {
        let plain = text.chars().all(|c| c.is_ascii_digit() || c == '.');
        plain && text.parse::<f64>().is_ok_and(|seconds| seconds <= 60.0)
    };
    // `12p` or `3,20p`
    let lines = |script: &&str| {
        let range = script.strip_suffix('p').unwrap_or_default();
        range.split(',').count() <= 2 && range.split(',').all(digits)
    };
    // of two folders `diff` shows all the files in them: one has to look like a file
    let file = |path: &&str| {
        let end = path.rsplit('/').next().and_then(|name| name.rsplit_once('.'));
        end.is_some_and(|(_, end)| end.starts_with(|c: char| c.is_ascii_alphabetic()))
    };
    // a patch shows files that nobody named, a tracked `.env` too, and starts the programs that the
    // git configuration names for it (`diff.external`, `textconv`)
    let in_git = |path: &&str| {
        let parts = path.split_once(':');
        parts.is_some_and(|(revision, path)| !revision.is_empty() && !path.is_empty())
    };
    match name {
        "sleep" => operands.iter().all(|time| seconds(time)),
        "date" => operands.iter().all(|format| format.starts_with('+')),
        // the old way to say `-n +5 -f`
        "tail" => !operands
            .iter()
            .any(|word| word.strip_prefix('+').is_some_and(|rest| !digits(rest))),
        "sed -n" => operands.first().is_some_and(lines),
        "diff" => operands.iter().any(file),
        // its own patterns find hidden files as well, but for those that leave files out
        "rg" => values
            .iter()
            .all(|value| value.starts_with('!') || !value.contains(['*', '?', '[', '{'])),
        "git diff" => values.iter().any(|word| matches!(*word, "--stat" | "--name-only")),
        // it prints a patch unless it is given files alone, each as `<revision>:<path>`
        "git show" => !operands.is_empty() && operands.iter().all(in_git),
        _ => true,
    }
}

/// A command of a text and what ends it: `|`, `&&`, a line break and so on, or nothing.
#[derive(Default)]
struct Command<'a> {
    words: Vec<Word>,
    end: &'a str,
    /// Where the text goes on behind that.
    behind: usize,
}

/// A word without its quotes.
struct Word {
    text: String,
    /// Where the part in quotes begins, which goes on to the end.
    quoted: usize,
    /// A dollar inside single quotes is a literal, even for $HOME.
    single_quoted: bool,
}

impl Word {
    /// What stands in no quotes.
    fn bare(&self) -> &str {
        &self.text[..self.quoted]
    }
}

/// The commands of a text and their words, without the quotes and the words of [`QUIET`]; `None` when
/// they are not sure: a quote holds less than a word or the value of an option, or there is a
/// comment, another redirection, a backslash or a command in a command, but for what is plain in
/// its quotes. A round bracket ends a command, as `;` does. A carriage return makes all unsure: it
/// ends the line when it is typed, and is a part of the word in a script.
fn commands(text: &str) -> Option<Vec<Command<'_>>> {
    parse_commands(text, false)
}

// Only the storage gate can reconstruct a path with a quoted directory
// and a separate glob. Other callers must reject partial quotes as before.
fn parse_commands(text: &str, storage_paths: bool) -> Option<Vec<Command<'_>>> {
    if text.contains('\r') {
        return None;
    }
    let ends = |c: char| " \t\n;|&()".contains(c);
    let mut commands = vec![Command::default()];
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let quiet = QUIET.iter().find_map(|word| rest.strip_prefix(word));
        if let Some(behind) = quiet.filter(|behind| !behind.starts_with(|c| !ends(c))) {
            rest = behind;
            continue;
        }
        if ends(first) {
            let double = ["&&", "||"].iter().any(|joint| rest.starts_with(joint));
            let (end, behind) = rest.split_at(if double { 2 } else { 1 });
            if !" \t".contains(first) {
                let command = commands.last_mut()?;
                // A newline after a separator in a multiline scan does not
                // start another pipeline or detach the preceding filter.
                if storage_paths && first == '\n' && command.words.is_empty() {
                    rest = behind;
                    continue;
                }
                command.end = end;
                command.behind = text.len() - behind.len();
                commands.push(Command::default());
            }
            rest = behind;
            continue;
        }
        // In the storage grammar only, a standalone escaped parenthesis
        // belongs to find's expression. Never interpret it as a shell group.
        if storage_paths
            && matches!(rest.as_bytes(), [b'\\', b'(' | b')', ..])
            && rest[2..].chars().next().is_none_or(ends)
            && commands.last()?.words.first()?.text.rsplit('/').next() == Some("find")
        {
            commands.last_mut()?.words.push(Word {
                text: rest[1..2].to_owned(),
                quoted: 0,
                single_quoted: false,
            });
            rest = &rest[2..];
            continue;
        }
        let boundary = |c| ends(c) || "'\"".contains(c);
        let mut end = rest.find(boundary).unwrap_or(rest.len());
        // Only the storage renderer quotes each operand again. Consume escaped
        // spaces in its literal paths, preserving byte offsets into the source.
        let unescaped;
        let plain = if storage_paths && rest[..end].ends_with('\\') {
            while rest[..end].ends_with('\\') && rest[end..].starts_with(' ') {
                let tail = &rest[end + 1..];
                end += 1 + tail.find(boundary).unwrap_or(tail.len());
            }
            unescaped = rest[..end].replace("\\ ", " ");
            unescaped.as_str()
        } else {
            &rest[..end]
        };
        let mut behind = &rest[end..];
        let single_quoted = behind.starts_with('\'');
        let mut held = "";
        let mut suffix = "";
        let mut sure = !plain.starts_with('#') && !plain.contains(['\\', '`', '<', '>']);
        sure &= !(plain.ends_with('$') && behind.starts_with('('));
        if let Some(quote) = behind.chars().next().filter(|c| !ends(*c)) {
            (held, behind) = behind[1..].split_once(quote)?;
            if storage_paths && (plain.ends_with('/') || behind.starts_with('/')) {
                (suffix, behind) = behind.split_at(behind.find(ends).unwrap_or(behind.len()));
                sure &= (plain.is_empty() || plain.ends_with('/'))
                    && !held.is_empty()
                    && !held.contains(['*', '?', '['])
                    && !(plain.is_empty() && held.starts_with('~'))
                    && matches!(suffix, "" | "/*" | "/.*" | "/.[!.]*" | "/..?*");
            } else {
                sure &= (plain.is_empty() || plain.ends_with('=')) && !behind.starts_with(|c| !ends(c));
            }
            sure &= quote == '\'' || !LIVE.is_match(held);
        }
        if !sure {
            return None;
        }
        let text = format!("{plain}{held}{suffix}");
        commands.last_mut()?.words.push(Word {
            // The quoted directory is literal. Only the trailing glob is live.
            quoted: if suffix.is_empty() { plain.len() } else { text.len() },
            text,
            single_quoted,
        });
        rest = behind;
    }
    Some(commands)
}

/// Whether a word leads to a hidden file or folder, or into `/proc`. Keys are often kept there
/// under names that [`SECRET`] does not list (`.npmrc`, `.zshrc`, `.docker`), and ripgrep reads
/// hidden files once it is pointed at them.
fn hidden(word: &str) -> bool {
    dotted(word) || word.split(['/', ':']).any(|part| part == "proc" || dot(part))
}

/// Whether some part of a path begins with a dot, but for `.` and `..`.
fn dotted(word: &str) -> bool {
    word.split(['/', ':', '=', ',', '{', '<', '>']).any(dot)
}

fn dot(part: &str) -> bool {
    part.starts_with('.') && part != "." && part != ".."
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}
