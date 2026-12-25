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

use super::{AHEAD, PAIR, QUOTES, regex, shell, splits};
use crate::tools;

/// Whether a command of Waja only reads, by the words behind its name. All others count as a change, as
/// `waja resume <id> schedule` sets work for another chat too.
pub(super) fn reads<'a>(mut words: impl Iterator<Item = &'a str>) -> bool {
    match words.next() {
        Some("query") => true,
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

/// A variable of the shell: `$NAME` or `${NAME}`.
static NAME: LazyLock<Regex> = LazyLock::new(|| regex(r"\$(?:(\w+)|\{(\w+)\})"));

/// How many folders a text may go to with `cd` until nobody follows it any more, and until each `cd` is
/// followed from the first and the last of them alone.
const FOLDERS: usize = 64;
const CLOSELY: usize = 16;

/// The most bytes of a path that a system opens.
const LONGEST: usize = 4096;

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

    /// Whether a text names what lies in the home, wherever in it and by whatever way there. It is no parser:
    /// every word counts as a path, in each folder that the text may have gone to by then.
    fn named(&self, text: &str, cwd: &Path) -> bool {
        if real(cwd, TURNS).is_some_and(|cwd| self.holds(&cwd)) {
            return true;
        }
        let text = text.replace("\\\n", "");
        let text = NAME.replace_all(&text, |found: &Captures| {
            let name = found.get(1).or(found.get(2)).map_or("", |name| name.as_str());
            match name {
                "PWD" => hide(&cwd.to_string_lossy()),
                _ => self
                    .app
                    .env(name)
                    .map_or_else(|| found[0].to_string(), |value| hide(&value)),
            }
        });
        // what stands in quotes is one name, or a command with names of its own
        let whole = PAIR.replace_all(&text, |found: &Captures| hide(&found[0]));
        self.leads(&text, cwd) || whole != text && self.leads(&whole, cwd)
    }

    fn leads(&self, text: &str, cwd: &Path) -> bool {
        let mut folders = vec![cwd.to_path_buf()];
        let mut seen = HashSet::new();
        let mut goes = false;
        for word in text.split(|c: char| splits(c) || c.is_whitespace() || "<>".contains(c)) {
            let bare = word.replace(QUOTES, "");
            let word = show(&bare);
            // `--into=path`, `-Cpath`, `host:path` and `{one,two}`
            let parts = word.split(['=', ':', ',', '{', '}']);
            let option = word.strip_prefix('-').and_then(|rest| rest.get(1..));
            for part in parts.chain(option).chain([word.as_str(), &bare]) {
                if part.is_empty() || !seen.insert(part.to_string()) {
                    continue;
                }
                if folders.iter().any(|folder| self.leads_from(folder, part)) {
                    return true;
                }
            }
            if goes && !word.is_empty() {
                let last = folders.len() - 1;
                let followed = |at: &usize| last < CLOSELY || [0, last].contains(at);
                let there = |at: usize| real(&self.place(&folders[at], &word)?, TURNS);
                let next: Vec<_> = (0..=last).filter(followed).filter_map(there).collect();
                for folder in next {
                    if !folders.contains(&folder) {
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

    fn leads_from(&self, folder: &Path, word: &str) -> bool {
        // most words are the name of nothing, and none is as long as a text
        let path = word.contains('/') || word.starts_with('~');
        if word.len() > LONGEST || !path && folder.join(word).symlink_metadata().is_err() {
            return false;
        }
        self.reached(folder, Path::new(word))
    }

    /// Whether a path that is named in `folder` leads into the home.
    pub fn reached(&self, folder: &Path, name: &Path) -> bool {
        let path = self.place(folder, &name.to_string_lossy());
        path.and_then(|path| real(&path, TURNS))
            .is_some_and(|path| self.holds(&path))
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

/// Which folder it is, whatever its name.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let found = path.metadata().ok()?;
    Some((found.dev(), found.ino()))
}

/// How many links to what is not there are followed one after another.
const TURNS: usize = 8;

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

/// Where the characters that end a word go while they are a part of one: a range that texts hardly use.
const HIDDEN: u32 = 0xE000;

fn hide(text: &str) -> String {
    let ends = |c: char| splits(c) || c.is_ascii_whitespace() || "<>=:,{}".contains(c);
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
