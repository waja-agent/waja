//! Detached worker checkouts. Never reset, merge or prune a user's worktree. A checkout that Waja made is
//! removed only after a look at it found nothing that would be lost.
//!
//! How the files of a checkout are frozen as a tree is ported to Rust from Open Vetta's working copies
//! (packages/runtime-node/src/working-copy/git-backend.ts, Apache-2.0) and changed: only the project's own
//! folder is looked through for new files, and no ref is written.
use crate::{Cancel, Error, FileLock, Result, folder::Scratch, fs::create_private_dir, id::random_hex};
use std::{
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{Mutex, MutexGuard},
};

pub(crate) struct Repository {
    root: PathBuf,
    common: PathBuf,
    copies: PathBuf,
    mutations: Mutex<()>,
    relative: PathBuf,
    env: Vec<(String, String)>,
}

/// The state that a worker started from: the commit, and the files as they were, uncommitted ones included.
pub(crate) struct Start {
    head: String,
    tree: String,
}

async fn git(cwd: &Path, env: &[(String, String)], args: &[&str]) -> Result<String> {
    String::from_utf8(git_bytes(cwd, env, args).await?)
        .map(|text| text.trim_end_matches('\n').to_owned())
        .map_err(|_| Error::Runtime("Invalid Git output".into()))
}

