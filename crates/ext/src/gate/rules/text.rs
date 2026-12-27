//! What a command says, taken apart roughly, for the rules that ask or deny. The sure parser of the gate gives
//! up on a `$`, a backslash or a redirection, and a denial has to see what stands there all the same. So this
//! one never gives up: it finds commands that the shell would not run rather than miss one that it would. For
//! that reason it must never allow anything.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use super::super::shell::RUNS_EACH;
use super::paths::braces;

/// How deep commands in commands are followed. Below that every bracket ends a command.
const DEEP: usize = 32;
/// How often a text may be read again, as one text can be in many others.
const AGAIN: usize = 2 * DEEP;
/// How many beginnings of one command are looked at, from its first and from its last word.
const BEGINNINGS: usize = 16;

/// What the shell reads ahead of a command.
const AHEAD: [&str; 11] = [
    "if", "then", "elif", "else", "while", "until", "do", "!", "{", "}", "time",
];
/// What runs the command that its words are, or that one of its words is.
const RUNNERS: [&str; 39] = [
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
];
/// Those of them that take a word of their own ahead of the command.
const ONE_AHEAD: [&str; 6] = ["arch", "chroot", "flock", "script", "ssh", "su"];
/// What takes commands from what is typed into it.
const SHELLS: [&str; 10] = [
    "bash", "busybox", "dash", "fish", "ksh", "sh", "ssh", "su", "sudo", "zsh",
];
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
#[derive(Default, Debug)]
pub(super) struct Part {
    pub words: Vec<String>,
    /// The files it is typed from, and those its output goes to.
    pub from: Vec<String>,
    pub to: Vec<String>,
    depth: usize,
}

/// The commands in a text, those in quotes, brackets and scripts of a shell among them.
pub(super) fn parts(command: &str) -> Vec<Part> {
    let mut finder = Finder {
        found: Vec::new(),
        seen: HashSet::new(),
        left: AGAIN * command.len(),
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
        // too many commands in commands to follow them all: whatever a sign parts may be one
        found.extend(command.split(|c| ";|&()`'\"\n".contains(c)).map(|text| Part {
            words: text.split_whitespace().map(str::to_owned).collect(),
            ..Part::default()
        }));
        found.retain(|part| !(part.words.is_empty() && part.from.is_empty() && part.to.is_empty()));
    }
    found
}

