//! Context: the AGENTS.md files that apply to the working directory.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, config, paths};
use waja_util::{Error, Result};

use crate::{agent, chat};
use waja_util::hash::sha256_hex;

pub const PLUGIN: Plugin = Plugin { id: "context", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    setup.after(&agent::SECTIONS, 0, |app, call| {
        let found = text(app)?;
        if !found.is_empty()
            && let Some(sections) = call.result.as_mut()
        {
            agent::put(
                sections,
                "context",
                &config::prompt(app, "context")?.replace("{files}", &found),
            );
        }
        if let Some(sections) = call.result.as_mut() {
            nested(app, sections)?;
        }
        Ok(())
    });
    Ok(())
}

/// The AGENTS.md files that apply, closest first: per folder from `cwd` (the app's by default) up
/// to `/` the user's own, then, of a trusted project folder, its `.waja` and itself.
pub fn files(app: &App, cwd: Option<&Path>) -> Vec<PathBuf> {
    let cwd = cwd.map_or_else(|| app.cwd(), Path::to_path_buf);
    let trusted: HashSet<PathBuf> = paths::projects(app, Some(&cwd))
        .into_iter()
        .filter(|project| paths::trust(app, project) == Some(true))
        .collect();
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in cwd.ancestors() {
        let mut folders = vec![paths::personal(app, Some(dir))];
        if trusted.contains(dir) {
            if !paths::is_a_home(app, &dir.join(paths::DIR)) {
                folders.push(dir.join(paths::DIR)); // the one of the home is for all folders
            }
            folders.push(dir.to_path_buf());
        }
        for folder in folders {
            let file = folder.join("AGENTS.md");
            if file.is_file() && !found.contains(&file) {
                found.push(file);
            }
        }
    }
    found
}

/// The AGENTS.md files as one text for the system prompt, each in a tag with its path, the
/// closest last. A file that cannot be read fails it, naming the file.
pub fn text(app: &App) -> Result<String> {
    let mut parts = Vec::new();
    for file in files(app, None).into_iter().rev() {
        let content =
            std::fs::read_to_string(&file).map_err(|error| Error::Runtime(format!("{}: {error}", file.display())))?;
        parts.push(format!(
            "<file path=\"{}\">\n{}\n</file>",
            file.display(),
            content.trim()
        ));
    }
    Ok(parts.join("\n\n"))
}

// Persist directories, never a trust decision. Re-check on resume and compaction.
const NESTED: &str = "instruction_dirs";
const MAX_INSTRUCTIONS: u64 = 512 * 1024;

fn visited_dirs(app: &App) -> Vec<PathBuf> {
    chat::meta(app)
        .get(NESTED)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

pub(crate) fn visited(app: &App, file: &Path) -> Result<()> {
    if chat::open_id(app).is_none() {
        return Ok(());
    }
    let root = app.cwd().canonicalize()?;
    let mut dirs = visited_dirs(app);
    let previous = dirs.len();
    for dir in file.ancestors().skip(1).take_while(|d| *d != root) {
        if dirs.len() >= 64 {
            break;
        }
        if !dirs.iter().any(|d| d == dir) && dir.starts_with(&root) && candidates(app, dir).iter().any(|p| p.is_file())
        {
            dirs.push(dir.to_owned());
        }
    }
    if previous != dirs.len() {
        chat::update(app, NESTED, Some(serde_json::to_value(&dirs)?))?;
    }
    if !dirs.is_empty() {
        agent::renew(app)?;
    }
    Ok(())
}

fn candidates(app: &App, dir: &Path) -> Vec<PathBuf> {
    let mut files = vec![paths::personal(app, Some(dir)).join("AGENTS.md")];
    if paths::trust(app, dir) == Some(true) {
        if !paths::is_a_home(app, &dir.join(paths::DIR)) {
            files.push(dir.join(paths::DIR).join("AGENTS.md"));
        }
        files.push(dir.join("AGENTS.md"));
    }
    files
}

fn nested(app: &App, sections: &mut Vec<(String, String)>) -> Result<()> {
    let mut dirs = visited_dirs(app);
    if dirs.is_empty() {
        return Ok(());
    }
    let root = app.cwd().canonicalize()?;
    dirs.sort();
    let mut budget = MAX_INSTRUCTIONS;
    for dir in dirs {
        if dir == root || !dir.starts_with(&root) || dir.canonicalize().ok().as_ref() != Some(&dir) {
            continue;
        }
        for file in candidates(app, &dir) {
            if !file.is_file() || file.canonicalize().ok().as_ref() != Some(&file) || file.metadata()?.len() > budget {
                continue;
            }
            let content = std::fs::read_to_string(&file)?;
            if content.len() as u64 > budget {
                continue;
            }
            budget -= content.len() as u64;
            let name = sha256_hex(file.as_os_str().as_encoded_bytes());
            agent::put(
                sections,
                &format!("instructions_{}", &name[..16]),
                &format!(
                    "Only for files under {}. More specific instructions take precedence. From {}\n{}",
                    dir.display(),
                    file.display(),
                    content.trim()
                ),
            );
        }
    }
    Ok(())
}
