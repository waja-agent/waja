//! Read-only find expressions for paths outside the project. Roots must never
//! expand into options. No action may consume a command or a destination file.
use super::{Word, count, quote};
use crate::gate::shell::{protected, resolve};
use std::path::{Path, PathBuf};

// Prune common credential stores and private files on broad scans. Explicit
// requests for protected names still go through the regular permission gate.
const OMIT: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".docker",
    ".waja",
    ".git",
    ".claude",
    ".opencode",
    ".profile",
    ".bashrc",
    ".zshrc",
    ".env*",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".password-store",
    "Keychains",
    "credentials",
    "*.pem",
    "*.key",
    "*.p12",
    "*.pfx",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "id_dsa",
];

// -P protects traversal below a root, but its ancestors (and cd) can
// still resolve through a link. Inspect the effective path as well.
pub(super) fn literal_path(word: &Word, cwd: &Path, home: Option<&str>) -> Option<(String, PathBuf)> {
    let text = word.text.as_str();
    if text.is_empty()
        || text.starts_with(['-', '!', '(', ')'])
        || word.bare().contains(['*', '?', '['])
        || (word.single_quoted && text.contains('$'))
        || protected(text).is_some()
    {
        return None;
    }
    let mut literal = text.to_owned();
    for prefix in ["$HOME", "${HOME}", "~"] {
        if prefix == "~" && word.bare().is_empty() {
            continue;
        }
        if let Some(rest) = text.strip_prefix(prefix) {
            if rest.contains('$') || (!rest.is_empty() && !rest.starts_with('/')) {
                return None;
            }
            literal = format!("{}{rest}", home?);
            break;
        }
    }
    if literal.contains('$') {
        return None;
    }
    let real = resolve(&cwd.join(&literal))?;
    if protected(real.to_str()?).is_some() {
        return None;
    }
    Some((quote(&literal), real))
}

fn number(s: &str) -> bool {
    let n = s.strip_prefix(['+', '-']).unwrap_or(s);
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
}

fn argument(test: &str, word: &Word) -> Option<String> {
    let s = word.text.as_str();
    let valid = match test {
        "-name" | "-iname" | "-path" | "-ipath" => {
            !s.is_empty()
                && !s.starts_with('-')
                && !s.contains('$')
                && !word.bare().contains(['*', '?', '[', '{'])
                && protected(s).is_none()
        }
        "-maxdepth" => count(s),
        // Higher minimums suppress -prune on directories directly under a root.
        "-mindepth" => matches!(s, "0" | "1"),
        "-type" => matches!(s, "b" | "c" | "d" | "f" | "l" | "p" | "s"),
        "-size" => number(s.strip_suffix(['c', 'k', 'M', 'G']).unwrap_or(s)),
        "-mtime" | "-mmin" | "-ctime" | "-cmin" | "-atime" | "-amin" => number(s),
        _ => return None,
    };
    valid.then(|| quote(s))
}

/// Each literal root becomes a separate find invocation. Keep predicates
/// together: splitting an OR across traversals changes -prune and ordering.
pub(super) struct Search {
    pub(super) roots: Vec<String>,
    pub(super) grouped: bool,
    expression: Vec<String>,
    prints: bool,
    named: bool,
}

pub(super) fn plan(args: &[Word], cwd: &Path, home: Option<&str>) -> Option<Search> {
    let mut words = args.iter().peekable();
    words.next_if(|w| w.text == "-P");
    let mut roots = Vec::new();
    while let Some(root) = words.next_if(|w| !w.text.starts_with(['-', '!', '(', ')'])) {
        roots.push(literal_path(root, cwd, home)?.0);
    }
    if roots.is_empty() {
        return None;
    }
    let mut expr = Vec::new();
    let mut prints = false;
    let mut named = false;
    let mut depth = 0usize;
    let mut grouped = false;
    // Adjacent tests imply AND. A closing group or binary operator
    // needs a complete test on its left, including after nested groups.
    let mut complete = false;
    while let Some(word) = words.next() {
        let test = word.text.as_str();
        let piece = match test {
            "(" => {
                grouped = true;
                depth += 1;
                complete = false;
                quote(test)
            }
            ")" => {
                if !complete {
                    return None;
                }
                depth = depth.checked_sub(1)?;
                quote(test)
            }
            "-and" | "-a" | "-or" | "-o" | "-not" | "!" => {
                if !complete && !matches!(test, "-not" | "!") {
                    return None;
                }
                complete = false;
                quote(test)
            }
            _ => {
                complete = true;
                named |= matches!(test, "-name" | "-iname");
                match test {
                    "-print" => {
                        prints = true;
                        quote(test)
                    }
                    "-newer" => {
                        let (path, _) = literal_path(words.next()?, cwd, home)?;
                        format!("-newer {path}")
                    }
                    "-empty" | "-xdev" | "-prune" => quote(test),
                    _ => format!("{test} {}", argument(test, words.next()?)?),
                }
            }
        };
        expr.push(piece);
    }
    if depth != 0 || !expr.is_empty() && !complete {
        return None;
    }
    Some(Search {
        roots,
        grouped,
        expression: expr,
        prints,
        named,
    })
}

impl Search {
    pub(super) fn render(&self, size_matches: bool) -> Option<String> {
        let omit = OMIT
            .iter()
            .map(|pattern| format!("-iname {}", quote(pattern)))
            .collect::<Vec<_>>()
            .join(" -o ");
        let mut cmd = format!(
            "search_roots {} {} '(' {omit} ')' -prune -o",
            self.roots.len(),
            self.roots.join(" ")
        );
        if !self.expression.is_empty() {
            cmd.push_str(&format!(" '(' {} ')'", self.expression.join(" ")));
        }
        if size_matches {
            if self.prints || !self.named {
                return None;
            }
            cmd.push_str(" -print0 | measure_matches");
        } else if !self.prints {
            cmd.push_str(" -print");
        }
        Some(cmd)
    }
}
