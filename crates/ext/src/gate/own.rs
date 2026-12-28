//! What is Waja's own: the commands that change what it does, and its home with the agents, the settings
//! and the chats. An agent could give itself more rights there, or set work for another chat, so no mode,
//! rule or grant lets a command through unasked, and the file tools refuse it. Only Full access that covers
//! everything does neither.
//!
//! It sees what a text shows and where the names in it lead by now, as the rest of the gate. A name that
//! the shell puts together, or a program that opens the file by itself, is not seen.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex_lite::{Captures, Regex};
use waja_core::App;

use super::{AHEAD, PAIR, QUOTES, Word, commands, known_read, regex, shell, splits};
use crate::{library, tools};

/// Whether a command of Waja only reads, by the words behind its name. All others count as a change, as
/// `waja resume <id> schedule` sets work for another chat too. What was said in a room and what waits for the
/// user in its memory is for its agents alone, which have a tool for it.
pub(super) fn reads<'a>(mut words: impl Iterator<Item = &'a str>) -> bool {
    match words.next() {
        Some("query") => words
            .next()
            .is_none_or(|what| what != "room" && what.bytes().all(|c| c.is_ascii_alphabetic())),
        Some("keeper") => words.next() == Some("status"),
        _ => false,
    }
}

/// Whether a text runs a command of Waja that does more than read, also behind what runs another command,
/// such as `sh -c`, `xargs` and `sudo`. Like [`super::environment`] it looks at the text without quotes, as
/// a text in quotes may be a command itself.
pub(super) fn runs(text: &str) -> bool {
    let text = text.replace("\\\n", "");
    let whole = PAIR.replace_all(&text, |found: &Captures| hide(&found[0]));
    [text.as_str(), &whole]
        .iter()
        .any(|text| text.replace(QUOTES, "").split(splits).any(changes))
}

/// Whether one command, without its quotes, is such a command of Waja or runs one.
fn changes(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    // whether a command may begin with this word, and whether it may belong to the one ahead of it
    let (mut begins, mut value) = (true, false);
    for (at, word) in words.iter().enumerate() {
        // `waja>out`, and nothing is left of `<in`
        let bare = word.split(['<', '>']).next().unwrap_or_default();
        let name = bare.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        if begins && name == "waja" {
            let behind = words[at + 1..].iter();
            if !reads(behind.map(|word| word.split('>').next().unwrap_or_default())) {
                return true;
            }
            (begins, value) = (false, false);
            continue;
        }
        let inner = show(word);
        if begins && inner.contains(char::is_whitespace) && runs(&inner) {
            return true;
        }
        let looks_up = *word == "-v" && at > 0 && words[at - 1] == "command"; // it runs nothing
        let ahead = AHEAD.contains(&name.as_str())
            || shell::WRAPPERS.contains(&name.as_str())
            || matches!(name.as_str(), "" | "elif" | "until")
            || bare.starts_with(|c: char| c == '-' || c.is_ascii_digit())
            || bare.contains('=');
        begins = shell::RUNS_EACH.contains(word) || begins && (ahead || value) && !looks_up;
        value = word.starts_with('-') || word.ends_with(['<', '>']);
    }
    false
}

/// What runs the script that is named right behind it.
const RUNNERS: [&str; 7] = ["python3", "node", "bash", "sh", "zsh", "ruby", "perl"];

/// Whether the shell gives a word on as it stands. A pattern may do for names in this folder, and below it.
fn settled(word: &Word) -> bool {
    let bare = word.bare();
    let pattern = bare.contains(['*', '?', '[']);
    let leads_out = word.text.starts_with(['/', '~']) || word.text.contains("..");
    let literal_home = word.quoted == 0 && word.text.starts_with('~');
    !word.text.contains(['$', '`']) && !bare.contains(['{', '}']) && !(pattern && leads_out) && !literal_home
}

/// A variable of the shell: `$NAME`, `${NAME}`, and `${NAME:-word}` with its sisters. Whatever else stands
/// behind the name, as in `${NAME%/}`, leaves most of the value.
static NAME: LazyLock<Regex> = LazyLock::new(|| regex(r"\$(?:(\w+)|\{(\w+)(:?[-=+?])?([^{}]*)\})"));

/// The most bytes of a text that is looked at, as many as [`shell`] reads of a command.
const LONG: usize = 65_536;