async fn git_bytes(cwd: &Path, env: &[(String, String)], args: &[&str]) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "submodule.recurse=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(90), command.output())
        .await
        .map_err(|_| Error::Runtime("Git worktree timed out".into()))??;
    if !output.status.success() {
        return Err(Error::Runtime(format!(
            "Git worktree: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

/// What both sides made of a text, or an error when they changed the same lines. No repository is needed.
pub(crate) async fn merge(
    folder: &Path,
    env: &[(String, String)],
    ours: &str,
    base: &str,
    theirs: &str,
) -> Result<Vec<u8>> {
    git_bytes(folder, env, &["merge-file", "-p", ours, base, theirs]).await
}

/// A fixed read-only diff scoped to the working folder. Pathspecs are literal.
pub async fn review(cwd: &Path, env: &[(String, String)], path: Option<&str>, staged: bool) -> Result<String> {
    let mut args = vec![
        "--literal-pathspecs",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--relative",
        "--ignore-submodules",
    ];
    if staged {
        args.push("--cached");
    }
    if path.is_none() {
        args.push("--name-only");
    }
    args.extend(["--", path.unwrap_or(".")]);
    git(cwd, env, &args).await
}

impl Repository {
    /// The repository that a folder is part of. `None` when there is none to check out from: no commit yet,
    /// Git does not run, the folder is ignored, or the checkouts would lie inside the repository itself.
    pub async fn discover(cwd: &Path, copies: &Path, env: &[(String, String)]) -> Result<Option<Self>> {
        let mut found = false;
        for parent in cwd.ancestors() {
            found |= parent.join(".git").try_exists()?;
        }
        if !found {
            return Ok(None);
        }
        let Ok(root) = git(cwd, env, &["rev-parse", "--show-toplevel"]).await else {
            return Ok(None);
        };
        let root = PathBuf::from(root).canonicalize()?;
        if copies.starts_with(&root)
            || git(&root, env, &["rev-parse", "--verify", "HEAD^{commit}"])
                .await
                .is_err()
        {
            return Ok(None);
        }
        let relative = cwd
            .strip_prefix(&root)
            .map_err(|_| Error::Runtime("Outside repository".into()))?
            .to_owned();
        if relative != Path::new("") && git(cwd, env, &["check-ignore", "-q", "."]).await.is_ok() {
            return Ok(None);
        }
        let common = root
            .join(git(&root, env, &["rev-parse", "--git-common-dir"]).await?)
            .canonicalize()?;
        Ok(Some(Self {
            root,
            common,
            copies: copies.into(),
            mutations: Mutex::new(()),
            relative,
            env: env.to_vec(),
        }))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The files of a checkout as they are now, as a tree: uncommitted and new ones too, ignored ones not.
    /// It is made on a copy of the index, so that nothing that the user staged changes. New files are
    /// looked for below `within` alone: a repository can span a whole home folder.
    async fn freeze(&self, checkout: &Path, within: &Path) -> Result<String> {
        let scratch = Scratch::new(&self.copies)?;
        let index = scratch.0.join("index");
        let real = checkout.join(git(checkout, &self.env, &["rev-parse", "--git-path", "index"]).await?);
        if real.try_exists()? {
            fs::copy(&real, &index)?;
            // Git trusts what the index knows of a file only when the file is older than the index
            let time = fs::metadata(&real)?.modified()?;
            fs::File::options()
                .write(true)
                .open(&index)?
                .set_times(fs::FileTimes::new().set_modified(time))?;
        }
        let mut env = self.env.clone();
        env.push(("GIT_INDEX_FILE".into(), index.to_string_lossy().into_owned()));
        git(checkout, &env, &["add", "-u"]).await?;
        let within = match within.to_str() {
            Some("") => ".",
            Some(path) => path,
            None => return Err(Error::Runtime("Invalid worktree path".into())),
        };
        let find = ["ls-files", "--others", "--exclude-standard", "-z", "--", within];
        let mut new = git_bytes(checkout, &env, &[&["--literal-pathspecs"], &find[..]].concat()).await?;
        // A repository further in is told as a folder. It is not part of this one, and Git refuses to add it
        // together with all else when it has no commit.
        let files = new.split_inclusive(|b| *b == 0).filter(|name| !name.ends_with(b"/\0"));
        new = files.collect::<Vec<_>>().concat();
        if !new.is_empty() {
            let names = scratch.0.join("new");
            fs::write(&names, new)?;
            let from = format!("--pathspec-from-file={}", names.display());
            let add = ["--literal-pathspecs", "add", &from, "--pathspec-file-nul"];
            git(checkout, &env, &add).await?;
        }
        git(checkout, &env, &["write-tree"]).await
    }

    // Git enumerates peer worktrees while registering a checkout. A concurrent add
    // can expose an incomplete commondir. Queue local writers and coordinate across
    // Waja sessions, including sessions started in different linked worktrees.
    async fn writer(&self) -> Result<(MutexGuard<'_, ()>, FileLock)> {
        let turn = self.mutations.lock().await;
        let lock = tokio::time::timeout(Duration::from_secs(90), async {
            loop {
                if !self.common.is_dir() {
                    return Err(Error::Runtime("Git directory missing".into()));
                }
                if let Some(held) = FileLock::try_exclusive(&self.common)? {
                    return Ok(held);
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .map_err(|_| Error::Runtime("Timed out waiting for Git worktree metadata".into()))??;
        Ok((turn, lock))
    }

    /// A checkout that holds what the user's folder holds now. What is not committed there is not committed
    /// here either.
    pub async fn checkout(&self, stop: &Cancel) -> Result<(PathBuf, Start)> {
        let _writer = tokio::select! {
            biased;
            ()=stop.cancelled()=>return Err(Error::Interrupted{partial:None}),
            held=self.writer()=>held?,
        };
        let head = git(&self.root, &self.env, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
        let tree = self.freeze(&self.root, &self.relative).await?;
        let path = self.copies.join(random_hex(12));
        create_private_dir(&path)?;
        let name = path
            .to_str()
            .ok_or_else(|| Error::Runtime("Invalid worktree path".into()))?;
        let add = ["worktree", "add", "--detach", "--no-checkout", name, &head];
        if let Err(error) = git(&self.root, &self.env, &add).await {
            let _ = fs::remove_dir(&path); // empty directories only
            return Err(Error::Runtime(format!("{error} ({name})")));
        }
        let filled = async {
            git(&path, &self.env, &["read-tree", "-u", "--reset", &tree]).await?;
            git(&path, &self.env, &["reset", "-q"]).await
        };
        if let Err(error) = filled.await {
            // nobody has worked in it
            let _ = git(&self.root, &self.env, &["worktree", "remove", "--force", name]).await;
            return Err(Error::Runtime(format!("{error} ({name})")));
        }
        Ok((path, Start { head, tree }))
    }

    pub fn cwd(&self, tree: &Path) -> Result<PathBuf> {
        let cwd = tree.join(&self.relative);
        fs::create_dir_all(&cwd)?; // Git keeps no empty folder
        let cwd = cwd.canonicalize()?;
        if !cwd.starts_with(tree.canonicalize()?) {
            return Err(Error::Runtime("Outside worker checkout".into()));
        }
        Ok(cwd)
    }

    /// The regular files that differ from the start, and the links and repositories that do.
    pub async fn changed(&self, tree: &Path, start: &Start) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
        let now = self.freeze(tree, Path::new("")).await?;
        let raw = git_bytes(
            tree,
            &self.env,
            &["diff-tree", "-r", "-z", "--raw", "--no-renames", &start.tree, &now],
        )
        .await?;
        let (mut files, mut left) = (vec![], vec![]);
        let mut fields = raw.split(|b| *b == 0);
        while let (Some(meta), Some(name)) = (fields.next(), fields.next()) {
            // :100644 100755 <blob> <blob> M
            let meta = String::from_utf8_lossy(meta);
            let words = meta.trim_start_matches(':').split(' ').collect::<Vec<_>>();
            let [before, after, from, to, _] = words[..] else {
                return Err(Error::Runtime("Invalid Git output".into()));
            };
            let regular = |mode: &str| mode.starts_with("100") || mode == "000000";
            let path = PathBuf::from(OsStr::from_bytes(name));
            // a checkout has only an empty folder where another repository is
            if before == "160000" && fs::read_dir(tree.join(&path)).map_or(true, |mut inner| inner.next().is_none()) {
                continue;
            }
            // of a file that only became executable there is no text to take back
            if regular(before) && regular(after) && from != to && path.to_str().is_some() {
                files.push(path);
            } else {
                left.push(path);
            }
        }
        Ok((files, left))
    }

    /// A file as it was at the start, as a checkout writes it.
    pub async fn before(&self, start: &Start, path: &str) -> Result<Vec<u8>> {
        let name = format!("{}:{path}", start.tree);
        git_bytes(&self.root, &self.env, &["cat-file", "--filters", &name]).await
    }

    /// Preserve commits, ignored build products and any uncertain checkout, and other changes unless they
    /// were taken back.
    pub async fn remove(&self, tree: &Path, start: &Start, taken: bool) -> Result<bool> {
        if git(tree, &self.env, &["rev-parse", "HEAD"]).await? != start.head
            || !taken && self.changed(tree, start).await? != (vec![], vec![])
            || !git(
                tree,
                &self.env,
                &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory"],
            )
            .await?
            .is_empty()
        {
            return Ok(false);
        }
        let name = tree
            .to_str()
            .ok_or_else(|| Error::Runtime("Invalid worktree path".into()))?;
        let _writer = self.writer().await?;
        // without force Git refuses what the user has not committed, which every checkout holds too
        git(&self.root, &self.env, &["worktree", "remove", "--force", name]).await?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TempDir;
    use futures_util::future::join_all;

    #[tokio::test]
    async fn concurrent_worktrees_from_two_sessions_share_one_registry() {
        let temp = TempDir::new("waja-swarm").unwrap();
        let home = temp.path().canonicalize().unwrap();
        let source = home.join("source");
        std::fs::create_dir(&source).unwrap();
        let env = vec![
            ("HOME".into(), home.to_string_lossy().into_owned()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ];
        git(&source, &env, &["init", "-q"]).await.unwrap();
        git(
            &source,
            &env,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-qm",
                "base",
            ],
        )
        .await
        .unwrap();
        let copies = home.join("worktrees");
        let a = Repository::discover(&source, &copies, &env).await.unwrap().unwrap();
        let b = Repository::discover(&source, &copies, &env).await.unwrap().unwrap();
        let stop = Cancel::new();
        let checkout = |i: usize| if i.is_multiple_of(2) { &a } else { &b };
        let trees = join_all((0..32).map(|i| checkout(i).checkout(&stop)))
            .await
            .into_iter()
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            git(&source, &env, &["worktree", "list", "--porcelain"])
                .await
                .unwrap()
                .matches("worktree ")
                .count(),
            33
        );
        let removed = join_all(
            trees
                .iter()
                .enumerate()
                .map(|(i, (path, start))| checkout(i).remove(path, start, false)),
        )
        .await;
        assert!(removed.into_iter().all(|r| matches!(r, Ok(true))));
        assert_eq!(std::fs::read_dir(&copies).unwrap().count(), 0);
        let _writer = a.writer().await.unwrap();
        stop.cancel();
        assert!(matches!(b.checkout(&stop).await, Err(Error::Interrupted { .. })));
    }
}