/// The commands in a text, each as it stands and without what is ahead of it: assignments, wrappers, the folder
/// of the program.
pub(super) fn pieces(command: &str) -> Vec<String> {
    let (mut read, mut seen) = (HashSet::new(), HashSet::new());
    let found = parts(command);
    let texts = found
        .iter()
        .filter(|part| read.insert(&part.words))
        .flat_map(Part::texts);
    texts.filter(|text| seen.insert(text.clone())).collect()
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

/// The folders that a text may be in by the end of it: `folder`, and those it goes to.
pub(super) fn folders(parts: &[Part], folder: &Path, home: &Path) -> Vec<PathBuf> {
    let mut folders = vec![folder.to_path_buf()];
    for part in parts {
        let goes = matches!(part.words.first().map(String::as_str), Some("cd" | "pushd"));
        let to = part.words.iter().skip(1).find(|word| !word.starts_with('-'));
        if let Some(to) = to.filter(|_| goes && folders.len() < BEGINNINGS) {
            for from in [folders[folders.len() - 1].clone(), folder.to_path_buf()] {
                let to = at(&from, to, home);
                if !folders.contains(&to) {
                    folders.push(to);
                }
            }
        }
    }
    folders
}

/// Where a word leads from a folder.
pub(super) fn at(folder: &Path, word: &str, home: &Path) -> PathBuf {
    for (begins, from) in [
        ("~", home),
        ("$HOME", home),
        ("${HOME}", home),
        ("~+", folder),
        ("$PWD", folder),
        ("${PWD}", folder),
    ] {
        match word.strip_prefix(begins) {
            Some("") => return from.to_path_buf(),
            Some(rest) if rest.starts_with('/') => return from.join(rest.trim_start_matches('/')),
            _ => {}
        }
    }
    folder.join(word)
}

/// The program that a word names, without its folder. A Mac finds `RM` as well.
fn program(word: &str) -> String {
    word.rsplit('/').next().unwrap_or_default().to_lowercase()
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
                    let texts_in = behind.iter().filter(|word| word.contains(char::is_whitespace));
                    texts.extend(texts_in.cloned());
                }
                // an option may have a value of its own, so the command begins at either
                let mut own = ONE_AHEAD.contains(&name.as_str());
                for (more, word) in behind.iter().enumerate().take(4 * BEGINNINGS) {
                    if word.starts_with(['-', '+']) {
                        own = true;
                    } else if !word.starts_with(|c: char| c.is_ascii_digit()) && !assigns(word) {
                        todo.push(at + 1 + more);
                        if !std::mem::take(&mut own) {
                            break;
                        }
                    }
                }
            }
        }
        found.sort_unstable();
        (found, texts)
    }

    fn texts(&self) -> Vec<String> {
        let mut found = self.beginnings().0;
        if found.len() > 2 * BEGINNINGS {
            found.drain(BEGINNINGS..found.len() - BEGINNINGS);
        }
        let mut texts = Vec::new();
        for at in found {
            texts.push(self.words[at..].join(" "));
            let name = program(&self.words[at]);
            if name != self.words[at] {
                let rest = self.words[at + 1..].iter().map(String::as_str);
                texts.push(std::iter::once(name.as_str()).chain(rest).collect::<Vec<_>>().join(" "));
            }
        }
        texts
    }

    /// The words of the command itself, without what is ahead of it.
    pub fn innermost(&self) -> &[String] {
        &self.words[self.beginnings().0.last().copied().unwrap_or_default()..]
    }

    /// What may name a file among the words: also behind `=`, `:` and `@`, and at an option of one letter.
    pub fn names(&self) -> Vec<&str> {
        let beginnings: BTreeSet<usize> = self.beginnings().0.into_iter().collect();
        let says = |at: &&usize| SAYS.contains(&program(&self.words[**at]).as_str());
        let end = beginnings.iter().find(says).copied().unwrap_or(self.words.len());
        let mut names = Vec::new();
        for (at, word) in self.words[..end].iter().enumerate() {
            let is_program = beginnings.contains(&at) && !word.contains('/');
            let is_pattern = at > 0 && NAMES.contains(&self.words[at - 1].as_str());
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

    fn ends_word(&mut self) {
        let Some(word) = self.word.take() else { return };
        match self.goes.take() {
            None => self.part.words.push(word),
            Some(Goes::From) => self.part.from.push(word),
            Some(Goes::To) => self.part.to.push(word),
            Some(Goes::Open) if word == "-" || word.bytes().all(|c| c.is_ascii_digit()) => {}
            Some(Goes::Open) => self.part.to.push(word),
            Some(Goes::Typed) => self.typed.push(word),
        }
    }

    fn ends(&mut self, depth: usize, found: &mut Vec<Part>) {
        self.ends_word();
        self.goes = None;
        let mut part = std::mem::take(&mut self.part);
        // `{rm,x}` is `rm x`
        if part
            .words
            .first()
            .is_some_and(|word| word.starts_with('{') && word.contains(','))
        {
            part.words.splice(..1, braces(&part.words[0].clone()));
        }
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
        if !self.seen.insert(text.to_owned()) {
            return;
        }
        if depth >= DEEP {
            self.left = 0; // not followed, so the whole is parted at every sign
        }
        self.left = self.left.saturating_sub(text.len());
        if self.left == 0 {
            return;
        }
        let found = &mut self.found;
        let first = found.len();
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
                    Some(c) => line.word().push(c),
                },
                '\'' => {
                    let text = reader.single();
                    line.word().push_str(&text);
                }
                '"' if whole => {
                    let (text, commands) = reader.double();
                    line.word().push_str(&text);
                    inner.extend(commands);
                }
                '$' if reader.takes("{IFS}") || reader.takes("IFS") => line.ends_word(), // a blank
                '$' if reader.peek() == Some('\'') => {} // the quotes behind it are read as any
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
                ';' | '|' | '&' | '(' | ')' | '`' => line.ends(depth, found),
                c if c.is_whitespace() => line.ends_word(),
                c => line.word().push(c),
            }
        }
        line.ends(depth, found);
        let is_shell = |word: &String| SHELLS.contains(&program(word).as_str());
        if found[first..].iter().any(|part| part.words.iter().any(is_shell)) {
            inner.append(&mut line.typed);
        }
        for text in inner {
            self.split(&text, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        ] {
            let found = pieces(command);
            assert!(!found.iter().any(|found| wild("rm *", found)), "{command}: {found:?}");
        }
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
            let found = pieces(&text);
            let last = &text[..text.len().min(12)];
            assert!(found.iter().any(|found| found == "rm x"), "{last}");
            let found = parts(&text);
            assert!(folders(&found, Path::new("/"), Path::new("/")).len() <= BEGINNINGS + 1);
            pieces(&text);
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
