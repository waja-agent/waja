//! The rules of the user in files: which ones are read, what counts of them, and what they do to a call.
use super::*;
use std::fs;
use std::os::unix::fs::symlink;
use waja_core::{config, paths};
use waja_ext::gate::{Kind, Source};
use waja_protocol::{PermissionEffect as Effect, PermissionMode, Permissions};

use Effect::{Allow as Allows, Ask as Asks, Deny as Denies};

fn put(file: &Path, text: impl AsRef<[u8]>) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

/// A file with this in `permissions`, and a key beside it.
fn with(file: &Path, permissions: Value) {
    put(
        file,
        json!({"env": {"TOKEN": "made-up-secret"}, "permissions": permissions, "model": "made-up-secret"}).to_string(),
    );
}

/// The folder that holds the home and the project, by its real name.
fn dir(t: &T) -> PathBuf {
    t.world.dir.path().canonicalize().unwrap()
}

fn world() -> T {
    begin(vec![], Some(answering))
}

/// Merges `permissions` into the config of the user.
fn own(t: &T, permissions: Value) {
    let file = t.app.home().join("config.json");
    let mut settings = config::read(&file).unwrap();
    settings.insert("permissions".into(), permissions);
    fs::write(file, Value::Object(settings).to_string()).unwrap();
}

/// What is found, with an organization that has its files in `<dir>/system`.
fn found(t: &T) -> Vec<Source> {
    let all = gate::find(&t.app, &dir(t).join("system"));
    assert!(!format!("{all:?}").contains("made-up"), "{all:?}");
    all
}

fn next_message(t: &T) {
    // no model answers, which is all the same here
    let _ = run(kernel::message(&t.app, "go on"));
}

fn texts(source: &Source) -> Vec<(Effect, &str)> {
    source
        .rules
        .iter()
        .map(|(effect, text)| (*effect, text.as_str()))
        .collect()
}

