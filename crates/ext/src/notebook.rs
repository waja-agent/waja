//! Notes that belong to an agent or to a room, in a `memory.json`. What a model notes itself waits for the
//! user. Until they keep it, it is in no prompt.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::{App, paths};
use waja_protocol::AgentNote;
use waja_util::id::random_id;
use waja_util::{Error, Result};

use crate::agents::files;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Agent,
    Room,
}

impl Of {
    fn name(self) -> &'static str {
        match self {
            Of::Agent => "agent",
            Of::Room => "room",
        }
    }
}

/// The notes of one agent or of one room, which is there.
pub struct Notebook<'a> {
    app: &'a App,
    path: PathBuf,
    of: Of,
    id: &'a str,
}

impl<'a> Notebook<'a> {
    pub(crate) fn of_agent(app: &'a App, path: PathBuf, id: &'a str) -> Notebook<'a> {
        Notebook {
            app,
            path,
            of: Of::Agent,
            id,
        }
    }

    /// `folder` is the one of the room, which only the user can look into.
    pub fn of_room(app: &'a App, folder: &Path, id: &'a str) -> Notebook<'a> {
        Notebook {
            app,
            path: folder.join("memory.json"),
            of: Of::Room,
            id,
        }
    }

    fn unusable(&self, why: impl std::fmt::Display) -> Error {
        Error::Runtime(format!(
            "memory.json of the {} {} cannot be used: {why}",
            self.of.name(),
            self.id
        ))
    }

    /// One that a later Waja wrote is an error, so it is never written over.
    fn load(&self) -> Result<Memory> {
        let Some(text) = files::own(&self.path).map_err(|why| self.unusable(why))? else {
            return Ok(Memory::default());
        };
        if text.len() > MAX {
            return Err(self.unusable("it is larger than 8 KB"));
        }
        let value: Value = serde_json::from_slice(&text).map_err(|why| self.unusable(why))?;
        if files::newer(&value) {
            return Err(self.unusable("it was written by a newer Waja"));
        }
        if value["v"] != 1 {
            return Err(self.unusable("it has no version"));
        }
        let part = |name: &str| match value.get(name) {
            None => Ok(Notes::new()),
            Some(notes) => serde_json::from_value(notes.clone()).map_err(|why| self.unusable(why)),
        };
        Ok(Memory {
            kept: part("kept")?,
            waiting: part("waiting")?,
        })
    }

    /// Reads, changes and writes the file while no other process does. An error leaves it as it was;
    /// `full` is the one for a change that would take it past its size.
    fn change(&self, full: &str, how: impl FnOnce(&mut Memory) -> Result<()>) -> Result<()> {
        let _lock = paths::locked(self.app)?;
        let mut memory = self.load()?;
        how(&mut memory)?;
        let text = json!({"v": 1, "kept": memory.kept, "waiting": memory.waiting}).to_string();
        if text.len() > MAX {
            return Err(Error::Runtime(full.into()));
        }
        if self.of == Of::Agent {
            files::memory_file(self.app, self.id)?; // it may have been deleted since
            files::private_folder(self.app, self.id)?; // one of Waja may have none yet
        } else if !self.path.parent().is_some_and(Path::is_dir) {
            return Err(Error::Lookup("The room is gone".into())); // and does not come back with a note
        }
        files::write_private(&self.path, text.as_bytes())
    }

    /// What the user kept: all of the memory that a prompt may hold.
    fn kept(&self) -> Result<Notes> {
        Ok(self.load()?.kept)
    }

    /// The same as a prompt holds it. Nothing when there is none.
    pub fn section(&self) -> Result<Option<String>> {
        let kept = self.kept()?;
        (!kept.is_empty()).then(|| memory::section(&kept)).transpose()
    }

    /// The notes that wait first, each part by its keys.
    pub fn all(&self) -> Result<Vec<AgentNote>> {
        let memory = self.load()?;
        let notes = |part: Notes, waiting| {
            part.into_iter()
                .map(move |(key, value)| AgentNote { key, value, waiting })
        };
        Ok(notes(memory.waiting, true).chain(notes(memory.kept, false)).collect())
    }

    /// A note of a model, which waits for the user.
    pub fn propose(&self, key: &str, value: &str) -> Result<()> {
        check_key(key)?;
        memory::check_note(key, value)?;
        // the model cannot forget a kept note, so it is not told to
        let full = format!(
            "The memory of this {} is full. Only the user can make room.",
            self.of.name()
        );
        self.change(&full, |memory| {
            if memory.waiting.len() >= WAITING && !memory.waiting.contains_key(key) {
                return Err(Error::Runtime(format!(
                    "The memory of this {} has {WAITING} notes that wait for the user. Do not add more.",
                    self.of.name()
                )));
            }
            memory.waiting.insert(key.into(), value.into());
            Ok(())
        })
    }

    /// A note of the user, kept at once; without a key it gets a new one.
    pub fn write(&self, key: Option<&str>, value: &str) -> Result<()> {
        if let Some(key) = key {
            check_key(key)?;
        }
        self.change(FULL, |memory| {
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

    /// The user keeps a note that waits, in place of a kept one with the same key: only as it was `read`, if
    /// that is given.
    pub fn keep(&self, key: &str, read: Option<&Read>) -> Result<()> {
        self.change(FULL, |memory| {
            memory.is_as(key, read)?;
            let value = memory.waiting.remove(key).ok_or_else(|| none_waits(key))?;
            memory.kept.insert(key.into(), value);
            Ok(())
        })
    }

    /// Drops the note that waits under `key`. With `kept`, when none waits, the kept one. Only as it was
    /// `read`, if that is given.
    pub fn forget(&self, key: &str, kept: bool, read: Option<&Read>) -> Result<()> {
        self.change(FULL, |memory| {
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

    /// What a model does with it. It proposes, and takes back only what still waits.
    pub fn run(&self, action: &str, args: &Settings) -> Result<ToolResult> {
        let text = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default();
        Ok(ToolResult::text(match action {
            "list" => {
                let memory = self.load()?;
                // what the user has not kept reaches no later chat, so only its key is told
                let waiting: Vec<&String> = memory.waiting.keys().collect();
                serde_json::to_string_pretty(&json!({"kept": memory.kept, "waiting": waiting}))?
            }
            "set" => {
                self.propose(text("key"), text("value"))?;
                "Proposed. It is not kept until the user agrees, so do not say that it is.".into()
            }
            "forget" => {
                self.forget(text("key"), false, None)?;
                format!("Dropped the note {} that waited", text("key"))
            }
            _ => return Err(Error::Runtime("Expected list, set or forget".into())),
        }))
    }
}

/// The key is an argument of `waja agent keep` and `waja room keep`, where one that begins with `-` is read as
/// an option.
fn check_key(key: &str) -> Result<()> {
    if key.starts_with('-') {
        return Err(Error::Runtime("Use a key that does not begin with -".into()));
    }
    memory::check_key(key)
}

impl Memory {
    /// Refuses when the note under `key` is another one than the user read. A model may have written it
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

fn none_waits(key: &str) -> Error {
    Error::Runtime(format!("No note waits under the key {key}"))
}
