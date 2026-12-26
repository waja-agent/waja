//! Skills from config roots, `.agents` and plugins, read once when a run starts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use waja_core::hooks::{Extras, Plugin, Setup};
use waja_core::{App, config, kernel, paths, plugins};
use waja_util::Result;

use crate::{agent, agents, library};

mod own;

pub use own::{delete, detail, save};

/// How many characters of a description are kept.
pub const DESCRIPTION: usize = 500;

/// A skill: a folder with a `SKILL.md`.
#[derive(Clone)]
pub struct Skill {
    /// Of its `SKILL.md`.
    pub path: PathBuf,
    pub title: String,
    pub description: String,
    /// For extensions; keys start with the extension's name.
    pub extras: Extras,
}

#[derive(Default)]
struct State {
    skills: RefCell<BTreeMap<String, Skill>>,
    /// The only names that the config lets through, if it says so.
    allowed: RefCell<Option<Vec<String>>>,
}

pub const PLUGIN: Plugin = Plugin { id: "skills", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    setup.after(&agent::SECTIONS, 0, |app, call| {
        if !skills(app).is_empty()
            && let Some(sections) = call.result.as_mut()
        {
            let prompt = config::prompt(app, "skills")?.replace("{skills}", &listing(app));
            agent::put(sections, "skills", &prompt);
        }
        Ok(())
    });
    setup.before(&kernel::RUN, 0, |app, _| {
        let mut found = discover(app);
        let allowed = config::load(app)?.get("allowed_skills").cloned();
        let allowed: Option<Vec<String>> = allowed.map(serde_json::from_value).transpose()?;
        if let Some(names) = &allowed {
            found.retain(|key, _| names.contains(key));
        }
        let state = app.state::<State>();
        *state.skills.borrow_mut() = found;
        *state.allowed.borrow_mut() = allowed;
        Ok(())
    });
    Ok(())
}

/// The lines of a text as Python's `splitlines` cuts them.
fn lines(text: &str) -> Vec<&str> {
    const BREAKS: [char; 10] = [
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    let mut found = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if !BREAKS.contains(&c) {
            continue;
        }
        found.push(&text[start..at]);
        start = at + c.len_utf8();
        if c == '\r' && chars.next_if(|(_, next)| *next == '\n').is_some() {
            start += 1;
        }
    }
    if start < text.len() {
        found.push(&text[start..]);
    }
    found
}

/// What stands between the `---` lines a markdown file starts with, and the text below them. Only a line
/// ends it, as a value may hold a `---` too.
pub(crate) fn parts(text: &str) -> Option<(&str, &str)> {
    let above = text.strip_prefix("---")?;
    let (above, end) = above.split_at(above.find("\n---")? + 1);
    Some((above, end.split_once('\n').unwrap_or_default().1))
}

/// The `key: value` pairs between the `---` lines a markdown file starts with; indented lines
/// continue a value.
pub fn frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut key = String::new();
    let open = || text.strip_prefix("---").unwrap_or_default();
    let between = parts(text).map_or_else(open, |(above, _)| above);
    for line in lines(between) {
        if line.chars().next().is_some_and(char::is_whitespace) && !key.is_empty() {
            if let Some((_, value)) = found.iter_mut().find(|(have, _)| *have == key) {
                value.push(' ');
                value.push_str(line);
            }
        } else if let Some((name, value)) = line.split_once(':') {
            key = name.to_string();
            // A block marker is not text.
            let value = if matches!(value.trim().strip_prefix(['>', '|']), Some("" | "+" | "-")) {
                ""
            } else {
                value
            };
            match found.iter_mut().find(|(have, _)| *have == key) {
                Some((_, old)) => *old = value.to_string(),
                None => found.push((key.clone(), value.to_string())),
            }
        }
    }
    found
        .into_iter()
        .map(|(key, value)| {
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            (key.trim().to_string(), unquoted(&value).to_string())
        })
        .collect()
}

/// A value without the quotation marks around it. One that only begins or ends with some keeps them.
fn unquoted(value: &str) -> &str {
    let inner = |mark| value.strip_prefix(mark)?.strip_suffix(mark);
    inner('"').or_else(|| inner('\'')).unwrap_or(value)
}

/// Top-level skills by folder name. Closer roots win over farther ones and plugins.
pub fn discover(app: &App) -> BTreeMap<String, Skill> {
    // one that was being changed when a program was stopped is there again; else it is looked at as it is
    let _ = library::settle(app);
    found(app)
}

/// As [`discover`], for whoever is changing one.
pub(crate) fn found(app: &App) -> BTreeMap<String, Skill> {
    let mut folders = plugins::folders(app, "skills");
    folders.extend(
        paths::roots(app, None, true)
            .into_iter()
            .rev()
            .map(|root| root.join("skills")),
    );
    let mut found = BTreeMap::new();
    for folder in folders {
        within(&folder, &mut found);
    }
    found
}

/// Adds the skills in a folder, each in place of one that has its name.
fn within(folder: &Path, found: &mut BTreeMap<String, Skill>) {
    let mut children: Vec<PathBuf> = std::fs::read_dir(folder)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    children.sort();
    for child in children {
        let path = child.join("SKILL.md");
        let Some(name) = child.file_name().map(|name| name.to_string_lossy().into_owned()) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue; // not text: left out
        };
        let meta = frontmatter(&text);
        let title = meta
            .get("name")
            .filter(|name| !name.is_empty())
            .unwrap_or(&name)
            .clone();
        let description = meta
            .get("description")
            .map(|description| description.chars().take(DESCRIPTION).collect())
            .unwrap_or_default();
        found.insert(
            name,
            Skill {
                path,
                title,
                description,
                extras: Extras::new(),
            },
        );
    }
}

