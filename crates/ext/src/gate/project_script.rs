//! Recognize small local edits eligible for classification or interactive review.
//! A match is never, by itself, permission to execute Python.
use super::{
    PermissionMode, Permissions,
    modes::{allowed_path, literal_char},
};
use std::collections::HashSet;
use std::path::Path;

pub(super) fn edit(command: &str, root: &Path, cwd: &Path, p: &Permissions) -> bool {
    if !p.rules.is_empty() || command.contains(['\r', '\0']) || command.len() > 65536 {
        return false;
    }
    let Some(root) = root.canonicalize().ok() else {
        return false;
    };
    if cwd.canonicalize().ok().as_ref() != Some(&root) {
        return false;
    }
    let mut command = command.trim_start_matches([' ', '\t']);
    if let Some(change) = command.strip_prefix("cd ") {
        let Some((dir, run)) = change.split_once("&&") else {
            return false;
        };
        let dir = dir.trim_matches([' ', '\t']);
        if !dir.starts_with('/')
            || !dir.chars().all(|c| c != ' ' && literal_char(c))
            || Path::new(dir).canonicalize().ok().as_ref() != Some(&root)
        {
            return false;
        }
        command = run.trim_start_matches([' ', '\t']);
    }
    let Some((head, script)) = command.split_once('\n') else {
        // No shell interpolation, escapes, second argument or command suffix.
        // Auto can submit this form to the classifier. Full access covers
        // it directly. Interactive grants for here-documents do not apply.
        let Some(arg) = command
            .strip_prefix("python3 -c ")
            .or_else(|| command.strip_prefix("python -c "))
        else {
            return false;
        };
        let Some(quote @ ('\'' | '"')) = arg.chars().next() else {
            return false;
        };
        let Some(body) = arg[1..].strip_suffix(quote) else {
            return false;
        };
        return matches!(p.mode, PermissionMode::Auto | PermissionMode::Bypass)
            && !body.contains([quote, '\\', '$', '`', '!'])
            && local_text(body, &root, p);
    };
    let Some((run, tag)) = head.trim().split_once("<<") else {
        return false;
    };
    let Some(tag) = tag.trim().strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) else {
        return false;
    };
    if tag.is_empty() || !tag.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return false;
    }
    let Some((body, end)) = script.trim_end_matches('\n').rsplit_once('\n') else {
        return false;
    };
    if end != tag || body.lines().any(|line| line == tag) {
        return false;
    }
    matches!(run.trim(), "python3 -" | "python -" | "python3" | "python") && local_text(body, &root, p)
}

// Keep the recognized subset small. Literal text can contain other languages,
// but only literal local filenames may be passed to open(). No eval, dynamic
// calls, format strings, arbitrary imports or other file/process APIs.
fn local_text(mut source: &str, root: &Path, p: &Permissions) -> bool {
    let mut file = false;
    let mut locals = HashSet::new();
    let script = source;
    while !source.is_empty() {
        source = source.trim_start();
        let Some(c) = source.chars().next() else { break };
        match c {
            '#' => source = source.split_once('\n').map_or("", |(_, tail)| tail),
            '\'' | '"' => {
                let Some(tail) = after_string(source) else { return false };
                source = tail;
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let attribute = script[..script.len() - source.len()].trim_end().ends_with('.');
                let n = source
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(source.len());
                let name = &source[..n];
                source = &source[n..];
                if name == "import" {
                    let (module, tail) = source.split_once('\n').unwrap_or((source, ""));
                    if module.trim() != "re"
                        || ["re.py", "re", "re.pyc"]
                            .iter()
                            .any(|name| !matches!(root.join(name).try_exists(), Ok(false)))
                    {
                        return false;
                    }
                    locals.insert("re");
                    source = tail;
                    continue;
                }
                let rest = source.trim_start();
                if name.contains("__")
                    || matches!(name, "from" | "class" | "def" | "lambda" | "with" | "as")
                    || source.starts_with(['\'', '"'])
                {
                    return false;
                }
                if name == "open" && !attribute {
                    let Some(arg) = rest.strip_prefix('(').map(str::trim_start) else {
                        return false;
                    };
                    let Some(quote @ ('\'' | '"')) = arg.chars().next() else {
                        return false;
                    };
                    let Some((path, tail)) = arg[1..].split_once(quote) else {
                        return false;
                    };
                    if !tail.trim_start().starts_with([',', ')'])
                        || !root.join(path).starts_with(root)
                        || !allowed_path(path, root, root, p)
                    {
                        return false;
                    }
                    file = true;
                } else if attribute {
                    if !rest.starts_with('(')
                        || !matches!(
                            name,
                            "read"
                                | "write"
                                | "replace"
                                | "index"
                                | "find"
                                | "rfind"
                                | "split"
                                | "join"
                                | "strip"
                                | "rstrip"
                                | "lstrip"
                                | "count"
                                | "startswith"
                                | "endswith"
                                | "sub"
                                | "search"
                        )
                    {
                        return false;
                    }
                } else if matches!(name, "len" | "print" | "assert") {
                    // A permitted call must not be rebound to another callable.
                    if !rest.starts_with('(') {
                        return false;
                    }
                } else if rest.starts_with('(') {
                    return false;
                } else if rest.starts_with('=') && !rest.starts_with("==") {
                    locals.insert(name);
                } else if !locals.contains(name) && !matches!(name, "True" | "False" | "None") {
                    return false;
                }
                source = rest.strip_prefix('(').unwrap_or(source);
            }
            '0'..='9' | '=' | '+' | '-' | '*' | '%' | '[' | ']' | ':' | '.' | ',' | ')' | '!' | '<' | '>' => {
                source = &source[1..];
            }
            _ => return false,
        }
    }
    file
}

fn after_string(source: &str) -> Option<&str> {
    let delim = if source.starts_with("\"\"\"") || source.starts_with("'''") {
        &source[..3]
    } else {
        &source[..1]
    };
    let mut tail = &source[delim.len()..];
    loop {
        if let Some(rest) = tail.strip_prefix(delim) {
            return Some(rest);
        }
        if delim.len() == 1 && tail.starts_with('\n') {
            return None;
        }
        tail = tail.strip_prefix('\\').unwrap_or(tail);
        tail = &tail[tail.chars().next()?.len_utf8()..];
    }
}
