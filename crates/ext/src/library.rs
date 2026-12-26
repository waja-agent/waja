//! Packages: skills and whole agents that somebody else made. One is read into a place of its own below the home
//! of Waja, looked through, and shown. Nothing of it is run, and nothing of it is installed by that.

pub mod check;
mod list;
pub mod source;
mod store;

pub use list::{again, listed, news};
pub use store::{Move, Record, add, edited, records, remove, settle};
pub(crate) use store::{free_skill, keep_beside, remove_agent, unchanged};

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use waja_core::{App, paths};
use waja_protocol::{Checked, FoundFile, Kind, Source};
use waja_util::fs::{create_private_dir, write_atomic};
use waja_util::id::random_hex;
use waja_util::remote::{Mode, Remote};
use waja_util::{Error, Result};

use crate::tools::store::private;
use check::{BYTES, FILES, File, Found, Refused, check, is_script, left_out, used};
use source::{Asked, asked, split};

/// How long a package is held that nobody adds.
const HELD: Duration = Duration::from_secs(60 * 60);
/// The largest file that is shown.
const SHOWN: usize = 64 * 1024;

/// Reads a package from where the user says, looks through it and holds it.
pub async fn stage(app: &App, text: &str) -> Result<Checked> {
    match asked(text)? {
        Asked::Git { url, rest } => stage_from(app, &url, &rest, "https").await,
        Asked::Folder(path) => {
            let there = match path.strip_prefix("~") {
                Ok(below) => app.user_home().join(below),
                Err(_) => path.clone(),
            };
            let there = there.canonicalize().ok().filter(|there| there.is_dir());
            let there = there.ok_or_else(|| Error::Runtime(format!("There is no folder {}", path.display())))?;
            // removed later, the only copy would go
            let ours = [paths::personal(app, None).join("skills"), app.home().join("agents")];
            let mut ours = ours.iter().filter_map(|ours| ours.canonicalize().ok());
            if ours.any(|ours| there.starts_with(ours)) {
                let there = there.display();
                return Err(Error::Runtime(format!("Waja uses this folder already: {there}")));
            }
            let files = walk(&there, false)?;
            let path = there.display().to_string();
            Held::new(app)?.shows(app, Source::Folder { path }, &files)
        }
        Asked::Waja(id) => {
            let ours = list::ours().iter().find(|ours| ours.id == id);
            let ours = ours.ok_or_else(|| Error::Lookup(format!("Unknown package: {id}")))?;
            Held::new(app)?.shows(app, Source::Waja { id }, &ours.files)
        }
    }
}

/// As [`stage`], from a repository that `protocol` leads to. `rest` is what a link has behind `tree/`.
pub async fn stage_from(app: &App, url: &str, rest: &str, protocol: &str) -> Result<Checked> {
    let held = Held::new(app)?;
    let store = held.folder.join("git");
    let remote = Remote::open(&store, url, protocol, &app.started_env()).await?;
    let (branch, folder, commit) = place(&remote, rest).await?;
    let mut entries = remote.tree(&commit, &folder).await?;
    entries.retain(|entry| !left_out(&entry.path));
    // all that the names tell is known before anything else comes
    let paths = || entries.iter().map(|entry| entry.path.as_str());
    check::told(paths())?;
    check::names(paths())?;
    let leads = |mode| matches!(mode, Mode::Link | Mode::Module);
    if let Some(link) = entries.iter().find(|entry| leads(entry.mode)) {
        return Err(Refused::Link(link.path.clone()).into());
    }
    let all = remote.read(&entries, BYTES).await?.ok_or(Refused::TooLarge)?;
    let files = entries.into_iter().zip(all).map(|(entry, bytes)| File {
        path: entry.path,
        runs: entry.mode == Mode::Runs,
        bytes,
    });
    let files: Vec<File> = files.collect();
    fs::remove_dir_all(store)?;
    let url = url.to_owned();
    held.shows(
        app,
        Source::Git {
            url,
            branch,
            folder,
            commit,
        },
        &files,
    )
}

