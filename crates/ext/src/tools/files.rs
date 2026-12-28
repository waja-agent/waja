//! Bounded operations on regular text files: those of the workspace, and others that the gate lets a call
//! through to. Inside the workspace no link is followed.
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use super::{
    ToolResult, format, required,
    snapshot::{self, Change, Image},
    store,
};
use crate::{context, gate};
use regex_lite::Regex;
use serde_json::Value;
use waja_core::{App, config::Settings, kernel};
use waja_util::{Error, Result, hash::sha256_hex, workcopy::Edit};

/// The most bytes of a file that a tool writes.
pub const FILE_LIMIT: usize = 1024 * 1024;
#[derive(Default)]
pub(super) struct Seen(pub RefCell<HashMap<PathBuf, String>>);

fn invalid() -> Error {
    Error::Runtime("Expected a regular, unprotected file inside the workspace".into())
}

fn protected(name: &str) -> bool {
    name.starts_with('.')
        || name.eq_ignore_ascii_case("credentials")
        || name.chars().any(char::is_control)
        || gate::protected(name)
}

/// The file that a tool may work on: one of the workspace, or one that the gate lets it through to. For
/// the latter a link counts as the place it leads to.
pub(super) fn resolve(app: &App, name: &Path) -> Result<PathBuf> {
    let inside = inside(app, name);
    if inside.is_ok() {
        return inside;
    }
    let Some(path) = place(app, name).filter(|path| gate::lets(app, path)) else {
        return inside;
    };
    match path.symlink_metadata() {
        Ok(m) if !m.is_dir() && (!m.is_file() || m.nlink() != 1) => Err(Error::Runtime(
            "Expected a regular file without other hard links".into(),
        )),
        Ok(_) => Ok(path),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(path),
        Err(e) => Err(e.into()),
    }
}