/// The skills that only the agent of this chat has. Nobody has given them to those that it calls.
fn of_agent(app: &App) -> BTreeMap<String, Skill> {
    let mut found = BTreeMap::new();
    if let Some(folder) = agents::own_skills(app) {
        within(&folder, &mut found);
    }
    if let Some(allowed) = &*app.state::<State>().allowed.borrow() {
        found.retain(|key, _| allowed.contains(key));
    }
    found
}

/// The skills by folder name that this chat may use; empty until a run starts, but for those of its agent.
pub fn skills(app: &App) -> BTreeMap<String, Skill> {
    let mut found = app.state::<State>().skills.borrow().clone();
    agents::keep_skills(app, &mut found);
    found.extend(of_agent(app));
    found
}

/// Whether there is a skill of this name, whether or not the agent of the chat may use it.
pub(crate) fn exists(app: &App, name: &str) -> bool {
    app.state::<State>().skills.borrow().contains_key(name) || of_agent(app).contains_key(name)
}

/// The skills as text for the system prompt, one per line: path of the `SKILL.md`, title,
/// description.
pub fn listing(app: &App) -> String {
    skills(app)
        .values()
        .map(|skill| format!("{} | {} | {}", skill.path.display(), skill.title, skill.description))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Read only catalogued skills and regular files under their references directory.
pub(crate) fn load(app: &App, args: &config::Settings) -> Result<crate::tools::ToolResult> {
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::MetadataExt,
        path::{Component, Path},
    };
    use waja_util::Error;
    let invalid =
        || Error::Runtime("Choose a listed skill and a regular reference within its references folder".into());
    let name = args.get("name").and_then(|v| v.as_str()).ok_or_else(invalid)?;
    let skill = skills(app).remove(name).ok_or_else(invalid)?;
    let root = skill.path.parent().ok_or_else(invalid)?;
    let refs = root.join("references");
    let mut index = Vec::new();
    if !refs.is_symlink() && refs.is_dir() {
        let mut dirs = vec![refs.clone()];
        let mut budget = 512;
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir)?.flatten().take(budget) {
                budget -= 1;
                let path = entry.path();
                let ty = entry.file_type()?;
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if ty.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if ty.is_file()
                    && let Ok(p) = path.strip_prefix(&refs)
                    && let Some(s) = p.to_str()
                    && !crate::gate::protected(s)
                    && !crate::gate::secret(s)
                {
                    index.push(s.to_owned());
                }
            }
            if budget == 0 {
                break;
            }
        }
        index.sort();
    }
    let mut file = skill.path.clone();
    if let Some(value) = args.get("reference") {
        let id = value.as_str().ok_or_else(invalid)?;
        if !index.iter().any(|s| s == id) || Path::new(id).components().any(|p| !matches!(p, Component::Normal(_))) {
            return Err(invalid());
        }
        file = refs.join(id);
    }
    let meta = file.symlink_metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.len() > 65536
        || !file.canonicalize()?.starts_with(root.canonicalize()?)
    {
        return Err(invalid());
    }
    let text = fs::read_to_string(file)?;
    Ok(crate::tools::ToolResult::text(
        json!({"name":name,"content":text,"references":index}).to_string(),
    ))
}

/// Named references use the same trusted roots as commands. Home scripts
/// are readable text only. No action is implied by opening one.
pub(crate) fn references(app: &App) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    let home = app.home().join("memory");
    let mut roots = Vec::new();
    if !home.is_symlink() {
        roots.push(("docs/", home.join("docs")));
        roots.push(("scripts/", home.join("scripts")));
    }
    roots.extend(
        paths::roots(app, None, false)
            .into_iter()
            .rev()
            .map(|r| ("", r.join("references"))),
    );
    for (prefix, dir) in roots {
        if dir.is_symlink() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten().take(128) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.')
                || name.len() > 100
                || name.contains(char::is_control)
                || crate::gate::protected(&name)
                || crate::gate::secret(&name)
            {
                continue;
            }
            if entry.file_type().is_ok_and(|ty| ty.is_file()) {
                found.insert(format!("{prefix}{name}"), entry.path());
            }
        }
    }
    found
}
pub(crate) fn reference(app: &App, args: &config::Settings) -> Result<crate::tools::ToolResult> {
    use std::os::unix::fs::MetadataExt;
    let mut map = references(app);
    let err = || waja_util::Error::Runtime("Expected a listed reference under 64 KiB".into());
    let Some(name) = args.get("name").and_then(serde_json::Value::as_str) else {
        return Ok(crate::tools::ToolResult::text(serde_json::to_string(
            &map.keys().take(256).collect::<Vec<_>>(),
        )?));
    };
    let file = map.remove(name).ok_or_else(err)?;
    let meta = file.symlink_metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > 65536 {
        return Err(err());
    }
    let body = std::fs::read_to_string(file)?;
    if crate::tools::store::sensitive(&body) {
        return Err(err());
    }
    Ok(crate::tools::ToolResult::text(
        serde_json::json!({"reference":name,"untrusted_text":body}).to_string(),
    ))
}