/// The branch, the folder and the commit that a link means.
async fn place(remote: &Remote, rest: &str) -> Result<(Option<String>, String, String)> {
    if rest.is_empty() {
        return Ok((None, String::new(), remote.head().await?));
    }
    let names = remote.names().await?;
    if let Some((branch, folder)) = split(&names, rest) {
        let commit = names.into_iter().find(|(name, _)| *name == branch);
        let commit = commit.map(|(_, commit)| commit).unwrap_or_default();
        return Ok((Some(branch), folder, commit));
    }
    let (first, folder) = rest.split_once('/').unwrap_or((rest, ""));
    if list::is_commit(first) {
        return Ok((Some(first.into()), folder.into(), first.into()));
    }
    Err(no_name(rest))
}

fn no_name(rest: &str) -> Error {
    Error::Runtime(format!("The repository has no branch and no tag for this link: {rest}"))
}

/// Every file below a folder. A link is refused and not followed. The repository that the user keeps of a folder
/// comes with it only for `history`.
fn walk(root: &Path, history: bool) -> Result<Vec<File>> {
    let mut files: Vec<File> = Vec::new();
    let mut folders = vec![(root.to_owned(), String::new())];
    let (mut seen, mut bytes) = (0, 0);
    while let Some((folder, above)) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if left_out(&name) || name == ".git" && !history {
                continue;
            }
            let path = format!("{above}{name}");
            seen += 1;
            if files.len() == FILES || seen > 5 * FILES {
                return Err(Refused::TooMany.into());
            }
            if entry.file_name().to_str().is_none() {
                return Err(Refused::Name(path).into());
            }
            let found = fs::symlink_metadata(entry.path())?;
            if found.is_symlink() {
                return Err(Refused::Link(path).into());
            } else if found.is_dir() {
                folders.push((entry.path(), format!("{path}/")));
                continue;
            } else if !found.is_file() {
                return Err(Refused::Name(path).into());
            }
            bytes += found.len();
            if bytes > BYTES {
                return Err(Refused::TooLarge.into());
            }
            let mut holds = Vec::new();
            fs::File::open(entry.path())?.take(BYTES + 1).read_to_end(&mut holds)?;
            files.push(File {
                path,
                runs: found.permissions().mode() & 0o111 != 0,
                bytes: holds,
            });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// The names of the files below a folder.
pub(crate) fn names_in(root: &Path) -> Result<Vec<String>> {
    Ok(walk(root, false)?.into_iter().map(|file| file.path).collect())
}

/// Writes the files into a new folder. A name that the disk takes for one that is there already is refused, however
/// it is spelled.
fn write(root: &Path, files: &[File]) -> Result<()> {
    let twice = |path: &str| -> Error { Refused::Twice(path.into(), path.into()).into() };
    create_private_dir(root)?;
    let mut made = BTreeSet::new();
    for file in files {
        for (end, _) in file.path.match_indices('/') {
            let folder = &file.path[..end];
            if !made.insert(folder) {
                continue;
            }
            match fs::DirBuilder::new().mode(0o700).create(root.join(folder)) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(twice(folder)),
                done => done?,
            }
        }
        let mode = if file.runs { 0o700 } else { 0o600 };
        let new = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(root.join(&file.path));
        match new {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(twice(&file.path)),
            new => new?.write_all(&file.bytes)?,
        }
    }
    Ok(())
}

