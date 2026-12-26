//! Packages of skills and agents: where they come from, and what is refused before anything of them is shown.
//! The repositories are on this disk.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde_json::json;
use waja_core::App;
use waja_core::boot::Table;
use waja_core::testing::{World, run};
use waja_ext::library::check::{File, Refused, check};
use waja_ext::library::source::{Asked, asked, split};
use waja_ext::library::{self, Move};
use waja_protocol::{Add, Checked, Files, How, Kind, LibraryItem, Source};
use waja_util::{Result, TempDir};

use crate::support::{T, again, start};

mod agents;

const SKILL: &str = "---\nname: PDF Tools\ndescription: Read a PDF.\n---\nOpen the file.\n";

fn home() -> T {
    start(vec![], json!({}), None)
}

/// What is held, by the names of its folders.
fn held(t: &T) -> Vec<PathBuf> {
    let entries = fs::read_dir(t.app.home().join("library/stage"));
    entries
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// A file as git keeps it: its path, its mode and what it holds.
type One = (String, &'static str, Vec<u8>);

fn plain(path: &str, holds: impl AsRef<[u8]>) -> One {
    (path.into(), "100644", holds.as_ref().to_vec())
}

fn with(more: One) -> Vec<One> {
    vec![plain("SKILL.md", SKILL), more]
}

/// A repository with these files in the folder `pack`. It is made piece by piece, so that it can hold what no git
/// would take from a folder.
struct Repository(TempDir);

impl Repository {
    fn new(files: &[One]) -> Repository {
        let repository = Repository(TempDir::new("waja-library").unwrap());
        repository.git(&["init", "--quiet", "--bare", "."], b"");
        repository.git(&["config", "uploadpack.allowFilter", "true"], b"");
        repository.commit("main", files);
        repository
    }

    fn url(&self) -> String {
        format!("file://{}", self.0.path().canonicalize().unwrap().display())
    }

    fn git(&self, args: &[&str], input: &[u8]) -> String {
        let mut child = Command::new("git")
            .current_dir(self.0.path())
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_NAME"), "somebody")))
            .envs(["AUTHOR", "COMMITTER"].map(|who| (format!("GIT_{who}_EMAIL"), "a@example.com")))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    /// Puts a branch on a new commit with these files.
    fn commit(&self, branch: &str, files: &[One]) -> String {
        let mut blobs: BTreeMap<&[u8], String> = BTreeMap::new();
        for (.., holds) in files {
            let blob = || self.git(&["hash-object", "-w", "--stdin"], holds);
            blobs.entry(holds.as_slice()).or_insert_with(blob);
        }
        let lines: Vec<(Vec<&str>, String)> = files
            .iter()
            .map(|(path, mode, holds)| {
                (
                    path.split('/').collect(),
                    format!("{mode} blob {}", blobs[holds.as_slice()]),
                )
            })
            .collect();
        let pack = self.tree(&lines);
        let root = self.git(&["mktree"], format!("040000 tree {pack}\tpack\n").as_bytes());
        let commit = self.git(&["commit-tree", "-m", "One", &root], b"");
        self.git(&["update-ref", &format!("refs/heads/{branch}"), &commit], b"");
        commit
    }

    fn tree(&self, files: &[(Vec<&str>, String)]) -> String {
        let mut lines = String::new();
        let mut folders: BTreeMap<&str, Vec<(Vec<&str>, String)>> = BTreeMap::new();
        for (path, what) in files {
            match path.as_slice() {
                [name] => lines += &format!("{what}\t{name}\0"),
                [folder, rest @ ..] => folders.entry(folder).or_default().push((rest.to_vec(), what.clone())),
                [] => unreachable!(),
            }
        }
        for (folder, files) in folders {
            lines += &format!("040000 tree {}\t{folder}\0", self.tree(&files));
        }
        self.git(&["mktree", "-z"], lines.as_bytes())
    }
}

fn from(t: &T, repository: &Repository, rest: &str) -> Result<Checked> {
    run(library::stage_from(&t.app, &repository.url(), rest, "file"))
}

#[test]
fn a_package_that_could_do_harm_is_refused_and_leaves_nothing() {
    let many = |count: usize| (0..count).map(|n| plain(&format!("n{n}.md"), "a"));
    let secret = format!("The key is ghp_{}.", "a".repeat(36));
    let long = format!("{}.md", "a".repeat(198));
    let t = home();
    for (files, why) in [
        (
            with(("link.md".into(), "120000", b"/etc/passwd".to_vec())),
            "The package has a link, which could lead out of it: link.md",
        ),
        (
            with(plain("../out/a.md", "a")),
            "The package has a name that Waja does not write: ../out/a.md",
        ),
        (
            with(plain(".git/config", "a")),
            "The package has a name that Waja does not write: .git/config",
        ),
        (
            with(plain("a/.GIT/hooks/post-checkout", "a")),
            "The package has a name that Waja does not write: a/.GIT/hooks/post-checkout",
        ),
        (
            with(plain("read\u{202e}dm.sh", "a")),
            "The package has a name that Waja does not write: read\\u{202e}dm.sh",
        ),
        (
            with(plain("two\nlines", "a")),
            "The package has a name that Waja does not write: two\\nlines",
        ),
        (
            with(plain(&long, "a")),
            "The package has a name that Waja does not write",
        ),
        (
            with(plain(".env", "A=1")),
            "The package seems to hold a key or a password: .env",
        ),
        (
            with(plain("notes.md", secret)),
            "The package seems to hold a key or a password: notes.md",
        ),
        (
            many(200).chain([plain("SKILL.md", SKILL)]).collect(),
            "The package has more than 200 files",
        ),
        (
            with(plain("large.md", vec![b'a'; 5 * 1024 * 1024])),
            "The package is larger than 5 MB",
        ),
        (
            with(plain("skill.md", "Something else")),
            "The package has two names that a disk can take for one: SKILL.md and skill.md",
        ),
        (
            with(plain("a/b.md", "a"))
                .into_iter()
                .chain([plain("A/c.md", "a")])
                .collect(),
            "The package has two names that a disk can take for one: A and a",
        ),
        (
            with(plain("a/b.md", "a"))
                .into_iter()
                .chain([plain("A", "a")])
                .collect(),
            "The package has two names that a disk can take for one: A and a",
        ),
        (
            with(plain(
                "model.bin",
                "version https://git-lfs.github.com/spec/v1\noid sha256:1\n",
            )),
            "The package has a file that is kept elsewhere (Git LFS): model.bin",
        ),
        (
            vec![plain("README.md", "Skills")],
            "The folder has no SKILL.md and no agent.json",
        ),
    ] {
        let there = Repository::new(&files);
        let error = from(&t, &there, "main/pack").unwrap_err().to_string();
        assert!(error.starts_with(why), "{why}: {error}");
        assert_eq!(held(&t), [] as [PathBuf; 0], "{why}");
    }
}

#[test]
fn a_package_is_held_as_it_was_shown() {
    let t = home();
    let there = Repository::new(&[plain("README.md", "nothing here")]);
    let files = [
        plain("SKILL.md", SKILL),
        ("scripts/read.py".into(), "100755", b"print(1)\n".to_vec()),
        plain("picture.png", [0x89, b'P', 0, 0xff]),
        plain("long.txt", "a".repeat(64 * 1024 + 1)),
        // what a computer makes by itself is no part of it
        plain(".DS_Store", "a"),
        plain("scripts/__pycache__/read.pyc", "a"),
    ];
    let commit = there.commit("work/pdf", &files);
    let checked = from(&t, &there, "work/pdf/pack").unwrap();
    assert_eq!(checked.number.len(), 16);
    assert_eq!(
        checked.source,
        Source::Git {
            url: there.url(),
            branch: Some("work/pdf".into()),
            folder: "pack".into(),
            commit: commit.clone()
        }
    );
    assert_eq!(
        (checked.kind, &*checked.name, &*checked.title),
        (Kind::Skill, "pdf-tools", "PDF Tools")
    );
    assert_eq!((&*checked.says, &*checked.version), ("Read a PDF.", &commit[..7]));
    let told: Vec<_> = checked
        .files
        .iter()
        .map(|file| (&*file.path, file.size, file.runs, file.text.as_deref()))
        .collect();
    assert_eq!(
        told,
        [
            ("SKILL.md", SKILL.len() as u64, false, Some(SKILL)),
            ("long.txt", 64 * 1024 + 1, false, None),
            ("picture.png", 4, false, None),
            ("scripts/read.py", 9, true, Some("print(1)\n")),
        ]
    );
    let folder = t.app.home().join("library/stage").join(&checked.number);
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(fs::read(folder.join("files/scripts/read.py")).unwrap(), b"print(1)\n");
    assert_eq!(mode(&folder.join("files/scripts/read.py")), 0o700);
    assert_eq!(mode(&folder.join("files/SKILL.md")), 0o600);
    assert_eq!(mode(&folder), 0o700);
    assert!(!folder.join("files/.DS_Store").exists());
    // nothing of the repository stays
    let mut names: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["check.json", "files"]);
    assert_eq!(library::checked(&t.app, &checked.number).unwrap(), checked);
}

#[test]
fn a_link_without_a_branch_is_the_one_that_the_repository_shows() {
    let t = home();
    let there = Repository::new(&[plain("SKILL.md", SKILL)]);
    there.git(&["symbolic-ref", "HEAD", "refs/heads/main"], b"");
    // the package is not at the top of it
    let error = from(&t, &there, "").unwrap_err().to_string();
    assert_eq!(error, "The folder has no SKILL.md and no agent.json");
    let commit = there.git(&["rev-parse", "main"], b"");
    // the link of one commit, as the page of a commit has it
    let checked = from(&t, &there, &format!("{commit}/pack")).unwrap();
    let Source::Git { branch, commit: of, .. } = checked.source else {
        panic!("{:?}", checked.source)
    };
    assert_eq!((branch.as_deref(), &*of), (Some(&*commit), &*commit));
    let error = from(&t, &there, "other/pack").unwrap_err().to_string();
    assert_eq!(
        error,
        "The repository has no branch and no tag for this link: other/pack"
    );
}

#[test]
fn a_name_of_a_branch_may_hold_a_slash() {
    let names = |all: &[&str]| -> Vec<(String, String)> {
        all.iter()
            .map(|name| (name.to_string(), format!("of {name}")))
            .collect()
    };
    let found = |all: &[&str], rest: &str| split(&names(all), rest);
    let is = |branch: &str, folder: &str| Some((branch.to_string(), folder.to_string()));
    assert_eq!(found(&["main"], "main"), is("main", ""));
    assert_eq!(found(&["main"], "main/skills/pdf"), is("main", "skills/pdf"));
    assert_eq!(found(&["work", "work/pdf"], "work/pdf/a"), is("work/pdf", "a"));
    assert_eq!(found(&["work", "work/pdf"], "work/pdfs/a"), is("work", "pdfs/a"));
    assert_eq!(found(&["main"], "mainly/a"), None);
}

#[test]
fn only_https_links_to_github_are_taken() {
    let git = |url: &str, rest: &str| Asked::Git {
        url: url.into(),
        rest: rest.into(),
    };
    let pdf = "https://github.com/example/skills";
    for (text, means) in [
        (pdf, git(pdf, "")),
        ("  https://github.com/example/skills/  ", git(pdf, "")),
        ("https://github.com/example/skills.git", git(pdf, "")),
        ("https://github.com/example/skills?tab=readme-ov-file#pdf", git(pdf, "")),
        (
            "https://github.com/example/skills/tree/main/skills/pdf",
            git(pdf, "main/skills/pdf"),
        ),
        (
            "https://github.com/example/skills/tree/main/my%20skills/%E0%B8%81",
            git(pdf, "main/my skills/ก"),
        ),
        ("/Users/me/skills/pdf", Asked::Folder("/Users/me/skills/pdf".into())),
        ("~/skills/pdf", Asked::Folder("~/skills/pdf".into())),
        ("waja:skill/meeting-tasks", Asked::Waja("skill/meeting-tasks".into())),
    ] {
        assert_eq!(asked(text).unwrap(), means, "{text}");
    }
    for text in [
        "",
        "pdf",
        "../pdf",
        "http://github.com/example/skills",
        "git@github.com:example/skills.git",
        "ssh://git@github.com/example/skills",
        "file:///Users/me/skills",
        "ext::sh -c id",
        "https://me:word@github.com/example/skills",
        "https://github.com:8443/example/skills",
        "https://github.com.example.com/example/skills",
        "https://gitlab.com/example/skills",
        "https://github.com/example",
        "https://github.com/../skills",
        "https://github.com/example/..",
        "https://github.com/--upload-pack=id/skills",
        "https://github.com/example/skills/tree",
        "https://github.com/example/skills/tree/main/../../other",
        "https://github.com/example/skills/tree/main/%2e%2e/other",
        "https://github.com/example/skills/tree/main//a",
        "https://github.com/example/skills/tree/main/a%0Ab",
        "https://github.com/example/skills/tree/main/a%zz",
        "https://github.com/example/skills/issues/1",
        "waja:skill/../agents",
        "waja:other/pdf",
    ] {
        assert!(asked(text).is_err(), "{text}");
    }
}

fn file(path: &str, runs: bool, holds: impl AsRef<[u8]>) -> File {
    File {
        path: path.into(),
        runs,
        bytes: holds.as_ref().to_vec(),
    }
}

#[test]
fn a_script_is_told_whatever_marks_it() {
    let all = [
        file("SKILL.md", false, SKILL),
        file("a", true, "text"),
        file("b", false, "#!/bin/sh\n"),
        file("c", false, [0xcf, 0xfa, 0xed, 0xfe, 0]),
        file("d", false, [0xca, 0xfe, 0xba, 0xbe, 0]),
        file("e", false, b"\x7fELF\x02"),
        file("f.PY", false, "print(1)"),
        file("g.command", false, "ls"),
        file("h.mjs", false, "1"),
        file("i.txt", false, "echo"),
        file("j.json", false, "{}"),
    ];
    let found = check(&all).unwrap();
    assert_eq!(found.scripts, ["a", "b", "c", "d", "e", "f.PY", "g.command", "h.mjs"]);
}

#[test]
fn the_hash_tells_a_moved_name_and_a_mode() {
    let hash = |files: &[File]| check(files).unwrap().hash;
    let skill = || file("SKILL.md", false, SKILL);
    let one = hash(&[skill(), file("ab", false, "c")]);
    assert_eq!(
        one,
        hash(&[file("ab", false, "c"), skill()]),
        "the order does not matter"
    );
    let others = [
        hash(&[skill()]),
        hash(&[skill(), file("a", false, "bc")]),
        hash(&[skill(), file("abc", false, "")]),
        hash(&[skill(), file("ab", true, "c")]),
        hash(&[skill(), file("ab", false, "d")]),
    ];
    assert!(!others.contains(&one));
}

#[test]
fn words_about_keys_are_no_keys() {
    let holds = |text: &str| check(&[file("SKILL.md", false, SKILL), file("a.md", false, text)]);
    for text in [
        "curl -H \"Authorization: Bearer $TOKEN\" https://api.example.com",
        "Authorization: Bearer <your-token-goes-here>",
        "Your key begins with sk- or ghp_ or github_pat_.",
        "export OPENAI_API_KEY=sk-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        "aws_secret_access_key=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "AKIAIOSFODNN7EXAMPLE",
        "GITHUB_TOKEN=ghp_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        "-----BEGIN PRIVATE KEY-----\n...\n-----END PRIVATE KEY-----",
        "class=\"task-management-of-the-whole-team-in-2026\"",
    ] {
        assert!(holds(text).is_ok(), "{text}");
    }
    let some = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8s9T0u1V2w3X4y5Z6a7B8c9D0e1F2g3H4i5J6k7L8m9N0";
    for text in [
        format!("OPENAI_API_KEY=sk-proj-{some}"),
        format!("sk-ant-api03-{some}"),
        format!("gho_{}", &some[..36]),
        format!("github_pat_{}_{}", &some[..22], &some[..59]),
        "AKIA2B3C4D5E6F7G8H9I".to_owned(),
        format!("AIza{}", &some[..35]),
        format!("xoxb-123456789012-1234567890123-{}", &some[..24]),
        format!("Authorization: Bearer {}", &some[..40]),
        format!("aws_secret_access_key = \"{}\"", &some[..40]),
        format!("-----BEGIN RSA PRIVATE KEY-----\n{some}\n"),
        format!("{{\"private_key\": \"-----BEGIN PRIVATE KEY-----\\n{some}\\n\"}}"),
    ] {
        assert_eq!(holds(&text).unwrap_err(), Refused::Secret("a.md".into()), "{text}");
    }
}

#[test]
fn a_manifest_that_cannot_be_used_says_why() {
    let why = |files: &[File]| check(files).unwrap_err().to_string();
    let large = format!("{SKILL}{}", "a".repeat(64 * 1024));
    assert_eq!(
        why(&[file("SKILL.md", false, large)]),
        "The package cannot be used: SKILL.md is larger than 64 KB"
    );
    assert_eq!(
        why(&[file("SKILL.md", false, [0xff, 0xfe])]),
        "The package cannot be used: SKILL.md is not UTF-8"
    );
    let told = why(&[file("agent.json", false, r#"{"v":1,"name":"A","runs":"rm -rf /"}"#)]);
    assert!(
        told.starts_with("The package cannot be used: agent.json: ") && told.contains("runs"),
        "{told}"
    );
    let told = why(&[file("agent.json", false, "{")]);
    assert!(told.starts_with("The package cannot be used: agent.json: "), "{told}");
}

#[test]
fn an_agent_is_told_with_what_it_asks_for() {
    let settings = json!({"v": 1, "name": "Meeting helper", "job": "Notes to tasks", "files": "edit",
        "apps": {"notion": {}, "linear": {}}});
    let found = check(&[
        file("agent.json", false, settings.to_string()),
        file("AGENT.md", false, "Help."),
        file("skills/notes/SKILL.md", false, SKILL),
    ])
    .unwrap();
    assert_eq!(
        (found.kind, &*found.name, &*found.title),
        (Kind::Agent, "meeting-helper", "Meeting helper")
    );
    assert_eq!(found.says, "Notes to tasks");
    assert_eq!(found.apps, ["notion", "linear"]);
    assert_eq!(found.settings.unwrap().files, Files::Edit);
}

#[test]
fn a_folder_of_this_computer_is_read_the_same_way() {
    let t = home();
    let folder = t.app.user_home().join("my skills/pdf");
    fs::create_dir_all(folder.join(".git/hooks")).unwrap();
    fs::create_dir_all(folder.join("scripts")).unwrap();
    fs::write(folder.join("SKILL.md"), "Open the file.\n").unwrap();
    fs::write(folder.join("scripts/read"), "a").unwrap();
    fs::set_permissions(folder.join("scripts/read"), fs::Permissions::from_mode(0o755)).unwrap();
    // a repository of the user is not part of the skill in it
    for n in 0..300 {
        fs::write(folder.join(format!(".git/hooks/{n}")), "a").unwrap();
    }
    let checked = run(library::stage(&t.app, "~/my skills/pdf")).unwrap();
    let path = folder.canonicalize().unwrap().display().to_string();
    assert_eq!(checked.source, Source::Folder { path });
    // the skill does not say how it is called
    assert_eq!((&*checked.name, &*checked.title), ("pdf", "pdf"));
    let told: Vec<_> = checked.files.iter().map(|file| (&*file.path, file.runs)).collect();
    assert_eq!(told, [("SKILL.md", false), ("scripts/read", true)]);
    let before = held(&t).len();
    symlink("/etc/passwd", folder.join("notes.md")).unwrap();
    let error = run(library::stage(&t.app, folder.to_str().unwrap()))
        .unwrap_err()
        .to_string();
    assert_eq!(error, "The package has a link, which could lead out of it: notes.md");
    let error = run(library::stage(&t.app, "~/nothing")).unwrap_err().to_string();
    assert_eq!(error, "There is no folder ~/nothing");
    assert_eq!(held(&t).len(), before);
}

#[test]
#[cfg(target_os = "macos")]
fn names_that_the_disk_takes_for_one_are_refused() {
    let t = home();
    for files in [
        [plain("caf\u{e9}.md", "a"), plain("cafe\u{301}.md", "b")],
        [plain("caf\u{e9}/a.md", "a"), plain("cafe\u{301}/b.md", "b")],
    ] {
        let there = Repository::new(&[vec![plain("SKILL.md", SKILL)], files.to_vec()].concat());
        let error = from(&t, &there, "main/pack").unwrap_err().to_string();
        assert!(
            error.starts_with("The package has two names that a disk can take for one: "),
            "{error}"
        );
        assert_eq!(held(&t), [] as [PathBuf; 0]);
    }
}

#[test]
fn what_was_staged_an_hour_ago_is_gone() {
    let t = home();
    let there = Repository::new(&[plain("SKILL.md", SKILL)]);
    let old = from(&t, &there, "main/pack").unwrap();
    let new = from(&t, &there, "main/pack").unwrap();
    let folder = t.app.home().join("library/stage").join(&old.number);
    let then = SystemTime::now() - Duration::from_secs(3601);
    fs::File::open(&folder).unwrap().set_modified(then).unwrap();
    assert_eq!(
        library::checked(&t.app, &old.number).unwrap_err().to_string(),
        "The check is too old. Check it again"
    );
    library::sweep(&t.app).unwrap();
    assert_eq!(held(&t), [t.app.home().join("library/stage").join(&new.number)]);
    for number in ["", "..", "../../agents", "0123456789abcdef"] {
        let error = library::checked(&t.app, number).unwrap_err().to_string();
        assert_eq!(error, "The check is too old. Check it again", "{number}");
    }
}

#[test]
fn a_place_to_hold_that_leads_elsewhere_is_not_used() {
    let t = home();
    let elsewhere = t.app.user_home().join("elsewhere");
    fs::create_dir_all(elsewhere.join("0123456789abcdef")).unwrap();
    fs::create_dir_all(t.app.home().join("library")).unwrap();
    symlink(&elsewhere, t.app.home().join("library/stage")).unwrap();
    let there = Repository::new(&[plain("SKILL.md", SKILL)]);
    assert!(from(&t, &there, "main/pack").is_err());
    assert!(library::sweep(&t.app).is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
}

/// Runs only with `WAJA_LIVE=1`: reads an agent of Waja from its own repository on GitHub.
#[test]
fn live_a_folder_of_a_repository_on_github() {
    if std::env::var("WAJA_LIVE").as_deref() != Ok("1") {
        return;
    }
    let t = home();
    let link = "https://github.com/waja-agent/waja/tree/main/assets/agents/lead";
    let checked = run(library::stage(&t.app, link)).unwrap();
    assert_eq!(checked.kind, Kind::Agent);
    let names: Vec<_> = checked.files.iter().map(|file| &*file.path).collect();
    assert_eq!(names, ["AGENT.md", "agent.json"]);
}

// ---- adding, updating and removing ----

/// Everything below the home that an operation may leave behind, by its path.
type State = BTreeMap<String, Vec<u8>>;

fn state(t: &T) -> State {
    fn walk(root: &Path, folder: &Path, all: &mut State) {
        for entry in fs::read_dir(folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.is_symlink() {
                walk(root, &path, all);
            } else {
                let name = path.strip_prefix(root).unwrap().display().to_string();
                all.insert(name, fs::read(&path).unwrap_or_default());
            }
        }
    }
    let mut all = State::new();
    for folder in ["config/.waja/skills", "agents", "library/kept", "library/old"] {
        walk(t.app.home(), &t.app.home().join(folder), &mut all);
    }
    for file in ["library.json", "library/change.json"] {
        if let Ok(text) = fs::read_to_string(t.app.home().join(file)) {
            // the same for every temporary home
            let text = text.replace(t.app.user_home().to_str().unwrap(), "~");
            all.insert(file.into(), text.into_bytes());
        }
    }
    all
}

/// The folder that the user gives, with a skill in it.
fn source(t: &T, folder: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = t.app.user_home().join(folder);
    let _ = fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

const ONE: [(&str, &str); 2] = [("SKILL.md", SKILL), ("scripts/read.py", "print(1)\n")];
const TWO: [(&str, &str); 3] = [
    ("SKILL.md", SKILL),
    ("scripts/read.py", "print(2)\n"),
    ("notes.md", "new"),
];

fn holds(t: &T, folder: &Path) -> Checked {
    run(library::stage(&t.app, folder.to_str().unwrap())).unwrap()
}

fn yes(checked: &Checked) -> Add {
    Add {
        hash: checked.hash.clone(),
        ..Default::default()
    }
}

fn adds(t: &T, folder: &str, files: &[(&str, &str)]) -> String {
    let checked = holds(t, &source(t, folder, files));
    library::add(&t.app, &checked.number, &yes(&checked)).unwrap()
}

fn skill(t: &T, name: &str) -> PathBuf {
    t.app.home().join("config/.waja/skills").join(name)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Work {
    Add,
    Update,
    UpdateEdited,
    KeepEdited,
    Remove,
    RemoveEdited,
}

impl Work {
    fn before(self) -> T {
        let t = home();
        if !matches!(self, Work::Add) {
            assert_eq!(adds(&t, "from", &ONE), "skill/pdf-tools");
        }
        if matches!(self, Work::UpdateEdited | Work::KeepEdited | Work::RemoveEdited) {
            fs::write(skill(&t, "pdf-tools/SKILL.md"), "mine").unwrap();
        }
        t
    }

    fn moves(self, t: &T) -> Move {
        if matches!(self, Work::Remove | Work::RemoveEdited) {
            return Move::removes(&t.app, "skill/pdf-tools").unwrap();
        }
        let checked = holds(t, &source(t, "from", &TWO));
        let keep = match self {
            Work::UpdateEdited => Some(false),
            Work::KeepEdited => Some(true),
            _ => None,
        };
        let add = Add { keep, ..yes(&checked) };
        Move::adds(&t.app, &checked.number, &add).unwrap()
    }
}

#[test]
fn a_stop_at_any_step_leaves_the_old_or_the_new_and_nothing_between() {
    for work in [
        Work::Add,
        Work::Update,
        Work::UpdateEdited,
        Work::KeepEdited,
        Work::Remove,
        Work::RemoveEdited,
    ] {
        let after = {
            let t = work.before();
            let moves = work.moves(&t);
            (0..Move::STEPS).for_each(|step| moves.step(&t.app, step).unwrap());
            state(&t)
        };
        assert!(!after.contains_key("library/change.json"), "{work:?}");
        let mut seen = [false; 2];
        for stop in 0..=Move::STEPS {
            let t = work.before();
            let before = state(&t);
            assert_ne!(before, after, "{work:?}");
            let moves = work.moves(&t);
            (0..stop).for_each(|step| moves.step(&t.app, step).unwrap());
            // a day later, when nothing is held any more
            let _ = fs::remove_dir_all(t.app.home().join("library/stage"));
            library::settle(&t.app).unwrap();
            let now = state(&t);
            let ended = [now == before, now == after];
            assert!(ended.contains(&true), "{work:?} {stop}: {:?}", now.keys());
            seen = [seen[0] | ended[0], seen[1] | ended[1]];
            library::settle(&t.app).unwrap();
            assert_eq!(state(&t), now, "settled is settled");
        }
        assert_eq!(seen, [true; 2], "{work:?}");
    }
}

#[test]
fn a_stop_while_it_is_settled_is_settled_too() {
    for work in [Work::Update, Work::UpdateEdited, Work::RemoveEdited] {
        let t = work.before();
        let before = state(&t);
        let moves = work.moves(&t);
        moves.step(&t.app, 0).unwrap();
        moves.step(&t.app, 1).unwrap();
        // what is put back has come to its place, and the note of it is still there
        fs::rename(
            t.app.home().join("library/old").join(moves.number()),
            skill(&t, "pdf-tools"),
        )
        .unwrap();
        library::settle(&t.app).unwrap();
        assert_eq!(state(&t), before, "{work:?}");
    }
}

#[test]
fn a_skill_is_added_updated_and_removed() {
    let t = home();
    assert_eq!(adds(&t, "from", &ONE), "skill/pdf-tools");
    assert_eq!(read(&skill(&t, "pdf-tools/scripts/read.py")), "print(1)\n");
    let record = &library::records(&t.app).unwrap()["skill/pdf-tools"];
    assert_eq!(record.files.len(), 2);
    assert_eq!(record.at, t.app.now());
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&t.app.home().join("library.json")), 0o600);

    let checked = holds(&t, &source(&t, "from", &TWO));
    assert_eq!(checked.replaces.as_deref(), Some("skill/pdf-tools"));
    assert_eq!((checked.edited, checked.same.as_deref()), (false, None));
    let changes: Vec<_> = checked
        .changes
        .iter()
        .map(|change| (&*change.path, change.how))
        .collect();
    assert_eq!(changes, [("notes.md", How::Added), ("scripts/read.py", How::Changed)]);
    library::add(&t.app, &checked.number, &yes(&checked)).unwrap();
    assert_eq!(read(&skill(&t, "pdf-tools/scripts/read.py")), "print(2)\n");
    assert_eq!(held(&t), [] as [PathBuf; 0], "nothing is held of what was added");

    let checked = holds(&t, &source(&t, "from", &ONE));
    let changes: Vec<_> = checked
        .changes
        .iter()
        .map(|change| (&*change.path, change.how))
        .collect();
    assert_eq!(changes, [("notes.md", How::Removed), ("scripts/read.py", How::Changed)]);

    library::remove(&t.app, "skill/pdf-tools").unwrap();
    assert!(!skill(&t, "pdf-tools").exists());
    assert!(library::records(&t.app).unwrap().is_empty());
    assert!(!t.app.home().join("library/kept").exists(), "nobody changed it");
    let error = library::remove(&t.app, "skill/pdf-tools").unwrap_err().to_string();
    assert_eq!(error, "Unknown package: skill/pdf-tools");
}

#[test]
fn only_what_was_shown_is_added() {
    let refused = "The package is not the one that was shown. Check it again";
    let t = home();
    let from = source(&t, "from", &ONE);
    let before = state(&t);
    type Change = fn(&Path);
    let changes: [Change; 4] = [
        |files| fs::write(files.join("scripts/read.py"), "print(3)\n").unwrap(),
        |files| fs::write(files.join("more.md"), "a").unwrap(),
        |files| fs::remove_file(files.join("scripts/read.py")).unwrap(),
        |files| fs::set_permissions(files.join("SKILL.md"), fs::Permissions::from_mode(0o700)).unwrap(),
    ];
    for change in changes {
        let checked = holds(&t, &from);
        change(&t.app.home().join("library/stage").join(&checked.number).join("files"));
        let error = library::add(&t.app, &checked.number, &yes(&checked)).unwrap_err();
        assert_eq!(error.to_string(), refused);
    }
    let checked = holds(&t, &from);
    let other = Add {
        hash: "0".repeat(64),
        ..Default::default()
    };
    let error = library::add(&t.app, &checked.number, &other).unwrap_err();
    assert_eq!(error.to_string(), refused);
    assert_eq!(state(&t), before);
    // the name comes from the files, and not from the note beside them
    let note = t
        .app
        .home()
        .join("library/stage")
        .join(&checked.number)
        .join("check.json");
    fs::write(&note, read(&note).replace("\"pdf-tools\"", "\"../../../agents/lead\"")).unwrap();
    let id = library::add(&t.app, &checked.number, &yes(&checked)).unwrap();
    assert_eq!(id, "skill/pdf-tools");
}

#[test]
fn the_same_package_twice_is_kept_once() {
    let t = home();
    adds(&t, "from", &ONE);
    let before = state(&t);
    let checked = holds(&t, &source(&t, "another", &ONE));
    assert_eq!(checked.same.as_deref(), Some("skill/pdf-tools"));
    assert_eq!(adds(&t, "another", &ONE), "skill/pdf-tools");
    assert_eq!(state(&t), before);
    // one that the user has put there by hand is known from then on
    let t = home();
    fs::create_dir_all(skill(&t, "pdf-tools")).unwrap();
    fs::write(skill(&t, "pdf-tools/SKILL.md"), SKILL).unwrap();
    assert_eq!(adds(&t, "from", &ONE[..1]), "skill/pdf-tools");
    assert_eq!(library::records(&t.app).unwrap().len(), 1);
    assert!(!library::edited(&t.app, "skill/pdf-tools").unwrap());
}

#[test]
fn another_package_of_the_same_name_gets_a_number() {
    let t = home();
    fs::create_dir_all(skill(&t, "pdf-tools")).unwrap();
    fs::write(skill(&t, "pdf-tools/SKILL.md"), "made by hand").unwrap();
    assert_eq!(adds(&t, "from", &ONE), "skill/pdf-tools-2");
    assert_eq!(adds(&t, "other", &TWO), "skill/pdf-tools-3");
    assert_eq!(read(&skill(&t, "pdf-tools/SKILL.md")), "made by hand");
    for n in 4..=20 {
        fs::create_dir_all(skill(&t, &format!("pdf-tools-{n}"))).unwrap();
        fs::write(skill(&t, &format!("pdf-tools-{n}/SKILL.md")), "made by hand").unwrap();
    }
    let checked = holds(&t, &source(&t, "third", &TWO[..2]));
    let error = library::add(&t.app, &checked.number, &yes(&checked)).unwrap_err();
    assert_eq!(error.to_string(), "There are too many packages called pdf-tools");
}

#[test]
fn what_the_user_changed_is_never_written_over() {
    let t = home();
    adds(&t, "from", &ONE);
    let mine = skill(&t, "pdf-tools/SKILL.md");
    fs::write(&mine, "mine").unwrap();
    fs::write(skill(&t, "pdf-tools/own.md"), "my own").unwrap();
    assert!(library::edited(&t.app, "skill/pdf-tools").unwrap());
    let checked = holds(&t, &source(&t, "from", &TWO));
    assert!(checked.edited);
    // it must be said
    let error = library::add(&t.app, &checked.number, &yes(&checked)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "You have changed this package. Say whether your changes stay"
    );
    assert_eq!(read(&mine), "mine");
    let keep = |keep| Add {
        keep: Some(keep),
        ..yes(&checked)
    };
    library::add(&t.app, &checked.number, &keep(true)).unwrap();
    assert_eq!(read(&mine), "mine");
    assert!(library::records(&t.app).unwrap()["skill/pdf-tools"].skipped.is_some());
    // now the new one, twice on one day
    for (n, files) in [(1, TWO.as_slice()), (2, ONE.as_slice())] {
        fs::write(&mine, format!("mine {n}")).unwrap();
        let checked = holds(&t, &source(&t, "from", files));
        let add = Add {
            keep: Some(false),
            ..yes(&checked)
        };
        library::add(&t.app, &checked.number, &add).unwrap();
        assert_eq!(read(&mine), SKILL);
        assert!(library::records(&t.app).unwrap()["skill/pdf-tools"].skipped.is_none());
    }
    fs::write(&mine, "mine 3").unwrap();
    library::remove(&t.app, "skill/pdf-tools").unwrap();
    let kept = t.app.home().join("library/kept");
    let mut names: Vec<_> = fs::read_dir(&kept)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    names.sort();
    let texts: Vec<_> = names.iter().map(|folder| read(&folder.join("SKILL.md"))).collect();
    assert_eq!(texts, ["mine 1", "mine 2", "mine 3"]);
    assert_eq!(read(&names[0].join("own.md")), "my own");
    let day = names[0].file_name().unwrap().to_str().unwrap().to_owned();
    assert!(
        day.starts_with("pdf-tools-2027-01-1") && day.len() == "pdf-tools-2027-01-15".len(),
        "{day}"
    );
}

#[test]
fn a_change_after_the_review_asks_for_another_review() {
    let t = home();
    adds(&t, "from", &ONE);
    let checked = holds(&t, &source(&t, "from", &TWO));
    assert!(!checked.edited);
    fs::write(skill(&t, "pdf-tools/SKILL.md"), "mine").unwrap();
    for keep in [None, Some(false), Some(true)] {
        let add = Add { keep, ..yes(&checked) };
        let error = library::add(&t.app, &checked.number, &add).unwrap_err();
        assert_eq!(
            error.to_string(),
            "What is installed was changed since the check. Check it again"
        );
    }
    assert_eq!(read(&skill(&t, "pdf-tools/SKILL.md")), "mine");
}

#[test]
fn what_a_computer_makes_by_itself_is_no_change() {
    let t = home();
    adds(&t, "from", &ONE);
    let folder = skill(&t, "pdf-tools");
    fs::create_dir_all(folder.join("scripts/__pycache__")).unwrap();
    fs::write(folder.join("scripts/__pycache__/read.cpython-313.pyc"), "a").unwrap();
    fs::write(folder.join(".DS_Store"), "a").unwrap();
    assert!(!library::edited(&t.app, "skill/pdf-tools").unwrap());
    // the history that somebody began to keep of it is theirs
    fs::create_dir_all(folder.join(".git")).unwrap();
    fs::write(folder.join(".git/HEAD"), "a").unwrap();
    assert!(library::edited(&t.app, "skill/pdf-tools").unwrap());
    fs::remove_dir_all(folder.join(".git")).unwrap();
    symlink("/etc/passwd", folder.join("link")).unwrap();
    assert!(library::edited(&t.app, "skill/pdf-tools").unwrap());
}

#[test]
fn one_that_the_user_threw_away_can_be_added_again() {
    let t = home();
    adds(&t, "from", &ONE);
    fs::remove_dir_all(skill(&t, "pdf-tools")).unwrap();
    let checked = holds(&t, &source(&t, "from", &TWO));
    assert_eq!((checked.edited, checked.changes.len()), (false, 0));
    assert_eq!(
        library::add(&t.app, &checked.number, &yes(&checked)).unwrap(),
        "skill/pdf-tools"
    );
    assert_eq!(read(&skill(&t, "pdf-tools/notes.md")), "new");
    fs::remove_dir_all(skill(&t, "pdf-tools")).unwrap();
    library::remove(&t.app, "skill/pdf-tools").unwrap();
    assert!(library::records(&t.app).unwrap().is_empty());
}

/// Another program on the same home.
fn beside(home: &Path) -> std::rc::Rc<App> {
    let world = World::new();
    let mut boot = world.boot();
    boot.home = home.to_owned();
    App::new(boot)
}

#[test]
fn two_programs_that_add_at_once_both_end_well() {
    let t = home();
    let one = holds(&t, &source(&t, "one", &ONE));
    let same = holds(&t, &source(&t, "same", &ONE));
    let other = holds(&t, &source(&t, "other", &TWO));
    let ids: Vec<String> = std::thread::scope(|scope| {
        let all = [&one, &same, &other].map(|checked| {
            let home = t.app.home().to_owned();
            scope.spawn(move || library::add(&beside(&home), &checked.number, &yes(checked)).unwrap())
        });
        all.into_iter().map(|one| one.join().unwrap()).collect()
    });
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[0], ids[2]);
    let records = library::records(&t.app).unwrap();
    let names: Vec<_> = records.keys().map(String::as_str).collect();
    assert_eq!(names, ["skill/pdf-tools", "skill/pdf-tools-2"]);
    for id in names {
        assert!(!library::edited(&t.app, id).unwrap(), "{id}");
    }
}

#[test]
fn a_newer_library_file_is_not_written_over() {
    for text in ["{\"v\":2,\"items\":{}}", "{", "{\"v\":1,\"items\":{\"skill/a\":{}}}"] {
        let t = home();
        let checked = holds(&t, &source(&t, "from", &ONE));
        let file = t.app.home().join("library.json");
        fs::write(&file, text).unwrap();
        let error = library::add(&t.app, &checked.number, &yes(&checked)).unwrap_err();
        assert!(error.to_string().starts_with("library.json"), "{error}");
        assert!(library::remove(&t.app, "skill/a").is_err());
        assert_eq!(read(&file), text);
        assert!(!skill(&t, "pdf-tools").exists());
    }
}

#[test]
fn a_note_of_a_newer_waja_is_left_to_it() {
    let t = home();
    let checked = holds(&t, &source(&t, "from", &ONE));
    let note = t.app.home().join("library/change.json");
    fs::write(&note, "{\"v\":2}").unwrap();
    assert!(library::settle(&t.app).is_err());
    assert!(library::add(&t.app, &checked.number, &yes(&checked)).is_err());
    assert_eq!(read(&note), "{\"v\":2}");
}

#[test]
fn a_place_that_is_a_link_or_somebody_elses_is_left_alone() {
    let t = home();
    let elsewhere = source(&t, "elsewhere", &ONE);
    fs::create_dir_all(skill(&t, "")).unwrap();
    symlink(&elsewhere, skill(&t, "pdf-tools")).unwrap();
    let checked = holds(&t, &source(&t, "from", &TWO));
    let error = library::add(&t.app, &checked.number, &yes(&checked)).unwrap_err();
    assert!(error.to_string().ends_with("pdf-tools is a symlink"), "{error}");
    // one that was installed and has become a link
    let t = home();
    adds(&t, "from", &ONE);
    fs::rename(skill(&t, "pdf-tools"), t.app.user_home().join("moved")).unwrap();
    symlink(t.app.user_home().join("moved"), skill(&t, "pdf-tools")).unwrap();
    assert!(library::remove(&t.app, "skill/pdf-tools").is_err());
    assert!(t.app.user_home().join("moved/SKILL.md").exists());
    // somebody takes the place while the old one is away
    let t = Work::UpdateEdited.before();
    let moves = Work::UpdateEdited.moves(&t);
    moves.step(&t.app, 0).unwrap();
    moves.step(&t.app, 1).unwrap();
    fs::create_dir_all(skill(&t, "pdf-tools")).unwrap();
    fs::write(skill(&t, "pdf-tools/SKILL.md"), "somebody else").unwrap();
    assert!(moves.step(&t.app, 2).is_err());
    library::settle(&t.app).unwrap();
    assert_eq!(read(&skill(&t, "pdf-tools/SKILL.md")), "somebody else");
    let all = state(&t);
    let kept: Vec<_> = all
        .iter()
        .filter(|(name, _)| name.starts_with("library/kept/"))
        .collect();
    assert!(
        kept.iter().any(|(_, text)| *text == b"mine"),
        "what was away is not lost: {:?}",
        all.keys()
    );
}

/// Nobody may delete what is in such a folder. The next change must not wait for that forever.
#[test]
fn an_old_package_that_cannot_be_deleted_holds_nothing_up() {
    let t = home();
    adds(&t, "from", &ONE);
    let scripts = skill(&t, "pdf-tools/scripts");
    fs::set_permissions(&scripts, fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(adds(&t, "from", &TWO), "skill/pdf-tools");
    assert_eq!(read(&skill(&t, "pdf-tools/notes.md")), "new");
    library::remove(&t.app, "skill/pdf-tools").unwrap();
    assert!(!t.app.home().join("library/change.json").exists());
    // so that the temporary home can go
    for entry in fs::read_dir(t.app.home().join("library/old")).unwrap() {
        let scripts = entry.unwrap().path().join("scripts");
        fs::set_permissions(scripts, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn a_run_settles_what_was_left() {
    let mut t = Work::Update.before();
    let before = state(&t);
    let moves = Work::Update.moves(&t);
    moves.step(&t.app, 0).unwrap();
    moves.step(&t.app, 1).unwrap();
    assert!(!skill(&t, "pdf-tools").exists());
    let table = Table {
        modules: waja_ext::MODULES,
        plugins: &[],
    };
    t = again(t, &table, &[], vec![]);
    waja_ext::skills::discover(&t.app);
    assert_eq!(state(&t), before);
}

// ---- what there is, and what is new ----

#[test]
fn every_skill_of_waja_passes_its_own_check() {
    let t = home();
    let mut listed = library::listed(&t.app).unwrap();
    listed.retain(|item| item.kind == Kind::Skill);
    let ids: Vec<_> = listed.iter().map(|item| item.id.as_str()).collect();
    let skills = [
        "skill/meeting-tasks",
        "skill/project-plan",
        "skill/summarize-documents",
        "skill/compare-sources",
        "skill/find-root-cause",
        "skill/write-tests",
    ];
    assert_eq!(ids, skills);
    for item in &listed {
        assert!(!item.installed && !item.edited && item.newer.is_none(), "{}", item.id);
        assert!(["general", "code"].contains(&item.group.as_str()), "{}", item.id);
        let english = item.english.as_ref().unwrap();
        for text in [&item.title, &item.says, &english.title, &english.says, &item.version] {
            assert!(!text.is_empty(), "{}", item.id);
        }
        assert_eq!(item.source, Source::Waja { id: item.id.clone() });
        let checked = run(library::stage(&t.app, &format!("waja:{}", item.id))).unwrap();
        assert_eq!(
            format!("skill/{}", checked.name),
            item.id,
            "it is installed under its own name"
        );
        assert_eq!(
            (checked.title, checked.version),
            (english.title.clone(), item.version.clone())
        );
        assert!(
            checked.says.contains("Use "),
            "it says when it is for: {}",
            checked.says
        );
        let files: Vec<_> = checked.files.iter().map(|file| &*file.path).collect();
        assert_eq!(files, ["SKILL.md"]);
        assert!(
            checked.files[0].size <= 6 * 1024 && !checked.files[0].runs,
            "{}",
            item.id
        );
    }
    // nothing lies there that the list does not name
    let named = |path: &str| {
        skills
            .iter()
            .any(|id| path == format!("{}/SKILL.md", id.replacen('/', "s/", 1)))
    };
    let lies = waja_core::assets::LIBRARY.iter().map(|(path, _)| *path);
    let lies = lies.filter(|path| *path != "index.json" && !path.starts_with("agents/"));
    assert!({ lies }.all(named));
}

#[test]
fn the_library_is_listed_without_the_net() {
    let t = home();
    let repository = Repository::new(&[plain("SKILL.md", SKILL.replace("PDF Tools", "Far"))]);
    let far = from(&t, &repository, "main/pack").unwrap();
    library::add(&t.app, &far.number, &yes(&far)).unwrap();
    drop(repository);
    adds(&t, "from", &ONE);
    let ours = run(library::stage(&t.app, "waja:skill/write-tests")).unwrap();
    library::add(&t.app, &ours.number, &yes(&ours)).unwrap();
    fs::write(skill(&t, "pdf-tools/SKILL.md"), "---\nname: Mine\n---\n").unwrap();

    let listed = library::listed(&t.app).unwrap();
    assert_eq!(listed.len(), 11);
    let one = |id: &str| listed.iter().find(|item| item.id == id).unwrap();
    let tests = one("skill/write-tests");
    assert!(tests.installed && !tests.edited && tests.newer.is_none());
    assert_eq!((tests.title.as_str(), tests.group.as_str()), ("เขียนเทสต์", "code"));
    assert!(!one("skill/meeting-tasks").installed);
    let far = one("skill/far");
    assert!(far.installed && !far.edited && far.newer.is_none() && far.failed.is_none());
    assert_eq!(
        (far.name.as_str(), far.title.as_str(), far.says.as_str()),
        ("far", "Far", "Read a PDF.")
    );
    assert_eq!((far.group.as_str(), far.version.len()), ("yours", 7));
    let mine = one("skill/pdf-tools");
    assert!(mine.edited && mine.english.is_none());
    assert_eq!((mine.title.as_str(), mine.says.as_str()), ("Mine", ""), "as it is now");
    // one that is gone is told by its name
    fs::remove_dir_all(skill(&t, "pdf-tools")).unwrap();
    let listed = library::listed(&t.app).unwrap();
    let mine = listed.iter().find(|item| item.id == "skill/pdf-tools").unwrap();
    assert!(mine.edited && mine.title == "pdf-tools");
}

/// Changes the note of what is installed, as an earlier Waja would have written it.
fn rewrite(t: &T, id: &str, change: impl FnOnce(&mut serde_json::Value)) {
    let file = t.app.home().join("library.json");
    let mut value: serde_json::Value = serde_json::from_str(&read(&file)).unwrap();
    change(&mut value["items"][id]);
    fs::write(file, value.to_string()).unwrap();
}

#[test]
fn a_skill_of_waja_that_is_older_is_told_and_renewed() {
    let t = home();
    let id = "skill/write-tests";
    let ours = run(library::stage(&t.app, "waja:skill/write-tests")).unwrap();
    library::add(&t.app, &ours.number, &yes(&ours)).unwrap();
    let old = "---\nname: Write tests\nversion: 0\n---\nOld.\n";
    fs::write(skill(&t, "write-tests/SKILL.md"), old).unwrap();
    rewrite(&t, id, |item| {
        item["files"]["SKILL.md"] = waja_util::hash::sha256_hex(old.as_bytes()).into();
        item["version"] = "0".into();
    });
    let one = |t: &T| -> LibraryItem {
        let listed = library::listed(&t.app).unwrap().into_iter();
        listed.into_iter().find(|item| item.id == id).unwrap()
    };
    let item = one(&t);
    assert_eq!((item.version.as_str(), item.newer.as_deref()), ("0", Some("1")));
    assert!(!item.edited);
    assert_eq!(run(library::news(&t.app, "file")).unwrap(), [item]);
    // the user stays with the old one
    fs::write(skill(&t, "write-tests/SKILL.md"), "mine").unwrap();
    let checked = run(library::again(&t.app, id, "file")).unwrap();
    let keep = Some(true);
    library::add(&t.app, &checked.number, &Add { keep, ..yes(&checked) }).unwrap();
    assert!(one(&t).newer.is_none() && one(&t).edited);
    assert!(run(library::news(&t.app, "file")).unwrap().is_empty());
    // and takes the new one after all
    let checked = run(library::again(&t.app, id, "file")).unwrap();
    assert_eq!(checked.replaces.as_deref(), Some(id));
    let keep = Some(false);
    library::add(&t.app, &checked.number, &Add { keep, ..yes(&checked) }).unwrap();
    assert_eq!((one(&t).version.as_str(), one(&t).edited), ("1", false));
}

#[test]
fn news_of_one_source_that_fails_does_not_hide_the_others() {
    let t = home();
    let named = |name: &str| [plain("SKILL.md", SKILL.replace("PDF Tools", name))];
    let add = |repository: &Repository, rest: &str| {
        let checked = from(&t, repository, rest).unwrap();
        library::add(&t.app, &checked.number, &yes(&checked)).unwrap()
    };
    let (gone, moves, stays) = ("Gone", "Moves", "Stays");
    let [gone, moves, stays] = [gone, moves, stays].map(|name| Repository::new(&named(name)));
    let pinned = Repository::new(&named("Pinned"));
    let commit = pinned.git(&["rev-parse", "refs/heads/main"], b"");
    add(&gone, "main/pack");
    add(&moves, "main/pack");
    add(&stays, "main/pack");
    add(&pinned, &format!("{commit}/pack"));
    assert!(run(library::news(&t.app, "file")).unwrap().is_empty());

    drop(gone);
    let mut more = named("Moves").to_vec();
    more.push(plain("notes.md", "new"));
    let newest = moves.commit("main", &more);
    pinned.commit("main", &more);
    let news = run(library::news(&t.app, "file")).unwrap();
    let ids: Vec<_> = news.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ids, ["skill/gone", "skill/moves"]);
    assert!(news[0].newer.is_none() && !news[0].failed.as_ref().unwrap().is_empty());
    assert_eq!((news[1].newer.as_deref(), &news[1].failed), (Some(&newest[..7]), &None));

    let checked = run(library::again(&t.app, "skill/moves", "file")).unwrap();
    assert_eq!(checked.replaces.as_deref(), Some("skill/moves"));
    assert_eq!(checked.changes.len(), 1);
    // the version that the user did not want is no news
    fs::write(skill(&t, "moves/SKILL.md"), "mine").unwrap();
    let checked = run(library::again(&t.app, "skill/moves", "file")).unwrap();
    let keep = Some(true);
    library::add(&t.app, &checked.number, &Add { keep, ..yes(&checked) }).unwrap();
    let news = run(library::news(&t.app, "file")).unwrap();
    assert_eq!(news.len(), 1, "{news:?}");
    // a branch that is gone is a reason as well
    stays.git(&["update-ref", "-d", "refs/heads/main"], b"");
    let news = run(library::news(&t.app, "file")).unwrap();
    assert!(news[1].failed.as_ref().unwrap().contains("no branch"), "{news:?}");
    assert!(held(&t).len() <= 8, "what was only looked at is not held");
}

#[test]
fn a_package_is_looked_at_again_only_where_it_came_from() {
    let t = home();
    let id = adds(&t, "from", &ONE);
    source(&t, "from", &TWO);
    let checked = run(library::again(&t.app, &id, "https")).unwrap();
    assert_eq!(checked.replaces.as_ref(), Some(&id));
    assert_eq!(checked.changes.len(), 2);
    for unknown in ["skill/other", "skill/../x", "pdf"] {
        let error = run(library::again(&t.app, unknown, "https")).unwrap_err();
        assert!(matches!(error, waja_util::Error::Lookup(_)), "{unknown}: {error}");
    }
    // a source that no user could have given
    for url in [
        "https://example.com/a/b",
        "https://name:word@github.com/a/b",
        "file:///tmp/a",
        "--upload-pack=x",
    ] {
        rewrite(&t, &id, |item| {
            item["source"] = json!({"from":"git","url":url,"branch":"main","folder":"x","commit":"a".repeat(40)});
        });
        let error = run(library::again(&t.app, &id, "https")).unwrap_err().to_string();
        assert!(error.starts_with("Give a link such as"), "{url}: {error}");
        let news = run(library::news(&t.app, "https")).unwrap();
        assert!(
            news[0].failed.as_ref().unwrap().starts_with("Give a link such as"),
            "{url}"
        );
    }
}

#[test]
fn a_new_skill_is_given_to_the_agents_that_were_chosen() {
    let t = home();
    crate::support::agent(&t, "few", json!({"v":1,"name":"a","skills":["one"],"files":"read"}));
    crate::support::agent(&t, "none", json!({"v":1,"name":"b","skills":[]}));
    crate::support::agent(&t, "all", json!({"v":1,"name":"c"}));
    let skills = |id: &str| waja_ext::agents::files::load(&t.app, id).unwrap().settings.skills;
    let listed = |names: &[&str]| Some(names.iter().map(|name| name.to_string()).collect::<Vec<_>>());
    let checked = holds(&t, &source(&t, "from", &ONE));
    let given = |agents: &[&str]| Add {
        agents: agents.iter().map(|id| id.to_string()).collect(),
        ..yes(&checked)
    };
    // one that is not there: nothing is done
    let error = library::add(&t.app, &checked.number, &given(&["few", "gone"])).unwrap_err();
    assert!(matches!(error, waja_util::Error::Lookup(_)), "{error}");
    assert!(!skill(&t, "pdf-tools").exists());
    assert_eq!(skills("few"), listed(&["one"]));

    let id = library::add(&t.app, &checked.number, &given(&["few", "all", "reviewer"])).unwrap();
    assert_eq!(id, "skill/pdf-tools");
    assert_eq!(skills("few"), listed(&["one", "pdf-tools"]));
    assert_eq!(skills("none"), listed(&[]), "it was not chosen");
    assert_eq!(skills("all"), None, "it has every skill");
    assert_eq!(skills("reviewer"), None);
    assert!(
        !t.app.home().join("agents/reviewer").exists(),
        "and is not written for that"
    );
    let few = waja_ext::agents::files::load(&t.app, "few").unwrap().settings;
    assert_eq!(
        (few.files, few.name.as_str()),
        (Files::Read, "a"),
        "nothing else of it changes"
    );
    // twice is once
    let checked = holds(&t, &t.app.user_home().join("from"));
    let agents = vec!["few".to_string()];
    library::add(
        &t.app,
        &checked.number,
        &Add {
            agents,
            ..yes(&checked)
        },
    )
    .unwrap();
    assert_eq!(skills("few"), listed(&["one", "pdf-tools"]));
}

/// The skills of the user are not all in the folder of the packages. One of the same name would speak in place of
/// theirs, also to an agent that was given only that name.
#[test]
fn a_package_does_not_hide_a_skill_that_the_user_has_elsewhere() {
    let t = home();
    let theirs = t.app.user_home().join(".agents/skills/pdf-tools");
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("SKILL.md"), "Theirs.").unwrap();
    assert_eq!(adds(&t, "from", &ONE), "skill/pdf-tools-2");
    let found = waja_ext::skills::discover(&t.app);
    assert_eq!(found["pdf-tools"].path, theirs.join("SKILL.md"));
    assert!(found.contains_key("pdf-tools-2"));
    // the same once more is still the same, and an update stays in its place
    let checked = holds(&t, &t.app.user_home().join("from"));
    assert_eq!(checked.same.as_deref(), Some("skill/pdf-tools-2"));
    assert_eq!(adds(&t, "from", &TWO), "skill/pdf-tools-2");
}

// ---- what must not be lost, and must not hold everything up ----

/// The copies that were kept, by what their skill says.
fn kept(t: &T) -> Vec<String> {
    let entries = fs::read_dir(t.app.home().join("library/kept")).into_iter().flatten();
    let mut all: Vec<String> = entries.map(|one| read(&one.unwrap().path().join("SKILL.md"))).collect();
    all.sort();
    all
}

#[test]
fn an_edit_while_a_package_is_replaced_or_removed_is_kept() {
    for work in [Work::Update, Work::Remove, Work::UpdateEdited] {
        let t = work.before();
        let moves = work.moves(&t);
        // the user saves the file after everything was compared
        fs::write(skill(&t, "pdf-tools/SKILL.md"), "just now").unwrap();
        (0..Move::STEPS).for_each(|step| moves.step(&t.app, step).unwrap());
        assert_eq!(kept(&t), ["just now"], "{work:?}");
        assert!(!t.app.home().join("library/change.json").exists());
    }
}

/// The new one is in its place and does not count yet. What the user does with it is theirs.
#[test]
fn an_edit_of_what_is_only_half_added_is_not_taken_back() {
    for (work, old) in [(Work::Add, vec![]), (Work::Update, vec![SKILL.to_string()])] {
        let t = work.before();
        let moves = work.moves(&t);
        (0..3).for_each(|step| moves.step(&t.app, step).unwrap());
        fs::write(skill(&t, "pdf-tools/SKILL.md"), "just now").unwrap();
        library::settle(&t.app).unwrap();
        assert_eq!(read(&skill(&t, "pdf-tools/SKILL.md")), "just now", "{work:?}");
        assert_eq!(kept(&t), old, "{work:?}");
        assert!(!t.app.home().join("library/change.json").exists());
    }
}

/// The library works on after `settle`: a package is added, and removed again.
fn goes_on(t: &T, what: &str) {
    library::settle(&t.app).unwrap_or_else(|error| panic!("{what}: {error}"));
    let other = SKILL.replace("PDF Tools", "Other");
    let id = adds(t, "other", &[("SKILL.md", &other)]);
    library::remove(&t.app, &id).unwrap_or_else(|error| panic!("{what}: {error}"));
}

#[test]
fn nothing_that_is_found_there_holds_the_library_up_for_good() {
    // the copies of the user lead elsewhere: it is said before anything is changed
    let t = Work::UpdateEdited.before();
    fs::create_dir(t.app.user_home().join("elsewhere")).unwrap();
    symlink(t.app.user_home().join("elsewhere"), t.app.home().join("library/kept")).unwrap();
    let checked = holds(&t, &source(&t, "from", &TWO));
    let add = Add {
        keep: Some(false),
        ..yes(&checked)
    };
    for error in [
        library::add(&t.app, &checked.number, &add).unwrap_err(),
        library::remove(&t.app, "skill/pdf-tools").unwrap_err(),
    ] {
        assert!(error.to_string().ends_with("library/kept is a symlink"), "{error}");
    }
    assert_eq!(read(&skill(&t, "pdf-tools/SKILL.md")), "mine");
    goes_on(&t, "kept is a link");

    // it became one when the change had begun
    let t = Work::UpdateEdited.before();
    let moves = Work::UpdateEdited.moves(&t);
    (0..4).for_each(|step| moves.step(&t.app, step).unwrap());
    let kept = t.app.home().join("library/kept");
    let _ = fs::remove_dir(&kept);
    symlink(t.app.user_home(), &kept).unwrap();
    goes_on(&t, "kept became a link");
    let old = t.app.home().join("library/old").join(moves.number());
    assert_eq!(read(&old.join("SKILL.md")), "mine", "it is still there");

    // the name of the copy is taken by then
    let t = Work::UpdateEdited.before();
    let moves = Work::UpdateEdited.moves(&t);
    (0..4).for_each(|step| moves.step(&t.app, step).unwrap());
    library::remove(&beside(t.app.home()), "skill/none").unwrap_err();
    assert_eq!(self::kept(&t), ["mine"], "whoever comes next settles it");

    // a link in the place
    for steps in [1, 2] {
        let t = Work::Update.before();
        let moves = Work::Update.moves(&t);
        (0..steps).for_each(|step| moves.step(&t.app, step).unwrap());
        let _ = fs::remove_dir_all(skill(&t, "pdf-tools"));
        symlink(t.app.user_home(), skill(&t, "pdf-tools")).unwrap();
        goes_on(&t, "a link in the place");
        if steps == 2 {
            assert_eq!(self::kept(&t), [SKILL], "the old one is not lost");
        }
    }

    // the folder of all skills is gone
    let t = Work::Update.before();
    let moves = Work::Update.moves(&t);
    (0..2).for_each(|step| moves.step(&t.app, step).unwrap());
    fs::remove_dir_all(skill(&t, "")).unwrap();
    goes_on(&t, "no folder for skills");
    assert_eq!(read(&skill(&t, "pdf-tools/SKILL.md")), SKILL);
}

/// A disk may take both spellings for one folder, and the note of the change takes only one of them.
#[test]
fn a_number_is_taken_as_it_was_given() {
    let t = home();
    let checked = loop {
        let checked = holds(&t, &source(&t, "from", &ONE));
        if checked.number.contains(|c: char| c.is_ascii_lowercase()) {
            break checked;
        }
    };
    let error = library::add(&t.app, &checked.number.to_uppercase(), &yes(&checked)).unwrap_err();
    assert_eq!(error.to_string(), "The check is too old. Check it again");
    library::add(&t.app, &checked.number, &yes(&checked)).unwrap();
}

/// Removed again, it would be gone with the only copy there is.
#[test]
fn a_skill_in_its_place_is_no_package() {
    let t = home();
    let mine = skill(&t, "mine");
    fs::create_dir_all(&mine).unwrap();
    fs::write(mine.join("SKILL.md"), SKILL).unwrap();
    fs::create_dir_all(t.app.home().join("agents/a")).unwrap();
    fs::write(t.app.home().join("agents/a/agent.json"), r#"{"v":1,"name":"a"}"#).unwrap();
    symlink(&mine, t.app.user_home().join("link")).unwrap();
    for folder in [
        mine.clone(),
        t.app.user_home().join("link"),
        t.app.home().join("agents/a"),
    ] {
        let error = run(library::stage(&t.app, folder.to_str().unwrap())).unwrap_err();
        assert!(
            error.to_string().starts_with("Waja uses this folder already: "),
            "{error}"
        );
    }
    assert!(held(&t).is_empty());
}

#[test]
fn a_change_waits_for_another_program_and_finishes_what_it_left() {
    let t = Work::Remove.before();
    let lock = waja_core::paths::locked(&t.app).unwrap();
    std::thread::scope(|scope| {
        let home = t.app.home().to_owned();
        let removes = scope.spawn(move || library::remove(&beside(&home), "skill/pdf-tools").unwrap());
        std::thread::sleep(Duration::from_millis(200));
        assert!(skill(&t, "pdf-tools").exists() && !removes.is_finished());
        drop(lock);
        removes.join().unwrap();
    });
    assert!(!skill(&t, "pdf-tools").exists());

    // a check settles what another one left, as it compares with what is installed
    let t = Work::Update.before();
    let moves = Work::Update.moves(&t);
    (0..2).for_each(|step| moves.step(&t.app, step).unwrap());
    let checked = holds(&t, &source(&t, "from", &TWO));
    assert!(!t.app.home().join("library/change.json").exists());
    assert!(checked.replaces.is_some() && !checked.edited, "{checked:?}");
}
