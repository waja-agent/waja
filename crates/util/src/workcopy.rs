//! Where the workers of a team write: each in a copy of the project, a Git worktree or a clone of the
//! folder, as the folder allows. What a worker changed comes back as whole files, merged with what became
//! of them meanwhile.
//!
//! The rules are those of Open Vetta's working copies (docs/adr/0181-swarm-working-copies.md and
//! packages/runtime-node/src/working-copy/service.ts, Apache-2.0), ported to Rust and changed: a worker is
//! gone once it answered, so nothing is merged into its copy and a conflict is told instead of written.
use crate::{
    Cancel, Error, Result,
    folder::{Base, Folder, Scratch},
    worktree::{self, Repository, Start},
};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    rc::Rc,
};

pub struct Source {
    root: PathBuf,
    copies: PathBuf,
    env: Vec<(String, String)>,
    kind: Kind,
}
enum Kind {
    Git(Repository),
    Folder(Folder),
}

pub struct Copy {
    pub path: PathBuf,
    /// The project in it, where the worker starts.
    pub cwd: PathBuf,
    from: From,
}
enum From {
    Git(Start),
    Folder(Rc<Base>),
}

/// Names as they are below the root of the copy.
#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    pub files: Vec<PathBuf>,
    /// What cannot be taken back: links, repositories, and files that only became executable.
    pub left: Vec<PathBuf>,
}

/// A file of the project, what it holds, and what it is to hold. `None` is no file.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub path: PathBuf,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
    /// The permissions that the worker gave it.
    pub mode: u32,
}

#[derive(Debug, Default)]
pub struct Merge {
    pub edits: Vec<Edit>,
    /// The user or another worker changed them in another way meanwhile.
    pub conflicts: Vec<PathBuf>,
    pub left: Vec<PathBuf>,
}

/// The content of a regular file up to `limit` bytes, `None` when there is no file.
fn read(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= limit => {}
        Ok(_) => {
            return Err(Error::Runtime(
                "Not a regular file of a size that can be taken back".into(),
            ));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let mut data = Vec::new();
    fs::File::open(path)?.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(Error::Runtime("Too large to be taken back".into()));
    }
    Ok(Some(data))
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    path.symlink_metadata()
        .map_or(0o600, |meta| meta.permissions().mode() & 0o777)
}

impl Source {
    /// Looks at the folder once per turn. The error says why workers cannot have copies of it.
    pub async fn open(cwd: &Path, home: &Path, mut env: Vec<(String, String)>) -> Result<Self> {
        env.retain(|(key, _)| matches!(key.as_str(), "PATH" | "HOME" | "TMPDIR" | "LANG"));
        let cwd = cwd.canonicalize()?;
        let copies = home.join("worktrees");
        fs::create_dir_all(&copies)?;
        let copies = copies.canonicalize()?;
        let (root, kind) = match Repository::discover(&cwd, &copies, &env).await? {
            Some(repository) => (repository.root().to_owned(), Kind::Git(repository)),
            None => {
                let folder = Folder::open(&cwd, &copies, env.clone()).await?;
                (cwd, Kind::Folder(folder))
            }
        };
        Ok(Self {
            root,
            copies,
            env,
            kind,
        })
    }

    pub fn is_git(&self) -> bool {
        matches!(self.kind, Kind::Git(_))
    }

    /// The folder that a copy is made of.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// A copy of the project as it is now, with what the user has not committed.
    pub async fn checkout(&self, stop: &Cancel) -> Result<Copy> {
        match &self.kind {
            Kind::Git(repository) => {
                let (path, start) = repository.checkout(stop).await?;
                let cwd = repository.cwd(&path)?;
                let from = From::Git(start);
                Ok(Copy { path, cwd, from })
            }
            Kind::Folder(folder) => tokio::select! {
                biased;
                () = stop.cancelled() => Err(Error::Interrupted { partial: None }),
                made = folder.checkout() => {
                    let (path, base) = made?;
                    Ok(Copy { cwd: path.clone(), path, from: From::Folder(base) })
                }
            },
        }
    }

