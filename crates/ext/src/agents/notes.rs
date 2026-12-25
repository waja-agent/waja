//! The memory of an agent: `<home>/agents/<id>/memory.json`. What the agent notes itself waits for
//! the user. Until they keep it, it is in no prompt.

use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::{App, paths};
use waja_protocol::AgentNote;
use waja_util::id::random_id;
use waja_util::{Error, Result};

use super::files::{self, Agent};
use crate::chat;
use crate::tools::ToolResult;
use crate::tools::memory::{self, MAX, Notes};

const WAITING: usize = 20;
const FULL: &str = "Memory is full. Forget a note first.";

/// A note as the user read it before they decided about it.
pub struct Read {
    pub value: String,
    pub waiting: bool,
}

#[derive(Default)]
struct Memory {
    kept: Notes,
    waiting: Notes,
}

fn unusable(id: &str, why: impl std::fmt::Display) -> Error {
    Error::Runtime(format!("memory.json of the agent {id} cannot be used: {why}"))
}

/// The file of an agent that is there. One that a later Waja wrote is an error, so it is never
/// written over.
fn load(app: &App, id: &str) -> Result<(PathBuf, Memory)> {
    let path = files::memory_file(app, id)?;
    let Some(text) = files::own(&path).map_err(|why| unusable(id, why))? else {
        return Ok((path, Memory::default()));
    };
    if text.len() > MAX {
        return Err(unusable(id, "it is larger than 8 KB"));
    }
    let value: Value = serde_json::from_slice(&text).map_err(|why| unusable(id, why))?;
    if files::newer(&value) {
        return Err(unusable(id, "it was written by a newer Waja"));
    }
    if value["v"] != 1 {
        return Err(unusable(id, "it has no version"));
    }
    let part = |name: &str| match value.get(name) {
        None => Ok(Notes::new()),
        Some(notes) => serde_json::from_value(notes.clone()).map_err(|why| unusable(id, why)),
    };
    let memory = Memory {
        kept: part("kept")?,
        waiting: part("waiting")?,
    };
    Ok((path, memory))
}

/// Reads, changes and writes the file while no other process does. An error leaves it as it was;
/// `full` is the one for a change that would take it past its size.
fn change(app: &App, id: &str, full: &str, how: impl FnOnce(&mut Memory) -> Result<()>) -> Result<()> {
    let _lock = paths::locked(app)?;
    let (path, mut memory) = load(app, id)?;
    how(&mut memory)?;
    let text = json!({"v": 1, "kept": memory.kept, "waiting": memory.waiting}).to_string();
    if text.len() > MAX {
        return Err(Error::Runtime(full.into()));
    }
    files::private_folder(app, id)?;
    files::write_private(&path, text.as_bytes())
}

/// What the user kept: all of the memory that a prompt may hold.
pub(crate) fn kept(app: &App, id: &str) -> Result<Notes> {
    Ok(load(app, id)?.1.kept)
}

/// The notes that wait first, each part by its keys.
pub fn all(app: &App, id: &str) -> Result<Vec<AgentNote>> {
    let (_, memory) = load(app, id)?;
    let notes = |part: Notes, waiting| {
        part.into_iter()
            .map(move |(key, value)| AgentNote { key, value, waiting })
    };
    Ok(notes(memory.waiting, true).chain(notes(memory.kept, false)).collect())
}

/// The key is an argument of `waja agent keep`, where one that begins with `-` is read as an option.
fn check_key(key: &str) -> Result<()> {
    if key.starts_with('-') {
        return Err(Error::Runtime("Use a key that does not begin with -".into()));
    }
    memory::check_key(key)
}

/// A note of the agent itself, which waits for the user.
pub fn propose(app: &App, id: &str, key: &str, value: &str) -> Result<()> {
    check_key(key)?;
    memory::check_note(key, value)?;
    // the agent cannot forget a kept note, so it is not told to
    let full = "The memory of this agent is full. Only the user can make room.";
    change(app, id, full, |memory| {
        if memory.waiting.len() >= WAITING && !memory.waiting.contains_key(key) {
            return Err(Error::Runtime(format!(
                "The memory of this agent has {WAITING} notes that wait for the user. Do not add more."
            )));
        }
        memory.waiting.insert(key.into(), value.into());
        Ok(())
    })
}

