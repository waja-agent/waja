//! The gate: the user is asked before a tool call runs, unless it is a known read.
//!
//! It is off until [`set`] turns it on, so a session in a terminal never asks. It knows of no
//! front end: whoever can ask hooks [`ASK`]. What is not surely a read is asked for, and without
//! an answer nothing runs. It is no sandbox: what the user allowed may do all the user may, also
//! to the shell that the next command runs in.

use std::cell::Cell;
use std::path::PathBuf;

use waja_core::config::Settings;
use waja_core::hooks::{AsyncPoint, Call, Plugin, Setup};
use waja_core::{App, kernel};
use waja_util::{Error, Result};

use crate::terminal::{flag, string};
use crate::tools::{self, ToolResult};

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
    /// It names a file that holds keys.
    Secret,
    /// It types into a program that runs.
    Input,
    /// Every call is, see [`Approve::All`].
    Every,
}

/// The user's answer.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Allow {
    /// This call.
    Once,
    /// This call and the rest of the turn, but for what names a secret.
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
    /// The app's working folder; a shell may have gone elsewhere since it started there.
    pub cwd: PathBuf,
    pub reason: Reason,
}

/// Asks the user. Nobody here: whoever can ask hooks it. The answer without a hook is `No`.
pub const ASK: AsyncPoint<Question, Allow> = AsyncPoint::new("extensions.gate.ask");
/// What the model gets for a call that was not allowed.
pub const REFUSED: &str = "The user did not allow this";

pub const PLUGIN: Plugin = Plugin { id: "gate", setup };

/// Characters that no known read holds, quoted or not.
const SPECIAL: &str = ";|&<>$`(){}*?[]\\#";

/// Parts of the names of files that hold keys, in lower case.
const SECRETS: &[&str] = &[
    ".env",
    ".ssh",
    ".aws",
    ".gnupg",
    "keychains",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    ".netrc",
    ".pem",
    "credentials",
    "/environ",
];

/// The long options of `git log` and `git show`.
const HISTORY: &[&str] = &["--oneline", "--stat", "--graph", "--all", "--decorate", "--name-only"];

/// The known reads: the command, its options of one letter, whether `-<number>` is one too, and
/// its long options. An option that writes, starts a program or leads to files that are not named
/// has no place here: `rg -t sh` also reads `.env`, and `git log -p` shows every file there was.
const READS: &[(&str, &str, bool, &[&str])] = &[
    ("pwd", "", false, &[]),
    ("ls", "aAlhtrSRFGdp1", false, &[]),
    ("cat", "nb", false, &[]),
    ("head", "nc", true, &[]),
    ("tail", "nc", true, &[]),
    ("wc", "lwcm", false, &[]),
    ("file", "b", false, &[]),
    ("stat", "x", false, &[]),
    ("du", "shd", false, &[]),
    ("grep", "nilvEFwochHABC", false, &[]),
    ("rg", "nilvFwocSgABC", false, &["--files"]),
    ("git status", "sb", false, &["--short", "--branch", "--porcelain"]),
    ("git log", "n", true, HISTORY),
    ("git show", "n", true, HISTORY),
    (
        "git diff",
        "",
        false,
        &["--stat", "--cached", "--staged", "--name-only"],
    ),
];

#[derive(Default)]
struct State {
    approve: Cell<Option<Approve>>,
    /// Whether the user allowed the rest of the turn.
    allowed: Cell<bool>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    setup.before(&kernel::MESSAGE, -2, |app, _| {
        forget(app);
        Ok(())
    });
    // behind all others, so the arguments are judged as the tool will get them
    setup.before_async(&tools::INVOKE, 1000, |app, call| Box::pin(check(app, call)));
    Ok(())
}

/// Turns the gate on, or off with `None`, which is how an app starts.
pub fn set(app: &App, approve: Option<Approve>) {
    app.state::<State>().approve.set(approve);
}

/// Takes back what was allowed until the end of the turn.
pub fn forget(app: &App) {
    app.state::<State>().allowed.set(false);
}