    pub async fn changed(&self, copy: &Copy) -> Result<Changed> {
        let (files, left) = match (&self.kind, &copy.from) {
            (Kind::Git(repository), From::Git(start)) => repository.changed(&copy.path, start).await?,
            (Kind::Folder(folder), From::Folder(base)) => folder.changed(&copy.path, base).await?,
            _ => return Err(Error::Runtime("Not a copy of this project".into())),
        };
        Ok(Changed { files, left })
    }

    async fn before(&self, copy: &Copy, path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
        match (&self.kind, &copy.from) {
            (Kind::Git(repository), From::Git(start)) => {
                // an error is a file that was not there, and then there is nothing to merge with
                Ok(repository.before(start, &path.to_string_lossy()).await.ok())
            }
            (_, From::Folder(base)) => read(&base.path().join(path), limit),
            _ => Ok(None),
        }
    }

    /// What the project becomes with the changes of a copy. Nothing is written.
    pub async fn merge(&self, copy: &Copy, limit: u64) -> Result<Merge> {
        let changed = self.changed(copy).await?;
        let mut merge = Merge {
            left: changed.left,
            ..Merge::default()
        };
        for name in changed.files {
            let path = self.root.join(&name);
            let Ok(ours) = read(&copy.path.join(&name), limit) else {
                merge.left.push(name);
                continue;
            };
            let Ok(theirs) = read(&path, limit) else {
                merge.conflicts.push(name);
                continue;
            };
            if ours == theirs {
                continue;
            }
            let base = self.before(copy, &name, limit).await?;
            let after = if theirs == base {
                ours
            } else if let (Some(ours), Some(theirs)) = (&ours, &theirs)
                && let Some(both) = self.both(ours, base.as_deref(), theirs).await?
            {
                Some(both)
            } else {
                merge.conflicts.push(name);
                continue;
            };
            if after != theirs {
                merge.edits.push(Edit {
                    path,
                    before: theirs,
                    after,
                    mode: mode(&copy.path.join(&name)),
                });
            }
        }
        Ok(merge)
    }

    /// A text with the changes of both sides, `None` when they cannot stand together.
    async fn both(&self, ours: &[u8], base: Option<&[u8]>, theirs: &[u8]) -> Result<Option<Vec<u8>>> {
        let Some(base) = base else { return Ok(None) };
        if [ours, base, theirs].iter().any(|text| text.contains(&0)) {
            return Ok(None);
        }
        let scratch = Scratch::new(&self.copies)?;
        for (name, text) in [("ours", ours), ("base", base), ("theirs", theirs)] {
            fs::write(scratch.0.join(name), text)?;
        }
        Ok(worktree::merge(&scratch.0, &self.env, "ours", "base", "theirs")
            .await
            .ok())
    }

