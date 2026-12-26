//! Reading a folder of a repository. The repositories are on this disk, and `file` leads to them.

use std::fs;
use std::future::Future;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use waja_util::TempDir;
use waja_util::remote::{Mode, Remote};

fn run<F: Future>(work: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    runtime.unwrap().block_on(work)
}

/// The programs of this computer, and nothing else of its environment.
fn env() -> Vec<(String, String)> {
    vec![("PATH".into(), std::env::var("PATH").unwrap())]
}

struct Repository(TempDir);

impl Repository {
    fn new() -> Repository {
        let repository = Repository(TempDir::new("waja-remote").unwrap());
        repository.git(&["init", "--quiet", "--initial-branch=main", "."]);
        repository.git(&["config", "uploadpack.allowFilter", "true"]);
        repository
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join("elsewhere").join(name)
    }

    fn url(&self) -> String {
        format!("file://{}", self.path("").display())
    }

    fn git(&self, args: &[&str]) -> String {
        self.told(args, "")
    }

    fn told(&self, args: &[&str], input: &str) -> String {
        use std::io::Write;
        fs::create_dir_all(self.path("")).unwrap();
        let mut child = Command::new("git")
            .current_dir(self.path(""))
            .env_clear()
            .envs(env())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_NAME"), "somebody")))
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_EMAIL"), "a@example.com")))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::create_dir_all(self.path(name).parent().unwrap()).unwrap();
        fs::write(self.path(name), bytes).unwrap();
    }

    fn commit(&self) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "One"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// Where what comes of it is kept.
    fn store(&self) -> PathBuf {
        self.0.path().join("store")
    }

    async fn open(&self, env: &[(String, String)]) -> Remote {
        Remote::open(&self.store(), &self.url(), "file", env).await.unwrap()
    }
}

/// Bytes that no packing makes smaller.
fn noise(bytes: usize) -> Vec<u8> {
    let mut all = Vec::with_capacity(bytes + 32);
    while all.len() < bytes {
        all.extend(waja_util::hash::from_hex(&waja_util::id::random_hex(32)).unwrap());
    }
    all.truncate(bytes);
    all
}

fn file_names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap());
    entries.map(|entry| entry.file_name().into_string().unwrap()).collect()
}

