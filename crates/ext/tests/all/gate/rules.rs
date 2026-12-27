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

// What the rules do to a call.

/// The hosts that a call is judged under: each mode, Full access for everything, and no gate at all.
fn hosts() -> Vec<(&'static str, Option<Permissions>)> {
    let mode = |mode| {
        Some(Permissions {
            mode,
            ..Default::default()
        })
    };
    let full = Permissions {
        mode: PermissionMode::Bypass,
        allow_all_commands: true,
        ..Default::default()
    };
    vec![
        ("manual", mode(PermissionMode::Manual)),
        ("edits", mode(PermissionMode::AcceptEdits)),
        ("auto", mode(PermissionMode::Auto)),
        ("bypass", mode(PermissionMode::Bypass)),
        ("full", Some(full)),
        ("plan", mode(PermissionMode::Plan)),
        ("silent", mode(PermissionMode::DontAsk)),
        ("none", None),
    ]
}

fn host(t: &T, host: &Option<Permissions>) {
    match host {
        Some(policy) => gate::configure(&t.app, policy.clone()),
        None => gate::set(&t.app, None),
    }
}

/// The settings of Claude Code of the user, with this in `permissions`.
fn claude(t: &T, permissions: Value) {
    with(&t.app.user_home().join(".claude/settings.json"), permissions);
    next_message(t);
}

fn questions(t: &T) -> Vec<Question> {
    t.app.state::<Asked>().questions.borrow().clone()
}

/// What becomes of a call: the text in place of a tool that did not run, and the questions.
fn becomes(t: &T, tool: &str, args: Value) -> (Option<String>, Vec<Question>) {
    let before = questions(t).len();
    let said = run(tools::invoke(&t.app, tool, object(args)));
    // a tool that fails was let through
    let refused = said.ok().filter(|said| {
        said.text == REFUSED || said.text.contains("Nothing ran") || said.text.contains("not allow this")
    });
    (refused.map(|said| said.text), questions(t).split_off(before))
}

/// A call of each kind, the rule that is about it, and whether it only reads.
fn calls() -> Vec<(&'static str, &'static str, Value, bool)> {
    vec![
        ("Bash(echo *)", "terminal", json!({"command": "echo hi"}), true),
        ("Bash(touch *)", "terminal", json!({"command": "touch made"}), false),
        ("Read(a.txt)", "read", json!({"path": "a.txt"}), true),
        ("Read(a.txt)", "terminal", json!({"command": "cat a.txt"}), true),
        (
            "Edit(a.txt)",
            "edit",
            json!({"path": "a.txt", "old_text": "x", "new_text": "y"}),
            false,
        ),
        ("Edit(made)", "terminal", json!({"command": "touch made"}), false),
        (
            "WebFetch(domain:a.test)",
            "fetch",
            json!({"url": "https://a.test/x"}),
            false,
        ),
        (
            "mcp__box__drop",
            "mcp",
            json!({"server": "box", "method": "tools/call", "name": "drop", "arguments": {}}),
            false,
        ),
        // there is none of this name, and Plan does not know what it is then
        ("Skill(pdf)", "skill", json!({"name": "pdf"}), false),
        (
            "Agent(coder)",
            "delegate",
            json!({"agent": "coder", "task": "x"}),
            false,
        ),
    ]
}

fn with_box() -> T {
    let servers = json!({"mcp": {"servers": {"box": {"url": "https://box.test/mcp"}}}});
    let t = start(vec![], servers, Some(answering));
    t.app.set_env("PATH", Some("/usr/bin:/bin"));
    put(&t.app.cwd().join("a.txt"), "x\n");
    t
}

