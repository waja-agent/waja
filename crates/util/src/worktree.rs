//! Detached worker checkouts. Never reset, merge, force-remove or prune a user's worktree.
use crate::{Cancel, Error, FileLock, Result, fs::create_private_dir, id::random_hex};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::Command,
    sync::{Mutex, MutexGuard},
};

pub struct Repository {
    root: PathBuf,
    common: PathBuf,
    mutations: Mutex<()>,
    relative: PathBuf,
    base: String,
    env: Vec<(String, String)>,
}

async fn git(cwd: &Path, env: &[(String, String)], args: &[&str]) -> Result<String> {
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
    String::from_utf8(output.stdout)
        .map(|text| text.trim_end_matches('\n').to_owned())
        .map_err(|_| Error::Runtime("Invalid Git output".into()))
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
    /// Pin the source revision once per turn. Auto mode falls back only outside Git.
    pub async fn discover(cwd: &Path, mut env: Vec<(String, String)>, required: bool) -> Result<Option<Self>> {
        let cwd = cwd.canonicalize()?;
        if !required {
            let mut found = false;
            for parent in cwd.ancestors() {
                if parent.join(".git").try_exists()? {
                    found = true;
                    break;
                }
            }
            if !found {
                return Ok(None);
            }
        }
        env.retain(|(key, _)| matches!(key.as_str(), "PATH" | "HOME" | "TMPDIR" | "LANG"));
        let root = PathBuf::from(git(&cwd, &env, &["rev-parse", "--show-toplevel"]).await?).canonicalize()?;
        let relative = cwd
            .strip_prefix(&root)
            .map_err(|_| Error::Runtime("Outside repository".into()))?
            .to_owned();
        let base = git(&root, &env, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
        let common = root
            .join(git(&root, &env, &["rev-parse", "--git-common-dir"]).await?)
            .canonicalize()?;
        Ok(Some(Self {
            root,
            common,
            mutations: Mutex::new(()),
            relative,
            base,
            env,
        }))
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

    pub async fn checkout(&self, home: &Path, stop: &Cancel) -> Result<PathBuf> {
        let _writer = tokio::select! {
            biased;
            ()=stop.cancelled()=>return Err(Error::Interrupted{partial:None}),
            held=self.writer()=>held?,
        };
        let path = home.join("worktrees").join(random_hex(12));
        if path.starts_with(&self.root) {
            return Err(Error::Runtime(
                "WAJA_HOME must be outside the source repository for worktrees".into(),
            ));
        }
        create_private_dir(&path)?;
        let name = path
            .to_str()
            .ok_or_else(|| Error::Runtime("Invalid worktree path".into()))?;
        if let Err(error) = git(
            &self.root,
            &self.env,
            &["worktree", "add", "--detach", name, &self.base],
        )
        .await
        {
            let _ = std::fs::remove_dir(&path); // empty directories only
            return Err(Error::Runtime(format!("{error} ({name})")));
        }
        Ok(path)
    }

    pub fn cwd(&self, tree: &Path) -> Result<PathBuf> {
        let cwd = tree.join(&self.relative).canonicalize()?;
        if !cwd.starts_with(tree.canonicalize()?) {
            return Err(Error::Runtime("Outside worker checkout".into()));
        }
        Ok(cwd)
    }

    /// Preserve commits, ignored build products, untracked files and any uncertain checkout.
    pub async fn remove_if_clean(&self, tree: &Path) -> Result<bool> {
        if git(tree, &self.env, &["rev-parse", "HEAD"]).await? != self.base
            || !git(
                tree,
                &self.env,
                &[
                    "status",
                    "--porcelain",
                    "--ignored",
                    "--untracked-files=normal",
                    "--ignore-submodules=none",
                ],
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
        git(&self.root, &self.env, &["worktree", "remove", name]).await?;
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
        let a = Repository::discover(&source, env.clone(), true).await.unwrap().unwrap();
        let b = Repository::discover(&source, env.clone(), true).await.unwrap().unwrap();
        let stop = Cancel::new();
        let checkout = |i: usize| if i.is_multiple_of(2) { &a } else { &b };
        let trees = join_all((0..32).map(|i| checkout(i).checkout(&home, &stop)))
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
                .map(|(i, path)| checkout(i).remove_if_clean(path)),
        )
        .await;
        assert!(removed.into_iter().all(|r| matches!(r, Ok(true))));
        assert_eq!(std::fs::read_dir(home.join("worktrees")).unwrap().count(), 0);
        let _writer = a.writer().await.unwrap();
        stop.cancel();
        assert!(matches!(b.checkout(&home, &stop).await, Err(Error::Interrupted { .. })));
    }
}
