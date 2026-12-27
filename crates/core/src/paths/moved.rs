//! The user's own config root for all folders is the home of Waja itself. Earlier versions had it in
//! `<home>/config/.waja`: what lies there moves into the home, and a link stays for those versions, which may
//! use the same home.

use std::cell::{OnceCell, RefCell};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use waja_util::fs::{create_private_dir, set_private};
use waja_util::id::random_hex;
use waja_util::{Error, Result};

use super::{DIR, locked, same};
use crate::App;

/// What cannot stay at its name when the config moves is laid in this folder of `<home>/config`; the next one
/// has a number too.
const ASIDE: &str = ".waja-before";
/// The link, until it is at its place.
const LINK: &str = ".waja-link";
/// How the Finder shows a folder. Nobody misses it.
const FINDER: &str = ".DS_Store";
/// What a config root has.
const ROOT: [&str; 9] = [
    "config.json",
    ".env",
    "AGENTS.md",
    "skills",
    "prompts",
    "plugins",
    "commands",
    "references",
    "extensions",
];
/// Whoever keeps these files in a repository would have the keys and the chats of the home in it too, with the
/// next `git add`.
const REPOSITORY: [&str; 4] = [".git", ".hg", ".jj", ".svn"];
/// What the home has for itself. In the old place such a name meant nothing, and in the home it would.
const HOME: [&str; 17] = [
    "agents",
    "app",
    "apps.json",
    "chats",
    "claude-code-quota.json",
    "claude-code.json",
    "config",
    "keeper.json",
    "library",
    "library.json",
    "locks",
    "mcp-auth",
    "memory",
    "model-auth",
    "rooms",
    "trust.json",
    "worktrees",
];

#[derive(Default)]
struct State {
    global: OnceCell<PathBuf>,
    why: RefCell<Option<String>>,
}

/// The old place, as it is on disk.
enum Old {
    Nothing,
    /// The link that leads to the home.
    Link,
    Folder,
    /// It leads out of the home: the user keeps the files somewhere else.
    Elsewhere,
}

fn config(app: &App) -> PathBuf {
    app.home().join("config")
}

fn old(app: &App) -> PathBuf {
    config(app).join(DIR)
}

fn look(app: &App) -> Old {
    let old = old(app);
    match old.symlink_metadata() {
        Ok(about) if about.is_dir() || about.is_symlink() => {}
        _ => return Old::Nothing,
    }
    match (old.canonicalize(), app.home().canonicalize()) {
        (Ok(real), Ok(home)) if real == home => Old::Link,
        (Ok(real), Ok(home)) if real == home.join("config").join(DIR) => Old::Folder,
        _ => Old::Elsewhere, // also when it leads to what is not there now, as on a disk that is not connected
    }
}

/// The user's own config root for all folders: the home. It is the old place when that could not be moved or
/// leads to somewhere else by a link of the user. An app keeps to the one it found first.
pub fn global(app: &App) -> PathBuf {
    let state = app.state::<State>();
    let found = state.global.get_or_init(|| match look(app) {
        Old::Nothing | Old::Link => app.home().to_path_buf(),
        Old::Folder | Old::Elsewhere => old(app),
    });
    found.clone()
}

/// Moves what lies in the old place into the home, once, and sees to it that the old place leads to the home:
/// an earlier version would begin anew there. On an error all is as before and is used there.
pub(crate) fn settle(app: &App) {
    if matches!(look(app), Old::Link | Old::Elsewhere) {
        return;
    }
    let done = locked(app).and_then(|_lock| {
        let link = config(app).join(LINK);
        if link.is_symlink() {
            fs::remove_file(&link)?; // of a program that was stopped
        }
        match look(app) {
            Old::Folder => go(app),
            Old::Nothing => lead(app),
            _ => Ok(()), // another program was faster
        }
    });
    // without the link alone, nothing is lost here
    if let (Err(error), Old::Folder) = (done, look(app)) {
        *app.state::<State>().why.borrow_mut() = Some(error.to_string());
    }
}

