//! The files of the agents: `<home>/agents/<id>/agent.json` and `AGENT.md`. The agents of Waja
//! are in the program; a file of the user with the same name stands in front of that one file.

use std::collections::BTreeSet;
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::{App, assets, paths};
use waja_protocol::{AgentSave, AgentSettings, Files, ModelChoice, Runs};
use waja_util::fs::{create_private_dir, write_atomic};
use waja_util::hash::sha256_hex;
use waja_util::id::{random_hex, random_id};
use waja_util::{Error, Result};

use crate::library::{self, check::Found};

/// The agents that come with Waja. Teams saved before there were agents name a role by its place
/// in this order.
pub const BUILTIN: [&str; 6] = ["analyst", "lead", "reviewer", "developer", "researcher", "designer"];

const SETTINGS: &str = "agent.json";
const INSTRUCTIONS: &str = "AGENT.md";
/// The two files of an agent.
pub(crate) const BOTH: [&str; 2] = [SETTINGS, INSTRUCTIONS];
/// What it remembers, beside them.
pub(crate) const MEMORY: &str = "memory.json";
/// The longest name, in characters.
const NAME: usize = 40;
const SETTINGS_KB: usize = 64;
const INSTRUCTIONS_KB: usize = 32;

/// Where the files of an agent come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Own,
    Builtin,
    /// One of Waja with a file of the user in front.
    Edited,
}

#[derive(Clone, Debug)]
pub struct Agent {
    pub id: String,
    pub settings: AgentSettings,
    pub instructions: String,
    pub origin: Origin,
    /// Of both files as they are in effect. The memory is left out: the agent writes it while a
    /// form is open.
    pub hash: String,
}

/// The files in effect, as they are: what they hold may not be usable.
struct Raw {
    settings: Option<Vec<u8>>,
    instructions: Option<Vec<u8>>,
    origin: Origin,
}

impl Raw {
    fn hash(&self) -> String {
        let mut all = Vec::new();
        for part in [&self.settings, &self.instructions] {
            let part = part.as_deref().unwrap_or_default();
            all.extend_from_slice(&(part.len() as u64).to_be_bytes());
            all.extend_from_slice(part);
        }
        sha256_hex(&all)
    }

    /// Whether a later Waja wrote the settings.
    fn newer(&self) -> bool {
        let value = self
            .settings
            .as_deref()
            .and_then(|text| serde_json::from_slice(text).ok());
        value.is_some_and(|value: Value| newer(&value))
    }
}

pub(crate) fn newer(value: &Value) -> bool {
    value["v"].as_f64().is_some_and(|v| v > 1.0)
}

fn newer_written() -> Error {
    broken("The agent was written by a newer Waja and is not written over")
}

fn builtin(id: &str) -> bool {
    BUILTIN.contains(&id)
}