    /// Removes a copy that holds nothing more than the project does. `taken`: its changes are in the project
    /// now. Whatever is uncertain stays, and the answer is `false`.
    pub async fn remove(&self, copy: &Copy, taken: bool) -> Result<bool> {
        match (&self.kind, &copy.from) {
            (Kind::Git(repository), From::Git(start)) => repository.remove(&copy.path, start, taken).await,
            _ => {
                if !taken && self.changed(copy).await? != Changed::default() {
                    return Ok(false);
                }
                fs::remove_dir_all(&copy.path)?;
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TempDir;
    use futures_util::future::join_all;
    use std::process::Command;

    const LIMIT: u64 = 1024;

    struct Place {
        _temp: TempDir,
        project: PathBuf,
        home: PathBuf,
        env: Vec<(String, String)>,
    }

    impl Place {
        fn new(git: bool) -> Self {
            let temp = TempDir::new("waja-copies").unwrap();
            let root = temp.path().canonicalize().unwrap();
            let place = Self {
                project: root.join("my project"),
                home: root.join("home"),
                env: vec![
                    ("HOME".into(), root.to_string_lossy().into_owned()),
                    ("PATH".into(), "/usr/bin:/bin".into()),
                ],
                _temp: temp,
            };
            fs::create_dir_all(place.project.join("sub")).unwrap();
            place.write("poem", "one\ntwo\nthree\nfour\nfive\n");
            place.write("sub/old", "old");
            place.write("same", "same");
            if git {
                place.git(&["init", "-q"]);
                place.commit();
            }
            place
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.project.join(name), text).unwrap();
        }

        fn text(&self, name: &str) -> String {
            fs::read_to_string(self.project.join(name)).unwrap()
        }

        fn git(&self, args: &[&str]) -> String {
            let who = ["-c", "user.name=Test", "-c", "user.email=test@example.invalid"];
            let mut command = Command::new("git");
            command.current_dir(&self.project).env_clear().envs(self.env.clone());
            let output = command.args(who).args(args).output().unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        }

        fn commit(&self) {
            self.git(&["add", "."]);
            self.git(&["commit", "-qm", "base"]);
        }

        async fn open(&self) -> Result<Source> {
            Source::open(&self.project, &self.home, self.env.clone()).await
        }

        /// What is left where the copies are.
        fn copies(&self) -> usize {
            fs::read_dir(self.home.join("worktrees")).unwrap().count()
        }
    }

    fn names(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[tokio::test]
    async fn a_copy_holds_the_folder_as_it_is_and_gives_its_changes_back() {
        for git in [false, true] {
            let place = Place::new(git);
            place.write("poem", "one\ntwo\nthree\nfour\nfive, not committed\n");
            place.write("new", "never added");
            let source = place.open().await.unwrap();
            assert_eq!(source.is_git(), git);
            let stop = Cancel::new();
            let copy = source.checkout(&stop).await.unwrap();
            let at = |name: &str| copy.cwd.join(name);
            assert!(fs::read_to_string(at("poem")).unwrap().ends_with("not committed\n"));
            assert_eq!(fs::read_to_string(at("new")).unwrap(), "never added");
            assert_eq!(source.changed(&copy).await.unwrap(), Changed::default(), "git {git}");

            fs::write(at("poem"), "ONE\ntwo\nthree\nfour\nfive, not committed\n").unwrap();
            fs::remove_file(at("sub/old")).unwrap();
            fs::create_dir(at("more")).unwrap();
            fs::write(at("more/ไทย"), "added").unwrap();
            // written again with the same text
            fs::write(at("same"), "same").unwrap();
            std::os::unix::fs::symlink("same", at("link")).unwrap();
            let changed = source.changed(&copy).await.unwrap();
            assert_eq!(changed.files, names(&["more/ไทย", "poem", "sub/old"]), "git {git}");
            assert_eq!(changed.left, names(&["link"]));

            // the user goes on in the same file, further down
            place.write("poem", "one\ntwo\nthree\nfour\nfive again\n");
            let merge = source.merge(&copy, LIMIT).await.unwrap();
            assert_eq!(merge.conflicts, names(&[]), "git {git}");
            assert_eq!(merge.left, names(&["link"]));
            let after = |name: &str| {
                let edit = merge.edits.iter().find(|e| e.path == place.project.join(name)).unwrap();
                edit.after.as_ref().map(|text| String::from_utf8(text.clone()).unwrap())
            };
            assert_eq!(merge.edits.len(), 3);
            assert_eq!(after("poem").unwrap(), "ONE\ntwo\nthree\nfour\nfive again\n");
            assert_eq!(after("more/ไทย").unwrap(), "added");
            assert_eq!(after("sub/old"), None);
            // nothing is written by a merge
            assert_eq!(place.text("poem"), "one\ntwo\nthree\nfour\nfive again\n");
            assert!(place.project.join("sub/old").exists());
            assert!(!source.remove(&copy, false).await.unwrap());
            assert!(copy.path.exists());
            assert!(source.remove(&copy, true).await.unwrap());
            assert!(!copy.path.exists());
            drop((source, copy));
            assert_eq!(place.copies(), 0, "git {git}");
            if git {
                assert_eq!(place.git(&["status", "--porcelain"]), " M poem\n?? new\n");
            }
        }
    }

    #[tokio::test]
    async fn changes_that_cannot_stand_together_are_told_and_not_written() {
        for git in [false, true] {
            let place = Place::new(git);
            let source = place.open().await.unwrap();
            let copy = source.checkout(&Cancel::new()).await.unwrap();
            for (name, ours, theirs) in [
                ("poem", "ours\n", "theirs\n"),
                ("both", "ours", "theirs"),
                ("same", "a\0b", "a\0c"),
            ] {
                fs::write(copy.cwd.join(name), ours).unwrap();
                place.write(name, theirs);
            }
            // changed here, deleted there
            fs::write(copy.cwd.join("sub/old"), "newer").unwrap();
            fs::remove_file(place.project.join("sub/old")).unwrap();
            // both did the same
            fs::write(copy.cwd.join("agreed"), "yes").unwrap();
            place.write("agreed", "yes");
            fs::write(copy.cwd.join("large"), "x".repeat(2000)).unwrap();
            let merge = source.merge(&copy, LIMIT).await.unwrap();
            assert_eq!(merge.edits, [], "git {git}");
            assert_eq!(merge.conflicts, names(&["both", "poem", "same", "sub/old"]));
            assert_eq!(merge.left, names(&["large"]));
            assert_eq!(place.text("poem"), "theirs\n");
        }
    }

    #[tokio::test]
    async fn a_later_worker_starts_from_what_was_taken_back() {
        for git in [false, true] {
            let place = Place::new(git);
            let source = place.open().await.unwrap();
            let stop = Cancel::new();
            let first = source.checkout(&stop).await.unwrap();
            place.write("sub/landed", "by the first");
            let second = source.checkout(&stop).await.unwrap();
            assert!(!first.cwd.join("sub/landed").exists());
            assert_eq!(
                fs::read_to_string(second.cwd.join("sub/landed")).unwrap(),
                "by the first"
            );
            for copy in [&first, &second] {
                assert_eq!(source.changed(copy).await.unwrap(), Changed::default());
                assert!(source.remove(copy, false).await.unwrap());
            }
        }
    }

    #[tokio::test]
    async fn what_a_command_brings_back_is_at_hand_but_not_taken_back() {
        let place = Place::new(false);
        fs::create_dir_all(place.project.join("web/node_modules/pkg")).unwrap();
        place.write("web/node_modules/pkg/index.js", "1");
        let source = place.open().await.unwrap();
        let copy = source.checkout(&Cancel::new()).await.unwrap();
        let module = copy.cwd.join("web/node_modules/pkg/index.js");
        assert!(module.exists());
        fs::write(module, "2").unwrap();
        assert_eq!(source.changed(&copy).await.unwrap(), Changed::default());
    }

    #[tokio::test]
    async fn commits_in_a_repository_further_in_are_not_lost() {
        let place = Place::new(true); // the repository is the folder inside
        let outer = place.project.parent().unwrap().join("outer");
        fs::create_dir(&outer).unwrap();
        fs::rename(&place.project, outer.join("inner")).unwrap();
        let source = Source::open(&outer, &place.home, place.env.clone()).await.unwrap();
        assert!(!source.is_git());
        let copy = source.checkout(&Cancel::new()).await.unwrap();
        let inner = Place {
            _temp: TempDir::new("waja-copies").unwrap(),
            project: copy.cwd.join("inner"),
            home: place.home.clone(),
            env: place.env.clone(),
        };
        inner.git(&["status"]);
        assert_eq!(source.changed(&copy).await.unwrap(), Changed::default());
        inner.git(&["commit", "--allow-empty", "-qm", "worker"]);
        assert_eq!(source.changed(&copy).await.unwrap().left, names(&["inner/.git"]));
        assert!(!source.remove(&copy, false).await.unwrap());
    }

    #[tokio::test]
    async fn a_repository_that_cannot_be_checked_out_is_copied_as_a_folder() {
        // no commit yet
        let place = Place::new(false);
        place.git(&["init", "-q"]);
        assert!(!place.open().await.unwrap().is_git());

        // an ignored folder of a repository
        let place = Place::new(true);
        place.write(".gitignore", "out\n");
        place.commit();
        fs::create_dir(place.project.join("out")).unwrap();
        place.write("out/made", "x");
        let source = Source::open(&place.project.join("out"), &place.home, place.env.clone())
            .await
            .unwrap();
        assert!(!source.is_git());

        // the home of Waja lies in the repository, as when a whole user's home is one
        let place = Place::new(true);
        let home = place.project.join("home");
        let source = Source::open(&place.project.join("sub"), &home, place.env.clone())
            .await
            .unwrap();
        assert!(!source.is_git());
        let copy = source.checkout(&Cancel::new()).await.unwrap();
        assert_eq!(fs::read_to_string(copy.cwd.join("old")).unwrap(), "old");
    }

    #[tokio::test]
    async fn a_folder_that_holds_the_copies_is_refused() {
        let place = Place::new(false);
        let error = Source::open(&place.project, &place.project.join("home"), place.env.clone())
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("Waja keeps its own files"), "{error}");
        assert_eq!(place.text("same"), "same");
    }

    #[tokio::test]
    async fn new_files_are_looked_for_in_the_project_alone() {
        let place = Place::new(true);
        place.write("private", "not part of the project");
        place.write("sub/new", "part of it");
        let source = Source::open(&place.project.join("sub"), &place.home, place.env.clone())
            .await
            .unwrap();
        let copy = source.checkout(&Cancel::new()).await.unwrap();
        assert_eq!(copy.cwd, copy.path.join("sub"));
        assert!(copy.cwd.join("new").exists());
        assert!(!copy.path.join("private").exists());
        // what a worker makes elsewhere in its copy is seen all the same
        fs::write(copy.path.join("elsewhere"), "x").unwrap();
        assert_eq!(source.changed(&copy).await.unwrap().files, names(&["elsewhere"]));
    }

    #[tokio::test]
    async fn a_repository_further_in_is_no_change_of_the_worker() {
        for commit in [false, true] {
            let place = Place::new(true);
            place.git(&["init", "-q", "inner"]);
            place.write("inner/file", "x");
            place.write("new", "never added");
            if commit {
                place.git(&["-C", "inner", "add", "."]);
                place.git(&["-C", "inner", "commit", "-qm", "inner"]);
            }
            let source = place.open().await.unwrap();
            assert!(source.is_git());
            let copy = source.checkout(&Cancel::new()).await.unwrap();
            assert_eq!(source.changed(&copy).await.unwrap(), Changed::default(), "{commit}");
            // the same as a submodule that the user moved on
            if commit {
                place.git(&["add", "inner"]);
                place.git(&["commit", "-qm", "with inner"]);
                place.git(&["-C", "inner", "commit", "--allow-empty", "-qm", "further"]);
                let copy = source.checkout(&Cancel::new()).await.unwrap();
                assert_eq!(source.changed(&copy).await.unwrap(), Changed::default());
                assert!(source.remove(&copy, false).await.unwrap());
            }
            assert!(copy.cwd.join("new").exists());
            assert!(source.remove(&copy, false).await.unwrap());
        }
    }

    #[tokio::test]
    async fn commits_and_build_products_of_a_worker_stay() {
        let place = Place::new(true);
        place.write(".gitignore", "built\n");
        place.commit();
        let source = place.open().await.unwrap();
        let copy = source.checkout(&Cancel::new()).await.unwrap();
        fs::write(copy.cwd.join("built"), "x").unwrap();
        assert_eq!(source.changed(&copy).await.unwrap(), Changed::default());
        assert!(!source.remove(&copy, true).await.unwrap());
        assert!(copy.path.exists());
    }

    #[tokio::test]
    async fn many_workers_share_one_base_and_a_stop_leaves_nothing() {
        let place = Place::new(false);
        let source = place.open().await.unwrap();
        let stop = Cancel::new();
        let copies = join_all((0..32).map(|_| source.checkout(&stop))).await;
        assert_eq!(place.copies(), 33);
        for copy in copies {
            assert!(source.remove(&copy.unwrap(), false).await.unwrap());
        }
        stop.cancel();
        assert!(matches!(source.checkout(&stop).await, Err(Error::Interrupted { .. })));
        drop(source);
        assert_eq!(place.copies(), 0);
    }
}