/// Only the link, where nothing is.
fn lead(app: &App) -> Result<()> {
    fs::create_dir_all(config(app))?;
    if config(app).canonicalize()? == app.home().canonicalize()?.join("config") {
        symlink("..", old(app))?;
    }
    Ok(())
}

/// What was renamed, to be taken back when a later step fails.
#[derive(Default)]
struct Moved(Vec<(PathBuf, PathBuf)>);

impl Moved {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)?;
        self.0.push((from.to_path_buf(), to.to_path_buf()));
        Ok(())
    }

    fn back(self) {
        for (from, to) in self.0.iter().rev() {
            let _ = fs::rename(to, from);
        }
    }
}

/// The settings last: until then a program of an earlier version finds them.
fn order(names: &mut [OsString]) {
    names.sort_by_key(|name| (name == ".env", name == "config.json", name.clone()));
}

fn go(app: &App) -> Result<()> {
    let (old, home, link, aside) = (old(app), app.home(), config(app).join(LINK), free(app));
    let mut names = names(&old)?;
    if let Some(repository) = REPOSITORY.iter().find(|name| names.iter().any(|there| there == *name)) {
        return Err(Error::Runtime(format!(
            "there is a repository ({repository}), which would take in the keys and the chats of the home. \
             To hear no more of this, keep the folder somewhere else and lay a link to it here"
        )));
    }
    lead_on(&old, 0)?;
    for secret in [".env", "config.json"].map(|name| old.join(name)) {
        // the folder may have kept others out, and the home need not
        if secret.symlink_metadata().is_ok_and(|about| about.is_file()) {
            set_private(&secret)?;
        }
    }
    order(&mut names);
    create_private_dir(&aside)?;
    let mut moved = Moved::default();
    let mut needless = Vec::new();
    let done = (|| -> io::Result<()> {
        symlink("..", &link)?;
        for name in &names {
            let (from, to, beside) = (old.join(name), home.join(name), aside.join(name));
            if is_of_home(name) || name == FINDER {
                moved.rename(&from, &beside)?;
                continue;
            }
            if to.symlink_metadata().is_ok() {
                // one may be a link to the other, and would lead to itself
                let twice = same(&from, &to);
                if twice {
                    needless.push(beside.clone());
                }
                if twice && from.is_symlink() {
                    moved.rename(&from, &beside)?;
                    continue;
                }
                moved.rename(&to, &beside)?; // what lies in the old place is what was used
            }
            moved.rename(&from, &to)?;
        }
        fs::remove_dir(&old)?;
        fs::rename(&link, &old)
    })();
    if done.is_err() {
        if old.symlink_metadata().is_err() {
            let _ = create_private_dir(&old);
        }
        moved.back();
        let _ = fs::remove_file(&link);
    } else {
        needless.push(aside.join(FINDER));
        for file in needless {
            let _ = fs::remove_file(file);
        }
    }
    let _ = fs::remove_dir(&aside); // when nothing is in it
    Ok(done?)
}

/// Also in other letters: the disk of a Mac takes them for the same.
fn is_of_home(name: &OsStr) -> bool {
    HOME.iter().any(|own| name.eq_ignore_ascii_case(own))
}

fn names(folder: &Path) -> io::Result<Vec<OsString>> {
    fs::read_dir(folder)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect()
}

/// A relative link that leads out of the old place gets the full path of where it leads: it is about to lie
/// somewhere else. That is right before the move as well as after it. `depth` is that of `folder` in the old
/// place.
fn lead_on(folder: &Path, depth: usize) -> Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            lead_on(&path, depth + 1)?;
        } else if kind.is_symlink() {
            let target = fs::read_link(&path)?;
            if leads_out(&target, depth) {
                let new = path.with_file_name(format!(".link.{}.tmp", random_hex(8)));
                symlink(full(&folder.canonicalize()?, &target), &new)?;
                fs::rename(&new, &path)?;
            }
        }
    }
    Ok(())
}

/// Whether a relative path goes above the old place at any point.
fn leads_out(target: &Path, mut depth: usize) -> bool {
    if target.is_absolute() {
        return false;
    }
    for step in target.components() {
        match step {
            Component::ParentDir if depth == 0 => return true,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            _ => {}
        }
    }
    false
}

