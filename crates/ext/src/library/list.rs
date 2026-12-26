//! What there is to add, what is installed, and whether there is a newer one of it.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use futures_util::StreamExt;
use futures_util::stream::iter;
use serde_json::Value;
use waja_core::App;
use waja_core::assets::LIBRARY;
use waja_protocol::{Checked, Kind, LibraryItem, Sketch, Source, Words};
use waja_util::remote::Remote;
use waja_util::{Error, Result};

use super::check::{File, check, compared};
use super::source::{Asked, asked};
use super::store::{Now, Record, id_of, parts, place_of, records, sums};
use super::{Held, no_name, stage, stage_from};
use crate::agents::files;

/// The group of what does not come with Waja.
const YOURS: &str = "yours";
/// How many repositories are asked at a time.
const AT_ONCE: usize = 4;

/// A package that comes with Waja.
pub(super) struct Ours {
    /// The kind and the name, such as `skill/write-tests`.
    pub id: String,
    pub files: Vec<File>,
    kind: Kind,
    /// In Thai and in English.
    title: [String; 2],
    says: [String; 2],
    group: String,
    /// It has to change with the files, as the user may have refused the one before. A skill says it itself, and the
    /// list says it of an agent.
    version: String,
    /// What an agent is like.
    sketch: Option<Sketch>,
}

/// The packages that come with Waja. The list is part of the program.
pub(super) fn ours() -> &'static [Ours] {
    static ALL: LazyLock<Vec<Ours>> = LazyLock::new(|| {
        let index = LIBRARY.iter().find(|(name, _)| *name == "index.json");
        let index: Value = serde_json::from_str(index.map_or("", |(_, text)| text)).unwrap_or_default();
        let all = |name: &str| index[name].as_array().cloned().unwrap_or_default();
        let agents = all("agents").into_iter().map(|one| Ours::read(Kind::Agent, &one));
        let skills = all("skills").into_iter().map(|one| Ours::read(Kind::Skill, &one));
        agents.chain(skills).collect()
    });
    &ALL
}

/// The version of a package that comes with Waja.
pub(super) fn version(id: &str) -> &'static str {
    let found = ours().iter().find(|ours| ours.id == id);
    found.map_or("", |ours| &ours.version)
}

impl Ours {
    fn read(kind: Kind, one: &Value) -> Ours {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let both = |value: &Value| [text(&value["th"]), text(&value["en"])];
        let name = text(&one["id"]);
        let folder = format!("{}s/{name}/", kind.code());
        let files = LIBRARY.iter().filter_map(|(path, text)| {
            Some(File {
                path: path.strip_prefix(&folder)?.into(),
                runs: false,
                bytes: text.as_bytes().to_vec(),
            })
        });
        let files: Vec<File> = files.collect();
        let found = check(&files).ok();
        let sketch = found.as_ref().and_then(|found| {
            Some(Sketch {
                look: found.settings.as_ref()?.look.clone(),
                skills: found.skills as u64,
                apps: found.apps.clone(),
            })
        });
        Ours {
            sketch,
            id: id_of(kind, &name),
            kind,
            title: both(&one["title"]),
            says: both(&one["says"]),
            group: text(&one["group"]),
            version: found
                .and_then(|found| found.version)
                .unwrap_or_else(|| text(&one["version"])),
            files,
        }
    }

    /// As one that is not installed.
    fn item(&self) -> LibraryItem {
        let [title, english] = self.title.clone();
        let [says, english_says] = self.says.clone();
        LibraryItem {
            id: self.id.clone(),
            kind: self.kind,
            name: self.id.rsplit('/').next().unwrap_or_default().into(),
            title,
            says,
            english: Some(Words {
                title: english,
                says: english_says,
            }),
            group: self.group.clone(),
            version: self.version.clone(),
            source: Source::Waja { id: self.id.clone() },
            installed: false,
            edited: false,
            newer: None,
            failed: None,
            agent: self.sketch.clone(),
        }
    }
}

/// The packages that come with Waja, and then the others that are installed. Nobody is asked for it.
pub fn listed(app: &App) -> Result<Vec<LibraryItem>> {
    let mut records = records(app)?;
    let mut all = Vec::new();
    for ours in ours() {
        let from = Source::Waja { id: ours.id.clone() };
        let id = records.iter().find(|(_, record)| record.source == from);
        let id = id.map(|(id, _)| id.clone());
        all.push(match id.and_then(|id| records.remove_entry(&id)) {
            Some((id, record)) => installed(app, &id, &record, Some(ours))?,
            None => ours.item(),
        });
    }
    for (id, record) in &records {
        all.push(installed(app, id, record, None)?);
    }
    Ok(all)
}