/// How often one text may ask where a name leads. Everything else waits for the answers.
const LOOKS: usize = 10_000;

/// How many folders a text may go to with `cd` until nobody follows it any more, and until each `cd` is
/// followed from the first and the last of them alone.
const FOLDERS: usize = 64;
const CLOSELY: usize = 16;

/// The most bytes of a path that a system opens.
const LONGEST: usize = 4096;

/// What was looked at for one text.
#[derive(Default)]
struct Looks {
    /// The paths that do not lead into the home.
    tried: HashSet<PathBuf>,
    count: usize,
}

impl Looks {
    /// Counts one more look, and whether that is one too many.
    fn over(&mut self) -> bool {
        self.count += 1;
        self.count > LOOKS
    }
}

/// The home of Waja, as a call may come upon it.
pub(super) struct Own<'a> {
    app: &'a App,
    home: PathBuf,
    /// The same folder under any other name: macOS has a second path to every file of the user.
    id: Option<(u64, u64)>,
    /// The copy of a project that this chat works in. It lies in the home and is a folder like any other.
    copy: Option<PathBuf>,
}

impl<'a> Own<'a> {
    pub fn new(app: &'a App) -> Own<'a> {
        let root = app.cwd();
        let (home, copy) = tools::home(app, &root.canonicalize().unwrap_or(root));
        Own {
            app,
            id: identity(&home),
            home,
            copy,
        }
    }

    /// Whether a path without links is the home or lies in it.
    fn holds(&self, path: &Path) -> bool {
        let below = |folder: &Path| path.starts_with(folder);
        !self.copy.as_deref().is_some_and(below)
            && (below(&self.home) || self.id.is_some() && path.ancestors().any(|at| identity(at) == self.id))
    }

    /// Whether a command that begins in `cwd` changes Waja, or works on what lies in its home.
    pub fn steers(&self, text: &str, cwd: &Path) -> bool {
        !text.is_empty() && (runs(text) || self.named(text, cwd))
    }

    /// Whether a text is one plain command that runs a script of an installed skill, or only reads files of such
    /// skills, and comes upon nothing else of Waja. The skills must be as they were installed. Such a command is
    /// judged like any other; that allows nothing by itself.
    pub fn runs_skill(&self, text: &str, cwd: &Path) -> bool {
        let at_home = real(cwd, TURNS).is_none_or(|cwd| self.holds(&cwd));
        if at_home || text.len() > LONG || runs(text) {
            return false;
        }
        let all = commands(text.trim()).unwrap_or_default();
        let [command] = all.as_slice() else {
            return false;
        };
        let words = &command.words;
        command.end.is_empty() && words.iter().all(settled) && (self.is_script(words, cwd) || self.is_read(words, cwd))
    }

    /// The unchanged skill that a word names a file of, and the name of the file there.
    fn of_skill(&self, word: &Word, cwd: &Path) -> Option<(String, String)> {
        let path = real(&self.place(cwd, &word.text)?, TURNS)?;
        library::unchanged(self.app, &path)
    }

    fn is_script(&self, words: &[Word], cwd: &Path) -> bool {
        let runner = words.first().is_some_and(|word| RUNNERS.contains(&word.text.as_str()));
        let Some((script, others)) = words.get(usize::from(runner)..).and_then(<[_]>::split_first) else {
            return false;
        };
        let Some((skill, _)) = self.of_skill(script, cwd) else {
            return false;
        };
        // a script may come upon the files beside it anyway
        let same = |word: &Word| self.of_skill(word, cwd).is_some_and(|(of, _)| of == skill);
        others.iter().all(|word| !self.named(&word.text, cwd) || same(word))
    }

    /// A known read, once the files of skills go by their names in the skill: a folder that is hidden makes it none.
    fn is_read(&self, words: &[Word], cwd: &Path) -> bool {
        let plain = |word: &Word| {
            let text = if self.named(&word.text, cwd) {
                self.of_skill(word, cwd)?.1
            } else {
                word.text.clone()
            };
            Some(Word {
                quoted: word.quoted.min(text.len()),
                text,
                single_quoted: word.single_quoted,
            })
        };
        let words: Option<Vec<Word>> = words.iter().map(plain).collect();
        words.is_some_and(|words| known_read(&words))
    }

    /// Whether a text names what lies in the home, wherever in it and by whatever way there. It is no parser:
    /// every word counts as a path, in each folder that the text may have gone to by then. A text that takes
    /// too long to follow counts as one that does.
    fn named(&self, text: &str, cwd: &Path) -> bool {
        if text.len() > LONG || real(cwd, TURNS).is_some_and(|cwd| self.holds(&cwd)) {
            return true;
        }
        let text = text.replace("\\\n", "");
        let mut texts = Vec::new();
        for words in [false, true] {
            let Some(text) = self.filled(&text, cwd, words) else {
                return true;
            };
            // what stands in quotes is one name, or a command with names of its own
            let whole = PAIR.replace_all(&text, |found: &Captures| hide(&found[0]));
            let whole = whole.into_owned();
            for text in [text, whole] {
                if !texts.contains(&text) {
                    texts.push(text);
                }
            }
        }
        let mut looks = Looks::default();
        texts.iter().any(|text| self.leads(text, cwd, &mut looks))
    }

    /// The text with the values of its variables, the innermost first, see [`Own::value`]. `None` when it
    /// gets too long or goes too deep.
    fn filled(&self, text: &str, cwd: &Path, words: bool) -> Option<String> {
        let mut text = text.to_string();
        for _ in 0..TURNS {
            let (mut next, mut at) = (String::new(), 0);
            for found in NAME.captures_iter(&text) {
                let whole = found.get(0)?;
                next.push_str(&text[at..whole.start()]);
                next.push_str(&self.value(&found, cwd, words));
                if next.len() > LONG {
                    return None;
                }
                at = whole.end();
            }
            next.push_str(&text[at..]);
            if next == text {
                return Some(text);
            }
            text = next;
        }
        None
    }

    /// What the shell puts in the place of a variable that [`NAME`] found. With `words` it is always the word
    /// behind the name, if there is one: the text may have set or cleared the variable itself.
    fn value(&self, found: &Captures, cwd: &Path, words: bool) -> String {
        let name = found.get(1).or(found.get(2)).map_or("", |name| name.as_str());
        let value = match name {
            "PWD" => Some(cwd.to_string_lossy().into_owned()),
            name => self.app.env(name),
        };
        let sign = found.get(3).map(|sign| sign.as_str());
        let instead = sign.is_some_and(|sign| sign.ends_with('+')); // of a value, not of none
        match (value, sign.map(|_| &found[4])) {
            (None, None) => found[0].to_string(),
            (None, Some(_)) if instead && !words => String::new(),
            (Some(value), word) if word.is_none() || !instead && !words => hide(&value),
            (_, word) => word.unwrap_or_default().to_string(),
        }
    }

    fn leads(&self, text: &str, cwd: &Path, looks: &mut Looks) -> bool {
        let mut folders = vec![cwd.to_path_buf()];
        let mut seen = HashSet::new();
        let mut goes = false;
        for word in text.split(|c: char| splits(c) || c.is_whitespace() || "<>".contains(c)) {
            let bare = word.replace(QUOTES, "");
            let word = show(&bare);
            // `--into=path`, `-Cpath`, `host:path` and `{one,two}`
            let parts = word.split(['=', ':', ',', '{', '}']);
            let option = word.strip_prefix('-').and_then(|rest| rest.get(1..));
            // `:-path`, of a variable that is none of `NAME`
            let words = parts.clone().map(|part| part.trim_start_matches(['-', '=', '+', '?']));
            for part in parts.chain(words).chain(option).chain([word.as_str(), &bare]) {
                // no name is as long as a text
                if part.is_empty() || part.len() > LONGEST || !seen.insert(part.to_string()) {
                    continue;
                }
                for folder in &folders {
                    let path = self.place(folder, part);
                    let Some(path) = path.filter(|path| !looks.tried.contains(path)) else {
                        continue;
                    };
                    // most words are the name of nothing
                    let named = part.contains('/') || part.starts_with('~');
                    if looks.over() || (named || path.symlink_metadata().is_ok()) && self.leads_to(&path) {
                        return true;
                    }
                    looks.tried.insert(path);
                }
            }
            if goes && !word.is_empty() {
                let last = folders.len() - 1;
                let followed = |at: &usize| last < CLOSELY || [0, last].contains(at);
                for at in (0..=last).filter(followed) {
                    if looks.over() {
                        return true;
                    }
                    let there = self.place(&folders[at], &word);
                    let there = there.and_then(|path| real(&path, TURNS));
                    if let Some(folder) = there.filter(|folder| !folders.contains(folder)) {
                        folders.push(folder);
                        seen.clear(); // the same names lead elsewhere from there
                    }
                }
                if folders.len() > FOLDERS {
                    return true;
                }
            }
            let cd = matches!(word.as_str(), "cd" | "pushd");
            if cd && !folders.contains(&self.user()) {
                folders.push(self.user()); // without a name behind it
                seen.clear();
            }
            goes = cd || goes && (word.is_empty() || word.starts_with('-'));
        }
        false
    }

    /// Whether a path that is named in `folder` leads into the home.
    pub fn reached(&self, folder: &Path, name: &Path) -> bool {
        let path = self.place(folder, &name.to_string_lossy());
        path.is_some_and(|path| self.leads_to(&path))
    }

    /// Whether the home lies in this folder, which has no links in its way.
    pub fn lies_in(&self, folder: &Path) -> bool {
        let id = identity(folder);
        let is_it = |at: &Path| at == folder || id.is_some() && identity(at) == id;
        self.home.ancestors().any(is_it)
    }

    fn leads_to(&self, path: &Path) -> bool {
        real(path, TURNS).is_some_and(|path| by_number(&path) || self.holds(&path))
    }

    /// What a word stands for as a path. `None` when nobody can tell.
    fn place(&self, folder: &Path, word: &str) -> Option<PathBuf> {
        let Some(rest) = word.strip_prefix('~') else {
            return Some(folder.join(word));
        };
        let (who, rest) = rest.split_once('/').unwrap_or((rest, ""));
        let home = match who {
            "" => self.user(),
            "+" => folder.to_path_buf(),
            who => self.user().parent()?.join(who), // the homes of all users lie side by side
        };
        Some(home.join(rest))
    }

    /// The home of the user.
    fn user(&self) -> PathBuf {
        let home = self.app.env("HOME").map(PathBuf::from);
        home.unwrap_or_else(|| self.app.user_home().to_path_buf())
    }
}

/// Whether macOS finds the file by a number: its path does not tell what it is.
pub(super) fn by_number(path: &Path) -> bool {
    path.components()
        .nth(1)
        .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case(".vol"))
}