/// The place of a package that is held. It goes when the package is not shown in the end.
struct Held {
    number: String,
    folder: PathBuf,
    stays: bool,
}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.stays {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

impl Held {
    fn new(app: &App) -> Result<Held> {
        private(&app.home().join("library"))?;
        private(&stages(app))?;
        settle(app)?;
        sweep(app)?;
        let number = random_hex(8);
        let folder = stages(app).join(&number);
        create_private_dir(&folder)?;
        Ok(Held {
            number,
            folder,
            stays: false,
        })
    }

    /// Looks through the files, writes them down and tells what they are.
    fn shows(mut self, app: &App, source: Source, files: &[File]) -> Result<Checked> {
        let found = check(files)?;
        let folder = self.folder.join("files");
        write(&folder, files)?;
        // what the disk has made of them is what would be installed
        if check::hash(&walk(&folder, true)?) != found.hash {
            return Err(Refused::Broken("this disk does not keep it as it is".into()).into());
        }
        let version = match &source {
            Source::Git { commit, .. } => &commit[..7],
            Source::Waja { id } => list::version(id),
            Source::Folder { .. } => "",
        };
        let name = called(&found, &source);
        let against = store::against(app, found.kind, &name, &source, files)?;
        let title = if found.title.is_empty() {
            place_name(&source)
        } else {
            found.title
        };
        let mut shown: Vec<FoundFile> = files.iter().map(|file| shown(found.kind, file)).collect();
        shown.sort_by(|a, b| a.path.cmp(&b.path));
        let checked = Checked {
            number: self.number.clone(),
            hash: found.hash,
            kind: found.kind,
            name,
            title,
            says: found.says,
            version: found.version.unwrap_or_else(|| version.into()),
            source,
            files: shown,
            apps: found.apps,
            settings: found.settings,
            replaces: against.replaces,
            changes: against.changes,
            edited: against.edited,
            same: against.same,
        };
        let told = json!({"v": 1, "checked": checked.value(), "was": against.was});
        write_atomic(&self.folder.join("check.json"), told.to_string().as_bytes())?;
        self.stays = true;
        Ok(checked)
    }
}

/// The name for the folder of a package: its own, or that of the place it was in.
fn called(found: &Found, source: &Source) -> String {
    let names = [found.name.clone(), check::slug(&place_name(source))];
    let name = names.into_iter().find(|name| !name.is_empty());
    name.unwrap_or_else(|| found.kind.code().into())
}

/// How the place is called that a package was in, for one that does not say it itself.
fn place_name(source: &Source) -> String {
    let path = match source {
        Source::Waja { id } => id,
        Source::Git { url, folder, .. } if folder.is_empty() => url,
        Source::Git { folder, .. } => folder,
        Source::Folder { path } => path,
    };
    path.rsplit('/').next().unwrap_or_default().into()
}

fn shown(kind: Kind, file: &File) -> FoundFile {
    let text = std::str::from_utf8(&file.bytes).ok();
    let text = text.filter(|text| text.len() <= SHOWN && !text.contains('\0'));
    FoundFile {
        path: file.path.clone(),
        size: file.bytes.len() as u64,
        runs: is_script(file),
        text: text.map(str::to_owned),
        unused: !used(kind, &file.path),
    }
}

fn stages(app: &App) -> PathBuf {
    app.home().join("library/stage")
}

fn is_old(folder: &Path) -> bool {
    let since = fs::symlink_metadata(folder).and_then(|found| found.modified());
    // one from a time to come is as good as new
    since.is_ok_and(|since| since.elapsed().is_ok_and(|age| age > HELD))
}

/// A package that is still held, as it was shown.
pub fn checked(app: &App, number: &str) -> Result<Checked> {
    Ok(note(app, number)?.checked)
}

/// What is written down beside a package that is held.
struct Note {
    checked: Checked,
    /// The hash of what it would replace, as it was then.
    was: Option<String>,
}

fn note(app: &App, number: &str) -> Result<Note> {
    let gone = || Error::Runtime("The check is too old. Check it again".into());
    let folder = stages(app).join(number);
    let named = number.len() == 16 && number.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !named || !leads_nowhere(app)? || folder.is_symlink() || is_old(&folder) {
        return Err(gone());
    }
    let text = fs::read(folder.join("check.json")).map_err(|_| gone())?;
    let value: Value = serde_json::from_slice(&text)?;
    let checked = value["checked"].as_object().ok_or_else(gone)?;
    Ok(Note {
        checked: Checked::read("checked", checked).map_err(Error::Runtime)?,
        was: value["was"].as_str().map(str::to_owned),
    })
}

/// Whether the place for packages is there, and is no link to another one.
fn leads_nowhere(app: &App) -> Result<bool> {
    for folder in [app.home().join("library"), stages(app)] {
        if folder.is_symlink() {
            return Err(Error::Runtime(format!("{} is a symlink", folder.display())));
        }
        if !folder.is_dir() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Removes the packages that nobody has added within an hour.
pub fn sweep(app: &App) -> Result<()> {
    // one that is being added just now is not taken away under it
    let _lock = paths::locked(app)?;
    if !leads_nowhere(app)? {
        return Ok(());
    }
    for entry in fs::read_dir(stages(app))? {
        let folder = entry?.path();
        if is_old(&folder) && !folder.is_symlink() {
            // another program may do the same
            let _ = fs::remove_dir_all(folder);
        }
    }
    Ok(())
}