fn broken(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

fn unknown(id: &str) -> Error {
    Error::Lookup(format!("Unknown agent: {id}"))
}

/// `[a-z][a-z0-9-]{1,31}`
pub fn valid_id(id: &str) -> bool {
    (2..=32).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn root(app: &App) -> PathBuf {
    app.home().join("agents")
}

/// The folder of the user's files of an agent, there or not.
pub fn folder(app: &App, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        return Err(unknown(id));
    }
    Ok(root(app).join(id))
}

/// What is at `path` itself, without following a symlink.
fn there(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// A file of the user; a symlink could lead anywhere.
pub(crate) fn own(path: &Path) -> Result<Option<Vec<u8>>> {
    let Some(found) = there(path)? else { return Ok(None) };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if found.is_symlink() {
        return Err(broken(format!("{name} is a symlink")));
    }
    if !found.is_file() {
        return Err(broken(format!("{name} is not a file")));
    }
    Ok(Some(fs::read(path)?))
}

fn check_root(app: &App) -> Result<()> {
    if root(app).is_symlink() {
        return Err(broken("the folder of the agents is a symlink"));
    }
    Ok(())
}

/// A file of an agent of Waja as it is in the program.
fn shipped(id: &str, file: &str) -> Option<Vec<u8>> {
    let path = format!("agents/{id}/{file}");
    let found = assets::FILES.iter().find(|(asset, _)| *asset == path);
    found.map(|(_, text)| text.as_bytes().to_vec())
}

fn raw(app: &App, id: &str) -> Result<Raw> {
    let folder = folder(app, id)?;
    check_root(app)?;
    let found = there(&folder)?;
    if let Some(found) = &found {
        if found.is_symlink() {
            return Err(broken("the folder is a symlink"));
        }
        if !found.is_dir() {
            return Err(broken("the folder is not a folder"));
        }
    } else if !builtin(id) {
        return Err(unknown(id));
    }
    let mut settings = own(&folder.join(SETTINGS))?;
    let mut instructions = own(&folder.join(INSTRUCTIONS))?;
    let mut origin = Origin::Own;
    if builtin(id) {
        origin = if settings.is_some() || instructions.is_some() {
            Origin::Edited
        } else {
            Origin::Builtin
        };
        settings = settings.or_else(|| shipped(id, SETTINGS));
        instructions = instructions.or_else(|| shipped(id, INSTRUCTIONS));
    }
    Ok(Raw {
        settings,
        instructions,
        origin,
    })
}

fn size(name: &str, bytes: &[u8], kb: usize) -> Result<()> {
    if bytes.len() > kb * 1024 {
        return Err(broken(format!("{name} is larger than {kb} KB")));
    }
    Ok(())
}

/// What the two files of an agent say, or why they cannot be used.
pub(crate) fn understood(settings: &[u8], instructions: &[u8]) -> Result<(AgentSettings, String)> {
    size(SETTINGS, settings, SETTINGS_KB)?;
    let value = serde_json::from_slice(settings).map_err(|e| broken(format!("{SETTINGS}: {e}")))?;
    let settings = AgentSettings::checked(&value).map_err(|wrong| broken(format!("{SETTINGS}: {wrong}")))?;
    size(INSTRUCTIONS, instructions, INSTRUCTIONS_KB)?;
    let instructions = std::str::from_utf8(instructions);
    let instructions = instructions.map_err(|_| broken(format!("{INSTRUCTIONS} is not UTF-8")))?;
    Ok((settings, instructions.to_owned()))
}

fn parse(id: &str, raw: Raw) -> Result<Agent> {
    let hash = raw.hash();
    let settings = raw.settings.ok_or_else(|| broken(format!("{SETTINGS} is missing")))?;
    let (settings, instructions) = understood(&settings, raw.instructions.as_deref().unwrap_or_default())?;
    Ok(Agent {
        id: id.into(),
        settings,
        instructions,
        origin: raw.origin,
        hash,
    })
}

/// One that is not there is `Error::Lookup`; one that cannot be used is `Error::Runtime` with why.
pub fn load(app: &App, id: &str) -> Result<Agent> {
    raw(app, id)
        .and_then(|raw| parse(id, raw))
        .map_err(|error| match error {
            Error::Io(error) => broken(error.to_string()),
            other => other,
        })
}

/// The hash of what is on disk, of files that cannot be used too.
pub fn hash(app: &App, id: &str) -> Result<String> {
    Ok(raw(app, id)?.hash())
}

/// What can still be read of the settings of an agent that cannot be used: each field that is good by
/// itself. A form repairs the agent from this, and that must not drop what the user restricted.
pub fn readable(app: &App, id: &str) -> AgentSettings {
    let read = || -> Option<Value> {
        check_root(app).ok()?;
        let folder = folder(app, id).ok()?;
        if folder.is_symlink() {
            return None;
        }
        let text = match own(&folder.join(SETTINGS)).ok()? {
            Some(text) => text,
            None => shipped(id, SETTINGS)?,
        };
        size(SETTINGS, &text, SETTINGS_KB).ok()?;
        serde_json::from_slice(&text).ok()
    };
    field_by_field(id, read().as_ref().and_then(Value::as_object))
}

/// A field that restricts the agent has its strictest value when that of the file cannot be read. So it
/// has when the file does not name it and says something that is not known: that may be this field,
/// misspelled. Else one that is missing means what it means in a file that can be used.
fn field_by_field(id: &str, file: Option<&Settings>) -> AgentSettings {
    let nothing = json!({"v": 1, "name": id});
    let mut good = nothing.clone();
    let mut unknown = file.is_none();
    for (field, value) in file.into_iter().flatten() {
        let mut alone = nothing.clone();
        alone[field] = value.clone();
        let wrong = AgentSettings::read(&alone).err();
        // a file is refused for one reason more: it says something that is not known
        unknown |= AgentSettings::checked(&alone).err().map(|wrong| wrong.to_string()) != wrong;
        if wrong.is_none() {
            good[field] = value.clone();
        } else {
            unknown |= field == "v"; // what another version means by its fields
        }
    }
    let strictest = [
        ("files", json!("read")),
        ("approve", json!("plan")),
        ("skills", json!([])),
        ("memory", json!(false)),
    ];
    for (field, value) in strictest {
        let named = file.is_some_and(|file| file.contains_key(field));
        if good.get(field).is_none() && (named || unknown) {
            good[field] = value;
        }
    }
    AgentSettings::read(&good).expect("each field is good by itself, and an id is a name")
}

/// `AGENT.md` of an agent that may not be usable, as far as it can be read: empty when it cannot.
pub fn instructions(app: &App, id: &str) -> String {
    let text = raw(app, id).ok().and_then(|raw| raw.instructions);
    String::from_utf8_lossy(&text.unwrap_or_default()).into_owned()
}

/// The agents of Waja in their order, then those of the user by name (a broken one by its id).
/// The hidden ones are among them.
pub fn all(app: &App) -> Vec<(String, Result<Agent>)> {
    let one = |id: String| {
        let agent = load(app, &id);
        (id, agent)
    };
    let mut all: Vec<_> = BUILTIN.iter().map(|id| one((*id).to_string())).collect();
    // what a symlink leads to is nothing of ours to list
    let entries = check_root(app).ok().and_then(|()| fs::read_dir(root(app)).ok());
    let entries = entries.into_iter().flatten().flatten();
    let mut own: Vec<_> = entries
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir() || kind.is_symlink()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|id| valid_id(id) && !builtin(id))
        .map(one)
        .collect();
    own.sort_by_cached_key(|(id, agent)| {
        let name = agent.as_ref().map_or(id, |agent| &agent.settings.name);
        (name.to_lowercase(), id.clone())
    });
    all.append(&mut own);
    all
}

fn hidden_file(app: &App) -> PathBuf {
    root(app).join("hidden.json")
}

/// The ids of the agents the user does not want to see.
pub fn hidden(app: &App) -> Result<BTreeSet<String>> {
    check_root(app)?;
    let Some(text) = own(&hidden_file(app))? else {
        return Ok(BTreeSet::new());
    };
    let value: Value = serde_json::from_slice(&text).map_err(|e| broken(format!("hidden.json: {e}")))?;
    if newer(&value) {
        return Err(broken("hidden.json was written by a newer Waja"));
    }
    let ids = value["ids"].as_array().filter(|_| value["v"] == 1);
    ids.and_then(|ids| ids.iter().map(|id| id.as_str().map(str::to_string)).collect())
        .ok_or_else(|| broken("hidden.json cannot be used"))
}

/// Makes a folder that only the user can look into, or makes the one that is there so.
fn private(folder: &Path) -> Result<()> {
    if folder.is_dir() {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        return Ok(());
    }
    create_private_dir(folder)
}

/// As [`write_atomic`], for a file that only the user can read, also when the one there was not so.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    // the new file takes the rights of the old one
    if there(path)?.is_some_and(|found| found.is_file()) {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    write_atomic(path, bytes)
}

/// Where the memory of an agent that is there is kept. An agent of Waja may have no folder yet.
pub(crate) fn memory_file(app: &App, id: &str) -> Result<PathBuf> {
    let folder = folder(app, id)?;
    check_root(app)?;
    match there(&folder)? {
        Some(found) if found.is_symlink() => Err(broken("the folder is a symlink")),
        Some(found) if !found.is_dir() => Err(broken("the folder is not a folder")),
        None if !builtin(id) => Err(unknown(id)),
        _ => Ok(folder.join(MEMORY)),
    }
}

/// Makes the folder of an agent, for a file of it.
pub(crate) fn private_folder(app: &App, id: &str) -> Result<()> {
    private(&root(app))?;
    private(&folder(app, id)?)
}

pub fn set_hidden(app: &App, id: &str, hidden: bool) -> Result<()> {
    let _lock = paths::locked(app)?;
    if !builtin(id) && there(&folder(app, id)?)?.is_none() {
        return Err(unknown(id));
    }
    let mut ids = self::hidden(app)?;
    if hidden {
        ids.insert(id.into());
    } else {
        ids.remove(id);
    }
    private(&root(app))?;
    write_hidden(app, &ids)
}

fn write_hidden(app: &App, ids: &BTreeSet<String>) -> Result<()> {
    write_atomic(&hidden_file(app), json!({"v": 1, "ids": ids}).to_string().as_bytes())
}

/// An id of six, with a digit so that it reads as no word, that no agent has.
fn fresh(app: &App) -> Result<String> {
    loop {
        let id = random_id(6);
        let digit = id.bytes().any(|b| b.is_ascii_digit());
        if digit && valid_id(&id) && there(&folder(app, &id)?)?.is_none() {
            return Ok(id);
        }
    }
}

/// Refuses a name that an agent other than `id` has, in any case of its letters.
fn free(app: &App, id: &str, name: &str) -> Result<()> {
    let name = name.to_lowercase();
    let taken = |(other, agent): &(String, Result<Agent>)| {
        other != id && agent.as_ref().is_ok_and(|a| a.settings.name.to_lowercase() == name)
    };
    if all(app).iter().any(taken) {
        return Err(broken("name: another agent has this name"));
    }
    Ok(())
}

/// The settings as their file has them.
pub(crate) fn written(settings: &AgentSettings) -> Result<String> {
    let text = serde_json::to_string_pretty(&settings.value())?;
    size(SETTINGS, text.as_bytes(), SETTINGS_KB)?;
    Ok(text)
}

/// The id and the settings of a new agent that somebody else made. It gets no app and no model, whatever its package
/// asks for, and `files` is what the user has chosen. A name that another agent has gets a number.
pub(crate) fn from_package(app: &App, found: &Found, files: Files) -> Result<(String, AgentSettings)> {
    let settings = found.settings.clone();
    let settings = settings.ok_or_else(|| broken(format!("{SETTINGS} is missing")))?;
    check_root(app)?;
    let agents = all(app);
    let agents = agents.iter().filter_map(|(_, agent)| agent.as_ref().ok());
    let names = agents.map(|agent| agent.settings.name.to_lowercase());
    let taken: BTreeSet<String> = names.chain(["waja".into()]).collect();
    let numbered = |n: usize| {
        let end = format!(" {n}");
        let begin: String = settings.name.chars().take(NAME - end.len()).collect();
        format!("{}{end}", begin.trim_end())
    };
    let mut names = std::iter::once(settings.name.clone()).chain((2..).map(numbered));
    let name = names.find(|name| !taken.contains(&name.to_lowercase()));
    let settings = AgentSettings {
        name: name.unwrap_or_default(),
        files,
        apps: Default::default(),
        model: ModelChoice::default(),
        runs: Runs::default(), // whose plan is used is for the user to say
        ..settings.clone()
    };
    Ok((fresh(app)?, settings))
}

/// Writes a form: a new agent without `id`, else a change of the one that was read as `save.hash`.
pub fn save(app: &App, id: Option<&str>, save: &AgentSave) -> Result<Agent> {
    // the fields are public: a value made by hand may be past the limits
    let settings = AgentSettings::checked(&save.settings.value()).map_err(|wrong| broken(wrong.to_string()))?;
    let text = written(&settings)?;
    if save.instructions.len() > INSTRUCTIONS_KB * 1024 {
        return Err(broken(format!("instructions: is larger than {INSTRUCTIONS_KB} KB")));
    }
    let _lock = paths::locked(app)?;
    let id = match id {
        Some(id) => {
            let present = raw(app, id)?;
            if present.newer() {
                return Err(newer_written());
            }
            if save.hash.as_deref() != Some(present.hash().as_str()) {
                return Err(broken("The agent was changed since it was read; read it again"));
            }
            id.to_string()
        }
        None => {
            check_root(app)?;
            fresh(app)?
        }
    };
    free(app, &id, &settings.name)?;
    let folder = folder(app, &id)?;
    private(&root(app))?;
    private(&folder)?;
    write_private(&folder.join(INSTRUCTIONS), save.instructions.as_bytes())?;
    write_private(&folder.join(SETTINGS), text.as_bytes())?;
    load(app, &id)
}

/// Gives an agent of Waja its files of the program back. Its memory stays.
pub fn reset(app: &App, id: &str) -> Result<()> {
    if !builtin(id) {
        return Err(broken("Only an agent that comes with Waja can be reset"));
    }
    let _lock = paths::locked(app)?;
    check_root(app)?;
    let folder = folder(app, id)?;
    if folder.is_symlink() {
        // the files behind it are not ours to delete
        return Err(broken("the folder is a symlink"));
    }
    // a link or what cannot be read says no version: removing it is how it is repaired
    if let Ok(Some(text)) = own(&folder.join(SETTINGS))
        && serde_json::from_slice(&text).is_ok_and(|value| newer(&value))
    {
        return Err(newer_written());
    }
    // the name it gets back may be another's by now
    let text = shipped(id, SETTINGS).unwrap_or_default();
    let settings =
        AgentSettings::checked(&serde_json::from_slice(&text)?).map_err(|wrong| broken(wrong.to_string()))?;
    free(app, id, &settings.name)?;
    // the settings last: half way, what the user restricts still holds
    for file in [INSTRUCTIONS, SETTINGS] {
        let path = folder.join(file);
        if there(&path)?.is_some() {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Refuses what [`remove`] does not take, for whoever changes something else first.
pub fn removable(app: &App, id: &str) -> Result<()> {
    if builtin(id) {
        return Err(broken(
            "An agent that comes with Waja cannot be deleted; hide it instead",
        ));
    }
    check_root(app)?;
    match there(&folder(app, id)?)? {
        Some(_) => Ok(()),
        None => Err(unknown(id)),
    }
}

/// Deletes an agent of the user with all its folder holds.
pub fn remove(app: &App, id: &str) -> Result<()> {
    let _lock = paths::locked(app)?;
    removable(app, id)?;
    let folder = folder(app, id)?;
    let found = fs::symlink_metadata(&folder)?;
    if !found.is_dir() || !library::remove_agent(app, id)? {
        // moved aside first, so that a delete that stops half way leaves no half of an agent
        let gone = root(app).join(format!(".gone-{}", random_hex(8)));
        fs::rename(&folder, &gone)?;
        if found.is_dir() {
            fs::remove_dir_all(gone)?;
        } else {
            fs::remove_file(gone)?;
        }
    }
    // the agent is gone by now: a list that cannot be changed keeps an id that no agent gets again
    if let Ok(mut ids) = hidden(app)
        && ids.remove(id)
    {
        let _ = write_hidden(app, &ids);
    }
    Ok(())
}