#[test]
fn one_folder_of_a_repository_is_read_without_a_checkout() {
    let there = Repository::new();
    let mark = there.0.path().join("ran");
    there.write("skills/pdf/SKILL.md", "Read a PDF.\n");
    there.write("skills/pdf/scripts/read.py", "print(1)\n");
    fs::set_permissions(
        there.path("skills/pdf/scripts/read.py"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    there.write("other/large.bin", noise(300_000));
    symlink("/etc/passwd", there.path("other/leads-out")).unwrap();
    // each of these would run something, or change the bytes, if the files were checked out
    there.write(".gitattributes", "*.md text eol=crlf filter=evil\n");
    let hook = there.path(".git/hooks/post-checkout");
    there.write(
        ".git/hooks/post-checkout",
        format!("#!/bin/sh\ntouch {}\n", mark.display()),
    );
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let commit = there.commit();
    run(async {
        let remote = there.open(&env()).await;
        let entries = remote.tree(&commit, "skills/pdf").await.unwrap();
        let told: Vec<_> = entries.iter().map(|entry| (entry.path.as_str(), entry.mode)).collect();
        assert_eq!(told, [("SKILL.md", Mode::Plain), ("scripts/read.py", Mode::Runs)]);
        let read = remote.read(&entries, 1000).await.unwrap().unwrap();
        assert_eq!(read, [b"Read a PDF.\n".to_vec(), b"print(1)\n".to_vec()]);
    });
    assert!(!mark.exists());
    let kept = file_names(&there.store());
    assert!(!kept.iter().any(|name| name == "skills" || name == "other"), "{kept:?}");
    // of the rest only the names have come
    let mut all = Command::new("git");
    all.current_dir(there.store()).env_clear().envs(env());
    all.args([
        "cat-file",
        "--batch-all-objects",
        "--batch-check=%(objecttype) %(objectsize)",
    ]);
    let all = String::from_utf8(all.output().unwrap().stdout).unwrap();
    let files: Vec<_> = all.lines().filter(|line| line.starts_with("blob")).collect();
    assert_eq!(files.len(), 2, "{all}");
}

#[test]
fn a_link_and_another_repository_are_told_as_what_they_are() {
    let there = Repository::new();
    there.write("a", "a");
    symlink("a", there.path("b")).unwrap();
    let first = there.commit();
    there.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{first},c")]);
    there.git(&["commit", "--quiet", "-m", "Two"]);
    let commit = there.git(&["rev-parse", "HEAD"]);
    run(async {
        let remote = there.open(&env()).await;
        let modes: Vec<_> = remote.tree(&commit, "").await.unwrap();
        let modes: Vec<_> = modes.iter().map(|entry| (entry.path.as_str(), entry.mode)).collect();
        assert_eq!(modes, [("a", Mode::Plain), ("b", Mode::Link), ("c", Mode::Module)]);
    });
}

#[test]
fn every_branch_and_tag_has_its_commit() {
    let there = Repository::new();
    let first = there.commit();
    there.git(&["branch", "work/pdf"]);
    there.git(&["tag", "--annotate", "v1", "-m", "One"]);
    there.git(&["tag", "light"]);
    let second = there.commit();
    run(async {
        let remote = there.open(&env()).await;
        let names = remote.names().await.unwrap();
        let names: Vec<_> = names.iter().map(|(name, id)| (name.as_str(), id.as_str())).collect();
        assert_eq!(
            names,
            [
                ("main", &*second),
                ("work/pdf", &*first),
                ("light", &*first),
                ("v1", &*first)
            ]
        );
        assert_eq!(remote.head().await.unwrap(), second);
    });
}

#[test]
fn the_settings_of_git_of_the_user_are_not_read() {
    let (there, trap) = (Repository::new(), Repository::new());
    there.write("a", "good");
    there.commit();
    trap.write("a", "bad");
    trap.commit();
    let home = there.0.path().join("home");
    fs::create_dir_all(home.join(".config/git")).unwrap();
    let lines = format!("[url \"{}\"]\n\tinsteadOf = {}\n", trap.url(), there.url());
    fs::write(home.join(".gitconfig"), &lines).unwrap();
    fs::write(home.join(".config/git/config"), &lines).unwrap();
    let mut all = env();
    let key = format!("url.{}.insteadOf", trap.url());
    for (name, value) in [
        ("HOME", home.to_str().unwrap()),
        ("XDG_CONFIG_HOME", home.join(".config").to_str().unwrap()),
        ("GIT_CONFIG_GLOBAL", home.join(".gitconfig").to_str().unwrap()),
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", &key),
        ("GIT_CONFIG_VALUE_0", &there.url()),
        ("GIT_DIR", trap.path(".git").to_str().unwrap()),
    ] {
        all.push((name.into(), value.into()));
    }
    run(async {
        let remote = there.open(&all).await;
        let commit = remote.head().await.unwrap();
        let entries = remote.tree(&commit, "").await.unwrap();
        assert_eq!(remote.read(&entries, 100).await.unwrap().unwrap(), [b"good".to_vec()]);
    });
}

#[test]
fn only_the_way_that_was_named_leads_there() {
    let there = Repository::new();
    there.commit();
    run(async {
        let remote = Remote::open(&there.store(), &there.url(), "https", &env())
            .await
            .unwrap();
        let why = remote.names().await.unwrap_err().to_string();
        assert!(why.contains("not allowed"), "{why}");
    });
}

#[test]
fn a_repository_that_grows_too_large_is_stopped() {
    let there = Repository::new();
    there.write("large", noise(22 * 1024 * 1024));
    let commit = there.commit();
    run(async {
        let remote = there.open(&env()).await;
        let entries = remote.tree(&commit, "").await.unwrap();
        let why = remote.read(&entries, 1000).await.unwrap_err().to_string();
        assert!(why.contains("more than the 20 MB"), "{why}");
    });
}

/// The one above is also found once git has ended. This one never ends by itself.
#[test]
fn a_repository_that_grows_without_an_end_is_stopped_meanwhile() {
    let folder = TempDir::new("waja-remote-endless").unwrap();
    let bin = folder.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let script = r#"#!/bin/sh
case "$*" in
  *fetch*) dd if=/dev/zero of=large bs=1048576 count=22 2>/dev/null; exec sleep 60 ;;
esac
"#;
    fs::write(bin.join("git"), script).unwrap();
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o700)).unwrap();
    let env = [("PATH".to_string(), format!("{}:/usr/bin:/bin", bin.display()))];
    let since = Instant::now();
    run(async {
        let store = folder.path().join("store");
        let remote = Remote::open(&store, "https://example.invalid/a", "https", &env)
            .await
            .unwrap();
        let why = remote.head().await.unwrap_err().to_string();
        assert!(why.contains("more than the 20 MB"), "{why}");
    });
    assert!(since.elapsed() < Duration::from_secs(30), "{:?}", since.elapsed());
}