/// A note of the user, kept at once; without a key it gets a new one.
pub fn write(app: &App, id: &str, key: Option<&str>, value: &str) -> Result<()> {
    if let Some(key) = key {
        check_key(key)?;
    }
    change(app, id, FULL, |memory| {
        let key = match key {
            Some(key) => key.to_string(),
            None => loop {
                let key = format!("note-{}", random_id(6));
                if !memory.kept.contains_key(&key) && !memory.waiting.contains_key(&key) {
                    break key;
                }
            },
        };
        memory::check_note(&key, value)?;
        memory.kept.insert(key, value.into());
        Ok(())
    })
}

impl Memory {
    /// Refuses when the note under `key` is another one than the user read. The agent may have written it
    /// anew since then, or another one that waits before the kept one.
    fn is_as(&self, key: &str, read: Option<&Read>) -> Result<()> {
        let Some(read) = read else { return Ok(()) };
        let waits = self.waiting.get(key).map(|value| (value, true));
        let now = waits.or_else(|| Some((self.kept.get(key)?, false)));
        if now == Some((&read.value, read.waiting)) {
            return Ok(());
        }
        Err(Error::Runtime(
            "The note was changed since it was read; read it again".into(),
        ))
    }
}

/// The user keeps a note that waits, in place of a kept one with the same key: only as it was `read`, if
/// that is given.
pub fn keep(app: &App, id: &str, key: &str, read: Option<&Read>) -> Result<()> {
    change(app, id, FULL, |memory| {
        memory.is_as(key, read)?;
        let value = memory.waiting.remove(key).ok_or_else(|| none_waits(key))?;
        memory.kept.insert(key.into(), value);
        Ok(())
    })
}

/// Drops the note that waits under `key`. With `kept`, when none waits, the kept one. Only as it was
/// `read`, if that is given.
pub fn forget(app: &App, id: &str, key: &str, kept: bool, read: Option<&Read>) -> Result<()> {
    change(app, id, FULL, |memory| {
        memory.is_as(key, read)?;
        if memory.waiting.remove(key).is_some() || kept && memory.kept.remove(key).is_some() {
            return Ok(());
        }
        Err(match kept {
            true => Error::Runtime(format!("There is no note with the key {key}")),
            false => none_waits(key),
        })
    })
}

fn none_waits(key: &str) -> Error {
    Error::Runtime(format!("No note waits under the key {key}"))
}

/// The agent whose memory the model of this chat may write. A worker, which others called, only
/// reads its own.
pub(crate) fn writer(app: &App) -> Result<Option<Rc<Agent>>> {
    if chat::meta(app).contains_key("parent_chat") || !super::within(app)?.is_empty() {
        return Ok(None);
    }
    Ok(super::current(app)?.filter(|agent| agent.settings.memory))
}

/// The tool `memory` with the scope `agent`. It proposes, and takes back only what still waits.
pub(crate) fn run(app: &App, action: &str, args: &Settings) -> Result<ToolResult> {
    let Some(agent) = writer(app)? else {
        return Err(Error::Runtime("This chat has no memory of an agent to write".into()));
    };
    let text = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default();
    Ok(ToolResult::text(match action {
        "list" => {
            let (_, memory) = load(app, &agent.id)?;
            // what the user has not kept reaches no later chat, so only its key is told
            let waiting: Vec<&String> = memory.waiting.keys().collect();
            serde_json::to_string_pretty(&json!({"kept": memory.kept, "waiting": waiting}))?
        }
        "set" => {
            propose(app, &agent.id, text("key"), text("value"))?;
            "Noted. The user decides whether it is kept.".into()
        }
        "forget" => {
            forget(app, &agent.id, text("key"), false, None)?;
            format!("Dropped the note {} that waited", text("key"))
        }
        _ => return Err(Error::Runtime("Expected list, set or forget".into())),
    }))
}