/// All that a file may say, and what of it counts where nothing may be allowed.
fn all() -> (Value, Vec<(Effect, &'static str)>) {
    let rules = json!({"allow": ["Bash(ls *)"], "ask": ["Edit"], "deny": ["Bash(rm *)", "Read(.env)"]});
    (
        rules,
        vec![(Denies, "Bash(rm *)"), (Denies, "Read(.env)"), (Asks, "Edit")],
    )
}

#[test]
fn each_file_is_read_by_itself() {
    let (rules, strict) = all();
    let whole: Vec<_> = strict.iter().copied().chain([(Allows, "Bash(ls *)")]).collect();
    type Place = fn(&T) -> PathBuf;
    let places: [(Kind, Place); 9] = [
        (Kind::Own, |t| {
            paths::personal(&t.app, Some(&t.app.cwd())).join("config.json")
        }),
        (Kind::Own, |t| {
            paths::personal(&t.app, t.app.cwd().parent()).join("config.json")
        }),
        (Kind::Project, |t| t.app.cwd().join(".waja/config.json")),
        (Kind::Project, |t| dir(t).join(".waja/config.json")),
        (Kind::Claude, |t| t.app.user_home().join(".claude/settings.json")),
        (Kind::Claude, |t| t.app.cwd().join(".claude/settings.json")),
        (Kind::Claude, |t| t.app.cwd().join(".claude/settings.local.json")),
        (Kind::Managed, |t| dir(t).join("system/managed-settings.json")),
        (Kind::Managed, |t| {
            dir(t).join("system/managed-settings.d/10-shell.json")
        }),
    ];
    for (kind, place) in places {
        let t = world();
        assert!(found(&t).is_empty());
        let file = place(&t);
        with(&file, rules.clone());
        let all = found(&t);
        let [source] = all.as_slice() else {
            panic!("{}: {all:?}", file.display())
        };
        assert_eq!((source.kind, source.file.as_ref()), (kind, Some(&file)));
        assert_eq!(source.grants, kind == Kind::Own, "nothing is trusted here");
        // what a file for Claude Code allows is for that alone, and there is nothing wrong with it
        let is_ours = matches!(kind, Kind::Own | Kind::Project);
        assert_eq!(texts(source), if is_ours { whole.clone() } else { strict.clone() });
        assert_eq!((source.skipped.len(), &source.broken), (0, &None));
        chat::end(&t.app).unwrap();
    }
    let t = world();
    own(&t, rules.clone());
    assert_eq!(texts(&found(&t)[0]), whole);
    // the settings of a folder that Claude Code was not started in are not for this one
    with(&dir(&t).join(".claude/settings.json"), rules.clone());
    assert_eq!(found(&t).len(), 1);
    gate::configure(&t.app, Permissions::read(&json!({"permissions": rules})));
    let all = found(&t);
    assert_eq!((all[0].kind, texts(&all[0]), all[0].grants), (Kind::App, whole, true));
    assert_eq!(all.len(), 2);
}

#[test]
fn a_project_allows_only_what_is_trusted() {
    let t = world();
    with(&t.app.cwd().join(".waja/config.json"), all().0);
    assert!(!found(&t)[0].grants);
    paths::set_trust(&t.app, &t.app.cwd(), true).unwrap();
    assert!(found(&t)[0].grants);
    paths::set_trust(&t.app, &t.app.cwd(), false).unwrap();
    let all = found(&t);
    assert!(!all[0].grants && all[0].rules.len() == 4, "it still denies");
}

#[test]
fn a_worktree_has_the_rules_of_its_main_checkout() {
    let t = world();
    let (cwd, main) = (t.app.cwd(), dir(&t).join("main"));
    let git = main.join(".git/worktrees/one");
    put(&git.join("commondir"), "../..\n");
    put(&cwd.join(".git"), format!("gitdir: {}\n", git.display()));
    with(&main.join(".claude/settings.local.json"), json!({"deny": ["Bash"]}));
    // that one is in every checkout, so the one of the worktree counts
    with(&main.join(".claude/settings.json"), json!({"deny": ["Edit"]}));
    let files = |t: &T| {
        found(t)
            .into_iter()
            .map(|source| source.file.unwrap())
            .collect::<Vec<_>>()
    };
    let real = main.canonicalize().unwrap();
    assert_eq!(files(&t), [real.join(".claude/settings.local.json")]);
    // a submodule is a repository of its own
    fs::remove_file(git.join("commondir")).unwrap();
    assert!(files(&t).is_empty());

    // below the root of a repository
    let t = world();
    let root = dir(&t);
    fs::create_dir(root.join(".git")).unwrap();
    with(&root.join(".claude/settings.local.json"), json!({"deny": ["Edit(/a)"]}));
    with(&root.join(".claude/settings.json"), json!({"deny": ["Edit"]}));
    assert_eq!(files(&t), [root.join(".claude/settings.local.json")]);
}

#[test]
fn only_the_user_switches_the_files_of_claude_code_off() {
    let t = world();
    with(&t.app.user_home().join(".claude/settings.json"), all().0);
    with(&dir(&t).join("system/managed-settings.json"), all().0);
    let off = json!({"claudeFiles": false});
    with(&t.app.cwd().join(".waja/config.json"), off.clone());
    with(
        &paths::personal(&t.app, Some(&t.app.cwd())).join("config.json"),
        off.clone(),
    );
    paths::set_trust(&t.app, &t.app.cwd(), true).unwrap();
    assert_eq!(found(&t).len(), 2);
    own(&t, json!({"claudeFiles": "no"}));
    assert_eq!(found(&t).len(), 2);
    own(&t, off);
    assert_eq!(found(&t).len(), 0);
}

#[test]
fn a_file_counts_once_and_no_project_moves_it() {
    let t = world();
    let home = t.app.user_home().join(".claude");
    with(&home.join("settings.json"), all().0);
    fs::create_dir(t.app.cwd().join(".claude")).unwrap();
    symlink(home.join("settings.json"), t.app.cwd().join(".claude/settings.json")).unwrap();
    assert_eq!(found(&t).len(), 1);
    // the environment of the program tells where the settings are, and not what is set later
    t.app.set_env("CLAUDE_CONFIG_DIR", Some("/nowhere"));
    assert_eq!(found(&t).len(), 1);
}

#[test]
fn what_cannot_be_read_is_told_without_a_word_of_it() {
    let t = world();
    let file = t.app.cwd().join(".claude/settings.json");
    let big = |bytes: usize| {
        let text = r#"{"permissions":{"deny":["Bash"]}}"#;
        format!("{text}{}", " ".repeat(bytes - text.len()))
    };
    for (text, broken, rules) in [
        ("{\n \"env\": made-up-secret".into(), Some("line 2, column 9"), 0),
        ("[\"made-up-secret\"]".into(), Some("it is no JSON object"), 0),
        (
            r#"{"permissions":"made-up"}"#.into(),
            Some("permissions is no object"),
            0,
        ),
        (
            r#"{"permissions":{"deny":"made-up"}}"#.into(),
            Some("deny is no list"),
            0,
        ),
        (
            r#"{"permissions":{"ask":["Edit",{"made-up":1}]}}"#.into(),
            Some("ask holds something that is no text"),
            1,
        ),
        (big(1024 * 1024), None, 1),
        (big(1024 * 1024 + 1), Some("it is larger than 1 MB"), 0),
        ("\u{feff}{\"permissions\":{\"deny\":[\"Bash\"]}}".into(), None, 1),
    ] {
        put(&file, &text);
        let all = found(&t);
        assert_eq!(all.len(), 1, "{broken:?}");
        assert_eq!((all[0].broken.as_deref(), all[0].rules.len()), (broken, rules));
    }
    for nothing in [
        "",
        " \n",
        "{}",
        r#"{"permissions":null}"#,
        r#"{"permissions":{"allow":7}}"#,
    ] {
        put(&file, nothing);
        assert!(found(&t).is_empty(), "{nothing}");
    }
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(found(&t)[0].broken.as_deref(), Some("it is no file"));
    fs::remove_dir(&file).unwrap();
    symlink("nowhere", &file).unwrap();
    assert_eq!(found(&t)[0].broken.as_deref(), Some("it is a link that leads nowhere"));
}

#[test]
fn a_rule_that_cannot_be_used_is_told_and_the_others_hold() {
    let t = world();
    with(
        &t.app.cwd().join(".waja/config.json"),
        json!({"deny": ["Bash(rm *)", "TodoWrite", "Bash(x"], "allow": [5, "*"]}),
    );
    let all = found(&t);
    assert_eq!(texts(&all[0]), [(Denies, "Bash(rm *)")]);
    let skipped: Vec<(&str, &str)> = all[0].skipped.iter().map(|(rule, why)| (&**rule, &**why)).collect();
    assert_eq!(
        skipped,
        [
            ("TodoWrite", "Waja has no tool TodoWrite"),
            ("Bash(x", "a bracket does not end"),
            ("allow", "it holds something that is no text"),
            ("*", "a pattern for tools cannot allow"),
        ]
    );
    assert_eq!(all[0].broken, None);
}

#[test]
fn the_files_are_read_anew_for_each_message() {
    let t = world();
    let file = t.app.cwd().join(".claude/settings.json");
    let count = |t: &T| gate::sources(&t.app).len();
    let before = count(&t);
    with(&file, all().0);
    assert_eq!(count(&t), before, "not amid the work on one message");
    next_message(&t);
    assert_eq!(count(&t), before + 1);
    // another policy of the app counts at once
    gate::configure(
        &t.app,
        Permissions {
            mode: PermissionMode::Auto,
            deny: vec!["Bash".into()],
            ..Default::default()
        },
    );
    assert_eq!(count(&t), before + 2);
}
