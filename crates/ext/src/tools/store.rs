//! Chat-scoped artifacts. Unsaved sessions leave no persistent output history.
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use regex_lite::Regex;

use super::{LIMIT, ToolResult, required};
use crate::chat;
use waja_core::{App, config::Settings, hooks::Setup};
use waja_util::{
    Error, Result, TempDir,
    fs::{create_private_dir, write_atomic},
    id::random_hex,
};

#[derive(Default)]
struct Scratch(RefCell<Option<TempDir>>);

pub(super) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 0, |app, _| {
        app.state::<Scratch>().0.borrow_mut().take();
        Ok(())
    });
}

pub(crate) fn private(path: &Path) -> Result<()> {
    match create_private_dir(path) {
        Ok(()) => Ok(()),
        Err(_) if path.is_dir() && !path.is_symlink() => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn directory(app: &App, kind: &str) -> Result<PathBuf> {
    let base = if chat::saved(app) {
        let folder = chat::folder(app, "")?;
        if app.home().join("chats").is_symlink() || folder.is_symlink() || !folder.is_dir() {
            return Err(Error::Runtime("Invalid chat folder".into()));
        }
        folder
    } else {
        let state = app.state::<Scratch>();
        let mut temp = state.0.borrow_mut();
        if temp.is_none() {
            *temp = Some(TempDir::new("waja-tools")?);
        }
        temp.as_ref().unwrap().path().to_owned()
    };
    let dir = base.join(kind);
    private(&dir)?;
    Ok(dir)
}

pub(super) fn artifact(app: &App, kind: &str, id: &str) -> Result<PathBuf> {
    if id.len() != 24 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Runtime("Invalid artifact id".into()));
    }
    let path = directory(app, kind)?.join(id);
    if path.is_symlink() {
        return Err(Error::Runtime("Invalid artifact path".into()));
    }
    Ok(path)
}

const MAX_BYTES: usize = 4 * 1024 * 1024;
const WEEK: Duration = Duration::from_secs(7 * 86400);

fn save(app: &App, text: &str) -> Result<String> {
    let id = random_hex(12);
    let path = artifact(app, "outputs", &id)?;
    let mut history = Vec::new();
    for entry in fs::read_dir(path.parent().unwrap())?.flatten() {
        if entry.file_type()?.is_file() {
            history.push((entry.metadata()?.modified()?, entry.path()));
        }
    }
    history.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
    for (index, (time, path)) in history.into_iter().enumerate() {
        if index >= 31 || time.elapsed().is_ok_and(|age| age > WEEK) {
            let _ = fs::remove_file(path);
        }
    }
    write_atomic(&path, text.as_bytes())?;
    Ok(id)
}

pub(crate) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "authorization: bearer ",
        "-----begin private key-----",
        "-----begin rsa private key-----",
        "-----begin openssh private key-----",
        "aws_secret_access_key=",
        "api_key=sk-",
        "github_pat_",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || holds_key(text)
}

/// Whether a text holds a key itself, and not only words about one. A form that is known counts when what follows
/// it has the length of a real one.
pub(crate) fn holds_key(text: &str) -> bool {
    // looked for first, as most texts have none of them
    const SIGNS: [&str; 13] = [
        "sk-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "AKIA",
        "AIza",
        "xox",
        "PRIVATE KEY",
        "earer",
        "EARER",
    ];
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?:^|[^A-Za-z0-9])(?:sk-[A-Za-z0-9_-]{32,}|gh[oprsu]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{60,}",
            r"|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35}|xox[a-z]-[0-9A-Za-z-]{24,})",
            r"|-----BEGIN [A-Z ]*PRIVATE KEY-----(?:\\n|\s)*[A-Za-z0-9+/]{40}",
            r#"|(?i:authorization["']?\s*[:=]\s*["']?bearer)\s+[A-Za-z0-9._~+/-]{20,}"#,
            r#"|(?i:aws_secret_access_key)["']?\s*[:=]\s*["']?[A-Za-z0-9/+]{40}"#,
        ))
        .expect("a valid pattern")
    });
    let lower = || text.to_ascii_lowercase().contains("aws_secret_access_key");
    if !SIGNS.iter().any(|sign| text.contains(sign)) && !lower() {
        return false;
    }
    // what stands in for a key in a guide says so, or has hardly a digit
    let stands_in = |found: &str| {
        let loose = found.contains("sk-") || found.to_ascii_lowercase().contains("bearer");
        let digits = found.bytes().filter(u8::is_ascii_digit).count();
        let filled = ["EXAMPLE", "xxxxxxxx", "XXXXXXXX"]
            .iter()
            .any(|fill| found.contains(fill));
        filled || loose && digits < 3
    };
    KEY.find_iter(text).any(|found| !stands_in(found.as_str()))
}

