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
use waja_core::testing::run;
use waja_ext::library::check::{File, Refused, check};
use waja_ext::library::source::{Asked, asked, split};
use waja_ext::library::{self};
use waja_protocol::{Checked, Files, Kind, Source};
use waja_util::{Result, TempDir};

use crate::support::{T, start};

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
