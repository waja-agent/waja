//! What the gate knows of the disk: where a command runs, and the names of what lies there. It never
//! looks into a file.

use std::path::{Path, PathBuf};

use crate::gate::secret;

/// Hidden files that hold no keys and lie about in many folders.
const HARMLESS: &[&str] = &[".gitignore", ".gitkeep", ".gitattributes", ".editorconfig", ".DS_Store"];

/// Whether a hidden file of this name is one of those.
pub(crate) fn is_harmless(name: &str) -> bool {
    HARMLESS.contains(&name)
}

/// Where a command runs. All folders are as the system knows them, without links.
#[derive(Clone, Debug)]
pub struct Place {
    /// The folder of the chat.
    chat: PathBuf,
    /// The folder of the shell; `None` when nobody can tell.
    now: Option<PathBuf>,
    /// What `~` stands for.
    home: Option<PathBuf>,
    /// Whether `grep` may go through a folder that it is given without an option for it, as in the shell of
    /// another program.
    digs: bool,
}

impl Place {
    pub fn new(chat: &Path, now: Option<PathBuf>, home: Option<PathBuf>) -> Place {
        Place {
            chat: chat.canonicalize().unwrap_or_else(|_| chat.to_path_buf()),
            now: now.and_then(|now| folder(&now)),
            home,
            digs: false,
        }
    }

    pub(crate) fn digging(self, digs: bool) -> Place {
        Place { digs, ..self }
    }

    /// Whether `grep` goes through one of these by itself.
    pub(crate) fn digs(&self, names: &[&str]) -> bool {
        let is_folder = |name: &&str| self.at(name, true).is_some_and(|path| path.is_dir());
        self.digs && names.iter().any(is_folder)
    }

    /// The same after a `cd` that surely runs; `tilde` tells whether the shell puts the home in place
    /// of a `~`. A folder that is not there leads nowhere.
    pub(crate) fn moved(&self, to: Option<&str>, tilde: bool) -> Place {
        let there = self.at(to.unwrap_or("~"), tilde || to.is_none());
        Place {
            now: there.and_then(|there| folder(&there)),
            ..self.clone()
        }
    }

    /// What a path of a command stands for here.
    fn at(&self, path: &str, tilde: bool) -> Option<PathBuf> {
        match path.strip_prefix('~').filter(|_| tilde) {
            Some(rest) => Some(self.home.as_ref()?.join(rest.trim_start_matches('/'))),
            None => Some(self.now.as_ref()?.join(path)),
        }
    }

    /// The same when it is not sure where the shell is.
    pub(crate) fn lost(&self) -> Place {
        Place {
            now: None,
            ..self.clone()
        }
    }

    /// Whether the shell is in the folder of the chat or below it.
    pub(crate) fn is_the_chats(&self) -> bool {
        self.now.as_ref().is_some_and(|now| now.starts_with(&self.chat))
    }

    /// The way to the shell's folder: from the folder of the chat, or else the whole of it.
    pub(crate) fn way(&self) -> Option<String> {
        Some(self.way_to(self.now.as_ref()?))
    }

    /// The same for where a path leads that a command names, its links followed; `None` when nothing is
    /// there.
    pub(crate) fn leads_to(&self, path: &str, tilde: bool) -> Option<String> {
        Some(self.way_to(&self.at(path, tilde)?.canonicalize().ok()?))
    }

    fn way_to(&self, path: &Path) -> String {
        let way = path.strip_prefix(&self.chat).unwrap_or(path);
        way.to_string_lossy().into_owned()
    }

    /// Whether nothing that may hold keys lies at `path` or below it, by its name, but for folders
    /// named in `without`. `left` is how many names may still be looked at.
    pub(crate) fn is_harmless(&self, path: &str, without: &[&str], left: &mut usize) -> bool {
        let found = self
            .now
            .as_ref()
            .and_then(|now| Some((now, now.join(path).canonicalize().ok()?)));
        let Some((now, root)) = found else {
            return false;
        };
        if !root.starts_with(now) {
            return false; // a link out of this folder
        }
        let mut folders = vec![root];
        while let Some(folder) = folders.pop() {
            if !folder.is_dir() {
                continue; // a file that was named
            }
            let Ok(entries) = folder.read_dir() else {
                return false;
            };
            for entry in entries {
                let Some(entry) = entry.ok().filter(|_| *left > 0) else {
                    return false;
                };
                *left -= 1;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                // a search follows no link that it meets on its way
                let goes_on = entry.file_type().is_ok_and(|kind| kind.is_dir());
                if goes_on && without.contains(&name.as_ref()) {
                    continue;
                }
                if secret(&name) || name.starts_with('.') && !is_harmless(&name) {
                    return false;
                }
                if goes_on {
                    folders.push(entry.path());
                }
            }
        }
        true
    }
}

/// A folder without links, if it is one.
fn folder(path: &Path) -> Option<PathBuf> {
    path.canonicalize().ok().filter(|path| path.is_dir())
}