#[test]
fn a_denial_holds_in_every_mode() {
    for (name, policy) in hosts() {
        let t = with_box();
        host(&t, &policy);
        for (rule, tool, args, _) in calls() {
            claude(&t, json!({"deny": [rule]}));
            let (refused, asked) = becomes(&t, tool, args.clone());
            let refused = refused.unwrap_or_else(|| panic!("{name}: {rule} for {tool} runs"));
            let begins = format!("Refused by the rule {rule} in ~/.claude/settings.json. Nothing ran.");
            assert!(refused.starts_with(&begins), "{name}: {refused}");
            assert!(asked.is_empty(), "{name}: {rule}");
        }
        assert!(!made(&t, "made"));
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn what_has_to_be_asked_is_asked_once_in_every_mode() {
    for (name, policy) in hosts() {
        let t = with_box();
        host(&t, &policy);
        for (rule, tool, args, reads) in calls() {
            claude(&t, json!({"ask": [rule]}));
            let (refused, asked) = becomes(&t, tool, args.clone());
            let refused = refused.unwrap_or_else(|| panic!("{name}: {rule} for {tool} runs"));
            let asks = match name {
                "silent" | "none" => false,
                "plan" => reads,
                _ => true,
            };
            assert_eq!(asked.len(), usize::from(asks), "{name}: {rule} for {tool}: {refused}");
            if let [asked] = asked.as_slice() {
                let told = json!({"from": "~/.claude/settings.json", "text": rule});
                assert_eq!(asked.args["rule"], told, "{name}");
                assert_eq!(refused, REFUSED);
            }
            if matches!(name, "silent" | "none") {
                assert!(
                    refused.contains("leave this step to the user"),
                    "{name}: {rule}: {refused}"
                );
                assert!(refused.contains(rule), "{name}: {refused}");
            }
        }
        // allowed, it runs, and only this once whatever the answer was
        if matches!(name, "manual" | "auto" | "full") {
            claude(&t, json!({"ask": ["Bash(touch *)"]}));
            for made_now in ["one", "two"] {
                answers(&t, &[Allow::Turn]);
                let (refused, asked) = becomes(&t, "terminal", json!({"command": format!("touch {made_now}")}));
                assert_eq!((refused, asked.len()), (None, 1), "{name}");
                assert!(made(&t, made_now), "{name}");
            }
        }
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn a_denial_weighs_more_than_a_question_and_both_more_than_a_grant() {
    let t = with_box();
    host(&t, &hosts()[4].1);
    own(
        &t,
        json!({"allow": ["Bash(echo *)"], "deny": ["Bash(echo no*)"], "ask": ["Bash"]}),
    );
    claude(&t, json!({"ask": ["Bash(echo no*)"]}));
    let (refused, _) = becomes(&t, "terminal", json!({"command": "echo no"}));
    assert!(refused.unwrap().contains("Bash(echo no*) in ~/.waja/config.json"));
    assert_eq!(becomes(&t, "terminal", json!({"command": "echo yes"})).1.len(), 1);
}

#[test]
fn a_question_shows_the_command_as_it_came() {
    let t = with_box();
    host(&t, &hosts()[2].1);
    let command = "du -h -d 1 .";
    answers(&t, &[Allow::Once]);
    claude(&t, json!({"ask": ["Bash(du *)"]}));
    let (refused, asked) = becomes(&t, "terminal", json!({"command": command}));
    assert_eq!(refused, None);
    let mut shown = asked[0].args.clone();
    shown.remove("rule");
    assert_eq!(Value::Object(shown), json!({"command": command}));
}

#[test]
fn a_rule_stands_in_the_way_of_nothing_else() {
    // Auto has the model judge what it cannot take apart, as without the rule
    let t = begin(vec![chat_text("ALLOW")], Some(answering));
    host(&t, &hosts()[2].1);
    with(
        &t.app.user_home().join(".claude/settings.json"),
        json!({"deny": ["Bash(rm *)", "Read(.env)"]}),
    );
    gate::asked_for(&t.app, "show the names");
    let (refused, asked) = becomes(
        &t,
        "terminal",
        json!({"command": "for f in $(ls); do echo \"$f\"; done"}),
    );
    assert_eq!((refused, asked.len()), (None, 0));
    chat::end(&t.app).unwrap();

    let t = with_box();
    host(&t, &hosts()[4].1);
    claude(&t, json!({"deny": ["Bash(rm *)", "Read(.env)"]}));
    let commit = json!({"command": "echo git commit -m \"take .env out of the docs\""});
    assert_eq!(becomes(&t, "terminal", commit).0, None);
}

#[test]
fn a_file_that_cannot_be_read_has_everything_asked_for_until_it_can() {
    for (name, policy) in hosts() {
        let t = with_box();
        tools::offer_todo(&t.app, true);
        host(&t, &policy);
        let file = t.app.user_home().join(".claude/settings.json");
        put(&file, "{\"permissions\": made-up");
        next_message(&t);
        let look = || becomes(&t, "read", json!({"path": "a.txt"}));
        let (refused, asked) = look();
        if matches!(name, "silent" | "none") {
            let refused = refused.unwrap();
            assert!(asked.is_empty());
            assert!(
                refused.starts_with("~/.claude/settings.json cannot be read (line 1, column"),
                "{refused}"
            );
            assert!(!refused.contains("made-up"));
        } else {
            assert_eq!(asked.len(), 1, "{name}");
            assert_eq!(asked[0].args["rule"]["from"], "~/.claude/settings.json");
        }
        // what asks by itself is let be
        assert!(becomes(&t, "todo", json!({"items": []})).1.is_empty());
        fs::write(&file, "{}").unwrap();
        next_message(&t);
        assert_eq!((look().0, look().1.len()), (None, 0), "{name}");
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn nobody_takes_a_rule_out_unasked() {
    let settings = ".claude/settings.json";
    let calls = [
        ("edit", json!({"path": settings, "old_text": "rm", "new_text": "xx"})),
        ("write", json!({"path": ".claude/settings.local.json", "content": "{}"})),
        ("write", json!({"path": "~/.claude/settings.json", "content": "{}"})),
        ("terminal", json!({"command": format!("sed -i '' s/rm/xx/ {settings}")})),
        (
            "terminal",
            json!({"command": format!("git checkout HEAD -- {settings}")}),
        ),
        ("terminal", json!({"command": "rm -rf .claude"})),
        (
            "terminal",
            json!({"command": "cd .claude && echo '{}' > settings.json"}),
        ),
        ("terminal", json!({"command": "mv x ~/.waja/config.json"})),
        ("terminal", json!({"command": "echo {} > $HOME/.waja/trust.json"})),
    ];
    for (name, policy) in hosts() {
        let t = with_box();
        host(&t, &policy);
        with(&t.app.cwd().join(settings), json!({"deny": ["Bash(shutdown *)"]}));
        next_message(&t);
        for (tool, args) in &calls {
            let before = questions(&t).len();
            // as another program does it, as Waja's own tools do not work on hidden files
            let refused = run(gate::foreign(&t.app, None, tool, object(args.clone()))).unwrap();
            assert!(refused.is_some(), "{name}: {args} runs");
            let asked = questions(&t).len() - before;
            let asks = !matches!(name, "plan" | "silent" | "none");
            assert!(
                asked == usize::from(asks) || refused.unwrap().contains("Waja itself"),
                "{name}: {args}: {asked}"
            );
        }
        // to look at them is free, and so is all beside them
        let look = |command: &str| becomes(&t, "terminal", json!({"command": command}));
        if name == "full" {
            assert_eq!(look(&format!("cat {settings}")).0, None);
            assert_eq!(look("mkdir -p .claude/skills/x && touch .claude/skills/x/y").0, None);
        }
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn a_script_is_held_to_the_rules_too() {
    let t = with_box();
    host(&t, &hosts()[4].1);
    claude(&t, json!({"deny": ["Read(a.txt)"]}));
    let steps = json!({"steps": [{"as": "a", "tool": "read", "args": {"path": "a.txt"}}]});
    let said = run(tools::invoke(&t.app, "execute", object(steps)));
    let said = said.map_or_else(|error| error.to_string(), |said| said.text);
    assert!(said.contains("Refused by the rule Read(a.txt)"), "{said}");
}

#[test]
fn a_search_passes_over_what_may_not_be_read() {
    let t = with_box();
    let cwd = t.app.cwd();
    for name in ["src/open.rs", "src/closed.rs", "closed/b.rs", "asked/c.rs"] {
        put(&cwd.join(name), "needle\n");
    }
    symlink("closed.rs", cwd.join("src/link.rs")).unwrap();
    host(&t, &hosts()[4].1);
    let rules = json!({"deny": ["Read(src/closed.rs)", "Read(closed/**)"], "ask": ["Read(asked/**)"]});
    claude(&t, rules);
    let said = |tool: &str, args: Value| run(tools::invoke(&t.app, tool, object(args))).unwrap().text;
    let left_out = "[Files that a rule of the user keeps from being read are left out]";
    assert_eq!(
        said("grep", json!({"pattern": "needle"})),
        format!("src/open.rs:1:needle\n{left_out}")
    );
    assert_eq!(
        said("glob", json!({"pattern": "**/*.rs"})),
        format!("src/open.rs\n{left_out}")
    );
    // who was asked for the folder is not asked for each file
    answers(&t, &[Allow::Once]);
    assert_eq!(
        said("grep", json!({"pattern": "needle", "path": "asked"})),
        "asked/c.rs:1:needle"
    );
    // another program would not pass over them
    let foreign = |tool: &str, args: Value| run(gate::foreign(&t.app, None, tool, object(args))).unwrap();
    for (tool, args) in [
        ("grep", json!({"pattern": "needle", "include": "*.rs"})),
        ("grep", json!({"pattern": "needle", "path": "src", "include": "*.rs"})),
        ("glob", json!({"pattern": "**/*.rs"})),
    ] {
        let refused = foreign(tool, args.clone()).unwrap_or_else(|| panic!("{args}"));
        assert!(refused.contains("Give glob with the extension"), "{refused}");
    }
    assert_eq!(foreign("grep", json!({"pattern": "x", "include": "*.md"})), None);
    let refused = foreign("grep", json!({"pattern": "x", "path": "closed"})).unwrap();
    assert!(refused.starts_with("Refused by the rule Read(closed/**)"), "{refused}");
}