/// Which folder it is, whatever its name.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let found = path.metadata().ok()?;
    Some((found.dev(), found.ino()))
}

/// How many links to what is not there are followed one after another.
const TURNS: usize = 8;

/// Where a path leads, as [`real`] finds it.
pub(super) fn leads(path: &Path) -> Option<PathBuf> {
    real(path, TURNS)
}

/// Where a path leads, also by a link to what is not there yet. A folder that is not there may be made by
/// then, so a `..` behind it leads back. `turns` is how many times it is looked at anew.
fn real(path: &Path, turns: usize) -> Option<PathBuf> {
    let turns = turns.checked_sub(1)?;
    let Some(found) = shell::resolve(path) else {
        let link = path.ancestors().find(|at| at.is_symlink())?;
        let to = link.parent()?.join(link.read_link().ok()?);
        return real(&to.join(path.strip_prefix(link).ok()?), turns);
    };
    if !found.components().any(|part| part == Component::ParentDir) {
        return Some(found);
    }
    let mut plain = PathBuf::new();
    for part in found.components() {
        match part {
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    real(&plain, turns)
}

/// Where the characters that end a word, or begin a variable, go while they are a part of one: a range that
/// texts hardly use.
const HIDDEN: u32 = 0xE000;

fn hide(text: &str) -> String {
    let ends = |c: char| splits(c) || c.is_ascii_whitespace() || "<>=:,{}$".contains(c);
    let hidden = |c: char| char::from_u32(HIDDEN + u32::from(c)).filter(|_| ends(c));
    text.chars().map(|c| hidden(c).unwrap_or(c)).collect()
}

/// The text of [`hide`] as it was.
fn show(text: &str) -> String {
    let shown = |c: char| {
        u32::from(c)
            .checked_sub(HIDDEN)
            .filter(|at| *at < 128)
            .and_then(char::from_u32)
    };
    text.chars().map(|c| shown(c).unwrap_or(c)).collect()
}
