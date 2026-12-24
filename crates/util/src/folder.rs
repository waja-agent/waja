//! Copies of a folder that is not a Git repository. Ported to Rust from Open Vetta's working copies
//! (packages/runtime-node/src/working-copy/clone-backend.ts, Apache-2.0) and changed: one base serves
//! every worker that starts from the same state, and a copy is taken back in one go.
use crate::{Error, Result, fs::create_private_dir, id::random_hex};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    rc::Rc,
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{Mutex, Semaphore},
};

/// What a command can bring back. A worker has it at hand, but it is neither compared nor taken back.
const DERIVED: [&str; 3] = ["node_modules", ".venv", "__pycache__"];
/// Files and folders of a project that is copied at all: each worker gets every one of them.
const ENTRIES: usize = 100_000;
/// Bytes that are really copied for one worker where the disk cannot share them.
const BYTES: u64 = 64 * 1024 * 1024;
const PROCESSES: usize = 4;

/// Removed with all that is in it once nothing needs it.
pub(crate) struct Scratch(pub PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
impl Scratch {
    pub fn keep(mut self) -> PathBuf {
        std::mem::take(&mut self.0)
    }

    pub fn new(copies: &Path) -> Result<Self> {
        let path = copies.join(format!(".{}", random_hex(12)));
        create_private_dir(&path)?;
        Ok(Self(path))
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    File {
        len: u64,
        runs: bool,
        time: (i64, i64),
    },
    /// A link with its target, or anything else that is not a regular file. It is never taken back.
    Other(PathBuf),
    /// The history of a repository further in. It moves with each commit there.
    History(u64, (i64, i64)),
}

type Listing = BTreeMap<PathBuf, Entry>;

/// The state of the folder that workers started from.
pub(crate) struct Base {
    kept: Scratch,
    files: Listing,
}
impl Base {
    pub fn path(&self) -> PathBuf {
        self.kept.0.join("base")
    }
}

pub(crate) struct Folder {
    root: PathBuf,
    copies: PathBuf,
    env: Vec<(String, String)>,
    base: Mutex<Rc<Base>>,
    turns: Semaphore,
}

struct Scan {
    files: Listing,
    entries: usize,
    bytes: u64,
}

fn scan(root: &Path) -> Result<Scan> {
    let mut found = Scan {
        files: Listing::new(),
        entries: 0,
        bytes: 0,
    };
    let mut folders = vec![(PathBuf::new(), false)];
    while let Some((folder, derived)) = folders.pop() {
        let entries = match fs::read_dir(root.join(&folder)) {
            Ok(entries) => entries,
            // a command may delete what was just listed
            Err(e) if e.kind() == ErrorKind::NotFound && !folder.as_os_str().is_empty() => continue,
            Err(e) => return Err(Error::Runtime(format!("{}: {e}", root.join(&folder).display()))),
        };
        for entry in entries {
            let entry = entry?;
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            found.entries += 1;
            if found.entries > ENTRIES {
                return Err(Error::Runtime(format!(
                    "the folder has more than {ENTRIES} files and folders"
                )));
            }
            let (name, path) = (entry.file_name(), folder.join(entry.file_name()));
            if meta.is_dir() {
                if name == OsStr::new(".git") {
                    if !derived && let Ok(log) = entry.path().join("logs/HEAD").metadata() {
                        let time = (log.mtime(), log.mtime_nsec());
                        found.files.insert(path.clone(), Entry::History(log.len(), time));
                    }
                    folders.push((path, true));
                } else {
                    let derived = derived || DERIVED.iter().any(|d| name == OsStr::new(d));
                    folders.push((path, derived));
                }
                continue;
            }
            found.bytes += meta.len();
            // a socket belongs to a program that runs, and `cp` leaves it out
            if derived || meta.file_type().is_socket() {
                continue;
            }
            let entry = if meta.is_file() {
                Entry::File {
                    len: meta.len(),
                    runs: meta.permissions().mode() & 0o111 != 0,
                    time: (meta.mtime(), meta.mtime_nsec()),
                }
            } else {
                Entry::Other(fs::read_link(entry.path()).unwrap_or_default())
            };
            found.files.insert(path, entry);
        }
    }
    Ok(found)
}

async fn scanned(root: PathBuf) -> Result<Scan> {
    tokio::task::spawn_blocking(move || scan(&root))
        .await
        .map_err(|e| Error::Runtime(e.to_string()))?
}

/// Whether copies from one folder to the other share their contents on disk. `cp -c` says nothing when
/// it falls back to copying them.
#[cfg(target_os = "macos")]
fn shares(from: &Path, to: &Path) -> Result<bool> {
    let name = rustix::fs::statfs(from)?.f_fstypename;
    let apfs = name.iter().zip(b"apfs\0").all(|(a, b)| a.to_ne_bytes() == [*b]);
    Ok(apfs && fs::metadata(from)?.dev() == fs::metadata(to)?.dev())
}
#[cfg(not(target_os = "macos"))]
fn shares(_: &Path, _: &Path) -> Result<bool> {
    Ok(false) // `cp --reflink` finds out
}

impl Folder {
    pub async fn open(root: &Path, copies: &Path, env: Vec<(String, String)>) -> Result<Self> {
        if copies.starts_with(root) {
            return Err(Error::Runtime("Waja keeps its own files in this folder".into()));
        }
        let folder = Self {
            root: root.into(),
            copies: copies.into(),
            env,
            base: Mutex::new(Rc::new(Base {
                kept: Scratch::new(copies)?,
                files: Listing::new(),
            })),
            turns: Semaphore::new(PROCESSES),
        };
        let first = folder.freeze(scanned(root.into()).await?).await?;
        *folder.base.lock().await = first;
        Ok(folder)
    }

    async fn copy(&self, from: &Path, to: &Path, really: bool) -> Result<()> {
        let (program, flag) = match (cfg!(target_os = "macos"), really) {
            (true, _) => ("/bin/cp", "-c"),
            (false, true) => ("cp", "--reflink=auto"),
            (false, false) => ("cp", "--reflink=always"),
        };
        let mut command = Command::new(program);
        command
            .args([flag, "-R", "-p"])
            .args([from, to])
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .kill_on_drop(true);
        let _turn = self.turns.acquire().await.expect("never closed");
        let output = tokio::time::timeout(Duration::from_secs(300), command.output())
            .await
            .map_err(|_| Error::Runtime("copying the folder took too long".into()))??;
        if !output.status.success() {
            let why = String::from_utf8_lossy(&output.stderr);
            let why = why.lines().next().unwrap_or("cp failed").to_owned();
            return Err(Error::Runtime(why));
        }
        // whatever the project's own folder allows others
        Ok(fs::set_permissions(to, fs::Permissions::from_mode(0o700))?)
    }

    async fn freeze(&self, now: Scan) -> Result<Rc<Base>> {
        let really = now.bytes <= BYTES;
        if cfg!(target_os = "macos") && !really && !shares(&self.root, &self.copies)? {
            return Err(Error::Runtime(format!(
                "the folder has more than {} MB and its disk cannot share them with {}",
                BYTES >> 20,
                self.copies.display()
            )));
        }
        let mut base = Base {
            kept: Scratch::new(&self.copies)?,
            files: Listing::new(),
        };
        self.copy(&self.root, &base.path(), really).await?;
        // of the copy, which the user does not go on editing
        base.files = scanned(base.path()).await?.files;
        Ok(Rc::new(base))
    }

    /// A copy of the folder as it is now. It is made from a base that nobody edits, so that what the user
    /// does meanwhile is never taken for the work of the worker.
    pub async fn checkout(&self) -> Result<(PathBuf, Rc<Base>)> {
        let base = {
            let mut base = self.base.lock().await;
            let now = scanned(self.root.clone()).await?;
            if now.files != base.files {
                *base = self.freeze(now).await?;
            }
            base.clone()
        };
        let path = self.copies.join(random_hex(12));
        let made = Scratch(path); // a copy that was cut off is of no use
        self.copy(&base.path(), &made.0, true).await?;
        Ok((made.keep(), base))
    }

    /// The regular files that differ from the base, and the rest that does.
    pub async fn changed(&self, copy: &Path, base: &Rc<Base>) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
        let now = scanned(copy.into()).await?.files;
        let (mut files, mut left) = (vec![], vec![]);
        for path in base.files.keys().filter(|path| !now.contains_key(*path)) {
            match base.files[path] {
                Entry::File { .. } => files.push(path.clone()),
                _ => left.push(path.clone()),
            }
        }
        for (path, entry) in now {
            match (base.files.get(&path), &entry) {
                (Some(before), after) if before == after => {}
                (None, Entry::File { .. }) => files.push(path),
                (Some(Entry::File { len, runs, .. }), Entry::File { len: l, runs: r, .. }) => {
                    if len != l || fs::read(base.path().join(&path))? != fs::read(copy.join(&path))? {
                        files.push(path);
                    } else if runs != r {
                        left.push(path);
                    }
                }
                _ => left.push(path),
            }
        }
        files.sort();
        Ok((files, left))
    }
}
