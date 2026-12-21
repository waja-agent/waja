//! One before-image per operation. Check every after-image before undoing any.
use super::{ToolResult, files, store};
use crate::chat;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use waja_core::{App, commands, config::Settings, hooks::Setup, kernel, ui};
use waja_util::{Error, Result, fs::write_atomic, hash::sha256_hex, id::random_hex};

tokio::task_local! {
    /// One ID across all model steps, parallel tools and execute children.
    pub(crate) static FILE_TURN: String;
}

pub(super) struct Change<T = String> {
    pub path: PathBuf,
    pub before: Option<T>,
    pub after: Option<T>,
}

// Keep the existing JSON representation for every text snapshot.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Image {
    Text(String),
    Binary(Vec<u8>),
}
impl Image {
    pub fn from_bytes(data: Vec<u8>) -> Self {
        match String::from_utf8(data) {
            Ok(text) if !text.contains('\0') => Self::Text(text),
            Ok(text) => Self::Binary(text.into_bytes()),
            Err(e) => Self::Binary(e.into_bytes()),
        }
    }
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(t) => t.as_bytes(),
            Self::Binary(b) => b,
        }
    }
    fn preview(&self) -> &str {
        match self {
            Self::Text(t) => t,
            Self::Binary(_) => "[binary data]\n",
        }
    }
}
pub(super) fn current(path: &Path) -> Result<Option<Image>> {
    Ok(files::load_bytes(path)?.map(Image::from_bytes))
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    before: Option<Image>,
    digest: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    root: PathBuf,
    files: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn: Option<String>,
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
            description: "List snapshots or restore files with revert [preview] [turn] <id>",
            run: |app, args| {
                Box::pin(async move {
                    let mut fields = Settings::new();
                    let mut words = args.split_whitespace().peekable();
                    if words.peek() == Some(&"preview") {
                        words.next();
                        fields.insert("preview".into(), true.into());
                    }
                    let key = if words.peek() == Some(&"turn") {
                        words.next();
                        "turn_id"
                    } else {
                        "id"
                    };
                    if let Some(id) = words.next() {
                        fields.insert(key.into(), id.into());
                    } else if key == "turn_id" || !fields.is_empty() {
                        return Err(invalid());
                    }
                    if words.next().is_some() {
                        return Err(invalid());
                    }
                    let result = revert(app, &fields)?;
                    ui::write(app, &result.text)
                })
            },
        },
    );
}

fn digest(value: &Option<Image>) -> Option<String> {
    value.as_ref().map(|s| sha256_hex(s.bytes()))
}

fn conflict(path: &Path) -> Error {
    Error::Runtime(format!(
        "{} has changed. Refusing to overwrite a later edit.",
        path.display()
    ))
}

fn replace(app: &App, path: &Path, before: &Option<Image>, after: &Option<Image>) -> Result<()> {
    if files::resolve(app, path)? != path || current(path)? != *before {
        return Err(conflict(path));
    }
    match after {
        Some(text) => write_atomic(path, text.bytes()),
        None => Ok(fs::remove_file(path)?),
    }
}

pub(super) fn apply(app: &App, changes: Vec<Change>) -> Result<ToolResult> {
    apply_images(
        app,
        changes
            .into_iter()
            .map(|c| Change {
                path: c.path,
                before: c.before.map(Image::Text),
                after: c.after.map(Image::Text),
            })
            .collect(),
    )
}
pub(super) fn apply_images(app: &App, changes: Vec<Change<Image>>) -> Result<ToolResult> {
    commit(app, changes, FILE_TURN.try_with(Clone::clone).ok())
}

