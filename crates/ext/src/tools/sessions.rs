//! Bounded, project-local search. No model instructions, tool data or file attachments.
use super::{ToolResult, required, store};
use crate::{chat, gate};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};
use waja_core::{App, config::Settings, kernel};
use waja_util::{Error, Result};

const MIB: u64 = 1024 * 1024;

fn regular(path: &Path, max: u64) -> Option<fs::Metadata> {
    let meta = path.symlink_metadata().ok()?;
    (meta.is_file() && meta.nlink() == 1 && meta.len() <= max).then_some(meta)
}

fn log(app: &App, root: &Path, id: &str) -> Option<(SystemTime, PathBuf, u64)> {
    if !chat::is_id(id) || chat::open_id(app).as_deref() == Some(id) || app.home().join("chats").is_symlink() {
        return None;
    }
    let dir = chat::folder(app, id).ok()?;
    if dir.is_symlink() {
        return None;
    }
    regular(&dir.join("meta.json"), MIB)?;
    let meta = chat::stored(app, id).ok()?;
    if meta.contains_key("parent_chat") || Path::new(meta.get("cwd")?.as_str()?).canonicalize().ok()? != root {
        return None;
    }
    let path = dir.join("messages.jsonl");
    let stat = regular(&path, 8 * MIB)?;
    Some((stat.modified().ok()?, path, stat.len()))
}

/// The same for a model that asks for it. What was said in a room is told by the room alone, and only as far as
/// its agents may know it.
fn told(app: &App, root: &Path, id: &str) -> Option<(SystemTime, PathBuf, u64)> {
    let found = log(app, root, id)?;
    let meta = chat::stored(app, id).ok()?;
    chat::in_room(&meta).is_none().then_some(found)
}

fn history(path: &Path, bytes: u64) -> Option<String> {
    regular(path, bytes)?;
    let mut body = String::new();
    fs::File::open(path)
        .ok()?
        .take(bytes + 1)
        .read_to_string(&mut body)
        .ok()?;
    // A chat can move between projects. Exclude mixed transcripts, even when
    // the user later returns to the original directory.
    if body.len() as u64 != bytes
        || body.contains("The <cwd> section")
        || body.contains("Working directory changed to ")
    {
        return None;
    }
    Some(body)
}

fn visible(line: &str) -> Option<(String, String)> {
    let row: Value = serde_json::from_str(line).ok()?;
    let role = row["role"].as_str()?;
    if !matches!(role, "user" | "assistant") || row["tool_calls"].as_array().is_some_and(|c| !c.is_empty()) {
        return None;
    }
    let content = &row["content"];
    let text = content.as_str().or_else(|| content[0]["text"].as_str())?;
    let lower = text.to_lowercase();
    if text.trim().is_empty()
        || text.starts_with("[system]")
        || text.starts_with("The user ran ")
        || text.starts_with("The <")
        || store::sensitive(text)
        || gate::secret(text)
        || [
            "password",
            "bearer ",
            "api_key",
            "api-key",
            "private key",
            "token=",
            "sk-",
            "ghp_",
        ]
        .iter()
        .any(|m| lower.contains(m))
    {
        return None;
    }
    Some((role.to_owned(), text.to_owned()))
}

pub(super) async fn search(app: &App, args: Settings) -> Result<ToolResult> {
    let query = required(&args, "query")?.trim().to_lowercase();
    if query.is_empty() || query.len() > 512 {
        return Err(Error::Runtime("Use a specific query up to 512 bytes".into()));
    }
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8).clamp(1, 20) as usize;
    let root = app.cwd().canonicalize()?;
    let mut files = Vec::new();
    let cancel = kernel::cancel(app);
    for (i, id) in chat::folders(app).into_iter().enumerate() {
        if i % 32 == 0 {
            tokio::task::yield_now().await;
        }
        if cancel.is_cancelled() {
            return Err(Error::Interrupted { partial: None });
        }
        if let Some((time, path, size)) = told(app, &root, &id) {
            files.push((time, id, path, size));
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    let mut results = Vec::new();
    let mut budget = 64 * MIB;
    let mut more = false;
    'logs: for (i, (_, id, path, size)) in files.into_iter().enumerate() {
        if i >= 256 || size > budget {
            more = true;
            break;
        }
        budget -= size;
        let Some(body) = history(&path, size) else { continue };
        for (index, line) in body.lines().enumerate() {
            if index % 64 == 0 {
                tokio::task::yield_now().await;
            }
            if cancel.is_cancelled() {
                return Err(Error::Interrupted { partial: None });
            }
            let Some((role, text)) = visible(line) else { continue };
            let lower = text.to_lowercase();
            let Some(pos) = lower.find(&query) else { continue };
            if results.len() >= limit {
                more = true;
                break 'logs;
            }
            let offset = lower[..pos].chars().count().saturating_sub(80);
            let excerpt: String = text.chars().skip(offset).take(320).collect();
            results.push(json!({"chat_id":id,"message":index+1,"role":role,"offset":offset,"excerpt":excerpt}));
        }
    }
    Ok(ToolResult::text(
        json!({"matches":results,"truncated":more}).to_string(),
    ))
}

pub(super) fn read(app: &App, args: &Settings) -> Result<ToolResult> {
    let id = required(args, "chat_id")?;
    let number = args.get("message").and_then(Value::as_u64).unwrap_or(0) as usize;
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let missing = || Error::Lookup("No readable message in this project".into());
    let (_, path, bytes) = told(app, &app.cwd().canonicalize()?, id).ok_or_else(missing)?;
    let body = history(&path, bytes).ok_or_else(missing)?;
    let (role, text) = body
        .lines()
        .nth(number.checked_sub(1).ok_or_else(missing)?)
        .and_then(visible)
        .ok_or_else(missing)?;
    let excerpt: String = text.chars().skip(offset).take(4000).collect();
    Ok(ToolResult::text(json!({"chat_id":id,"message":number,"role":role,"offset":offset,"total_chars":text.chars().count(),"text":excerpt}).to_string()))
}

/// The maintenance pass looks only at human text, with source coordinates.
pub(super) fn candidates(app: &App) -> Result<Vec<Value>> {
    let root = app.cwd().canonicalize()?;
    let mut logs = chat::folders(app)
        .into_iter()
        .filter_map(|id| log(app, &root, &id).map(|(t, path, n)| (t, path, n, id)))
        .collect::<Vec<_>>();
    logs.sort_unstable_by(|a, b| b.cmp(a));
    let mut out = Vec::new();
    let mut budget = 16 * MIB;
    for (_, path, size, id) in logs.into_iter().take(32) {
        if size > budget {
            break;
        }
        budget -= size;
        let Some(body) = history(&path, size) else { continue };
        let mut recent = std::collections::VecDeque::new();
        for (i, line) in body.lines().enumerate() {
            let Some((role, text)) = visible(line) else { continue };
            if role != "user"
                || text.starts_with('[')
                || text.starts_with('/')
                || text.len() > 512
                || text.contains('\n')
            {
                continue;
            }
            recent.push_front(json!({"chat_id":id,"message":i+1,"text":text}));
            recent.truncate(16);
        }
        out.extend(recent);
        if out.len() >= 48 {
            break;
        }
    }
    out.truncate(48);
    Ok(out)
}
