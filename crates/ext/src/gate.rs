//! The gate: the user is asked before a tool call runs, unless it is a known read.
//!
//! It is off until [`set`] turns it on, so a session in a terminal never asks. It knows of no
//! front end: whoever can ask hooks [`ASK`]. What is not surely a read is asked for, and without
//! an answer nothing runs.
//!
//! It sees only what the text of a call shows: a script, a link or a name put together by the shell
//! may still lead to a secret. It is no sandbox: what the user allowed may do all the user may, also
//! to the shell that the next command runs in.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::LazyLock;

use regex_lite::{Captures, Regex};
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
    /// It names a file that holds keys, or is seen to sweep up or print secrets.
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
    /// This call and the rest of the turn, but for a [`Reason::Secret`].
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

/// The known reads: the command, its options of one letter, whether `-<number>` is one too, and
/// its long options. Left out is also what prints files that nobody named, though it only reads:
/// `rg -t sh` comes to `.env`, `git log -p` to every file there was. See [`patch`] for the rest.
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
    (
        "git log",
        "n",
        true,
        &["--oneline", "--stat", "--graph", "--all", "--decorate", "--name-only"],
    ),
    ("git show", "", false, &[]),
    (
        "git diff",
        "",
        false,
        &["--stat", "--cached", "--staged", "--name-only"],
    ),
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
/// A program that searches files.
static SEARCH: LazyLock<Regex> = LazyLock::new(|| regex(r"\b([ef]?grep|rg)\b"));
/// A quoted word, or value of an option, which may hold blanks.
static QUOTED: LazyLock<Regex> = LazyLock::new(|| regex(r#"(^|[\s=])("(\\.|[^"\\])*"|'[^']*')"#));
/// A character behind a backslash, or a quoted text on one line.
static PAIR: LazyLock<Regex> = LazyLock::new(|| regex(r#"\\.|"(\\.|[^"\\\n])*"|'[^'\n]*'"#));
/// What ends the words of a command: the next command, or a redirection.
static END: LazyLock<Regex> = LazyLock::new(|| regex(r"[;|&()`\n]|\d*[<>]"));

/// What may stand ahead of the name of a command.
const AHEAD: &[&str] = &[
    "sudo", "exec", "command", "time", "nohup", "xargs", "sh", "bash", "zsh", "if", "then", "else", "while", "do", "{",
    "!",
];
/// The long options of grep whose value may be a word of its own.
const VALUED: &[&str] = &[
    "--regexp",
    "--file",
    "--include",
    "--exclude",
    "--exclude-dir",
    "--exclude-from",
    "--context",
    "--after-context",
    "--before-context",
    "--max-count",
    "--directories",
    "--devices",
    "--binary-files",
    "--label",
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

/// Turns the gate on, or off with `None`, which is how an app starts. What was allowed until the
/// end of the turn is taken back.
pub fn set(app: &App, approve: Option<Approve>) {
    app.state::<State>().approve.set(approve);
    forget(app);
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
    if [&command, &input].into_iter().any(|text| secret(text) || sweeps(text)) {
        Some(Reason::Secret)
    } else if !input.is_empty() {
        Some(Reason::Input)
    } else if command.is_empty() || approve == Approve::Changes && !flag(args, "background") && known_read(&command) {
        None // without a command it waits, or resets the session
    } else {
        Some(other)
    }
}

/// Whether a text names a file that holds keys: as it stands, or without quotes, backslashes and
/// all that is not printed in ASCII, as `.e''nv` is `.env` to the shell.
fn secret(text: &str) -> bool {
    // macOS takes these letters for an `s` and `ss` in the name of a file
    let text = text.to_lowercase().replace('ſ', "s").replace('ß', "ss");
    let mut plain = text.replace("\\\n", "");
    plain.retain(|c| (c.is_ascii_graphic() || c.is_ascii_whitespace()) && !matches!(c, '\'' | '"' | '\\'));
    SECRET.is_match(&text) || SECRET.is_match(&plain)
}

/// Whether a text is seen to sweep up or print secrets without naming one. These are plain signs,
/// looked for anywhere in it, also behind other commands and, but for [`patterns`], inside quotes.
fn sweeps(text: &str) -> bool {
    let text = text.replace("\\\n", ""); // a command that goes on on the next line
    let quotes = ['\'', '"', '\\'];
    let splits = |c: char| ";|&()`\n".contains(c);
    VARIABLE.is_match(&text)
        || text.replace(quotes, "").split(splits).any(environment)
        || patterns(&text)
            .replace(quotes, "")
            .split(|c: char| splits(c) || c.is_whitespace())
            .any(|word| word.contains(['*', '?', '[']) && dotted(word))
        || SEARCH.find_iter(&text).any(|found| {
            let words = arguments(&text[found.end()..]);
            let words: Vec<&str> = words.split_whitespace().collect();
            if found.as_str() == "rg" {
                uncovers(&words)
            } else {
                roams(&words)
            }
        })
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
    matches!(name, Some("env" | "printenv" | "/usr/bin/env" | "/usr/bin/printenv"))
}

/// The words behind the name of a command, up to its end. A quoted one stays one word: what would
/// split it becomes `_`. A quote that is left at the end belongs to a text around the command; with
/// one ahead of that the words are not sure, and this folder is put behind them.
fn arguments(text: &str) -> String {
    let quotes = ['\'', '"', '\\'];
    let text = QUOTED.replace_all(text, |found: &Captures| {
        let word = found[2].replace(|c: char| c.is_whitespace() || ";|&()<>`".contains(c), "_");
        format!("{}{}", &found[1], word.replace(quotes, ""))
    });
    let end = END.find(&text).map_or(text.len(), |end| end.start());
    let words = text[..end].trim_end_matches(|c: char| c.is_whitespace() || quotes.contains(&c));
    let unsure = if words.contains(['\'', '"']) { " ." } else { "" };
    words.replace(quotes, "") + unsure
}

/// Whether ripgrep is told to read hidden or ignored files.
fn uncovers(words: &[&str]) -> bool {
    words.iter().any(|word| {
        let short = bundle(word, "ABCEMTdefgjmrt").is_some_and(|(flags, _)| flags.contains(['u', '.']));
        short || matches!(*word, "--hidden" | "--unrestricted") || word.starts_with("--no-ignore")
    })
}

/// Whether grep goes through folders, and not only through ones that are named below this one.
fn roams(words: &[&str]) -> bool {
    let (mut folders, mut pattern) = (false, false);
    let mut named = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            named.push(*word);
            continue;
        }
        let mut valued = VALUED.contains(word);
        if let Some((flags, value)) = bundle(word, "ABCDdefm") {
            folders |= flags.contains(['r', 'R']);
            pattern |= value.starts_with(['e', 'f']);
            valued = value.len() == 1;
        }
        pattern |= word.starts_with("--regexp") || word.split('=').next() == Some("--file");
        // `--recursive`, `--dereference-recursive`, `--directories=recurse`, `-d recurse`
        let value = if valued { words.next() } else { None };
        folders |= word.contains("recurs") || value == Some(&"recurse");
    }
    let paths = named.get(usize::from(!pattern)..).unwrap_or_default(); // behind the pattern
    folders && (paths.is_empty() || paths.iter().any(|path| wide(path)))
}

/// Whether a path is this folder, all that is in it, or may be outside of it.
fn wide(path: &str) -> bool {
    path.starts_with(['/', '~'])
        || path.contains("..")
        || path.contains('$')
        || path.split('/').all(|part| matches!(part, "" | "." | "*"))
}

/// The flags of a bundle such as `-rn`, and behind them the one of `valued` with its value, if any.
fn bundle<'a>(word: &'a str, valued: &str) -> Option<(&'a str, &'a str)> {
    let letters = word.strip_prefix('-').filter(|letters| !letters.starts_with('-'))?;
    let at = letters.find(|c| valued.contains(c)).unwrap_or(letters.len());
    Some(letters.split_at(at))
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
/// under names that [`SECRET`] does not list (`.npmrc`, `.zshrc`, `.docker`), and ripgrep reads
/// hidden files once it is pointed at them.
fn hidden(word: &str) -> bool {
    dotted(word) || word.split('/').any(|part| part == "proc")
}

/// Whether some part of a path begins with a dot, but for `.` and `..`.
fn dotted(word: &str) -> bool {
    word.split(['/', ':', '=', ',', '{', '<', '>'])
        .any(|part| part.starts_with('.') && part != "." && part != "..")
}

/// Whether git would print a patch, or a file by its id. A patch shows files that nobody named, a
/// tracked `.env` too, and starts the programs that the git configuration names for it
/// (`diff.external`, `textconv`). `git show` prints one unless it is given files alone, each as
/// `<revision>:<path>`.
fn patch(name: &str, args: &[&str]) -> bool {
    let file = |word: &&str| {
        let parts = word.split_once(':');
        parts.is_some_and(|(revision, path)| !revision.is_empty() && !path.is_empty())
    };
    match name {
        "git diff" => !args.iter().any(|word| matches!(*word, "--stat" | "--name-only")),
        "git show" => args.is_empty() || !args.iter().all(file),
        _ => false,
    }
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}