// Restores have their own undo snapshot and never join the turn being undone.
fn commit(app: &App, changes: Vec<Change<Image>>, turn: Option<String>) -> Result<ToolResult> {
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
        if let Some(image) = &change.after {
            if image.bytes().len() > files::FILE_LIMIT {
                return Err(invalid());
            }
            if let Image::Text(text) = image {
                files::check(text)?;
            }
        }
        if files::resolve(app, &change.path)? != change.path || current(&change.path)? != change.before {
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
    let snapshot = Snapshot { root, files, turn };
    write_atomic(&path, &serde_json::to_vec(&snapshot)?)?;
    let index = if let Some(turn) = &snapshot.turn {
        let index = store::artifact(app, "turns", turn)?;
        let old = if index.exists() {
            fs::read(&index)?
        } else {
            b"[]".to_vec()
        };
        let mut ids: Vec<String> = serde_json::from_slice(&old)?;
        ids.push(id.clone());
        if let Err(e) = write_atomic(&index, &serde_json::to_vec(&ids)?) {
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        Some((index, old))
    } else {
        None
    };
    super::javascript::receipt::file(app, &id)?;
    for (i, change) in changes.iter().enumerate() {
        if let Err(e) = replace(app, &change.path, &change.before, &change.after) {
            let mut failed = false;
            for prior in changes[..i].iter().rev() {
                failed |= replace(app, &prior.path, &prior.after, &prior.before).is_err();
            }
            if failed {
                return Err(Error::Runtime(format!("{e}. Partial rollback, inspect snapshot {id}.")));
            }
            if let Some((index, old)) = &index {
                write_atomic(index, old)?;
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
    Ok(ToolResult::text(summary(snapshot, &id)))
}

pub(super) fn confirmed(app: &App, id: &str) -> Result<String> {
    let root = app.cwd().canonicalize()?;
    let snapshot = load(app, id, &root)?;
    if snapshot.turn != FILE_TURN.try_with(Clone::clone).ok() {
        return Err(invalid());
    }
    for entry in &snapshot.files {
        let path = root.join(&entry.path);
        if files::resolve(app, &path)? != path || digest(&current(&path)?) != entry.digest {
            return Err(conflict(&path));
        }
    }
    Ok(summary(snapshot, id))
}
fn summary(snapshot: Snapshot, id: &str) -> String {
    let names = snapshot
        .files
        .iter()
        .map(|f| f.path.to_string_lossy())
        .collect::<Vec<_>>()
        .join(", ");
    let turn = snapshot.turn.map(|t| format!("Turn {t}\n")).unwrap_or_default();
    format!("Updated {names}\n{turn}Snapshot {id}")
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
    let snapshot = target(app, args, &app.cwd().canonicalize()?)?;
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

fn invalid() -> Error {
    Error::Runtime("Specify one snapshot id or turn_id. Use preview=true to inspect it.".into())
}

fn target(app: &App, args: &Settings, root: &Path) -> Result<Snapshot> {
    if !args.contains_key("turn_id") {
        return load(app, super::required(args, "id")?, root);
    }
    if args.contains_key("id") {
        return Err(invalid());
    }
    let turn = super::required(args, "turn_id")?;
    let index = store::artifact(app, "turns", turn)?;
    let ids: Vec<String> = serde_json::from_slice(&fs::read(index)?)?;
    let mut files = BTreeMap::<PathBuf, Entry>::new();
    // Fold in execution order. The previous after-image must be the next
    // before-image, including edits that touched the same file repeatedly.
    for id in ids {
        let snap = load(app, &id, root)?;
        if snap.turn.as_deref() != Some(turn) {
            return Err(invalid());
        }
        for entry in snap.files {
            if let Some(first) = files.get_mut(&entry.path) {
                if first.digest != digest(&entry.before) {
                    return Err(conflict(&entry.path));
                }
                first.digest = entry.digest;
            } else {
                files.insert(entry.path.clone(), entry);
            }
        }
    }
    let files = files.into_values().filter(|e| digest(&e.before) != e.digest).collect();
    Ok(Snapshot {
        root: root.into(),
        files,
        turn: Some(turn.into()),
    })
}

fn preview(changes: &[Change<Image>]) -> String {
    let mut diff = String::from("Preview only. Native file changes, excluding shell and chat history.\n");
    for change in changes {
        let name = change.path.display().to_string();
        let old = change
            .before
            .as_ref()
            .map_or("", Image::preview)
            .split_inclusive('\n')
            .collect::<Vec<_>>();
        let new = change
            .after
            .as_ref()
            .map_or("", Image::preview)
            .split_inclusive('\n')
            .collect::<Vec<_>>();
        let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let end = old[start..]
            .iter()
            .rev()
            .zip(new[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let a = &old[start..old.len() - end];
        let b = &new[start..new.len() - end];
        diff.push_str(&format!(
            "--- {}\n+++ {}\n@@ -{},{} +{},{} @@\n",
            if change.before.is_some() { &name } else { "/dev/null" },
            if change.after.is_some() { &name } else { "/dev/null" },
            start + usize::from(!a.is_empty()),
            a.len(),
            start + usize::from(!b.is_empty()),
            b.len()
        ));
        for (mark, lines) in [('-', a), ('+', b)] {
            for line in lines {
                diff.push(mark);
                diff.push_str(line);
                if !line.ends_with('\n') {
                    diff.push_str("\n\\ No newline at end of file\n");
                }
            }
        }
    }
    diff
}

pub(super) fn revert(app: &App, args: &Settings) -> Result<ToolResult> {
    let root = app.cwd().canonicalize()?;
    if !args.contains_key("id") && !args.contains_key("turn_id") {
        if args.contains_key("preview") {
            return Err(invalid());
        }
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
                let turn = snapshot.turn.map(|t| format!(" turn_id={t}")).unwrap_or_default();
                list.push(format!("{}{turn} {names}", path.file_name().unwrap().to_string_lossy()));
            }
        }
        if list.is_empty() {
            list.push("No snapshots in this chat".into());
        }
        return Ok(ToolResult::text(list.join("\n")));
    };
    if args.get("preview").is_some_and(|v| !v.is_boolean()) {
        return Err(invalid());
    }
    let snapshot = target(app, args, &root)?;
    if snapshot.files.is_empty() {
        return Ok(ToolResult::text("No net file changes in this turn."));
    }
    let mut changes = Vec::new();
    for entry in snapshot.files {
        let path = files::resolve(app, &entry.path)?;
        let before = current(&path)?;
        if digest(&before) != entry.digest {
            return Err(conflict(&path));
        }
        changes.push(Change {
            path,
            before,
            after: entry.before,
        });
    }
    if args.get("preview").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(ToolResult::text(preview(&changes)));
    }
    commit(app, changes, None)
}
