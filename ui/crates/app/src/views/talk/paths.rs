//! Inline code that names a file becomes a link to it, once the answer is whole and if the file is there:
//! at that path, or anywhere in the project if it ends like that. A press shows the file in the panel.
//!
//! What reads as a path is adapted from `code_paths` of opencode's desktop app (MIT, Copyright (c) 2026
//! Anomaly).

use std::collections::{BTreeMap, BTreeSet};

use rune_kit::Markdown;

use crate::link::{self, Inside};
use crate::look::Ground;
use crate::views::window::Screen;

/// How many paths of one answer are looked for. Nobody looks at more.
const MOST: usize = 64;

/// Names of files that have neither a dot nor a folder.
const NAMES: [&str; 12] = [
    "CHANGELOG",
    "CODEOWNERS",
    "Containerfile",
    "Dockerfile",
    "Gemfile",
    "Justfile",
    "LICENSE",
    "Makefile",
    "Procfile",
    "README",
    "Rakefile",
    "Vagrantfile",
];

/// The answer `markdown` with links for the files that `says` names, seen from the folder `root`.
pub(super) fn linked(markdown: Markdown, s: &Screen, on: &Ground, root: &str, says: &str) -> Markdown {
    let Some(host) = &s.host else { return markdown };
    let found: BTreeMap<String, String> = codes(says)
        .into_iter()
        .take(MOST)
        .filter_map(|code| {
            let (path, line) = with_line(code);
            if let Some(path) = host.file(&whole(path, root, &s.home)?) {
                return Some((code.to_owned(), Inside::File(&path, line).address()));
            }
            // A folder that holds the home of the user is not looked through: that is no project, and the
            // system would ask about every private folder in it.
            if path.starts_with(['/', '~']) || path.contains("..") || within(&s.home, root) {
                return None;
            }
            let address = match host.named(root, path).as_slice() {
                [] => return None,
                [one] => Inside::File(one, line).address(),
                _ => Inside::Named(path, line).address(),
            };
            Some((code.to_owned(), address))
        })
        .collect();
    if found.is_empty() {
        return markdown;
    }
    let known: BTreeSet<String> = found.values().cloned().collect();
    markdown
        .link_targets(move |url| link::opens(url) || known.contains(url))
        .code_link(on.path(), move |code| found.get(code).cloned())
}

/// The inline code that reads as a path, without that in blocks.
fn codes(says: &str) -> BTreeSet<&str> {
    let mut all = BTreeSet::new();
    let mut fenced = false;
    for line in says.lines() {
        let begins = line.trim_start();
        if begins.starts_with("```") || begins.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced {
            let mut parts = line.split('`').skip(1);
            while let (Some(code), Some(_)) = (parts.next(), parts.next()) {
                let code = code.trim();
                if reads_as_path(code) {
                    all.insert(code);
                }
            }
        }
    }
    all
}

fn reads_as_path(code: &str) -> bool {
    let odd = |c: char| c.is_control() || "{}<>\"'`;=|&*,\\".contains(c);
    if code.is_empty() || code.contains(odd) || code.contains("://") {
        return false;
    }
    let (path, _) = with_line(code);
    let letter = path.contains(|c: char| c.is_ascii_alphabetic());
    if code.contains(' ') {
        // a command rather than a path
        let command = code.contains(['?', '$']) || [" /", "/ ", ": ", " -"].iter().any(|part| code.contains(part));
        return letter && !command && path.contains('/');
    }
    NAMES.contains(&path) || (letter && path.contains(['.', '/']))
}

/// Whether the folder `path` is `root` or below it.
fn within(path: &str, root: &str) -> bool {
    let rest = path.strip_prefix(root.trim_end_matches('/'));
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The path, and the first of the lines behind it: `file:12`, `file:12:5`, `file:12-20` and `file#L12-L20`.
fn with_line(code: &str) -> (&str, Option<u32>) {
    let mut marks = code.match_indices("#L").chain(code.match_indices(':'));
    let found = marks.find(|(at, mark)| {
        let lines = &code[at + mark.len()..];
        lines.starts_with(|c: char| c.is_ascii_digit())
            && lines.chars().all(|c| c.is_ascii_digit() || ":-LC".contains(c))
    });
    let Some((at, mark)) = found else { return (code, None) };
    let lines = &code[at + mark.len()..];
    let first = lines.split(|c: char| !c.is_ascii_digit()).next();
    (&code[..at], first.and_then(|line| line.parse().ok()))
}

/// From the root of the system, so that it means one file only.
fn whole(path: &str, root: &str, home: &str) -> Option<String> {
    let (base, rest) = match path.strip_prefix("~/") {
        Some(rest) => (home, rest),
        None if path.starts_with('/') => return Some(path.into()),
        None => (root, path),
    };
    base.starts_with('/')
        .then(|| format!("{}/{rest}", base.trim_end_matches('/')))
}
