//! One before-image per operation. Check every after-image before undoing any.
use super::{ToolResult, files, store};
use crate::chat;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use waja_core::{App, commands, config::Settings, hooks::Setup, kernel, ui};
use waja_util::{Error, Result, fs::write_atomic, hash::sha256_hex, id::random_hex};

pub(super) struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    before: Option<String>,
    digest: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    root: PathBuf,
    files: Vec<Entry>,
}

pub(super) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 0, |app, _| {
        app.state::<files::Seen>().0.borrow_mut().clear();
        Ok(())
    });
    commands::register(
        setup,
        commands::Command {
            name: "revert",
            aliases: &[],
            options: &[],
            description: "List snapshots or undo a file change with revert <id>",
            run: |app, args| {
                Box::pin(async move {
                    let result = revert(app, (!args.is_empty()).then_some(args.as_str()))?;
                    ui::write(app, &result.text)
                })
            },
        },
    );
}

fn digest(value: &Option<String>) -> Option<String> {
    value.as_ref().map(|s| sha256_hex(s.as_bytes()))
}

fn conflict(path: &Path) -> Error {
    Error::Runtime(format!(
        "{} has changed. Refusing to overwrite a later edit.",
        path.display()
    ))
}

fn replace(app: &App, path: &Path, before: &Option<String>, after: &Option<String>) -> Result<()> {
    if files::resolve(app, path)? != path || files::load(path)? != *before {
        return Err(conflict(path));
    }
    match after {
        Some(text) => write_atomic(path, text.as_bytes()),
        None => Ok(fs::remove_file(path)?),
    }
}

pub(super) fn apply(app: &App, changes: Vec<Change>) -> Result<ToolResult> {
    let root = app.cwd().canonicalize()?;
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    if changes.is_empty() {
        return Err(Error::Runtime("No file changes".into()));
    }
    for change in &changes {
        if change.before == change.after || !seen.insert(&change.path) {
            return Err(Error::Runtime("Empty change or duplicate file".into()));
        }
        if let Some(text) = &change.after {
            files::check(text)?;
        }
        if files::resolve(app, &change.path)? != change.path || files::load(&change.path)? != change.before {
            return Err(conflict(&change.path));
        }
        files.push(Entry {
            path: change.path.strip_prefix(&root).unwrap().to_path_buf(),
            before: change.before.clone(),
            digest: digest(&change.after),
        });
    }
    if kernel::cancel(app).is_cancelled() {
        return Err(Error::Interrupted { partial: None });
    }
    let id = random_hex(12);
    let path = store::artifact(app, "snapshots", &id)?;
    let snapshot = Snapshot { root, files };
    write_atomic(&path, &serde_json::to_vec(&snapshot)?)?;
    for (i, change) in changes.iter().enumerate() {
        if let Err(e) = replace(app, &change.path, &change.before, &change.after) {
            let mut failed = false;
            for prior in changes[..i].iter().rev() {
                failed |= replace(app, &prior.path, &prior.after, &prior.before).is_err();
            }
            if failed {
                return Err(Error::Runtime(format!("{e}. Partial rollback, inspect snapshot {id}.")));
            }
            let _ = fs::remove_file(path);
            return Err(e);
        }
    }
    let state = app.state::<files::Seen>();
    let mut reads = state.0.borrow_mut();
    for change in &changes {
        reads.remove(&change.path);
    }
    let names = snapshot
        .files
        .iter()
        .map(|f| f.path.to_string_lossy())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(ToolResult::text(format!("Updated {names}\nSnapshot {id}")))
}

fn load(app: &App, id: &str, root: &Path) -> Result<Snapshot> {
    let snapshot: Snapshot = serde_json::from_slice(&fs::read(store::artifact(app, "snapshots", id)?)?)?;
    if snapshot.root != root {
        return Err(Error::Runtime("Snapshot belongs to a different workspace".into()));
    }
    Ok(snapshot)
}

/// Show the consequences of this ID on the approval card without disclosing file contents.
/// Only the original ID is passed to the tool. Execution still checks every after-image.
pub(crate) fn describe_revert(app: &App, args: &mut Settings) -> Result<()> {
    let id = super::required(args, "id")?;
    let snapshot = load(app, id, &app.cwd().canonicalize()?)?;
    for (label, remove) in [("restore", false), ("remove", true)] {
        let paths: Vec<_> = snapshot
            .files
            .iter()
            .filter(|f| f.before.is_none() == remove)
            .map(|f| &f.path)
            .collect();
        if !paths.is_empty() {
            args.insert(label.to_owned(), serde_json::to_value(paths)?);
        }
    }
    Ok(())
}

pub(super) fn revert(app: &App, id: Option<&str>) -> Result<ToolResult> {
    let root = app.cwd().canonicalize()?;
    let Some(id) = id else {
        let mut entries = Vec::new();
        for entry in fs::read_dir(store::directory(app, "snapshots")?)?.flatten() {
            if entry.file_type()?.is_file() {
                entries.push((entry.metadata()?.modified()?, entry.path()));
            }
        }
        entries.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        let mut list = Vec::new();
        for (_, path) in entries.into_iter().take(32) {
            let snapshot: Snapshot = serde_json::from_slice(&fs::read(&path)?)?;
            if snapshot.root == root {
                let names = snapshot
                    .files
                    .iter()
                    .map(|f| f.path.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(", ");
                list.push(format!("{} {names}", path.file_name().unwrap().to_string_lossy()));
            }
        }
        if list.is_empty() {
            list.push("No snapshots in this chat".into());
        }
        return Ok(ToolResult::text(list.join("\n")));
    };
    let snapshot = load(app, id, &root)?;
    let mut changes = Vec::new();
    for entry in snapshot.files {
        let path = files::resolve(app, &entry.path)?;
        let before = files::load(&path)?;
        if digest(&before) != entry.digest {
            return Err(conflict(&path));
        }
        changes.push(Change {
            path,
            before,
            after: entry.before,
        });
    }
    apply(app, changes)
}
