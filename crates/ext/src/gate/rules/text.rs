//! What a command says, taken apart roughly, for the rules that ask or deny. The sure parser of the gate gives
//! up on a `$`, a backslash or a redirection, and a denial has to see what stands there all the same. So this
//! one never gives up: it finds commands that the shell would not run rather than miss one that it would. For
//! that reason it must never allow anything.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use regex_lite::Regex;

use super::super::shell::RUNS_EACH;
use super::paths::{braces, straight};

/// How deep commands in commands are followed. Below that every bracket ends a command.
const DEEP: usize = 32;
/// How often a text may be read again, as one text can be in many others.
const AGAIN: usize = 2 * DEEP;
/// How many beginnings of one command are looked at as a whole, from its first and from its last word.
const BEGINNINGS: usize = 16;
/// How many words of the others are.
const WORDS: usize = 64;
/// In how many folders a text may be by the end of it. With more, nobody knows where it is.
const FOLDERS: usize = 32;

/// What the shell reads ahead of a command.
const AHEAD: [&str; 10] = ["if", "then", "elif", "else", "while", "until", "do", "!", "{", "}"];
/// What runs the command that its words are, or that one of its words is.
const RUNNERS: [&str; 52] = [
    "arch",
    "bash",
    "builtin",
    "caffeinate",
    "chroot",
    "command",
    "dash",
    "doas",
    "env",
    "eval",
    "exec",
    "fish",
    "flock",
    "ionice",
    "ksh",
    "nice",
    "nocorrect",
    "noglob",
    "nohup",
    "parallel",
    "script",
    "setsid",
    "sh",
    "ssh",
    "stdbuf",
    "su",
    "sudo",
    "time",
    "timeout",
    "trap",
    "unbuffer",
    "watch",
    "xargs",
    "zsh",
    "busybox",
    "coproc",
    "gtimeout",
    "nsenter",
    "unshare",
    "chrt",
    "entr",
    "gnice",
    "gnohup",
    "gstdbuf",
    "gxargs",
    "pkexec",
    "repeat",
    "runuser",
    "systemd-run",
    "taskset",
    "toybox",
    "xcrun",
];
/// What runs a command that is its first word, or stands behind one of [`LAUNCH`].
const LAUNCHERS: [&str; 14] = [
    "asdf", "bundle", "bunx", "devbox", "direnv", "mise", "nix", "npx", "pipenv", "pnpx", "poetry", "rtk", "uv", "uvx",
];
/// Those of them that take a word of their own ahead of the command.
const ONE_AHEAD: [&str; 8] = ["arch", "chroot", "coproc", "flock", "repeat", "script", "ssh", "su"];
const LAUNCH: [&str; 7] = ["--", "--command", "-c", "exec", "proxy", "run", "x"];
/// What takes commands from what is typed into it.
const SHELLS: [&str; 12] = [
    "bash", "busybox", "dash", "eval", "fish", "ksh", "sh", "source", "ssh", "su", "sudo", "zsh",
];
/// What puts what is typed into it behind its own words.
const APPENDS: [&str; 3] = ["gxargs", "parallel", "xargs"];
/// What writes the files that its words name, or takes them away.
const WRITERS: [&str; 17] = [
    "chmod", "chown", "cp", "dd", "ditto", "ln", "mkdir", "mv", "patch", "rm", "rmdir", "rsync", "shred", "tee",
    "touch", "truncate", "unlink",
];
/// What only looks like a file that is written.
const SINKS: [&str; 4] = ["/dev/null", "/dev/stderr", "/dev/stdout", "/dev/tty"];
/// What opens none of the files that its words may name.
const SAYS: [&str; 14] = [
    ":", "[", "[[", "alias", "echo", "export", "false", "print", "printf", "test", "true", "type", "unset", "which",
];
/// The options of `find` with a pattern for names, not a name.
const NAMES: [&str; 8] = [
    "-name",
    "-iname",
    "-path",
    "-ipath",
    "-wholename",
    "-iwholename",
    "-regex",
    "-iregex",
];

/// One command, its words as they are once the quotes are gone.
#[derive(Default, Debug, PartialEq)]
pub(super) struct Part {
    pub words: Vec<String>,
    /// The files it is typed from, and those its output goes to.
    pub from: Vec<String>,
    pub to: Vec<String>,
    depth: usize,
    /// Whether what it says goes to the next one.
    piped: bool,
}

/// The commands in a text, those in quotes, brackets and scripts of a shell among them.
pub(super) fn parts(command: &str) -> Vec<Part> {
    let mut finder = Finder {
        found: Vec::new(),
        seen: HashSet::new(),
        left: AGAIN * command.len().max(1024),
    };
    finder.split(command, 0);
    let mut at = 0;
    while at < finder.found.len() && finder.left > 0 {
        let depth = finder.found[at].depth + 1;
        for text in finder.found[at].beginnings().1 {
            finder.split(&text, depth);
        }
        at += 1;
    }
    let mut found = finder.found;
    if finder.left == 0 {
        // too many commands in commands to follow them all: whatever a sign parts may be one, or a file
        found.extend(command.split(|c| ";|&()<>`'\"\n".contains(c)).map(|text| {
            let words: Vec<String> = plain(text).split(' ').flat_map(braces).collect();
            Part {
                to: words.first().cloned().into_iter().collect(),
                words,
                ..Part::default()
            }
        }));
        found.retain(|part| !(part.words.concat().is_empty() && part.from.is_empty() && part.to.concat().is_empty()));
    }
    found
}

/// Commands as texts, each as it stands and without what is ahead of it: assignments, wrappers, the folder of the
/// program.
pub(super) fn texts(parts: &[Part]) -> Vec<String> {
    let (mut read, mut seen) = (HashSet::new(), HashSet::new());
    let new = parts
        .iter()
        .filter(|part| part.words.is_empty() || read.insert(&part.words));
    let texts = new.flat_map(Part::texts);
    texts.filter(|text| seen.insert(text.clone())).collect()
}

/// Whether a rule is about a command, by what `is` tells of the two. The shell may find the program by a pattern:
/// `/usr/bin/r?` is `rm` as well.
pub(super) fn runs(rule: &str, command: &str, is: impl Fn(&str, &str) -> bool) -> bool {
    if is(rule, command) {
        return true;
    }
    let (word, rest) = command.split_at(command.find(' ').unwrap_or(command.len()));
    let name = word.rsplit('/').next().unwrap_or_default();
    let meant = rule.split(' ').next().unwrap_or_default().replace('*', "");
    if !name.contains(['*', '?', '[']) || meant.is_empty() || !is(rule, &format!("{meant}{rest}")) {
        return false;
    }
    let pattern = super::paths::name(name).and_then(|name| Regex::new(&format!("(?si)^{name}$")).map_err(|_| name));
    pattern.is_ok_and(|pattern| pattern.is_match(&meant))
}

