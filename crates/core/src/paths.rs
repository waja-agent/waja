//! Where Waja lives and which config roots apply to a folder.

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use waja_util::fs::{read_optional, write_atomic};
use waja_util::{Error, FileLock, Result};

use crate::App;

mod moved;

pub(crate) use moved::settle;
pub use moved::{global, left};

/// The name of a project's config folder.
pub const DIR: &str = ".waja";

/// The installation: `<home>/app/<version>`.
pub fn root(app: &App) -> PathBuf {
    app.home().join("app").join(app.version())
}

/// How a shell reaches this program: `waja` when the first `waja` on the app's `PATH` is this
/// program, else its full path.
pub fn command(app: &App) -> String {
    let full = app.program().display().to_string();
    let Some(path) = app.env("PATH") else {
        return full;
    };
    let Some(found) = entries(&path)
        .map(|dir| dir.join("waja"))
        .find(|candidate| candidate.is_file())
    else {
        return full;
    };
    match (std::fs::canonicalize(&found), std::fs::canonicalize(app.program())) {
        (Ok(a), Ok(b)) if a == b => "waja".to_string(),
        _ => full,
    }
}

/// The folders of a `PATH` value that can be looked at: non-empty and absolute. A relative entry
/// would mean the process's working folder, which is not the app's.
fn entries(path: &str) -> impl Iterator<Item = &Path> {
    path.split(':').map(Path::new).filter(|dir| dir.is_absolute())
}

/// The program of this name on the app's `PATH`.
pub fn find(app: &App, program: &str) -> Option<PathBuf> {
    let path = app.env("PATH")?;
    let runs = |file: &PathBuf| std::fs::metadata(file).is_ok_and(|about| about.is_file() && about.mode() & 0o111 != 0);
    entries(&path).map(|dir| dir.join(program)).find(runs)
}

/// The user's own config root for a folder, `<home>/config/<the folder's path>/.waja`; without a
/// folder, and for `/`, the [`global`] one.
pub fn personal(app: &App, folder: Option<&Path>) -> PathBuf {
    let folder = folder.unwrap_or(Path::new("/"));
    let relative = folder.strip_prefix("/").unwrap_or(folder);
    if relative.as_os_str().is_empty() {
        return global(app);
    }
    app.home().join("config").join(relative).join(DIR)
}

/// Whether a folder is the home of Waja, by whatever name. What lies there is the user's own and no project's.
pub fn is_home(app: &App, folder: &Path) -> bool {
    same(folder, app.home())
}

/// Whether a folder is a home of Waja: that of this one, `~/.waja`, or any other that was named by `WAJA_HOME`
/// once, by the link that [`moved`] leaves there. The settings and keys there are not those of a project.
pub fn is_a_home(app: &App, folder: &Path) -> bool {
    is_home(app, folder) || same(folder, &app.user_home().join(DIR)) || same(folder, &folder.join("config").join(DIR))
}