/// The full path of `target` from `folder`, which has no links in it, and no step back in the path.
fn full(folder: &Path, target: &Path) -> PathBuf {
    let mut path = folder.to_path_buf();
    for step in target.components() {
        match step {
            Component::ParentDir => {
                path.pop();
            }
            Component::Normal(name) => path.push(name),
            _ => {}
        }
    }
    match folder.join(target).canonicalize() {
        // a step back behind a link goes on from where that leads
        Ok(real) if path.canonicalize().ok().as_ref() != Some(&real) => real,
        _ => path,
    }
}

/// The first name for what is laid aside that is not taken.
fn free(app: &App) -> PathBuf {
    let numbered = (2..).map(|n| format!("{ASIDE}-{n}"));
    std::iter::once(ASIDE.to_string())
        .chain(numbered)
        .map(|name| config(app).join(name))
        .find(|path| path.symlink_metadata().is_err())
        .expect("there is always a further number")
}

/// What the user should know of the move: that it could not be done, or which files are not used.
pub fn left(app: &App) -> Option<String> {
    let (old, home) = (old(app), app.home());
    if let Some(why) = app.state::<State>().why.borrow().as_ref() {
        return Some(format!(
            "The settings in {} could not be moved to {} and are used where they are: {why}",
            old.display(),
            home.display()
        ));
    }
    if matches!(look(app), Old::Elsewhere) {
        let unused: Vec<PathBuf> = ROOT.map(|name| home.join(name)).into_iter().collect();
        let unused = told(
            unused
                .into_iter()
                .filter(|path| path.symlink_metadata().is_ok())
                .collect(),
        )?;
        return Some(format!(
            "Not used: {unused}. {} is a link of yours, and what it leads to is used.",
            old.display()
        ));
    }
    let mut aside = Vec::new();
    for folder in names(&config(app)).unwrap_or_default() {
        if folder.to_string_lossy().starts_with(ASIDE) {
            let folder = config(app).join(folder);
            let names = names(&folder).unwrap_or_default();
            aside.extend(
                names
                    .iter()
                    .filter(|name| *name != FINDER)
                    .map(|name| folder.join(name)),
            );
        }
    }
    let aside = told(aside)?;
    Some(format!(
        "Not used, and laid aside when the settings moved to {}: {aside}. Take over what you need, then remove them.",
        home.display()
    ))
}

/// The paths as a list, or nothing for none.
fn told(mut paths: Vec<PathBuf>) -> Option<String> {
    paths.sort();
    let paths: Vec<String> = paths.iter().map(|path| path.display().to_string()).collect();
    (!paths.is_empty()).then(|| paths.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_go_last() {
        let mut names = [".env", "zeta", "config.json", "AGENTS.md", ".DS_Store"].map(OsString::from);
        order(&mut names);
        assert_eq!(names, [".DS_Store", "AGENTS.md", "zeta", "config.json", ".env"]);
    }

    #[test]
    fn a_path_leads_out_when_it_does_so_on_the_way() {
        for (target, depth, out) in [
            ("a", 0, false),
            ("./a/..", 0, false),
            ("../a", 0, true),
            ("../a", 1, false),
            ("../../a", 1, true),
            ("a/../../b", 0, true),
            ("a/../../b/c/d", 0, true),
            ("/a", 0, false),
        ] {
            assert_eq!(leads_out(Path::new(target), depth), out, "{target} at {depth}");
        }
    }

    #[test]
    fn what_was_renamed_goes_back() {
        let dir = waja_util::TempDir::new("waja-moved").unwrap();
        let at = |name: &str| dir.path().join(name);
        fs::write(at("old"), "old").unwrap();
        fs::write(at("new"), "new").unwrap();
        let mut moved = Moved::default();
        moved.rename(&at("new"), &at("aside")).unwrap();
        moved.rename(&at("old"), &at("new")).unwrap();
        assert!(moved.rename(&at("nothing"), &at("x")).is_err());
        moved.back();
        assert_eq!(fs::read_to_string(at("old")).unwrap(), "old");
        assert_eq!(fs::read_to_string(at("new")).unwrap(), "new");
        assert!(!at("aside").exists());
    }
}