/// The whole path of a name, `~` being the home of the user.
fn whole(app: &App, name: &Path) -> PathBuf {
    match (name.strip_prefix("~"), app.env("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => app.cwd().join(name),
    }
}

/// Where a name leads once `~` and the links are followed.
fn place(app: &App, name: &Path) -> Option<PathBuf> {
    gate::real(&whole(app, name)).filter(|path| !path.components().any(|part| part == Component::ParentDir))
}

/// The files that a call is about, as it names them.
fn names(app: &App, tool: &str, args: &Settings) -> Vec<PathBuf> {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    match tool {
        "read" | "write" | "edit" | "glob" | "grep" => text("path").map(PathBuf::from).into_iter().collect(),
        "patch" => {
            let headers = text("patch").unwrap_or_default().lines();
            let names = headers.filter_map(|line| line.strip_prefix("*** ")?.split_once(": "));
            names.map(|(_, name)| PathBuf::from(name)).collect()
        }
        "revert" => snapshot::names(app, args),
        _ => vec![],
    }
}

/// The same by their whole paths. A search that names no folder is about that of the work.
pub(crate) fn named(app: &App, tool: &str, args: &Settings) -> Vec<PathBuf> {
    let mut names = names(app, tool, args);
    if names.is_empty() && matches!(tool, "glob" | "grep") {
        names.push(".".into());
    }
    names.iter().map(|name| whole(app, name)).collect()
}

/// Refuses a call about a file that is Waja's `own`, as the tool itself would, before anybody is asked for it.
pub(crate) fn refuse_own(app: &App, tool: &str, args: &Settings, own: impl Fn(&Path) -> bool) -> Result<()> {
    match names(app, tool, args).iter().any(|name| own(name)) {
        true => Err(invalid()),
        false => Ok(()),
    }
}

/// The files outside the workspace that a call is about, where they are really. Those of Waja's own home
/// are left out, as nobody is asked for them.
pub(crate) fn outside(app: &App, tool: &str, args: &Settings) -> Result<Vec<PathBuf>> {
    let names = names(app, tool, args);
    if names.is_empty() {
        return Ok(vec![]);
    }
    let root = app.cwd().canonicalize()?;
    let home = app.home().canonicalize().unwrap_or_else(|_| app.home().to_owned());
    let places = names.iter().filter_map(|name| place(app, name));
    Ok(places
        .filter(|path| !path.starts_with(&root) && !path.starts_with(&home))
        .collect())
}

/// A file of the workspace that is neither hidden nor protected, and that no link leads to.
fn inside(app: &App, name: &Path) -> Result<PathBuf> {
    let root = app.cwd().canonicalize()?;
    let path = if name.is_absolute() {
        name.strip_prefix(&root)
            .or_else(|_| name.strip_prefix(app.cwd()))
            .map_err(|_| invalid())?
    } else {
        name
    };
    let mut at = root;
    for part in path.components() {
        if part == Component::CurDir {
            continue;
        }
        let Component::Normal(part) = part else {
            return Err(invalid());
        };
        if protected(part.to_str().ok_or_else(invalid)?) {
            return Err(invalid());
        }
        at.push(part);
        match at.symlink_metadata() {
            Ok(m) if !m.is_dir() && (!m.is_file() || m.nlink() != 1) => return Err(invalid()),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    if own(app, &app.cwd().canonicalize()?)(&at) {
        return Err(invalid());
    }
    Ok(at)
}

/// Waja's own home, and `root` when a chat there works in the home all the same: the copy of a project
/// that a worker of a team is given lies there too, and is a workspace like any other.
pub(crate) fn home(app: &App, root: &Path) -> (PathBuf, Option<PathBuf>) {
    let home = app.home().canonicalize().unwrap_or_else(|_| app.home().to_owned());
    let copy = root.strip_prefix(home.join("worktrees"));
    let copy = copy
        .is_ok_and(|rest| !rest.as_os_str().is_empty())
        .then(|| root.to_owned());
    (home, copy)
}

/// Whether a path is one of Waja's own home, where no file tool of a chat in `root` works.
fn own(app: &App, root: &Path) -> impl Fn(&Path) -> bool {
    let (home, copy) = home(app, root);
    move |path| path.starts_with(&home) && !copy.as_ref().is_some_and(|copy| path.starts_with(copy))
}

pub(super) fn check(text: &str) -> Result<()> {
    if text.len() > FILE_LIMIT || text.contains('\0') {
        return Err(Error::Runtime("Expected UTF-8 text up to 1 MiB".into()));
    }
    Ok(())
}

pub(super) fn load_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Ok(m) if !m.is_file() || m.nlink() != 1 || m.len() > FILE_LIMIT as u64 => return Err(invalid()),
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut data = Vec::new();
    fs::File::open(path)?
        .take(FILE_LIMIT as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > FILE_LIMIT {
        return Err(invalid());
    }
    Ok(Some(data))
}
pub(super) fn load(path: &Path) -> Result<Option<String>> {
    let Some(bytes) = load_bytes(path)? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    check(&text)?;
    Ok(Some(text))
}

fn existing(path: &Path) -> Result<String> {
    load(path)?.ok_or_else(|| Error::Lookup(format!("Missing file {}", path.display())))
}

pub(super) fn read(app: &App, args: &Settings) -> Result<ToolResult> {
    let path = resolve(app, Path::new(required(args, "path")?))?;
    if super::javascript::inside() {
        match args.get("format").and_then(Value::as_str) {
            Some("stat") => {
                let value = match path.symlink_metadata() {
                    Ok(m) => {
                        serde_json::json!({"size":m.len(),"mtimeMs":m.mtime()*1000+m.mtime_nsec()/1_000_000,"directory":m.is_dir()})
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => Value::Null,
                    Err(e) => return Err(e.into()),
                };
                return Ok(ToolResult::text(value.to_string()));
            }
            Some("bytes") => {
                let bytes = load_bytes(&path)?.ok_or_else(|| Error::Lookup("ENOENT".into()))?;
                context::visited(app, &path)?;
                app.state::<Seen>().0.borrow_mut().insert(path, sha256_hex(&bytes));
                return Ok(ToolResult::text(bytes.iter().fold(String::new(), |mut s, b| {
                    use std::fmt::Write;
                    write!(&mut s, "{b:02x}").unwrap();
                    s
                })));
            }
            _ => {}
        }
    }
    let text = existing(&path)?;
    let script = super::EXECUTE_STEP
        .try_with(|s| s["name"] == "javascript")
        .unwrap_or(false);
    let format = args.get("format").and_then(Value::as_str);
    // a script works with the text, where numbers and a head would be taken for a part of it
    let bare = script && format == Some("text");
    let whole = match format {
        Some("text") if bare => !args.contains_key("offset") && !args.contains_key("limit"),
        None | Some("text") => false,
        Some("raw") if script => true,
        Some("json") if !args.contains_key("offset") && !args.contains_key("limit") => {
            serde_json::from_str::<Value>(&text)?;
            true
        }
        _ => return Err(Error::Runtime("Use format json only for a whole JSON file.".into())),
    };
    let start = args
        .get("offset")
        .and_then(|v| v.as_u64())
        .unwrap_or(1)
        .saturating_sub(1) as usize;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(2000)
        .clamp(1, 10000) as usize;
    let total = text.lines().count();
    if start >= total && start != 0 {
        return Err(Error::Runtime(format!("File has {total} lines")));
    }
    let lines = text.lines().enumerate().skip(start).take(limit);
    let output = if bare {
        lines.map(|(_, line)| line.to_string()).collect()
    } else {
        let mut output = vec![format!("[{} lines in {}]", total, path.display())];
        output.extend(lines.map(|(i, line)| format!("{}: {line}", i + 1)));
        if start + limit < total {
            output.push(format!("[Continue at offset {}]", start + limit + 1));
        }
        output
    };
    context::visited(app, &path)?;
    app.state::<Seen>()
        .0
        .borrow_mut()
        .insert(path, sha256_hex(text.as_bytes()));
    Ok(ToolResult::text(if whole { text } else { output.join("\n") }))
}

pub(super) async fn write(app: &App, args: &Settings, edit: bool) -> Result<ToolResult> {
    let turn = app.state::<format::Turn>();
    let _turn = turn.0.lock().await;
    let path = resolve(app, Path::new(required(args, "path")?))?;
    if !edit
        && super::javascript::inside()
        && let Some(op) = args.get("operation").and_then(Value::as_str)
    {
        return bun_write(app, path, args, op);
    }
    let before = load(&path)?;
    let after = if edit {
        let old = required(args, "old_text")?;
        let new = required(args, "new_text")?;
        let all = args.get("replace_all").and_then(|v| v.as_bool()).unwrap_or(false);
        let Some(text) = &before else {
            return Err(invalid());
        };
        if old.is_empty() || !text.contains(old) || !all && text.matches(old).count() != 1 {
            return Err(Error::Runtime(
                "Expected a unique nonempty match. Read the file or specify replace_all.".into(),
            ));
        }
        let count = if all { text.matches(old).count() } else { 1 };
        if new.len().saturating_mul(count) > FILE_LIMIT {
            return Err(invalid());
        }
        text.replacen(old, new, count)
    } else {
        if let Some(text) = &before
            && app.state::<Seen>().0.borrow().get(&path) != Some(&sha256_hex(text.as_bytes()))
        {
            return Err(unread(&path));
        }
        required(args, "content")?.to_owned()
    };
    apply(
        app,
        vec![Change {
            path,
            before,
            after: Some(after),
        }],
    )
    .await
}

/// Writes the texts as the formatters leave them. A change that a formatter takes back is none.
async fn apply(app: &App, changes: Vec<Change>) -> Result<ToolResult> {
    let mut kept = Vec::new();
    let mut told = Vec::new();
    for mut change in changes {
        if let Some(text) = change.after.take_if(|text| change.before.as_ref() != Some(text)) {
            check(&text)?;
            let (text, notes) = format::shape(app, &change.path, text).await?;
            told.extend(notes);
            if change.before.as_ref() == Some(&text) {
                continue;
            }
            change.after = Some(text);
        }
        kept.push(change);
    }
    if kept.is_empty() && !told.is_empty() {
        told.push("Unchanged: formatted, the text is what the file already holds".into());
        return Ok(ToolResult::text(told.join("\n")));
    }
    // What the agent wrote whole, or changed in a text that it had read, it knows as it is now. An edit of a
    // text that it never read shows it only a part.
    let known: Vec<(PathBuf, String)> = {
        let seen = app.state::<Seen>();
        let seen = seen.0.borrow();
        let hash = |text: &String| sha256_hex(text.as_bytes());
        let knew = |change: &Change| {
            let before = change.before.as_ref().map(hash);
            before.is_none_or(|before| seen.get(&change.path) == Some(&before))
        };
        let changed = kept.iter().filter(|change| knew(change));
        changed
            .filter_map(|change| Some((change.path.clone(), hash(change.after.as_ref()?))))
            .collect()
    };
    let mut result = snapshot::apply(app, kept)?;
    app.state::<Seen>().0.borrow_mut().extend(known);
    if !told.is_empty() {
        result.text = format!("{}\n{}", told.join("\n"), result.text);
    }
    Ok(result)
}

/// Says which file it is and what to do now: a model that is told neither sends the same call again.
fn unread(path: &Path) -> Error {
    Error::Runtime(format!(
        "Read the current file before overwriting it. {} is there and was not read as it is now. Nothing was written. Call read with this path, then write again",
        path.display()
    ))
}

fn bun_write(app: &App, path: PathBuf, args: &Settings, op: &str) -> Result<ToolResult> {
    let before = snapshot::current(&path)?;
    if let Some(old) = &before
        && app.state::<Seen>().0.borrow().get(&path) != Some(&sha256_hex(old.bytes()))
    {
        return Err(unread(&path));
    }
    let after = match op {
        "delete" => None,
        "put" | "append" => {
            if args.get("createPath") == Some(&Value::Bool(false)) && !path.parent().is_some_and(Path::is_dir) {
                return Err(invalid());
            }
            let content = required(args, "content")?;
            let mut bytes = if op == "append" {
                before.as_ref().map_or_else(Vec::new, |image| image.bytes().to_vec())
            } else {
                vec![]
            };
            if args.get("encoding").is_some_and(|e| e == "hex") {
                if content.len() % 2 != 0 || !content.is_ascii() {
                    return Err(invalid());
                }
                for pair in content.as_bytes().as_chunks::<2>().0 {
                    bytes.push(
                        u8::from_str_radix(std::str::from_utf8(pair).map_err(|_| invalid())?, 16)
                            .map_err(|_| invalid())?,
                    );
                }
            } else {
                bytes.extend(content.as_bytes());
            }
            if bytes.len() > FILE_LIMIT {
                return Err(invalid());
            }
            Some(snapshot::Image::from_bytes(bytes))
        }
        _ => return Err(invalid()),
    };
    if before == after && after.is_some() {
        return Ok(ToolResult::text("Unchanged"));
    }
    let hash = after.as_ref().map(|i| sha256_hex(i.bytes()));
    let result = snapshot::apply_images(
        app,
        vec![Change {
            path: path.clone(),
            before,
            after,
        }],
    )?;
    if let Some(hash) = hash {
        app.state::<Seen>().0.borrow_mut().insert(path, hash);
    }
    Ok(result)
}

fn glob(pattern: &str, bun: bool) -> Result<Regex> {
    let mut braces = 0;
    let mut re = String::from("^");
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.next_if_eq(&'*').is_some() => {
                re.push_str(if chars.next_if_eq(&'/').is_some() {
                    "(.*/)?"
                } else {
                    ".*"
                });
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            '{' if bun => {
                braces += 1;
                re.push_str("(?:");
            }
            ',' if braces > 0 => re.push('|'),
            '}' if braces > 0 => {
                braces -= 1;
                re.push(')');
            }
            '[' if bun => {
                re.push('[');
                if chars.next_if_eq(&'!').is_some() {
                    re.push('^')
                }
                for item in chars.by_ref() {
                    if matches!(item, '\\' | '[') {
                        re.push('\\')
                    }
                    re.push(item);
                    if item == ']' {
                        break;
                    }
                }
            }
            c => {
                if ".+()[]{}|^$\\".contains(c) {
                    re.push('\\');
                }
                re.push(c);
            }
        }
    }
    re.push('$');
    regex(&re)
}

fn regex(pattern: &str) -> Result<Regex> {
    if pattern.len() > 2048 {
        return Err(Error::Runtime("Pattern too long".into()));
    }
    Regex::new(pattern).map_err(|e| Error::Runtime(e.to_string()))
}

pub(super) async fn search(app: &App, args: Settings, grep: bool) -> Result<ToolResult> {
    let base = resolve(app, Path::new(args.get("path").and_then(|v| v.as_str()).unwrap_or(".")))?;
    let root = app.cwd().canonicalize()?;
    let pattern = required(&args, "pattern")?;
    let filter = if grep {
        args.get("include").and_then(|v| v.as_str()).unwrap_or("**")
    } else {
        pattern
    };
    let bun = !grep && super::javascript::inside() && args.get("bun") == Some(&Value::Bool(true));
    let absolute = bun && args.get("absolute") == Some(&Value::Bool(true));
    let all = bun && args.get("onlyFiles") == Some(&Value::Bool(false));
    let dot = bun && args.get("dot") == Some(&Value::Bool(true));
    let paths = glob(filter, bun)?;
    let query = if grep { Some(regex(pattern)?) } else { None };
    let cancel = kernel::cancel(app);
    let own = own(app, &root);
    let kept = gate::Hidden::of(app, &base);
    let mut left_out = false;
    let mut dirs = vec![base.clone()];
    let mut output = Vec::new();
    let mut visited = 0;
    let mut bytes = 0;
    let mut size = 0;
    'walk: while let Some(dir) = dirs.pop() {
        if dir.canonicalize().as_ref().ok() != Some(&dir) {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if dir == base => return Err(e.into()),
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited % 64 == 0 {
                tokio::task::yield_now().await;
            }
            if cancel.is_cancelled() {
                return Err(Error::Interrupted { partial: None });
            }
            if visited > 20000 || bytes >= 32 * FILE_LIMIT || output.len() >= 1000 || size >= FILE_LIMIT {
                output.push("[Search limit reached. Narrow path or pattern.]".to_string());
                break 'walk;
            }
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let visible_dot = dot
                && name.starts_with('.')
                && !gate::protected(name)
                && !name.chars().any(char::is_control)
                && !matches!(name, ".ssh" | ".gnupg" | ".aws" | ".config" | ".cache" | ".env")
                && !name.starts_with(".env.")
                && entry.file_type().is_ok_and(|t| t.is_file());
            if protected(name) && !visible_dot || own(&path) {
                continue;
            }
            if kept.has(&path) {
                left_out = true;
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if !matches!(name, "target" | "node_modules") {
                    dirs.push(path.clone());
                }
                if !all {
                    continue;
                }
            }
            if (!kind.is_file() && !all)
                || !paths.is_match(if grep && !filter.contains('/') {
                    name
                } else {
                    path.strip_prefix(&base).unwrap().to_str().unwrap()
                })
            {
                continue;
            }
            let relative = if absolute {
                &path
            } else {
                // what lies outside the workspace is told with its whole path
                path.strip_prefix(if bun { &base } else { &root }).unwrap_or(&path)
            }
            .display();
            if let Some(re) = &query {
                if path.canonicalize().as_ref().ok() != Some(&path) {
                    continue;
                }
                let Ok(Some(text)) = load(&path) else {
                    continue;
                };
                bytes += text.len();
                if text.len() > 64 * 1024 {
                    tokio::task::yield_now().await;
                }
                for (i, line) in text.lines().enumerate() {
                    if re.is_match(line) {
                        let item = format!("{relative}:{}:{line}", i + 1);
                        size += item.len();
                        output.push(item);
                        if output.len() >= 1000 || size >= FILE_LIMIT {
                            output.push("[Search limit reached]".into());
                            break 'walk;
                        }
                    }
                }
            } else {
                output.push(relative.to_string());
            }
        }
    }
    output.sort();
    if bun {
        return Ok(ToolResult::text(serde_json::to_string(&output)?));
    }
    if output.is_empty() {
        output.push("No matches".into());
    }
    if left_out {
        output.push("[Files that a rule of the user keeps from being read are left out]".into());
    }
    Ok(ToolResult::text(output.join("\n")))
}

fn malformed() -> Error {
    Error::Runtime("Invalid patch or ambiguous hunk. Use exact lines and unique context.".into())
}

/// Match complete lines, preserving the original line endings and final newline.
fn update(text: &str, body: &[&str]) -> Result<String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result: Vec<_> = text.lines().collect();
    let mut from = 0;
    let mut i = 0;
    if body.is_empty() {
        return Err(malformed());
    }
    while i < body.len() {
        if !body[i].starts_with("@@") {
            return Err(malformed());
        }
        i += 1;
        let mut old = vec![];
        let mut new = vec![];
        while i < body.len() && !body[i].starts_with("@@") {
            let line = body[i];
            let value = line.get(1..).ok_or_else(malformed)?;
            match line.as_bytes()[0] {
                b' ' => {
                    old.push(value);
                    new.push(value);
                }
                b'-' => old.push(value),
                b'+' => new.push(value),
                _ => return Err(malformed()),
            }
            i += 1;
        }
        if old.is_empty() {
            return Err(malformed());
        }
        let mut hits = result[from..].windows(old.len()).enumerate().filter(|(_, w)| *w == old);
        let at = from + hits.next().ok_or_else(malformed)?.0;
        if hits.next().is_some() {
            return Err(malformed());
        }
        from = at + new.len();
        result.splice(at..at + old.len(), new);
    }
    let mut changed = result.join(newline);
    if text.ends_with('\n') && !result.is_empty() {
        changed.push_str(newline);
    }
    Ok(changed)
}

pub(super) async fn patch(app: &App, patch: &str) -> Result<ToolResult> {
    let turn = app.state::<format::Turn>();
    let _turn = turn.0.lock().await;
    check(patch)?;
    let mut lines = patch.lines();
    if lines.next() != Some("*** Begin Patch") || lines.next_back() != Some("*** End Patch") {
        return Err(malformed());
    }
    let mut lines = lines.peekable();
    let mut changes = vec![];
    while let Some(header) = lines.next() {
        let (action, name) = header.split_once(": ").ok_or_else(malformed)?;
        if name.trim().is_empty() || changes.len() >= 16 {
            return Err(malformed());
        }
        let path = resolve(app, Path::new(name))?;
        let before = load(&path)?;
        let mut body = vec![];
        while lines.peek().is_some_and(|line| !line.starts_with("*** ")) {
            body.push(lines.next().unwrap());
        }
        let after = match (action, &before) {
            ("*** Add File", None) => {
                let mut content = String::new();
                for line in body {
                    content.push_str(line.strip_prefix('+').ok_or_else(malformed)?);
                    content.push('\n');
                }
                Some(content)
            }
            ("*** Delete File", Some(_)) if body.is_empty() => None,
            ("*** Update File", Some(text)) => Some(update(text, &body)?),
            _ => return Err(malformed()),
        };
        changes.push(Change { path, before, after });
    }
    apply(app, changes).await
}

/// Writes what a worker of a team changed in its copy of the project, all of it or nothing, with a snapshot
/// to undo it by. The text is taken as the worker left it. Files that no tool may write are given back.
pub async fn land(app: &App, edits: Vec<Edit>) -> Result<(Option<ToolResult>, Vec<PathBuf>)> {
    let turn = app.state::<format::Turn>();
    let _turn = turn.0.lock().await;
    let (mut changes, mut left, mut modes) = (vec![], vec![], vec![]);
    for edit in edits {
        let Ok(path) = resolve(app, &edit.path) else {
            left.push(edit.path);
            continue;
        };
        if edit.before.is_none() && edit.after.is_some() {
            modes.push((path.clone(), edit.mode));
        }
        changes.push(Change {
            path,
            before: edit.before.map(Image::from_bytes),
            after: edit.after.map(Image::from_bytes),
        });
    }
    if changes.is_empty() {
        return Ok((None, left));
    }
    let result = snapshot::apply_images(app, changes)?;
    for (path, mode) in modes {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok((Some(result), left))
}

pub(super) async fn review(app: &App, args: Settings) -> Result<ToolResult> {
    let root = app.cwd().canonicalize()?;
    let file = args
        .get("path")
        .and_then(Value::as_str)
        .map(|p| inside(app, Path::new(p)))
        .transpose()?;
    let path = file
        .as_ref()
        .and_then(|p| p.strip_prefix(&root).ok())
        .and_then(|p| p.to_str());
    let diff = waja_util::worktree::review(
        &root,
        &app.started_env(),
        path,
        args.get("staged") == Some(&Value::Bool(true)),
    )
    .await?;
    if path.is_none() {
        let kept = gate::Hidden::of(app, &root);
        return Ok(ToolResult::text(
            diff.lines()
                .filter(|p| inside(app, Path::new(p)).is_ok_and(|path| !kept.has(&path)))
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    check(&diff)?;
    if store::sensitive(&diff) {
        return Err(invalid());
    }
    Ok(ToolResult::text(diff))
}