fn same(one: &Path, other: &Path) -> bool {
    one == other || matches!((one.canonicalize(), other.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Folders from `cwd` upwards that bring instructions, config or shared skills, closest first.
pub fn projects(app: &App, cwd: Option<&Path>) -> Vec<PathBuf> {
    let cwd = cwd.map_or_else(|| app.cwd(), Path::to_path_buf);
    cwd.ancestors()
        .filter(|d| {
            (d.join("AGENTS.md").is_file() && !is_a_home(app, d))
                || (d.join(DIR).is_dir() && !is_a_home(app, &d.join(DIR)))
                || (*d != app.user_home() && d.join(".agents/skills").is_dir())
        })
        .map(Path::to_path_buf)
        .collect()
}

/// Whether the user trusts what a project folder brings, `None` when not asked yet.
/// `<home>/trust.json` says so by path.
pub fn trust(app: &App, project: &Path) -> Option<bool> {
    let text = read_optional(&app.home().join("trust.json")).ok()??;
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Object(known) => known.get(project.to_string_lossy().as_ref())?.as_bool(),
        _ => None,
    }
}

/// Serializes shared edits of the home folder.
pub fn locked(app: &App) -> Result<FileLock> {
    std::fs::create_dir_all(app.home())?;
    FileLock::exclusive(app.home())
}

/// Keeps the user's answer about a project folder in `<home>/trust.json`, where the folder
/// cannot write it itself.
pub fn set_trust(app: &App, project: &Path, trusted: bool) -> Result<()> {
    set_trust_all(app, &[project.to_path_buf()], trusted)
}

/// As [`set_trust`], one answer for several project folders: it is kept for all of them or, on an
/// error, for none.
pub fn set_trust_all(app: &App, projects: &[PathBuf], trusted: bool) -> Result<()> {
    edit_trust(app, |known| {
        for project in projects {
            known.insert(project.to_string_lossy().into_owned(), Value::Bool(trusted));
        }
    })
}

/// While a worker is in its copy of the folder `from`, the copy is trusted as far as the user trusts the
/// project there, and no further.
pub fn lend_trust(app: &App, from: &Path, copy: &Path) -> Result<()> {
    let lent: Vec<PathBuf> = projects(app, None)
        .into_iter()
        .filter(|project| trust(app, project) == Some(true))
        .filter_map(|project| {
            let below = project.canonicalize().ok()?.strip_prefix(from).ok()?.to_owned();
            // joined to nothing, a path ends in a slash and is another name
            Some(copy.join(below).components().collect())
        })
        .collect();
    if lent.is_empty() {
        return Ok(());
    }
    set_trust_all(app, &lent, true)
}

/// Takes back what [`lend_trust`] gave.
pub fn end_trust(app: &App, copy: &Path) -> Result<()> {
    let text = read_optional(&app.home().join("trust.json"))?;
    let known: Map<String, Value> = text
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if !known.keys().any(|path| Path::new(path).starts_with(copy)) {
        return Ok(());
    }
    edit_trust(app, |known| known.retain(|path, _| !Path::new(path).starts_with(copy)))
}

fn edit_trust(app: &App, change: impl FnOnce(&mut Map<String, Value>)) -> Result<()> {
    let file = app.home().join("trust.json");
    let _lock = locked(app)?;
    let mut known = match read_optional(&file)? {
        None => Map::new(),
        Some(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(known)) => known,
            Ok(_) => return Err(Error::Runtime(format!("Expected a JSON object in {}", file.display()))),
            Err(error) => return Err(Error::Runtime(format!("{}: {error}", file.display()))),
        },
    };
    change(&mut known);
    let text = serde_json::to_string_pretty(&Value::Object(known))?;
    write_atomic(&file, format!("{text}\n").as_bytes())
}

/// Config roots, closest first, ending with the installation. Only skill discovery includes
/// `.agents` after `.waja` at each level.
pub fn roots(app: &App, cwd: Option<&Path>, skills: bool) -> Vec<PathBuf> {
    let cwd = cwd.map_or_else(|| app.cwd(), Path::to_path_buf);
    let trusted: HashSet<PathBuf> = projects(app, Some(&cwd))
        .into_iter()
        .filter(|d| trust(app, d) == Some(true))
        .collect();
    let mut found = Vec::new();
    for d in cwd.ancestors() {
        found.push(personal(app, Some(d)));
        if trusted.contains(d) {
            if !is_a_home(app, &d.join(DIR)) {
                found.push(d.join(DIR));
            }
            if skills && d != app.user_home() {
                found.push(d.join(".agents"));
            }
        }
    }
    if skills {
        found.push(app.user_home().join(".agents"));
    }
    found.push(root(app));
    found.into_iter().filter(|root| root.is_dir()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_the_non_empty_absolute_ones() {
        let found: Vec<&Path> = entries(":bin:/a::./x:/b").collect();
        assert_eq!(found, [Path::new("/a"), Path::new("/b")]);
    }
}
