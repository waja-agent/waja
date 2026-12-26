//! What is installed, and how that changes. `library.json` says of every package where it came from and what its files
//! held then. A change is written down before its first step, so that one that was stopped half way is finished or
//! taken back by whoever comes next: there is always the old package or the new one.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use waja_core::{App, paths};
use waja_protocol::{Add, AgentSave, AgentSettings, Change, How, Kind, Source};
use waja_util::fs::{read_optional, set_private, write_atomic};
use waja_util::hash::sha256_hex;
use waja_util::id::random_hex;
use waja_util::time::local_time;
use waja_util::{Error, Result};

use super::check::{self, File, SKILLS, check, compared, of_skill, used};
use super::{Note, called, note, stages, walk, write};
use crate::agents::files;
use crate::skills;
use crate::tools::store::private;

const FILE: &str = "library.json";
/// The change that is being made, beside the packages that are held.
const CHANGE: &str = "library/change.json";
/// The folder with an agent as it is to be, beside the files of its package.
const AGENT: &str = "agent";
/// How many packages of one name there can be.
const ALIKE: usize = 20;

fn wrong(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

/// What is known of an installed package.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub source: Source,
    pub version: String,
    /// Unix seconds.
    pub at: i64,
    /// The SHA-256 of what every file held when it was installed, as [`compared`] has them.
    pub files: BTreeMap<String, String>,
    /// The version that the user did not want in place of their own changes.
    pub skipped: Option<String>,
}

impl Record {
    fn read(value: &Value) -> std::result::Result<Record, String> {
        let o = value.as_object().ok_or("an item is no object")?;
        let text = |name: &str| {
            let text = o.get(name).and_then(Value::as_str);
            text.map(str::to_owned).ok_or_else(|| format!("{name} is no text"))
        };
        let files = o.get("files").and_then(Value::as_object).ok_or("files is no object")?;
        let files = files.iter().map(|(path, sum)| {
            let sum = sum.as_str().ok_or("the sum of a file is no text")?;
            Ok((path.clone(), sum.to_owned()))
        });
        Ok(Record {
            source: Source::read("source", o.get("source").unwrap_or(&Value::Null))?,
            version: text("version")?,
            at: o.get("at").and_then(Value::as_i64).ok_or("at is no number")?,
            files: files.collect::<std::result::Result<_, &str>>()?,
            skipped: o.contains_key("skipped").then(|| text("skipped")).transpose()?,
        })
    }

    fn value(&self) -> Value {
        let files: Map<String, Value> = self
            .files
            .iter()
            .map(|(path, sum)| (path.clone(), sum.as_str().into()))
            .collect();
        let mut value = json!({"source": self.source.value(), "version": self.version, "at": self.at, "files": files});
        if let Some(skipped) = &self.skipped {
            value["skipped"] = skipped.as_str().into();
        }
        value
    }
}

/// Everything that is installed, by its id. A file that a newer Waja wrote, or that says something odd, is an error:
/// it is not written over.
pub fn records(app: &App) -> Result<BTreeMap<String, Record>> {
    let Some(text) = read_optional(&app.home().join(FILE))? else {
        return Ok(BTreeMap::new());
    };
    let read = || -> std::result::Result<BTreeMap<String, Record>, String> {
        let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        if value["v"].as_u64() != Some(1) {
            return Err("it was written by a newer Waja".into());
        }
        let items = value["items"].as_object().ok_or("items is no object")?;
        let items = items.iter().map(|(id, item)| {
            place_of(app, id).map_err(|_| format!("{id} is no package"))?;
            let record = Record::read(item).map_err(|why| format!("{id}: {why}"))?;
            Ok((id.clone(), record))
        });
        items.collect()
    };
    read().map_err(|why| wrong(format!("{FILE} cannot be used: {why}")))
}

fn write_records(app: &App, records: &BTreeMap<String, Record>) -> Result<()> {
    let items: Map<String, Value> = records
        .iter()
        .map(|(id, record)| (id.clone(), record.value()))
        .collect();
    write_note(app, FILE, &json!({"v": 1, "items": items}))
}

fn write_note(app: &App, name: &str, value: &Value) -> Result<()> {
    let file = app.home().join(name);
    write_atomic(&file, serde_json::to_string_pretty(value)?.as_bytes())?;
    set_private(&file)
}

