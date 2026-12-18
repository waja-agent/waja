//! Skills from config roots, `.agents` and plugins, read once when a run starts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use waja_core::hooks::{Extras, Plugin, Setup};
use waja_core::{App, config, kernel, paths, plugins};
use waja_util::Result;

use crate::agent;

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
        let found = discover(app);
        *app.state::<State>().skills.borrow_mut() = found;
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

/// The `key: value` pairs between the `---` lines a markdown file starts with; indented lines
/// continue a value.
pub fn frontmatter(text: &str) -> BTreeMap<String, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut key = String::new();
    let between = text
        .strip_prefix("---")
        .map_or("", |rest| rest.split("---").next().unwrap_or_default());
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
            (key.trim().to_string(), value.trim_matches(['"', '\'']).to_string())
        })
        .collect()
}

/// Top-level skills by folder name. Closer roots win over farther ones and plugins.
pub fn discover(app: &App) -> BTreeMap<String, Skill> {
    let mut folders = plugins::folders(app, "skills");
    folders.extend(
        paths::roots(app, None, true)
            .into_iter()
            .rev()
            .map(|root| root.join("skills")),
    );
    let mut found = BTreeMap::new();
    for folder in folders {
        let mut children: Vec<PathBuf> = std::fs::read_dir(&folder)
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
    found
}

/// The skills by folder name; empty until a run starts.
pub fn skills(app: &App) -> BTreeMap<String, Skill> {
    app.state::<State>().skills.borrow().clone()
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