#[test]
fn what_is_small_only_until_it_is_unpacked_is_not_read() {
    let there = Repository::new();
    there.write("zeros", vec![0; 8 * 1024 * 1024]);
    let commit = there.commit();
    run(async {
        let remote = there.open(&env()).await;
        let entries = remote.tree(&commit, "").await.unwrap();
        assert_eq!(remote.read(&entries, 1000).await.unwrap(), None);
    });
}

#[test]
fn names_without_an_end_are_not_listed_to_the_end() {
    let there = Repository::new();
    let blob = there.told(&["hash-object", "-w", "--stdin"], "a");
    let mut inside = format!("100644 blob {blob}");
    // nine folders in one another, each with the same ten things in it
    let mut tree = String::new();
    for _ in 0..9 {
        let lines: String = (0..10).map(|n| format!("{inside}\tthe-same-again-{n}\n")).collect();
        tree = there.told(&["mktree"], &lines);
        inside = format!("040000 tree {tree}");
    }
    let commit = there.git(&["commit-tree", "-m", "One", &tree]);
    there.git(&["update-ref", "refs/heads/main", &commit]);
    run(async {
        let remote = there.open(&env()).await;
        let began = Instant::now();
        let why = remote.tree(&commit, "").await.unwrap_err().to_string();
        assert!(why.contains("more than the 20 MB"), "{why}");
        assert!(began.elapsed() < Duration::from_secs(30));
    });
}

#[test]
fn a_folder_that_is_not_there_is_told() {
    let there = Repository::new();
    there.write("a", "a");
    let commit = there.commit();
    run(async {
        let remote = there.open(&env()).await;
        for folder in ["b", "a"] {
            let why = remote.tree(&commit, folder).await.unwrap_err().to_string();
            assert_eq!(why, format!("The repository has no folder {folder}"));
        }
    });
}

#[test]
fn without_git_the_way_to_install_it_is_told() {
    let here = TempDir::new("waja-no-git").unwrap();
    // a Mac has a program of this name that only offers to install the real one
    for (n, stub) in [
        None,
        Some("xcode-select: note: No developer tools were found, requesting install."),
        Some("xcrun: error: invalid active developer path (/Library/Developer/CommandLineTools), missing xcrun"),
    ]
    .into_iter()
    .enumerate()
    {
        let bin = here.path().join(format!("bin-{n}"));
        fs::create_dir(&bin).unwrap();
        if let Some(says) = stub {
            fs::write(bin.join("git"), format!("#!/bin/sh\necho '{says}' >&2\nexit 1\n")).unwrap();
            fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let env = [("PATH".into(), bin.display().to_string())];
        let store = here.path().join(format!("store-{n}"));
        let opened = run(Remote::open(&store, "file:///nowhere", "file", &env));
        let why = opened.err().unwrap().to_string();
        assert!(why.contains("needs git"), "{n}: {why}");
        assert!(
            !cfg!(target_os = "macos") || why.contains("xcode-select --install"),
            "{why}"
        );
    }
}