// ---- where a package is, and what is there now ----

/// The kind and the name in an id. The name is that of one folder.
pub(super) fn parts(id: &str) -> Result<(Kind, &str)> {
    let unknown = || Error::Lookup(format!("Unknown package: {id}"));
    let (kind, name) = id.split_once('/').ok_or_else(unknown)?;
    let kind = match kind {
        "skill" => Kind::Skill,
        "agent" => Kind::Agent,
        _ => return Err(unknown()),
    };
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || !name.chars().all(plain) {
        return Err(unknown());
    }
    Ok((kind, name))
}

pub(super) fn id_of(kind: Kind, name: &str) -> String {
    format!("{}/{name}", kind.code())
}

pub(super) fn place_of(app: &App, id: &str) -> Result<PathBuf> {
    let (kind, name) = parts(id)?;
    Ok(match kind {
        Kind::Skill => paths::personal(app, None).join("skills").join(name),
        Kind::Agent => app.home().join("agents").join(name),
    })
}

/// What is at `path` itself. A link is refused: what it leads to is not ours.
fn there(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_symlink() => Err(wrong(format!("{} is a symlink", path.display()))),
        Ok(found) => Ok(Some(found)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn sums(files: &[File]) -> BTreeMap<String, String> {
    let sum = |file: &File| (file.path.clone(), sha256_hex(&file.bytes));
    files.iter().map(sum).collect()
}

/// The files in the place of a package. An agent has others beside them, such as its memory.
fn read(place: &Path, kind: Kind) -> Result<Vec<File>> {
    if kind == Kind::Skill {
        return walk(place, true);
    }
    let mut all = Vec::new();
    for name in files::BOTH {
        let bytes = files::own(&place.join(name))?;
        all.extend(bytes.map(|bytes| File {
            path: name.into(),
            runs: false,
            bytes,
        }));
    }
    let skills = place.join(SKILLS);
    if there(&skills)?.is_some() {
        all.extend(walk(&skills, true)?.into_iter().map(|file| File {
            path: format!("{SKILLS}/{}", file.path),
            ..file
        }));
    }
    Ok(compared(kind, all))
}

/// What is in the place of a package now.
pub(super) struct Now {
    /// `None` when it holds what no package can hold, such as a link.
    pub files: Option<Vec<File>>,
    /// Tells one state of it from another.
    hash: String,
}

impl Now {
    /// `None` when nothing is there.
    pub fn of(place: &Path, kind: Kind) -> Result<Option<Now>> {
        if there(place)?.is_none() {
            return Ok(None);
        }
        Ok(Some(match read(place, kind) {
            Ok(files) => Now {
                hash: check::hash(&files),
                files: Some(files),
            },
            Err(why) => Now {
                files: None,
                hash: why.to_string(),
            },
        }))
    }

    pub fn holds(&self, sums_then: &BTreeMap<String, String>) -> bool {
        self.files.as_ref().is_some_and(|files| sums(files) == *sums_then)
    }
}

/// Whether the files of a package are not those that were installed.
pub fn edited(app: &App, id: &str) -> Result<bool> {
    let records = records(app)?;
    let record = records
        .get(id)
        .ok_or_else(|| Error::Lookup(format!("Unknown package: {id}")))?;
    let now = Now::of(&place_of(app, id)?, parts(id)?.0)?;
    Ok(!now.is_some_and(|now| now.holds(&record.files)))
}

/// The installed skill that a file is of, and the name of the file there. `None` unless every file of its package is
/// as it was installed, as one can load another; also when nobody can tell. `path` has no links in it.
pub(crate) fn unchanged(app: &App, path: &Path) -> Option<(String, String)> {
    let above = |kind| place_of(app, &id_of(kind, "x")).ok()?.parent()?.canonicalize().ok();
    let within = |kind| path.strip_prefix(above(kind)?).ok()?.to_str()?.split_once('/');
    let (kind, (name, file)) = [Kind::Skill, Kind::Agent]
        .into_iter()
        .find_map(|kind| Some((kind, within(kind)?)))?;
    let id = id_of(kind, name);
    let record = records(app).ok()?.remove(&id)?;
    let now = Now::of(&place_of(app, &id).ok()?, kind).ok()??;
    if !record.files.contains_key(file) || !now.holds(&record.files) {
        return None;
    }
    match kind {
        Kind::Skill => Some((id, file.into())),
        Kind::Agent => of_skill(file).map(|(skill, file)| (format!("{id}/{skill}"), file.into())),
    }
}

// ---- a package beside what is installed ----

/// Whether two packages are the same one at different times.
fn is_same_source(a: &Source, b: &Source) -> bool {
    match (a, b) {
        (Source::Git { url, folder, .. }, Source::Git { url: u, folder: f, .. }) => (url, folder) == (u, f),
        _ => a == b,
    }
}

/// What a package means for what is installed.
#[derive(Default)]
pub(super) struct Against {
    pub replaces: Option<String>,
    /// The hash of what is replaced, if anything is there.
    pub was: Option<String>,
    pub changes: Vec<Change>,
    pub edited: bool,
    pub same: Option<String>,
}

pub(super) fn against(app: &App, kind: Kind, name: &str, source: &Source, files: &[File]) -> Result<Against> {
    let records = records(app)?;
    let of_kind = |id: &str| parts(id).is_ok_and(|(of, _)| of == kind);
    let replaced = records
        .iter()
        .find(|(id, record)| of_kind(id) && is_same_source(&record.source, source));
    let files = compared(kind, files.to_vec());
    let hash = check::hash(&files);
    let Some((id, record)) = replaced else {
        if kind == Kind::Agent {
            return Ok(Against::default()); // the user can have as many of them as they like
        }
        let elsewhere = elsewhere(app);
        let same = names(kind, name).find_map(|id| match Now::of(&place_of(app, &id).ok()?, kind) {
            Ok(Some(now)) => (now.hash == hash).then_some(Some(id)),
            Ok(None) => (!elsewhere.contains(&id)).then_some(None), // the first that is free
            Err(_) => None,
        });
        return Ok(Against {
            same: same.flatten(),
            ..Default::default()
        });
    };
    let mut against = Against {
        replaces: Some(id.clone()),
        ..Default::default()
    };
    if let Some(now) = Now::of(&place_of(app, id)?, kind)? {
        against.edited = !now.holds(&record.files);
        against.same = (now.hash == hash).then(|| id.clone());
        against.changes = changes(&sums(now.files.as_deref().unwrap_or_default()), &sums(&files));
        against.was = Some(now.hash);
    }
    Ok(against)
}

/// The ids that a package of this name can get, in their order.
fn names(kind: Kind, name: &str) -> impl Iterator<Item = String> {
    let first = id_of(kind, name);
    let more = (2..=ALIKE).map({
        let first = first.clone();
        move |n| format!("{first}-{n}")
    });
    std::iter::once(first).chain(more)
}

fn changes(old: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Vec<Change> {
    let paths: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let how = |path: &String| match (old.get(path), new.get(path)) {
        (None, _) => Some(How::Added),
        (_, None) => Some(How::Removed),
        (a, b) => (a != b).then_some(How::Changed),
    };
    let one = |path: &String| {
        Some(Change {
            path: path.clone(),
            how: how(path)?,
        })
    };
    paths.into_iter().filter_map(one).collect()
}

// ---- a change of what is installed ----

/// One change, as it is written down before its first step. The places come from the id and the number, so that the
/// note cannot name others.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    id: String,
    /// That of the package that is held, or of the removal.
    number: String,
    /// Whether the package that is held goes into its place.
    comes: bool,
    /// Whether what is in the place goes away.
    goes: bool,
    /// The hash of what goes, as it was compared. What was changed since is kept.
    was: Option<String>,
    /// The folder in `library/kept` for what goes, when the user has changed it.
    kept: Option<String>,
    /// What is known of the package in the end; `None` when it is removed.
    record: Option<Record>,
}

impl Move {
    /// How many steps there are. The one before the last three makes it count.
    pub const STEPS: usize = 6;

    /// What is to be done to add a package that is held. Whoever carries it out has the lock of the home.
    pub fn adds(app: &App, number: &str, add: &Add) -> Result<Move> {
        let Note { checked, was } = note(app, number)?;
        let files = walk(&stages(app).join(number).join("files"), true)?;
        if check::hash(&files) != add.hash || checked.hash != add.hash {
            return Err(wrong("The package is not the one that was shown. Check it again"));
        }
        let found = check(&files)?;
        let kind = found.kind;
        let name = called(&found, &checked.source);
        let against = against(app, kind, &name, &checked.source, &files)?;
        if against.replaces != checked.replaces || against.was != was {
            return Err(wrong("What is installed was changed since the check. Check it again"));
        }
        let mut record = Record {
            version: checked.version,
            at: app.now(),
            files: sums(&compared(kind, files.clone())),
            skipped: None,
            source: checked.source,
        };
        let still = |id: String, record: Record| Move {
            id,
            number: number.into(),
            comes: false,
            goes: false,
            was: None,
            kept: None,
            record: Some(record),
        };
        // a new agent has of the package what gives it no right; one that is there keeps all but what it is for
        let new_agent = || {
            let own = found.settings.as_ref().map(|settings| settings.files);
            files::from_package(app, &found, add.files.or(own).unwrap_or_default())
        };
        let mut records = records(app)?;
        let Some(id) = against.replaces else {
            if let Some(id) = against.same {
                let record = records.remove(&id).unwrap_or(record);
                return Ok(still(id, record));
            }
            let id = match kind {
                Kind::Skill => free(app, &name)?,
                Kind::Agent => {
                    let (id, settings) = new_agent()?;
                    makes(app, number, &files, &settings, None)?;
                    id_of(kind, &id)
                }
            };
            let comes = true;
            return Ok(Move {
                comes,
                ..still(id, record)
            });
        };
        if against.same.is_some() {
            return Ok(still(id, record));
        }
        if against.edited && add.keep != Some(false) {
            if add.keep.is_none() {
                return Err(wrong("You have changed this package. Say whether your changes stay"));
            }
            let mut old = records.remove(&id).unwrap_or(record.clone());
            old.skipped = Some(marked(&record));
            return Ok(still(id, old));
        }
        let was = against.was;
        let goes = was.is_some();
        let kept = (goes && against.edited)
            .then(|| to_keep(app, parts(&id)?.1))
            .transpose()?;
        if kind == Kind::Agent {
            let settings = if goes {
                // of one that cannot be used all that can be read, and else what allows least
                let name = parts(&id)?.1;
                let now = files::load(app, name).map(|agent| agent.settings);
                let now = now.unwrap_or_else(|_| files::readable(app, name));
                let job = found.says.clone();
                AgentSettings { job, ..now }
            } else {
                new_agent()?.1
            };
            // it is never there without what it remembers
            let memory = files::own(&place_of(app, &id)?.join(files::MEMORY))?;
            makes(app, number, &files, &settings, memory)?;
        }
        record.skipped = None;
        Ok(Move {
            comes: true,
            goes,
            was,
            kept,
            ..still(id, record)
        })
    }

    /// What is to be done to remove a package.
    pub fn removes(app: &App, id: &str) -> Result<Move> {
        let records = records(app)?;
        let record = records
            .get(id)
            .ok_or_else(|| Error::Lookup(format!("Unknown package: {id}")))?;
        let (kind, name) = parts(id)?;
        let now = Now::of(&place_of(app, id)?, kind)?;
        // who deletes an agent is told that all of it goes
        let edited = kind == Kind::Skill && now.as_ref().is_some_and(|now| !now.holds(&record.files));
        Ok(Move {
            id: id.into(),
            number: random_hex(8),
            comes: false,
            goes: now.is_some(),
            was: now.map(|now| now.hash),
            kept: edited.then(|| to_keep(app, name)).transpose()?,
            record: None,
        })
    }

    pub fn number(&self) -> &str {
        &self.number
    }

    fn value(&self) -> Value {
        json!({"v": 1, "id": self.id, "number": self.number, "comes": self.comes, "goes": self.goes,
            "was": self.was, "kept": self.kept, "record": self.record.as_ref().map(Record::value)})
    }

    fn read(value: &Value) -> std::result::Result<Move, String> {
        if value["v"].as_u64() != Some(1) {
            return Err("it was written by a newer Waja".into());
        }
        let text = |name: &str| value[name].as_str().ok_or_else(|| format!("{name} is no text"));
        let flag = |name: &str| {
            value[name]
                .as_bool()
                .ok_or_else(|| format!("{name} is not true or false"))
        };
        // these become the names of folders
        let plain = |name: &str| -> std::result::Result<String, String> {
            let text = text(name)?;
            let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            let good = !text.is_empty() && text.chars().all(fits);
            good.then(|| text.to_owned())
                .ok_or_else(|| format!("{name} is no name"))
        };
        let id = text("id")?;
        parts(id).map_err(|why| why.to_string())?;
        Ok(Move {
            id: id.into(),
            number: plain("number")?,
            comes: flag("comes")?,
            goes: flag("goes")?,
            was: value["was"].as_str().map(str::to_owned),
            kept: (!value["kept"].is_null()).then(|| plain("kept")).transpose()?,
            record: (!value["record"].is_null())
                .then(|| Record::read(&value["record"]))
                .transpose()?,
        })
    }

    /// Where what goes waits until the change counts.
    fn old(&self, app: &App) -> PathBuf {
        app.home().join("library/old").join(&self.number)
    }

    /// Where what comes waits: a skill as it is held, an agent as it is to be.
    fn waits_at(&self, app: &App) -> PathBuf {
        let agent = matches!(parts(&self.id), Ok((Kind::Agent, _)));
        stages(app).join(&self.number).join(if agent { AGENT } else { "files" })
    }

    pub fn step(&self, app: &App, step: usize) -> Result<()> {
        let place = place_of(app, &self.id)?;
        match step {
            0 => {
                private(&app.home().join("library"))?;
                write_note(app, CHANGE, &self.value())
            }
            1 if self.goes => {
                private(&app.home().join("library/old"))?;
                Ok(fs::rename(&place, self.old(app))?)
            }
            2 if self.comes => {
                if there(&place)?.is_some() {
                    return Err(wrong(format!("{} is taken", place.display())));
                }
                if let Some(above) = place.parent() {
                    fs::create_dir_all(above)?;
                }
                Ok(fs::rename(self.waits_at(app), &place)?)
            }
            3 => {
                let mut records = records(app)?;
                match &self.record {
                    Some(record) => records.insert(self.id.clone(), record.clone()),
                    None => records.remove(&self.id),
                };
                write_records(app, &records)
            }
            4 if self.goes => self.lets_go(app),
            5 => Ok(fs::remove_file(app.home().join(CHANGE))?),
            _ => Ok(()),
        }
    }

    /// What went away is kept when the user has changed it, and deleted when not.
    fn lets_go(&self, app: &App) -> Result<()> {
        let old = self.old(app);
        if there(&old)?.is_none() {
            return Ok(());
        }
        let (kind, _) = parts(&self.id)?;
        let same = Now::of(&old, kind)?.is_some_and(|now| Some(now.hash) == self.was);
        let all = match kind {
            Kind::Skill => same,
            Kind::Agent if self.record.is_none() => true,
            Kind::Agent => same & self.carries_over(app)?,
        };
        // one that cannot be deleted or moved stays there: no other change waits for it
        let _ = match &self.kept {
            None if all => fs::remove_dir_all(old).map_err(Error::from),
            _ => self.keeps(app),
        };
        Ok(())
    }

    /// What an agent has beside its package, such as its memory, stays with it. Whether all of that has moved.
    fn carries_over(&self, app: &App) -> Result<bool> {
        let place = place_of(app, &self.id)?;
        let mut all = true;
        for entry in fs::read_dir(self.old(app))? {
            let entry = entry?;
            let name = entry.file_name();
            let is_package = name == SKILLS || files::BOTH.iter().any(|file| name == *file);
            if is_package {
                continue;
            }
            let to = place.join(&name);
            all &= match fs::symlink_metadata(&to) {
                Err(_) => fs::rename(entry.path(), to).is_ok(),
                // the memory, which came with the new one and is not to stay in a copy
                Ok(_) => {
                    let same = matches!((files::own(&entry.path()), files::own(&to)), (Ok(old), Ok(new)) if old == new);
                    same && fs::remove_file(entry.path()).is_ok()
                }
            };
        }
        Ok(all)
    }

    /// Moves what went away to the copies that are kept.
    fn keeps(&self, app: &App) -> Result<()> {
        let name = match &self.kept {
            Some(kept) if fs::symlink_metadata(copies(app)?.join(kept)).is_err() => kept.clone(),
            _ => to_keep(app, parts(&self.id)?.1)?,
        };
        Ok(fs::rename(self.old(app), copies(app)?.join(name))?)
    }

    /// Puts everything back as it was before the first step.
    fn takes_back(&self, app: &App) -> Result<()> {
        let place = place_of(app, &self.id)?;
        let (kind, _) = parts(&self.id)?;
        let is_new = || -> Result<bool> {
            let came = self.comes && !self.waits_at(app).exists();
            // what cannot be a package, such as a link, is not the new one
            let now = Now::of(&place, kind).ok().flatten();
            Ok(came
                && now
                    .zip(self.record.as_ref())
                    .is_some_and(|(now, record)| now.holds(&record.files)))
        };
        let away = self.goes && there(&self.old(app))?.is_some();
        // while the old one is still in its place, the new one has not come
        if (away || !self.goes) && is_new()? {
            let out = self.old(app).with_extension("new");
            private(&app.home().join("library/old"))?;
            fs::rename(&place, &out)?;
            fs::remove_dir_all(out)?;
        }
        if away && fs::symlink_metadata(&place).is_err() {
            if let Some(above) = place.parent() {
                fs::create_dir_all(above)?;
            }
            fs::rename(self.old(app), &place)?;
        } else if away {
            // somebody else has taken the place; what cannot be moved stays where it is
            let _ = self.keeps(app);
        }
        Ok(fs::remove_file(app.home().join(CHANGE))?)
    }
}

/// How a version is called when the user does not want it: by its commit, or by what it says itself.
pub(super) fn marked(record: &Record) -> String {
    match &record.source {
        Source::Git { commit, .. } => commit.clone(),
        _ => record.version.clone(),
    }
}

/// The ids of the skills that the user has in another place, such as `~/.agents` or a plugin. A package of the same
/// name would speak in their place, or they in its.
fn elsewhere(app: &App) -> BTreeSet<String> {
    let found = skills::found(app);
    found.keys().map(|name| id_of(Kind::Skill, name)).collect()
}

/// Writes an agent as it is to be beside the package that is held: with the files that are used, these settings and
/// what it remembers.
fn makes(app: &App, number: &str, files: &[File], settings: &AgentSettings, memory: Option<Vec<u8>>) -> Result<()> {
    let folder = stages(app).join(number).join(AGENT);
    if there(&folder)?.is_some() {
        fs::remove_dir_all(&folder)?; // an addition that was refused
    }
    let mut all: Vec<File> = files
        .iter()
        .filter(|file| used(Kind::Agent, &file.path))
        .cloned()
        .collect();
    for file in all.iter_mut().filter(|file| of_skill(&file.path).is_none()) {
        file.runs = false;
        if file.path == files::BOTH[0] {
            file.bytes = files::written(settings)?.into_bytes();
        }
    }
    all.extend(memory.map(|bytes| File {
        path: files::MEMORY.into(),
        runs: false,
        bytes,
    }));
    write(&folder, &all)
}

/// The first id of this name that no skill has.
fn free(app: &App, name: &str) -> Result<String> {
    let elsewhere = elsewhere(app);
    for id in names(Kind::Skill, name) {
        if there(&place_of(app, &id)?)?.is_none() && !elsewhere.contains(&id) {
            return Ok(id);
        }
    }
    Err(wrong(format!("There are too many packages called {name}")))
}

/// The folder for a new skill of this title. The caller has the lock of the home.
pub(crate) fn free_skill(app: &App, title: &str) -> Result<PathBuf> {
    let name = Some(check::slug(title)).filter(|name| !name.is_empty());
    let name = name.unwrap_or_else(|| format!("skill-{}", random_hex(3)));
    place_of(app, &free(app, &name)?)
}

/// Moves a skill that the library knows nothing of out of the way, to a copy that is kept. The caller has the lock.
pub(crate) fn keep_beside(app: &App, place: &Path) -> Result<()> {
    let name = check::slug(&place.file_name().unwrap_or_default().to_string_lossy());
    let name = if name.is_empty() { "skill" } else { &name };
    Ok(fs::rename(place, copies(app)?.join(to_keep(app, name)?))?)
}

/// The folder for what the user has changed or written and that had to go.
fn copies(app: &App) -> Result<PathBuf> {
    let folder = app.home().join("library/kept");
    private(&app.home().join("library"))?;
    there(&folder)?;
    private(&folder)?;
    Ok(folder)
}

/// A name in `library/kept` that nothing has: that of the package, and the day.
fn to_keep(app: &App, name: &str) -> Result<String> {
    let day = local_time(app.now());
    let first = format!("{name}-{:04}-{:02}-{:02}", day.year, day.month, day.day);
    let more = (2..).map(|n| format!("{first}-{n}"));
    let copies = copies(app)?;
    let is_free = |name: &String| fs::symlink_metadata(copies.join(name)).is_err();
    let mut all = std::iter::once(first.clone()).chain(more);
    all.find(is_free).ok_or_else(|| wrong("no name is free"))
}

/// Installs a package that is held, or puts it in place of the one from the same source. Gives its id. The agents
/// that were chosen get a skill once it is there.
pub fn add(app: &App, number: &str, add: &Add) -> Result<String> {
    for id in &add.agents {
        files::load(app, id)?;
    }
    let change = {
        let _lock = paths::locked(app)?;
        settled(app)?;
        let change = Move::adds(app, number, add)?;
        carry_out(app, &change)?;
        change
    };
    let _ = fs::remove_dir_all(stages(app).join(number));
    if let (Kind::Skill, name) = parts(&change.id)? {
        add.agents.iter().try_for_each(|id| gives(app, id, name))?;
    }
    Ok(change.id)
}

/// Lets an agent use a skill. One that has every skill, or this one, stays as it is.
fn gives(app: &App, id: &str, skill: &str) -> Result<()> {
    let agent = files::load(app, id)?;
    let mut settings = agent.settings;
    match &mut settings.skills {
        Some(skills) if !skills.iter().any(|name| name == skill) => skills.push(skill.into()),
        _ => return Ok(()),
    }
    let save = AgentSave {
        settings,
        instructions: agent.instructions,
        hash: Some(agent.hash),
    };
    files::save(app, Some(id), &save).map(|_| ())
}

/// Removes a skill. What the user has changed in it is kept beside.
pub fn remove(app: &App, id: &str) -> Result<()> {
    if parts(id)?.0 == Kind::Agent {
        // it has chats, schedules and a memory, which nobody was told of here
        return Err(wrong("An agent goes with agent delete <id>"));
    }
    let _lock = paths::locked(app)?;
    settled(app)?;
    carry_out(app, &Move::removes(app, id)?)
}

/// Deletes an agent that came as a package, with all that is known of it here. Whether it was one; also not when the
/// library cannot be read. The caller has the lock of the home.
pub(crate) fn remove_agent(app: &App, id: &str) -> Result<bool> {
    let id = id_of(Kind::Agent, id);
    if !settled(app)
        .and_then(|()| records(app))
        .is_ok_and(|records| records.contains_key(&id))
    {
        return Ok(false);
    }
    carry_out(app, &Move::removes(app, &id)?)?;
    Ok(true)
}

fn carry_out(app: &App, change: &Move) -> Result<()> {
    for step in 0..Move::STEPS {
        if let Err(error) = change.step(app, step) {
            // or the next one does it
            let _ = settled(app);
            return Err(error);
        }
    }
    Ok(())
}

/// Finishes or takes back a change that was stopped half way.
pub fn settle(app: &App) -> Result<()> {
    if fs::symlink_metadata(app.home().join(CHANGE)).is_err() {
        return Ok(());
    }
    let _lock = paths::locked(app)?;
    settled(app)
}

fn settled(app: &App) -> Result<()> {
    let Some(text) = read_optional(&app.home().join(CHANGE))? else {
        return Ok(());
    };
    let value = serde_json::from_str(&text).map_err(|error| error.to_string());
    let change = value.and_then(|value| Move::read(&value));
    let change = change.map_err(|why| wrong(format!("{CHANGE} cannot be used: {why}")))?;
    if records(app)?.get(&change.id) != change.record.as_ref() {
        return change.takes_back(app);
    }
    (4..Move::STEPS).try_for_each(|step| change.step(app, step))
}