/// Asks for a call that has to be asked for, and answers in place of the tool when it is refused.
async fn check(app: &App, call: &mut Call<'_, (String, Settings), ToolResult>) -> Result<()> {
    let state = app.state::<State>();
    let Some(approve) = state.approve.get() else {
        return Ok(());
    };
    if call.result.is_some() || call.error.is_some() {
        return Ok(()); // the tool does not run
    }
    let (tool, args) = &call.args;
    let Some(reason) = reason(approve, tool, args) else {
        return Ok(());
    };
    if state.allowed.get() && reason != Reason::Secret {
        return Ok(());
    }
    let question = Question {
        step: tools::step().map(|step| step.id),
        tool: tool.clone(),
        args: args.clone(),
        cwd: app.cwd(),
        reason,
    };
    let cancel = kernel::cancel(app);
    let allow = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        allow = ASK.call(app, question, |_, _| Box::pin(async { Ok(Allow::No) })) => allow?,
    };
    match allow {
        Allow::Once => {}
        Allow::Turn => state.allowed.set(true),
        Allow::No => {
            call.result = Some(ToolResult {
                text: REFUSED.into(),
                ok: Some(false),
                ..ToolResult::default()
            });
        }
    }
    Ok(())
}

/// Why a call has to be asked for; `None`: it runs at once.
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
    if secret(&command) || secret(&input) {
        Some(Reason::Secret)
    } else if !input.is_empty() {
        Some(Reason::Input)
    } else if command.is_empty() || approve == Approve::Changes && !flag(args, "background") && known_read(&command) {
        None // without a command it waits, or resets the session
    } else {
        Some(other)
    }
}

/// Whether a text names a file that holds keys. It is compared without quotes, backslashes and
/// all that is not printed in ASCII, as `.e''nv` is `.env` to the shell; that finds all that is
/// in the text as it stands too.
fn secret(text: &str) -> bool {
    // macOS takes these letters for an `s` and `ss` in the name of a file
    let mut plain = text.to_lowercase().replace('ſ', "s").replace('ß', "ss");
    plain.retain(|c| matches!(c, ' '..='~') && !matches!(c, '\'' | '"' | '\\'));
    SECRETS.iter().any(|name| plain.contains(name))
}

/// Whether a command is one of [`READS`] alone, with no other options than the ones listed there.
fn known_read(command: &str) -> bool {
    let special = |c: char| SPECIAL.contains(c) || c.is_control() || (c.is_whitespace() && c != ' ');
    if command.contains(special) {
        return false;
    }
    // the name is compared as it is written: a quoted one is none of the table
    let mut bare = command.split(' ').filter(|word| !word.is_empty());
    let mut name = bare.next().unwrap_or_default().to_string();
    let mut taken = 1;
    if name == "git" {
        name = format!("git {}", bare.next().unwrap_or_default());
        taken = 2;
    }
    let Some((_, letters, number, long)) = READS.iter().find(|read| read.0 == name) else {
        return false;
    };
    let Some(words) = words(command) else {
        return false;
    };
    let args: Vec<&str> = words.iter().skip(taken).map(String::as_str).collect();
    args.iter()
        .all(|word| option(word, letters, *number, long) && !hidden(word))
        && !patch(&name, &args)
}

/// The words of a command without [`SPECIAL`] characters, their quotes taken off and empty ones
/// left out; `None` when a quote is not closed.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == ' ' => words.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

/// Whether a word is no option, or one of these. A value is a word of its own: `-n 5`, not `-n5`.
/// Where `-<number>` is an option, `+<number>` is an old one, and `tail +5f` follows its file.
fn option(word: &str, letters: &str, number: bool, long: &[&str]) -> bool {
    let digits = |text: &str| text.chars().all(|c| c.is_ascii_digit());
    if let Some(count) = word.strip_prefix('+') {
        return !number || digits(count);
    }
    let Some(short) = word.strip_prefix('-') else {
        return true;
    };
    let known = number && digits(short) || short.chars().all(|c| letters.contains(c));
    long.contains(&word) || known && !short.is_empty()
}

/// Whether a word leads to a hidden file or folder, or into `/proc`. Keys are often kept there
/// under names that [`SECRETS`] does not list (`.npmrc`, `.zshrc`, `.docker`), and ripgrep reads
/// hidden files once it is pointed at them.
fn hidden(word: &str) -> bool {
    word.split(['/', ':'])
        .any(|part| part == "proc" || part.starts_with('.') && part != "." && part != "..")
}

/// Whether git would print a patch. It shows files that nobody named, a tracked `.env` too, and
/// starts the programs that the git configuration names for it (`diff.external`, `textconv`).
/// `<revision>:<path>` is the file itself.
fn patch(name: &str, args: &[&str]) -> bool {
    if args.iter().any(|word| matches!(*word, "--stat" | "--name-only")) {
        return false;
    }
    let names: Vec<&&str> = args.iter().filter(|word| !word.starts_with('-')).collect();
    match name {
        "git diff" => true,
        "git show" => names.is_empty() || names.iter().any(|word| matches!(word.find(':'), None | Some(0))),
        _ => false,
    }
}