/// One that is installed, as its files tell it now.
fn installed(app: &App, id: &str, record: &Record, ours: Option<&Ours>) -> Result<LibraryItem> {
    let (kind, name) = parts(id)?;
    // a link in its place is as good as nothing
    let now = Now::of(&place_of(app, id)?, kind).ok().flatten();
    let edited = !now.as_ref().is_some_and(|now| now.holds(&record.files));
    let newer = ours.filter(|ours| sums(&compared(kind, ours.files.clone())) != record.files);
    let newer = newer.map(|ours| ours.version.clone());
    let newer = newer.filter(|version| record.skipped.as_ref() != Some(version));
    let item = LibraryItem {
        id: id.into(),
        kind,
        name: name.into(),
        title: name.into(),
        says: String::new(),
        english: None,
        group: ours.map_or(YOURS, |ours| &ours.group).into(),
        version: record.version.clone(),
        source: record.source.clone(),
        installed: true,
        edited,
        newer,
        failed: None,
        agent: None,
    };
    if kind == Kind::Agent {
        // it is called as the user calls it
        return Ok(match files::load(app, name) {
            Ok(agent) => LibraryItem {
                title: agent.settings.name,
                says: agent.settings.job,
                ..item
            },
            Err(_) => item,
        });
    }
    if let Some(ours) = ours.filter(|_| !edited) {
        let LibraryItem {
            title, says, english, ..
        } = ours.item();
        return Ok(LibraryItem {
            title,
            says,
            english,
            ..item
        });
    }
    let Some(found) = now.and_then(|now| check(&now.files?).ok()) else {
        return Ok(item);
    };
    let title = Some(found.title).filter(|title| !title.is_empty());
    Ok(LibraryItem {
        title: title.unwrap_or(item.title),
        says: found.says,
        ..item
    })
}

/// Looks at an installed package anew, where it came from. `protocol` is what leads there.
pub async fn again(app: &App, id: &str, protocol: &str) -> Result<Checked> {
    let record = records(app)?.remove(id);
    let unknown = || Error::Lookup(format!("Unknown package: {id}"));
    match record.ok_or_else(unknown)?.source {
        Source::Waja { id } => stage(app, &format!("waja:{id}")).await,
        Source::Folder { path } => stage(app, &path).await,
        Source::Git {
            url, branch, folder, ..
        } => {
            leads_there(&url, protocol)?;
            let rest = [branch.unwrap_or_default(), folder].join("/");
            stage_from(app, &url, rest.trim_matches('/'), protocol).await
        }
    }
}

/// Refuses an address in `library.json` that the user could not have given.
fn leads_there(url: &str, protocol: &str) -> Result<()> {
    let good = |found: Asked| matches!(found, Asked::Git { url: same, rest } if same == url && rest.is_empty());
    match protocol {
        "https" if !asked(url).is_ok_and(good) => asked("").map(|_| ()),
        _ => Ok(()),
    }
}

/// The branches and tags of a repository with their commits, and the commit of whoever names none.
type There = (Vec<(String, String)>, Option<String>);

/// The installed packages whose source has changed, and those whose source could not be asked, with the reason.
/// Only the commit of a repository is known by that, not whether anything in the package is new.
pub async fn news(app: &App, protocol: &str) -> Result<Vec<LibraryItem>> {
    let records = records(app)?;
    let mut wanted: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for record in records.values() {
        if let Source::Git { url, branch, .. } = &record.source {
            let wants = wanted.entry(url).or_default();
            match branch {
                None => wants.1 = true,
                Some(branch) if is_commit(branch) => {}
                Some(_) => wants.0 = true,
            }
        }
    }
    wanted.retain(|_, wants| wants.0 || wants.1);
    let mut there: BTreeMap<&str, Result<There>> = BTreeMap::new();
    if !wanted.is_empty() {
        let held = Held::new(app)?;
        let env = app.started_env();
        let all = wanted.into_iter().enumerate().map(|(at, (url, (names, head)))| {
            let (store, env) = (held.folder.join(at.to_string()), &env);
            async move {
                let told = async {
                    leads_there(url, protocol)?;
                    let remote = Remote::open(&store, url, protocol, env).await?;
                    let names = if names { remote.names().await? } else { vec![] };
                    let head = if head { Some(remote.head().await?) } else { None };
                    Ok((names, head))
                };
                (url, told.await)
            }
        });
        there = iter(all).buffer_unordered(AT_ONCE).collect().await;
    }
    let mut items = listed(app)?;
    for item in &mut items {
        let Some(record) = records.get(&item.id).filter(|_| item.installed) else {
            continue;
        };
        if let Source::Git {
            url, branch, commit, ..
        } = &record.source
            && !branch.as_deref().is_some_and(is_commit)
            && let Some(there) = there.get(url.as_str())
        {
            match there.as_ref().map(|there| now(there, branch.as_deref())) {
                Err(why) => item.failed = Some(why.to_string()),
                Ok(None) => item.failed = Some(no_name(branch.as_deref().unwrap_or_default()).to_string()),
                Ok(Some(now)) if now != commit && record.skipped.as_deref() != Some(now) => {
                    item.newer = Some(now[..7].into());
                }
                Ok(Some(_)) => {}
            }
        }
    }
    items.retain(|item| item.newer.is_some() || item.failed.is_some());
    Ok(items)
}

/// The commit that a branch or a tag is on now.
fn now<'a>((names, head): &'a There, branch: Option<&'a str>) -> Option<&'a str> {
    match branch {
        None => head.as_deref(),
        Some(branch) => {
            let named = names.iter().find(|(name, _)| name == branch);
            named.map(|(_, commit)| commit.as_str())
        }
    }
}

/// Whether a link names a commit itself, which never moves.
pub(super) fn is_commit(name: &str) -> bool {
    matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit())
}