pub(super) fn fits(text: &str) -> bool {
    text.len() <= 50 * 1024 && text.chars().count() <= LIMIT && text.lines().count() <= 2000
}

pub(crate) fn display(app: &App, text: String) -> String {
    display_with_preview(app, text, None)
}

/// Save the original even when the tool offers a compact view of its data.
pub(super) fn display_with_preview(app: &App, text: String, preview: Option<&str>) -> String {
    if fits(&text) {
        return text;
    }
    // Avoid creating a second, recoverable copy of common credential dumps.
    // This is a precaution, not a general secret detector.
    if sensitive(&text) {
        return "[Long output withheld because it may contain credentials. Request a narrower result.]".into();
    }
    let trimmed = text.len() > MAX_BYTES;
    let text = if trimmed {
        format!(
            "{}\n[Capture limit reached, middle omitted]\n{}",
            &text[..text.floor_char_boundary(MAX_BYTES / 2)],
            &text[text.ceil_char_boundary(text.len() - MAX_BYTES / 2)..]
        )
    } else {
        text
    };
    let note = match save(app, &text) {
        Ok(id) => format!(
            "read_output id={id} ({} chars{})",
            text.chars().count(),
            if trimmed { ", capture limited" } else { "" }
        ),
        Err(_) => "could not save output".to_string(),
    };
    // Put the handle first so further clipping by Goal or compaction preserves it.
    let header = format!("[{note}]\n");
    if let Some(preview) = preview {
        let view = format!("{header}{preview}");
        if fits(&view) {
            return view;
        }
    }
    let marker = "\n[... output shortened ...]\n";
    let half = (LIMIT - header.len() - marker.len()) / 2;
    let edge = |s: &str| {
        s.char_indices()
            .take(half)
            .take_while(|(i, _)| *i < 25 * 1024)
            .map(|(i, c)| i + c.len_utf8())
            .last()
            .unwrap_or(0)
    };
    let left = edge(&text).min(text.match_indices('\n').nth(999).map_or(text.len(), |(i, _)| i));
    let right = text
        .char_indices()
        .rev()
        .take(half)
        .take_while(|(i, _)| text.len() - i <= 25 * 1024)
        .map(|(i, _)| i)
        .last()
        .unwrap_or(text.len())
        .max(text.rmatch_indices('\n').nth(999).map_or(0, |(i, _)| i + 1));
    format!("{header}{}{marker}{}", &text[..left], &text[right..])
}

pub(super) fn read(app: &App, args: &Settings) -> Result<ToolResult> {
    let id = required(args, "id")?;
    let path = artifact(app, "outputs", id)?;
    if !path.is_file() || path.metadata()?.modified()?.elapsed().is_ok_and(|age| age > WEEK) {
        return Err(Error::Lookup("No such output in this chat or expired".into()));
    }
    let text = fs::read_to_string(path)?;
    let mut offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(8000)
        .clamp(1, 12000) as usize;
    let mut start = text.char_indices().nth(offset).map_or(text.len(), |(i, _)| i);
    if let Some(query) = args.get("query").and_then(|v| v.as_str()) {
        let Some(pos) = text[start..].find(query) else {
            return Ok(ToolResult::text("No match"));
        };
        start += pos;
        offset = text[..start].chars().count();
    }
    let body: String = text[start..]
        .chars()
        .take(limit)
        .scan(0, |lines, c| {
            if c == '\n' {
                *lines += 1;
            }
            (*lines <= 1900).then_some(c)
        })
        .collect();
    let next = offset + body.chars().count();
    Ok(ToolResult::text(format!(
        "[{id} chars {offset}..{next} of {}]\n{body}",
        text.chars().count()
    )))
}