/// A text without quotes, with one blank for many.
pub(super) fn plain(text: &str) -> String {
    let mut reader = Reader::new(text);
    let mut plain = String::new();
    while let Some(c) = reader.next() {
        match c {
            '\\' => plain.extend(reader.next().filter(|c| *c != '\n')),
            '\'' => plain.push_str(&reader.single()),
            '"' => plain.push_str(&reader.double().0),
            '$' if reader.takes("'") => plain.push_str(&reader.escaped()),
            '$' if reader.peek() == Some('"') => {}
            c if c.is_whitespace() => {
                if !plain.ends_with(' ') {
                    plain.push(' ');
                }
            }
            c => plain.push(c),
        }
    }
    plain.trim().to_string()
}

/// `*` is any text, blanks too. One `*` at the end behind a blank also stands for nothing.
pub(crate) fn wild(pattern: &str, text: &str) -> bool {
    let bare = pattern.strip_suffix(" *").filter(|bare| !bare.contains('*'));
    bare == Some(text) || like(pattern, text, false)
}

/// Whether a text is as a pattern says, in which `*` is any text and, with `one`, `?` any character.
pub(crate) fn like(pattern: &str, text: &str, one: bool) -> bool {
    let (pattern, text): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut p, mut t) = (0, 0);
    let mut star = None; // the last `*`, and where the text that it stands for ends
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(&c) if one && c == '?' || c == text[t] => (p, t) = (p + 1, t + 1),
            _ => {
                let Some((at, end)) = star else { return false };
                star = Some((at, end + 1));
                (p, t) = (at + 1, end + 1);
            }
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// The folders that a text may be in by the end of it: `folder`, and those it goes to. `work` is that of the
/// chat, where the shell may have been before. Tells too whether there are more than are looked at.
pub(super) fn folders(parts: &[Part], folder: &Path, work: &Path, home: &Path) -> (Vec<PathBuf>, bool) {
    let mut folders = vec![folder.to_path_buf()];
    let words = || parts.iter().flat_map(|part| &part.words);
    let before = |word: &String| word == "-" || word.contains("OLDPWD") || word.starts_with("~-");
    if work != folder && words().any(before) {
        folders.push(work.to_path_buf());
    }
    // by its words alone, as the shell takes it, and where it is
    let known = |path: &Path| (straight(path), path.canonicalize().ok());
    let mut seen: Vec<_> = folders.iter().map(|folder| known(folder)).collect();
    let mut gone = HashSet::new();
    let mut last = 0; // where it is if it goes from one to the next
    for (to, stays) in parts.iter().flat_map(Part::goes) {
        if !gone.insert((to, last, folders.len())) {
            continue; // it leads nowhere else than before
        }
        let begins = last;
        for from in 0..folders.len() {
            let path = at(&folders[from], to, home);
            // one that is not there may be made by the command itself
            if from != begins && from != 0 && !path.is_dir() {
                continue;
            }
            let is = known(&path);
            let at = match seen.iter().position(|seen| *seen == is) {
                Some(at) => at,
                None if folders.len() == FOLDERS => return (folders, true),
                None => {
                    folders.push(if is.1.as_ref().is_none_or(|real| *real == is.0) {
                        is.0.clone()
                    } else {
                        path
                    });
                    seen.push(is);
                    folders.len() - 1
                }
            };
            if from == begins && !stays {
                last = at;
            }
        }
    }
    (folders, false)
}

/// Where a word leads from a folder.
pub(super) fn at(folder: &Path, word: &str, home: &Path) -> PathBuf {
    let begin = |word: &str| match known(folder, word, home) {
        Some((from, "")) => from.to_path_buf(),
        Some((from, rest)) => from.join(rest.trim_start_matches('/')),
        None => folder.join(word),
    };
    // `/Volumes/x$HOME/a`
    let within = word.match_indices('$').find(|(at, _)| *at > 0);
    let within = within.and_then(|(at, _)| Some((&word[..at], known(folder, &word[at..], home)?)));
    match within {
        Some((ahead, (from, rest))) => begin(&format!("{ahead}{}{rest}", from.display())),
        None => begin(word),
    }
}

/// What begins with a folder that every shell knows, and what stands behind it.
fn known<'a>(folder: &'a Path, word: &'a str, home: &'a Path) -> Option<(&'a Path, &'a str)> {
    let (from, rest) = if let Some(rest) = word.strip_prefix('~') {
        let (name, rest) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let own = home
            .file_name()
            .is_some_and(|own| own.to_string_lossy().eq_ignore_ascii_case(name));
        match name {
            "" => (home, rest),
            // where it was before is one of the folders that are looked at
            "+" | "-" => (folder, rest),
            _ if own => (home, rest),
            _ => return None,
        }
    } else {
        let word = word.strip_prefix('$')?;
        let of = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
        let (name, rest) = match word.strip_prefix('{') {
            // `${HOME%/}` and the like change little of it
            Some(word) => {
                let (inner, rest) = word.split_once('}')?;
                (inner.split(of).next().unwrap_or_default(), rest)
            }
            None => word.split_at(word.find(of).unwrap_or(word.len())),
        };
        match name {
            "HOME" => (home, rest),
            "PWD" | "OLDPWD" => (folder, rest),
            _ => return None,
        }
    };
    (rest.is_empty() || rest.starts_with('/')).then_some((from, rest))
}

/// The program that a word names, without its folder. A Mac finds `RM` as well, and zsh `=rm`.
fn program(word: &str) -> String {
    let name = word.rsplit('/').next().unwrap_or_default();
    name.strip_prefix('=').unwrap_or(name).to_lowercase()
}

/// Where the command may begin in what stands behind one of [`LAUNCHERS`].
fn launched(behind: &[&str]) -> Vec<usize> {
    let first = behind.iter().position(|word| !word.starts_with('-'));
    let others = (1..behind.len()).filter(|at| LAUNCH.contains(&behind[at - 1]));
    first.into_iter().chain(others).collect()
}

