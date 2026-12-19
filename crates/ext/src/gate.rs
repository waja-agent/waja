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

use crate::terminal::{self, flag, string};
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
    let folder = match tool.as_str() {
        "terminal" => terminal::folder(app, args),
        _ => Some(app.cwd()),
    };
    let cwd = folder.unwrap_or_default();
    let question = Question {
        step: tools::step().map(|step| step.id),
        tool: tool.clone(),
        args: args.clone(),
        cwd: cwd.clone(),
        reason,
    };
    let cancel = kernel::cancel(app);
    let allow = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        allow = ASK.call(app, question, |_, _| Box::pin(async { Ok(Allow::No) })) => allow?,
    };
    match allow {
        Allow::Once => {
            if let Some(step) = tools::step() {
                let cwd = cwd.to_string_lossy().into_owned();
                step.extras.borrow_mut().insert(FOLDER.into(), cwd.into());
            }
        }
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
/// looked for in the whole of it, whatever stands around them.
fn sweeps(text: &str) -> bool {
    let text = text.replace("\\\n", ""); // a command that goes on on the next line
    let bare = text.replace(QUOTES, "");
    let splits = |c: char| ";|&()`\n".contains(c);
    VARIABLE.is_match(&text)
        || bare.split(splits).any(environment)
        || patterns(&text)
            .replace(QUOTES, "")
            .split(|c: char| splits(c) || c.is_whitespace())
            .any(|word| word.contains(['*', '?', '[']) && dotted(word))
        || searches(&text, &bare)
}

/// Whether a search goes through files that nobody named. The options of a command count for that
/// command alone; where the commands are not sure, those in the whole text do. A quoted text may be
/// a command itself, so they are looked for without quotes; what grep takes for its pattern and its
/// paths is told by the words as they are.
fn searches(text: &str, bare: &str) -> bool {
    let uncovered = |text: &str| tokens(text).any(|word| word == "rg") && tokens(text).any(uncovers);
    let roaming = |text: &str| tokens(text).any(grep) && tokens(text).any(roams);
    let Some(commands) = commands(text) else {
        return uncovered(bare) || roaming(bare);
    };
    commands.iter().any(|words| {
        let bare: Vec<String> = words.iter().map(|word| word.replace(QUOTES, "")).collect();
        let at = bare.iter().position(|word| tokens(word).any(grep)).unwrap_or_default();
        let sure = || grep(&words[at]) && stays(&words[at + 1..]);
        uncovered(&bare.join(" ")) || roaming(&bare[at..].join(" ")) && !sure()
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
fn stays(words: &[String]) -> bool {
    let mut pattern = false;
    let mut named = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if let Some((_, value)) = bundle(word, VALUED) {
            pattern |= value.starts_with(['e', 'f']);
            if value.len() == 1 {
                words.next();
            }
        } else if !word.starts_with("--") {
            named.push(word);
        } else if word != "--recursive" && !word.starts_with("--include=") && !word.starts_with("--exclude-dir=") {
            return false; // it may hold the pattern, or take the next word
        }
    }
    let paths = named.get(usize::from(!pattern)..).unwrap_or_default();
    // this folder, all that is in it, or what may be outside of it
    let wide = |path: &&String| {
        path.starts_with(['/', '~'])
            || path.contains("..")
            || path.contains(['$', '{'])
            || path.split('/').all(|part| matches!(part, "" | "." | "*"))
    };
    !paths.is_empty() && !paths.iter().any(wide)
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
    let commands = commands(command);
    let Some([words]) = commands.as_deref() else {
        return false;
    };
    let args: Vec<&str> = words.iter().skip(taken).map(String::as_str).collect();
    args.iter()
        .all(|word| option(word, letters, *number, long) && !hidden(word))
        && !patch(&name, &args)
}

/// The commands of a text and their words, without the quotes and the words of [`QUIET`]; `None` when
/// they are not sure: a quote holds less than a word or the value of an option, or there is a
/// comment, another redirection, a backslash or a command in a command, but for what is plain in
/// its quotes. A round bracket ends a command, as `;` does. A carriage return makes all unsure: it
/// ends the line when it is typed, and is a part of the word in a script.
fn commands(text: &str) -> Option<Vec<Vec<String>>> {
    if text.contains('\r') {
        return None;
    }
    let ends = |c: char| " \t\n;|&()".contains(c);
    let mut commands = vec![Vec::new()];
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let quiet = QUIET.iter().find_map(|word| rest.strip_prefix(word));
        if let Some(behind) = quiet.filter(|behind| !behind.starts_with(|c| !ends(c))) {
            rest = behind;
            continue;
        }
        if ends(first) {
            if !" \t".contains(first) {
                commands.push(Vec::new());
            }
            rest = &rest[1..];
            continue;
        }
        let end = rest.find(|c| ends(c) || "'\"".contains(c)).unwrap_or(rest.len());
        let (plain, mut behind) = rest.split_at(end);
        let mut held = "";
        let mut sure = !plain.starts_with('#') && !plain.contains(['\\', '`', '<', '>']);
        sure &= !(plain.ends_with('$') && behind.starts_with('('));
        if let Some(quote) = behind.chars().next().filter(|c| !ends(*c)) {
            (held, behind) = behind[1..].split_once(quote)?;
            sure &= (plain.is_empty() || plain.ends_with('=')) && !behind.starts_with(|c| !ends(c));
            sure &= quote == '\'' || !LIVE.is_match(held);
        }
        if !sure {
            return None;
        }
        commands.last_mut()?.push(format!("{plain}{held}"));
        rest = behind;
    }
    Some(commands)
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
    dotted(word) || word.split(['/', ':']).any(|part| part == "proc" || dot(part))
}

/// Whether some part of a path begins with a dot, but for `.` and `..`.
fn dotted(word: &str) -> bool {
    word.split(['/', ':', '=', ',', '{', '<', '>']).any(dot)
}

fn dot(part: &str) -> bool {
    part.starts_with('.') && part != "." && part != ".."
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