/// The commands that a program may run which its words name, each from there on, and whether nobody can tell them.
pub(crate) fn inner<'a>(name: &str, args: &'a [&'a str]) -> (Vec<&'a [&'a str]>, bool) {
    let begins = match LAUNCHERS.contains(&name) {
        true => launched(args),
        false => Vec::new(),
    };
    (
        begins.into_iter().map(|at| &args[at..]).collect(),
        RUNNERS.contains(&name),
    )
}

fn assigns(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let name = name.trim_end_matches('+').split('[').next().unwrap_or_default();
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

impl Part {
    /// Where a command may begin in the words, and the texts among them that are commands themselves.
    fn beginnings(&self) -> (Vec<usize>, Vec<String>) {
        let words = &self.words;
        let (mut found, mut texts) = (Vec::new(), Vec::new());
        let (mut seen, mut todo, mut looked) = (HashSet::new(), vec![0], false);
        let mut searched = words.len(); // from here on the commands of `find` are known
        let mut walked = HashSet::new(); // from where on another one has looked already
        while let Some(mut at) = todo.pop() {
            while words.get(at).is_some_and(|word| AHEAD.contains(&word.as_str())) {
                at += 1;
            }
            let Some(word) = words.get(at).filter(|_| seen.insert(at)) else {
                continue;
            };
            found.push(at);
            let name = program(word);
            if assigns(word) {
                todo.push(at + 1);
            } else if name == "function" {
                todo.push(at + 2);
            } else if name == "find" {
                let runs = (at..searched).filter(|at| RUNS_EACH.contains(&words[*at].as_str()));
                todo.extend(runs.map(|at| at + 1));
                searched = searched.min(at);
            } else if RUNNERS.contains(&name.as_str()) {
                let behind = &words[at + 1..];
                if name == "command" && behind.first().is_some_and(|word| matches!(word.as_str(), "-v" | "-V")) {
                    continue; // it runs nothing
                }
                if !std::mem::replace(&mut looked, true) {
                    for word in behind.iter().filter(|word| word.contains(char::is_whitespace)) {
                        texts.push(word.clone());
                        // `env -S'rm x'` and `--split-string=rm x`
                        texts.extend(word.get(2..).filter(|_| word.starts_with('-')).map(str::to_owned));
                        let value = word.split_once('=').filter(|_| word.starts_with('-'));
                        texts.extend(value.map(|(_, value)| value.to_owned()));
                    }
                }
                // an option may have a value of its own, so the command begins at either
                let mut own = ONE_AHEAD.contains(&name.as_str());
                for (more, word) in words.iter().enumerate().skip(at + 1) {
                    if !walked.insert((more, own)) {
                        break;
                    }
                    if word.starts_with(['-', '+']) {
                        own = true;
                    } else if !word.starts_with(|c: char| c.is_ascii_digit()) && !assigns(word) {
                        todo.push(more);
                        if !std::mem::take(&mut own) {
                            break;
                        }
                    }
                }
            } else if LAUNCHERS.contains(&name.as_str()) {
                let behind: Vec<&str> = words[at + 1..].iter().take(WORDS).map(String::as_str).collect();
                todo.extend(launched(&behind).into_iter().map(|begins| at + 1 + begins));
            } else if name == "alias" {
                let values = words[at + 1..].iter().filter_map(|word| word.split_once('='));
                texts.extend(values.map(|(_, value)| value.to_owned()));
            }
        }
        found.sort_unstable();
        (found, texts)
    }

    fn texts(&self) -> Vec<String> {
        if self.words.is_empty() {
            // `> a.txt` is a command too
            let to = self.to.iter().map(|to| format!("> {to}"));
            return to.chain(self.from.iter().map(|from| format!("< {from}"))).collect();
        }
        let found = self.beginnings().0;
        let mut texts = Vec::new();
        for (number, at) in found.iter().copied().enumerate() {
            let outer = number < BEGINNINGS || number + BEGINNINGS >= found.len();
            let end = if outer {
                self.words.len()
            } else {
                self.words.len().min(at + WORDS)
            };
            texts.push(self.words[at..end].join(" "));
            let name = program(&self.words[at]);
            if name != self.words[at] {
                let rest = self.words[at + 1..end].iter().map(String::as_str);
                texts.push(std::iter::once(name.as_str()).chain(rest).collect::<Vec<_>>().join(" "));
            }
        }
        texts
    }

    /// The words of the command itself, without what is ahead of it.
    fn innermost(&self) -> &[String] {
        &self.words[self.beginnings().0.last().copied().unwrap_or_default()..]
    }

    /// The folders that it goes to, and those that it does its work in and comes back from, which is told too.
    fn goes(&self) -> Vec<(&str, bool)> {
        let mut goes = Vec::new();
        for at in self.beginnings().0 {
            if matches!(program(&self.words[at]).as_str(), "cd" | "chdir" | "pushd") {
                let mut to = self.words[at + 1..].iter().map(String::as_str);
                goes.push(match to.find(|word| *word == "-" || !word.starts_with('-')) {
                    None => ("~", false),
                    Some("-") => ("$OLDPWD", false),
                    Some(to) => (to, false),
                });
            }
        }
        let options = ["-C", "--directory", "--chdir", "--cwd"];
        for (at, word) in self.words.iter().enumerate() {
            let to = match options.contains(&word.as_str()) {
                true => self.words.get(at + 1).map(String::as_str),
                false => options.iter().find_map(|option| word.strip_prefix(option)),
            };
            goes.extend(to.map(|to| (to.strip_prefix('=').unwrap_or(to), true)));
        }
        goes
    }

    /// Whether it changes none of the files that it names, as far as `reads` knows the commands in it.
    pub fn only_reads(&self, reads: impl Fn(&[String]) -> bool) -> bool {
        let (words, found) = (&self.words, self.beginnings().0);
        let searches = found.first().is_some_and(|at| program(&words[*at]) == "find");
        let prints = |word: &String| word == "-delete" || word.starts_with("-fprint") || word == "-fls";
        // up to the end of the command that `find` runs, with a name for each file that it finds
        let run = |at: usize| {
            let run = words[at..]
                .iter()
                .take_while(|word| !matches!(word.as_str(), ";" | "+"));
            run.map(|word| word.replace("{}", "a")).collect::<Vec<_>>()
        };
        let known = |at: usize| match program(&words[at]).as_str() {
            "script" | "tee" | "trap" => false,
            "find" => reads(&words[at..]) || found.len() > 1 && !words.iter().any(prints),
            name if RUNNERS.contains(&name) && words.len() > at + 1 => found.last() != Some(&at),
            _ if assigns(&words[at]) => true,
            _ if searches => reads(&run(at)),
            _ => reads(&words[at..]),
        };
        !found.is_empty() && self.sed().is_empty() && found.iter().all(|at| known(*at))
    }

    /// Whether it surely writes a file, whatever its name is.
    pub fn writes(&self) -> bool {
        let is_file = |name: &str| !(name.is_empty() || SINKS.contains(&name) || name.starts_with("/dev/fd/"));
        self.to.iter().any(|to| is_file(to))
            || self.beginnings().0.into_iter().any(|at| {
                let behind = &self.words[at + 1..];
                let has = |options: &[&str]| behind.iter().any(|word| options.contains(&word.as_str()));
                // the letters of `-pi`, without what stands behind one that takes a value
                let letters = |word: &str, ends: &str| {
                    let letters = word.strip_prefix('-').filter(|rest| !rest.starts_with('-'));
                    let letters = letters.and_then(|letters| letters.split(|c| ends.contains(c)).next());
                    letters.unwrap_or_default().to_owned()
                };
                match program(&self.words[at]).as_str() {
                    "sed" | "gsed" => {
                        !self.sed().is_empty()
                            || behind
                                .iter()
                                .any(|word| word.starts_with("--in-place") || letters(word, "efl").contains('i'))
                    }
                    "perl" | "ruby" => behind.iter().any(|word| letters(word, "eEmMIr").contains('i')),
                    "curl" => behind.iter().enumerate().any(|(at, word)| {
                        let next = || behind.get(at + 1).is_none_or(|next| is_file(next) && next != "-");
                        let short = letters(word, "dHXuwAe");
                        word == "--output" && next()
                            || word.strip_prefix("--output=").is_some_and(is_file)
                            || word.starts_with("--remote-name")
                            || short.contains('O')
                            || short
                                .split_once('o')
                                .is_some_and(|(_, to)| if to.is_empty() { next() } else { is_file(to) })
                    }),
                    "wget" => !has(&["--spider"]) && !behind.iter().any(|word| word.ends_with("O-") || word == "-"),
                    "unzip" => !has(&["-l", "-p", "-t", "-v", "-Z"]),
                    "tar" | "bsdtar" | "gtar" => {
                        let first = behind.first().filter(|word| !word.starts_with("--"));
                        let makes = |word: &String| word.contains('c') && word.contains('f') && !has(&["-"]);
                        first.is_some_and(|word| word.contains('x') || makes(word))
                            || has(&["-x", "--extract", "--get", "--create"])
                    }
                    "git" => has(&[
                        "am",
                        "apply",
                        "checkout",
                        "cherry-pick",
                        "clean",
                        "merge",
                        "mv",
                        "pull",
                        "rebase",
                        "reset",
                        "restore",
                        "revert",
                        "rm",
                        "stash",
                        "switch",
                    ]),
                    "install" => behind.iter().filter(|word| !word.starts_with('-')).count() > 1,
                    name => WRITERS.contains(&name),
                }
            })
    }

    /// What it writes for the next command, if it is one that only says something.
    fn says(&self) -> Option<String> {
        let words = self.innermost();
        if !matches!(program(words.first()?).as_str(), "echo" | "print" | "printf") {
            return None;
        }
        let words = words[1..].iter().skip_while(|word| word.starts_with('-'));
        let text = words.map(String::as_str).collect::<Vec<_>>().join(" ");
        Some(Reader::new(&text.replace('\'', "\\'")).escaped())
    }

    /// Files that it reads or, with `changed`, writes without a word that names them alone: `keep/a` in `cp a keep`.
    /// And what it works on with all that is in it.
    pub fn moves(&self, changed: bool) -> (Vec<String>, Vec<String>) {
        let words = self.innermost();
        let name = words.first().map(|word| program(word)).unwrap_or_default();
        let is = |names: &[&str]| names.contains(&name.as_str());
        if is(&["rm"]) {
            let gone = words[1..].iter().filter(|word| changed && !word.starts_with('-'));
            return (Vec::new(), gone.cloned().collect());
        }
        if !is(&["cp", "ditto", "install", "ln", "mv", "rsync"]) {
            return (Vec::new(), Vec::new());
        }
        let (mut names, mut into) = (Vec::new(), None);
        let mut words = words[1..].iter();
        while let Some(word) = words.next() {
            let to = word.strip_prefix("--target-directory=").or(word.strip_prefix("-t"));
            match to.filter(|_| name != "rsync") {
                Some("") => into = words.next().cloned(),
                Some(to) => into = Some(to.to_owned()),
                None if word.starts_with('-') => {}
                None => names.push(word.clone()),
            }
        }
        let into = into.or_else(|| names.pop());
        if !changed {
            return (Vec::new(), names);
        }
        let Some(into) = into else {
            return (Vec::new(), Vec::new());
        };
        let copies = names.iter().map(|name| {
            let last = name.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
            format!("{}/{last}", into.trim_end_matches('/'))
        });
        let copies: Vec<String> = copies.collect();
        let mut whole = copies.clone();
        if is(&["mv"]) {
            whole.append(&mut names);
        }
        if is(&["ditto", "rsync"]) || copies.iter().any(|copy| copy.ends_with("/.") || copy.ends_with("/..")) {
            whole.push(into); // what is in the folder goes there, and not the folder
        }
        (copies, whole)
    }

    /// What may name a file among the words: also behind `=`, `:` and `@`, and at an option of one letter.
    pub fn names(&self) -> Vec<&str> {
        let beginnings: BTreeSet<usize> = self.beginnings().0.into_iter().collect();
        // what stands ahead of the last one may be the value of an option: `env -u echo cat x`
        let says = |at: &&usize| SAYS.contains(&program(&self.words[**at]).as_str());
        let end = beginnings.last().filter(says).copied().unwrap_or(self.words.len());
        let mut names = self.sed();
        for (at, word) in self.words[..end].iter().enumerate() {
            let is_program = beginnings.contains(&at) && !word.contains('/');
            let is_pattern = at > 0 && NAMES.contains(&self.words[at - 1].as_str());
            if let Some((_, path)) = word.split_once("file://") {
                names.push(path.strip_prefix("localhost").unwrap_or(path));
            }
            if is_program || is_pattern || word.contains("://") {
                continue;
            }
            names.push(word.as_str());
            names.extend(word.strip_prefix('@'));
            names.extend(word.split_once('=').map(|(_, value)| value.trim_start_matches('@')));
            names.extend(word.split_once(':').map(|(_, path)| path));
            if word.starts_with('-') && !word.starts_with("--") {
                names.extend(word.get(2..));
            }
        }
        names.retain(|name| !name.is_empty());
        names
    }

    /// The files that a script of `sed` writes to: `w name` and `s/a/b/w name`.
    fn sed(&self) -> Vec<&str> {
        let is_sed = |word: &String| matches!(program(word).as_str(), "sed" | "gsed");
        let Some(at) = self.words.iter().position(is_sed) else {
            return Vec::new();
        };
        let words = &self.words[at + 1..];
        let glued = |word: &'_ String| word.starts_with("-e") || word.starts_with("--expression");
        let given = words.iter().enumerate().filter(|(at, word)| {
            glued(word)
                || *at > 0
                    && (words[at - 1].ends_with('e') && words[at - 1].starts_with('-')
                        || words[at - 1] == "--expression")
        });
        let mut scripts: Vec<&String> = given.map(|(_, word)| word).collect();
        if scripts.is_empty() {
            // on a Mac `-i` has a value of its own
            scripts.extend(
                words
                    .iter()
                    .filter(|word| !word.starts_with('-') && !word.is_empty())
                    .take(1),
            );
        }
        let mut names = Vec::new();
        for line in scripts.into_iter().flat_map(|script| script.lines()) {
            for (at, _) in line.match_indices('w') {
                // nothing but an address or the flags of `s` stands ahead of it
                let ahead = line[..at].trim_end_matches(|c: char| c.is_ascii_digit() || "gpiIme".contains(c));
                let name = line[at + 1..].trim_start();
                if !name.is_empty() && !ahead.ends_with(|c: char| c.is_alphanumeric()) {
                    names.push(name);
                }
            }
        }
        names
    }
}

/// Reads a text character by character.
struct Reader {
    text: Vec<char>,
    at: usize,
    /// Whether a command in the text does not end, so that nobody looks for the end of the next one.
    open: bool,
    /// What no further line is.
    absent: HashSet<String>,
}

impl Reader {
    fn new(text: &str) -> Reader {
        Reader {
            text: text.chars().collect(),
            at: 0,
            open: false,
            absent: HashSet::new(),
        }
    }

    fn next(&mut self) -> Option<char> {
        let c = self.text.get(self.at).copied();
        self.at += usize::from(c.is_some());
        c
    }

    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    /// Goes past `next` if the text goes on with it.
    fn takes(&mut self, next: &str) -> bool {
        let goes = next
            .chars()
            .eq(self.text[self.at..].iter().copied().take(next.chars().count()));
        self.at += if goes { next.chars().count() } else { 0 };
        goes
    }

    /// The rest of a text in single quotes.
    fn single(&mut self) -> String {
        std::iter::from_fn(|| self.next().filter(|c| *c != '\'')).collect()
    }

    /// The rest of a text in `$'`, in which a backslash stands for more than itself.
    fn escaped(&mut self) -> String {
        let mut text = String::new();
        while let Some(c) = self.next().filter(|c| *c != '\'') {
            if c != '\\' {
                text.push(c);
                continue;
            }
            let Some(c) = self.next() else { break };
            let mut number = |reader: &mut Reader, radix: u32, most: usize, first: Option<char>| {
                let mut digits: String = first.into_iter().collect();
                while let Some(c) = reader.peek().filter(|c| digits.len() < most && c.is_digit(radix)) {
                    digits.push(c);
                    reader.at += 1;
                }
                text.extend(u32::from_str_radix(&digits, radix).ok().and_then(char::from_u32));
            };
            match c {
                'x' => number(self, 16, 2, None),
                'u' => number(self, 16, 4, None),
                'U' => number(self, 16, 8, None),
                '0'..='7' => number(self, 8, 3, Some(c)),
                'n' | 'r' => text.push('\n'),
                't' | 'v' | 'f' => text.push(' '),
                'a' | 'b' | 'e' | 'E' => {}
                'c' => _ = self.next(),
                c => text.push(c),
            }
        }
        text
    }

    /// The rest of a text in double quotes, and where commands begin in it.
    fn double(&mut self) -> (String, Vec<String>) {
        let (mut text, mut inner) = (String::new(), Vec::new());
        while let Some(c) = self.next() {
            match c {
                '"' => break,
                '\\' => match self.next() {
                    Some('\n') | None => {}
                    Some(c) if "$`\"\\".contains(c) => text.push(c),
                    Some(c) => text.extend(['\\', c]),
                },
                '`' | '$' => {
                    let known = self.open;
                    match self.command(c) {
                        Some(command) => {
                            text.push_str(&command);
                            inner.push(command);
                        }
                        None => {
                            text.push(c);
                            if self.open && !known {
                                inner.push(self.text[self.at..].iter().collect());
                            }
                        }
                    }
                }
                c => text.push(c),
            }
        }
        (text, inner)
    }

    /// The command that begins behind a backtick or in the bracket behind a `$`, once it ends somewhere.
    fn command(&mut self, first: char) -> Option<String> {
        let from = self.at;
        if self.open || first == '$' && self.peek() != Some('(') {
            return None;
        }
        if first == '`' {
            let mut text = String::new();
            while let Some(c) = self.next() {
                match c {
                    '`' => return Some(text),
                    '\\' => text.extend(self.next()),
                    c => text.push(c),
                }
            }
        } else if self.takes("(") {
            let begins = self.at;
            let mut open = 1;
            while let Some(c) = self.next() {
                match c {
                    '\\' => _ = self.next(),
                    '$' if self.takes("'") => _ = self.escaped(),
                    '\'' => _ = self.single(),
                    '"' => {
                        while self.next().is_some_and(|c| c != '"') {
                            self.at += usize::from(self.text[self.at - 1] == '\\');
                        }
                    }
                    '(' => open += 1,
                    ')' if open == 1 => return Some(self.text[begins..self.at - 1].iter().collect()),
                    ')' => open -= 1,
                    _ => {}
                }
            }
        }
        self.at = from;
        self.open = true;
        None
    }

    /// The lines up to the one that is `end`. Without such a line nothing is taken: they are commands, then.
    fn lines(&mut self, end: &str) -> Option<String> {
        if self.absent.contains(end) {
            return None;
        }
        let begins = self.at;
        let mut line = begins;
        while line < self.text.len() {
            let ends = self.text[line..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(self.text.len(), |at| line + at);
            let tabs = self.text[line..ends].iter().take_while(|c| **c == '\t').count();
            if self.text[line + tabs..ends].iter().copied().eq(end.chars()) {
                self.at = (ends + 1).min(self.text.len());
                return Some(self.text[begins..line].iter().collect());
            }
            line = ends + 1;
        }
        self.absent.insert(end.to_owned());
        None
    }
}

/// What stands for a sign that was in quotes, until its word has ended.
const SHIELDS: [(char, char); 3] = [('{', '\u{f0000}'), ('}', '\u{f0001}'), (',', '\u{f0002}')];

/// Where the word behind a redirection belongs.
#[derive(Clone, Copy)]
enum Goes {
    From,
    To,
    /// The number of an open file or `-`, but for a name.
    Open,
    /// It is typed into the command.
    Typed,
}

#[derive(Default)]
struct Line {
    part: Part,
    word: Option<String>,
    goes: Option<Goes>,
    typed: Vec<String>,
}

impl Line {
    fn word(&mut self) -> &mut String {
        self.word.get_or_insert_default()
    }

    /// Adds what stood in quotes: no sign in it stands for more than itself.
    fn quoted(&mut self, text: &str) {
        let kept = |c| {
            SHIELDS
                .iter()
                .find(|(sign, _)| *sign == c)
                .map_or(c, |(_, shield)| *shield)
        };
        self.word().extend(text.chars().map(kept));
    }

    fn ends_word(&mut self) {
        let Some(word) = self.word.take() else { return };
        let goes = self.goes.take();
        // `{rm,x}` is `rm x`, and `{,rm}` is `rm`
        let several = word.contains('{');
        let words = if several { braces(&word) } else { vec![word] };
        for word in words {
            let sign = |c| {
                SHIELDS
                    .iter()
                    .find(|(_, shield)| *shield == c)
                    .map_or(c, |(sign, _)| *sign)
            };
            let word: String = word.chars().map(sign).collect();
            match goes {
                _ if several && word.is_empty() => {}
                None => self.part.words.push(word),
                Some(Goes::From) => self.part.from.push(word),
                Some(Goes::To) => self.part.to.push(word),
                Some(Goes::Open) if word == "-" || word.bytes().all(|c| c.is_ascii_digit()) => {}
                Some(Goes::Open) => self.part.to.push(word),
                Some(Goes::Typed) => self.typed.push(word),
            }
        }
    }

    fn ends(&mut self, depth: usize, found: &mut Vec<Part>) {
        self.ends_word();
        self.goes = None;
        let mut part = std::mem::take(&mut self.part);
        if !(part.words.is_empty() && part.from.is_empty() && part.to.is_empty()) {
            part.depth = depth;
            found.push(part);
        }
    }
}

struct Finder {
    found: Vec<Part>,
    /// The texts that were read.
    seen: HashSet<String>,
    /// How many characters may still be read.
    left: usize,
}

impl Finder {
    fn split(&mut self, text: &str, depth: usize) {
        if self.left == 0 || !self.seen.insert(text.to_owned()) {
            return;
        }
        if depth >= DEEP {
            self.left = 0; // not followed, so the whole is parted at every sign
        }
        self.left = self.left.saturating_sub(text.len());
        if self.left == 0 {
            return;
        }
        let first = self.found.len();
        let found = &mut self.found;
        let mut reader = Reader::new(text);
        let mut line = Line::default();
        let mut inner = Vec::new();
        // the ends of the texts that begin on the next line, and whether commands in them are run
        let mut here: Vec<(String, bool)> = Vec::new();
        let mut whole = depth + 1 < DEEP; // until a bracket is found that does not end
        while let Some(c) = reader.next() {
            match c {
                '\\' => match reader.next() {
                    Some('\n') | None => {}
                    Some(c) => line.quoted(c.encode_utf8(&mut [0; 4])),
                },
                // not every shell takes that for a comment, so what stands there is looked at by itself
                '#' if line.word.is_none() => {
                    let text: String = std::iter::from_fn(|| {
                        let c = reader.peek().filter(|c| *c != '\n')?;
                        reader.next();
                        Some(c)
                    })
                    .collect();
                    if text.contains([';', '|', '&', '(', '`']) {
                        inner.push(format!("_{text}"));
                    }
                }
                '\'' => {
                    let text = reader.single();
                    line.quoted(&text);
                }
                '"' if whole => {
                    let (text, commands) = reader.double();
                    line.quoted(&text);
                    inner.extend(commands);
                }
                '$' if reader.takes("{IFS}") || reader.takes("IFS") => line.ends_word(), // a blank
                '$' if reader.takes("'") => {
                    let text = reader.escaped();
                    line.quoted(&text);
                }
                '$' if reader.peek() == Some('"') => {} // to be translated
                '$' if reader.peek() == Some('{') => {
                    line.word().push('$');
                    // up to its end no brace stands for several words
                    if let Some(long) = reader.text[reader.at..].iter().take(LONG).position(|c| *c == '}') {
                        let text: String = reader.text[reader.at..=reader.at + long].iter().collect();
                        reader.at += long + 1;
                        line.quoted(&text);
                        inner.extend(Reader::new(&text).double().1);
                    }
                }
                '`' | '$' if whole => match reader.command(c) {
                    Some(command) => {
                        line.word().push_str(&command);
                        inner.push(command);
                    }
                    None => {
                        whole = !reader.open;
                        match c {
                            '`' => line.ends(depth, found),
                            c => line.word().push(c),
                        }
                    }
                },
                '<' | '>' if whole && reader.peek() == Some('(') => match reader.command('$') {
                    Some(command) => {
                        line.word().push_str(&command);
                        inner.push(command);
                    }
                    None => whole = false,
                },
                '<' if reader.takes("<<") => {
                    line.ends_word();
                    line.goes = Some(Goes::Typed);
                }
                '<' if reader.takes("<") => {
                    line.ends_word();
                    reader.takes("-");
                    while reader.peek().is_some_and(|c| c == ' ' || c == '\t') {
                        reader.next();
                    }
                    let from = reader.at;
                    while reader
                        .peek()
                        .is_some_and(|c| !c.is_whitespace() && !";|&()<>".contains(c))
                    {
                        reader.next();
                    }
                    let end: String = reader.text[from..reader.at].iter().collect();
                    here.push((plain(&end), !end.contains(['\'', '"', '\\'])));
                }
                '<' | '>' => {
                    if line
                        .word
                        .as_ref()
                        .is_some_and(|word| word.bytes().all(|c| c.is_ascii_digit()))
                    {
                        line.word = None; // the number of the file that is meant
                    }
                    line.ends_word();
                    line.goes = Some(if c == '>' { Goes::To } else { Goes::From });
                    if reader.takes("&") {
                        line.goes = Some(Goes::Open);
                    } else if reader.takes(">") || reader.takes("|") {
                        line.goes = Some(Goes::To);
                    }
                }
                '&' if reader.takes(">") => {
                    line.ends_word();
                    reader.takes(">");
                    line.goes = Some(Goes::To);
                }
                '\n' => {
                    line.ends(depth, found);
                    for (end, runs) in here.drain(..) {
                        let Some(text) = reader.lines(&end) else { continue };
                        if runs {
                            let mut quoted = Reader::new(&text.replace('"', ""));
                            inner.extend(quoted.double().1);
                        }
                        line.typed.push(text);
                    }
                }
                '|' => {
                    line.part.piped = reader.peek() != Some('|');
                    line.ends(depth, found);
                }
                ';' | '&' | '(' | ')' | '`' => line.ends(depth, found),
                c if c.is_whitespace() => line.ends_word(),
                c => line.word().push(c),
            }
        }
        line.ends(depth, found);
        let is = |names: &[&str], part: &Part| part.words.iter().any(|word| names.contains(&program(word).as_str()));
        if found[first..].iter().any(|part| is(&SHELLS, part)) {
            inner.append(&mut line.typed);
        }
        // what is said into a shell is a command, and what is said to `xargs` stands behind its words
        let (mut shell, mut appends): (bool, Option<usize>) = (false, None);
        for at in (first..found.len()).rev() {
            if !found[at].piped {
                (shell, appends) = (false, None);
            } else if let Some(text) = found[at].says().filter(|_| shell || appends.is_some()) {
                if shell {
                    inner.push(text.clone());
                }
                if let Some(to) = appends {
                    let words = found[to]
                        .words
                        .iter()
                        .map(String::as_str)
                        .chain(text.split_whitespace());
                    let words = words.map(str::to_owned).collect();
                    found.push(Part {
                        words,
                        depth,
                        ..Part::default()
                    });
                }
            }
            shell |= is(&SHELLS, &found[at]);
            appends = appends.or(is(&APPENDS, &found[at]).then_some(at));
        }
        // words with braces may have become many
        let long: usize = found[first..]
            .iter()
            .flat_map(|part| &part.words)
            .map(String::len)
            .sum();
        self.left = self.left.saturating_sub(long.saturating_sub(text.len()));
        for text in inner {
            self.split(&text, depth + 1);
        }
        // where nobody can tell what is in quotes, a command may begin behind each of them
        if is_doubtful(text) {
            for (at, _) in text.match_indices(['\'', '"', '`', '\n']) {
                self.split(&text[at + 1..], depth);
            }
        }
    }
}

/// How far the end of `${` is looked for.
const LONG: usize = 256;

/// Whether shells do not agree on where the quotes in a text end, or on where the text that is typed into a command
/// does: quotes in `${x#"'"}` and `$'\''`, and `<<` where it may be a sum, as in `((x<<2))`.
fn is_doubtful(text: &str) -> bool {
    let (mut ahead, mut braces) = (' ', 0usize);
    let (mut sums, mut inside, mut escaped) = (false, false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if ahead == '$' => braces += 1,
            '}' => braces = braces.saturating_sub(1),
            '\\' if escaped && chars.peek() == Some(&'\'') => return true,
            '\'' if ahead == '$' => escaped = true,
            '\'' | '"' | '`' | '\\' if braces > 0 => return true,
            '(' if ahead == '(' => sums = true,
            ')' if ahead == ')' => sums = false,
            '[' if ahead == '$' || ahead == '_' || ahead.is_alphanumeric() => inside = true,
            ']' | '\n' => inside = false,
            '<' if ahead == '<' && (sums || inside || braces > 0) => return true,
            _ => {}
        }
        ahead = c;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(command: &str) -> Vec<String> {
        texts(&parts(command))
    }

    #[test]
    fn a_star_is_any_text_and_the_last_one_also_nothing() {
        // the table of "Wildcard patterns" in the guide of Claude Code
        for (rule, does, does_not) in [
            ("npm run build", vec!["npm run build"], vec!["npm run build --watch"]),
            (
                "npm run *",
                vec!["npm run build", "npm run test --watch", "npm run"],
                vec!["npm install"],
            ),
            (
                "git log * main",
                vec!["git log --oneline main", "git log -5 main", "git log --output=x main"],
                vec!["git log main", "git push origin main"],
            ),
            (
                "git * main",
                vec![
                    "git merge main",
                    "git push origin main",
                    "git -c core.fsmonitor=x diff main",
                ],
                vec!["git log"],
            ),
            (
                "* --version",
                vec!["node --version", "bash -c 'echo hi' --version"],
                vec!["node -v"],
            ),
            ("ls *", vec!["ls -la", "ls"], vec!["lsof"]),
            ("ls*", vec!["ls -la", "lsof"], vec![]),
            ("* --help *", vec!["npm --help x"], vec!["npm --help"]),
            ("what?", vec!["what?"], vec!["whats"]),
        ] {
            for text in does {
                assert!(wild(rule, text), "{rule} for {text}");
            }
            for text in does_not {
                assert!(!wild(rule, text), "{rule} for {text}");
            }
        }
    }

    #[test]
    fn what_is_ahead_of_a_command_is_taken_off() {
        for (command, piece) in [
            ("rm x", "rm x"),
            ("FOO=1 timeout 30 /bin/rm -rf x", "rm -rf x"),
            ("FOO=1 timeout 30 /bin/rm -rf x", "timeout 30 /bin/rm -rf x"),
            ("A=1 B='2 3' rm x", "rm x"),
            ("timeout -s KILL 5m rm x", "rm x"),
            ("sudo -u root rm x", "rm x"),
            ("sudo rm x", "sudo rm x"),
            ("env -i -u A PATH=/bin rm x", "rm x"),
            ("nice -n 5 nohup stdbuf -oL rm x", "rm x"),
            ("command rm x", "rm x"),
            ("builtin noglob exec rm x", "rm x"),
            ("ls | xargs -n1 rm", "rm"),
            ("ls | xargs -I {} rm {}", "rm {}"),
            ("sh -c 'rm x'", "rm x"),
            ("bash -lc \"cd a && rm x\"", "rm x"),
            ("sh -c rm", "rm"),
            ("eval 'rm x'", "rm x"),
            ("eval rm x", "rm x"),
            ("su me -c 'rm x'", "rm x"),
            ("ssh host 'rm x'", "rm x"),
            ("env sh -c \"sh -c 'rm x'\"", "rm x"),
            ("find . -exec rm {} +", "rm {} +"),
            ("find . -name a -execdir /bin/rm {} \\;", "rm {} ;"),
            ("RM x", "rm x"),
            ("r\\m x", "rm x"),
            ("'rm' \"x\"", "rm x"),
            ("$'rm' x", "rm x"),
            ("rm  \t x", "rm x"),
            ("rm \\\n x", "rm x"),
            ("rm x > log 2>&1", "rm x"),
            (">log rm x", "rm x"),
            ("rm x &>log", "rm x"),
            ("</dev/null rm x", "rm x"),
            ("rm${IFS}x", "rm x"),
            ("{rm,x}", "rm x"),
            ("$HOME/../bin/rm x", "rm x"),
            ("trap 'rm x' EXIT", "rm x"),
            ("env -S 'rm x'", "rm x"),
            ("find . -exec sh -c 'rm x' \\;", "rm x"),
            ("find . -exec a \\; -exec rm {} \\;", "rm {} ;"),
        ] {
            let found = pieces(command);
            assert!(found.iter().any(|found| found == piece), "{command}: {found:?}");
        }
    }

    #[test]
    fn every_command_in_a_text_is_found() {
        for command in [
            "cd a && rm x",
            "cd a;rm x",
            "a|rm x",
            "a & rm x",
            "a\nrm x",
            "a || rm x",
            "(rm x)",
            "X=$(rm x)",
            "coproc rm x",
            "rm x &",
            "{ rm x; }",
            "cd a && $(rm x)",
            "echo \"$(rm x)\"",
            "echo \"a `rm x` b\"",
            "echo `rm x`",
            "echo ${a:-$(rm x)}",
            "diff <(rm x) b",
            "if a; then rm x; fi",
            "for f in *; do rm x; done",
            "while ! rm x; do a; done",
            "f() { rm x; }; f",
            "function f { rm x; }",
            "case a in b) rm x;; esac",
            "$(echo \")\"; rm x)",
            "echo $(rm x",
            "echo \"$(rm x\"",
            "echo `rm x",
            "echo a # b; rm x",
            "cat <<A\n$(rm x)\nA",
            "bash <<'A'\nrm x\nA",
            "cat <<A | sh\nrm x\nA",
            "bash <<< 'rm x'",
            "cat <<A\nrm x",
            "cat <<A\na\nA\nrm x",
            "cat <<-A\n\ta\n\tA\nrm x",
            // quotes that are none, and words that the shell makes
            "ls # don't\nrm x",
            "echo $(ls # don't\nrm x)",
            "echo $'\\''; rm x; echo ''",
            "((a=1<<b))\nrm x\nb",
            "a[1<<b]=1\nrm x\nb",
            "echo ${a#\"'\"}; rm x; echo \"'\"",
            "$'\\x72\\155' x",
            "$\"rm\" x",
            "r{m,m} x; {,rm} x",
            "{rm,x}",
            // what runs others, by its words or by what it is given
            "time -p rm x",
            "xcrun --sdk macosx rm x",
            "env -S'rm x'",
            "env --split-string='rm x'",
            "npx rm x",
            "bundle exec rm x",
            "uv run --isolated -- rm x",
            "nix develop -c rm x",
            "coproc a { rm x; }",
            "alias a='rm x'",
            "echo 'rm x' | sh",
            "echo x | xargs rm",
            "printf 'a\\nrm x\\n' | tee a | bash",
            "zsh -c '=rm x'",
        ] {
            let found = pieces(command);
            assert!(found.iter().any(|found| found == "rm x"), "{command}: {found:?}");
        }
    }

    #[test]
    fn what_is_only_said_is_no_command() {
        for command in [
            "echo \"a; rm x\"",
            "echo 'a && rm x'",
            "echo '$(rm x)'",
            "echo \"\\$(rm x)\"",
            "echo a\\;rm x",
            "git commit -m \"take rm x out\"",
            "cat > a.sh <<'A'\nrm x\n$(rm x)\nA",
            "cat > a.sh <<A\nrm x\nA",
            "command -v rm x",
            "for f in $(ls); do echo \"$f\"; done",
            "ls # rm x",
            "ls # don't rm x",
            "echo 'rm x' | grep a",
            "echo '{rm,x}'",
            "[ -f a ] && cat > ${b}/a.sh <<'A'\nrm x\nA",
            "echo \"it's\" $((1 + 2)); echo 'rm x'",
            "uv run pytest rm x",
        ] {
            let found = pieces(command);
            assert!(!found.iter().any(|found| wild("rm *", found)), "{command}: {found:?}");
        }
    }

    #[test]
    fn a_program_is_found_by_a_pattern_too() {
        for (rule, command, does) in [
            ("rm *", "/bin/r? x", true),
            ("rm *", "/bin/[r]m x", true),
            ("rm*", "/bin/r* x", true),
            ("rm *", "/bin/c? x", false),
            ("rm -f *", "/bin/r? x", false),
        ] {
            assert_eq!(runs(rule, command, wild), does, "{rule} for {command}");
        }
    }

    #[test]
    fn a_text_goes_to_the_folders_that_it_names() {
        let to = |command: &str| {
            let (folders, lost) = folders(&parts(command), "/w/a".as_ref(), "/w".as_ref(), "/home/me".as_ref());
            assert!(!lost, "{command}");
            folders
                .iter()
                .map(|folder| folder.display().to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (command, folders) in [
            ("ls", "/w/a"),
            ("cd b", "/w/a /w/a/b"),
            ("cd b; cd c", "/w/a /w/a/b /w/a/c /w/a/b/c"),
            ("if cd b; then ls; fi", "/w/a /w/a/b"),
            ("cd ..", "/w/a /w"),
            ("cd", "/w/a /home/me"),
            ("cd ~me/b", "/w/a /home/me/b"),
            ("cd ${HOME%/}/b", "/w/a /home/me/b"),
            ("cd -", "/w/a /w"),
            ("cat $OLDPWD/x", "/w/a /w"),
            ("git -C b status", "/w/a /w/a/b"),
            ("make -Cb", "/w/a /w/a/b"),
            ("grep -C 3 x y; cd b", "/w/a /w/a/3 /w/a/b"),
        ] {
            assert_eq!(to(command), folders, "{command}");
        }
        let many: String = (0..40).map(|n| format!("cd {n};")).collect();
        assert!(super::folders(&parts(&many), "/w".as_ref(), "/w".as_ref(), "/".as_ref()).1);
    }

    #[test]
    fn no_text_takes_long() {
        let many = |text: &str| text.repeat(65_536 / text.len());
        let began = std::time::Instant::now();
        for text in [
            many("$("),
            many("\"$("),
            many("`"),
            many("("),
            many("nice "),
            many("sh -c '"),
            many("a=1 "),
            many("<<a\n"),
            many("env -u "),
            many("cd a;"),
            many("sh $(a \"$("),
            many("find . -exec "),
            many("a 'b c' "),
            format!("{}rm x{}", many("$(")[..32_000].to_owned(), ")".repeat(16_000)),
        ] {
            // and what stands behind it is found all the same
            let text = format!("{text}\nrm x");
            let found = parts(&text);
            let last = &text[..text.len().min(12)];
            assert!(texts(&found).iter().any(|found| found == "rm x"), "{last}");
            let root = Path::new("/");
            assert!(folders(&found, root, root, root).0.len() <= FOLDERS);
        }
        assert!(began.elapsed().as_secs() < 30, "{:?}", began.elapsed());
        let deep = format!("{}rm x{}", "$(".repeat(100), ")".repeat(100));
        assert!(pieces(&deep).iter().any(|found| found == "rm x"));
        let nice = format!("{}rm x", "nice ".repeat(100));
        assert!(pieces(&nice).iter().any(|found| found == "rm x"));
        // no depth hides one
        for depth in DEEP - 4..DEEP + 4 {
            let deep = format!("{}sh -c 'a;rm x'{}", "$(".repeat(depth), ")".repeat(depth));
            assert!(pieces(&deep).iter().any(|found| found == "rm x"), "{depth}");
        }
        // each text holds the next one twice
        let shells = (0..DEEP).fold("rm x".to_string(), |inner, _| format!("sh -c \"a $({inner})\""));
        assert!(pieces(&shells).iter().any(|found| found == "rm x"));
    }

    #[test]
    fn names_of_files_are_found_in_words() {
        let names = |command: &str| {
            let found = parts(command);
            let names = found.iter().flat_map(|part| part.names());
            names.map(str::to_owned).collect::<Vec<_>>()
        };
        for (command, name) in [
            ("cat .env", ".env"),
            ("dd if=.env of=x", ".env"),
            ("curl -d @.env", ".env"),
            ("curl --data=@.env", ".env"),
            ("grep -f.env a", ".env"),
            ("git show HEAD:.env", ".env"),
            ("sudo cat .env", ".env"),
            ("./run.sh", "./run.sh"),
            ("sh -c 'cat .env'", ".env"),
        ] {
            assert!(
                names(command).iter().any(|found| found == name),
                "{command}: {:?}",
                names(command)
            );
        }
        for command in [
            "echo .env >> .gitignore",
            "git commit -m \"take .env out of the docs\"",
            "find . -name .env",
            "test -f .env && true",
            "curl https://a.test/.env",
        ] {
            assert!(
                !names(command).iter().any(|found| found.ends_with(".env")),
                "{command}: {:?}",
                names(command)
            );
        }
        let found = parts("a 2>&1 >x >>y 2>z <in >&w <&3 &>v");
        assert_eq!(
            (found[0].to.join(" "), found[0].from.join(" ")),
            ("x y z w v".into(), "in".into())
        );
        assert_eq!(found[0].words, ["a"]);
    }
}
