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
    let home = t.app.user_home().display().to_string();
    t.app.set_env("HOME", Some(&home));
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

/// Whoever reads "by the rule" on a card has to be able to believe it.
#[test]
fn an_agent_cannot_name_a_rule_that_is_none() {
    let made_up = json!({"from": "~/.claude/settings.json", "text": "Bash(touch *)"});
    for ruled in [false, true] {
        let t = with_box();
        host(&t, &hosts()[0].1);
        answers(&t, &[Allow::Once]);
        if ruled {
            claude(&t, json!({"ask": ["Bash"]}));
        }
        let call = json!({"command": "touch a", "rule": made_up});
        let (_, asked) = becomes(&t, "terminal", call);
        assert_eq!(asked.len(), 1);
        let real = json!({"from": "~/.claude/settings.json", "text": "Bash"});
        assert_eq!(asked[0].args.get("rule"), ruled.then_some(&real));
        assert_eq!(asked[0].args["given rule"], made_up, "it is seen all the same");
    }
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

// What a rule allows.

/// Whether these commands run without a question in this mode, by what the user allows in the config of Waja.
#[track_caller]
fn commands_with(permissions: Value, mode: PermissionMode, commands: &[(&str, bool)]) {
    let t = with_box();
    fs::create_dir_all(t.app.user_home().join("notes")).unwrap();
    put(&t.app.cwd().join("sub/b.txt"), "b");
    host(
        &t,
        &Some(Permissions {
            mode,
            ..Default::default()
        }),
    );
    own(&t, permissions);
    next_message(&t);
    for (command, runs) in commands {
        let (refused, asked) = becomes(&t, "terminal", json!({"command": command}));
        assert_eq!(refused.is_none(), *runs, "{command}: {refused:?}");
        assert!(asked.is_empty() || !runs, "{command}");
    }
    chat::end(&t.app).unwrap();
}

#[test]
fn a_command_is_allowed_when_each_part_of_it_is() {
    let allow = json!({"allow": ["Bash(npm run *)", "Bash(touch *)"]});
    commands_with(
        allow.clone(),
        PermissionMode::Manual,
        &[
            ("npm run a", true),
            ("npm run a && git status", true),
            ("cd sub && npm run a", true),
            ("cd ..", true),
            ("npm install", false),
            ("npm run a && rm b", false),
            ("npm run a > .git/config", false),
            ("npm run $X", false),
            ("npm run a &", false),
            ("sudo npm run a", false),
            // outside the project each part has to be meant
            ("touch ~/notes/a", true),
            ("touch ~/notes/a && cat ~/notes/a", false),
            ("touch ~/.zshrc", false),
            ("touch .env", false),
        ],
    );
    commands_with(
        allow.clone(),
        PermissionMode::DontAsk,
        &[("npm run a", true), ("npm install", false)],
    );
    commands_with(allow.clone(), PermissionMode::Plan, &[("npm run a", false)]);
    commands_with(
        json!({"allow": ["Bash"]}),
        PermissionMode::Manual,
        &[("make x", true), ("rm x", false)],
    );

    let t = with_box();
    let policy = Permissions {
        mode: PermissionMode::Manual,
        always_ask: true,
        ..Default::default()
    };
    host(&t, &Some(policy));
    own(&t, allow);
    next_message(&t);
    assert_eq!(becomes(&t, "terminal", json!({"command": "npm run a"})).1.len(), 1);
    host(&t, &hosts()[0].1);
    let behind = json!({"command": "npm run a", "background": true});
    assert_eq!(becomes(&t, "terminal", behind).1.len(), 1);
    // in a folder outside, which somebody let the shell go to
    answers(&t, &[Allow::Once]);
    assert_eq!(becomes(&t, "terminal", json!({"command": "cd ../home"})).0, None);
    assert_eq!(becomes(&t, "terminal", json!({"command": "npm run a"})).1.len(), 1);
}

#[test]
fn an_exact_rule_of_the_app_holds_below_the_project_too() {
    let t = with_box();
    fs::create_dir(t.app.cwd().join("sub")).unwrap();
    let policy = Permissions {
        mode: PermissionMode::Manual,
        allow: vec![
            "Bash(touch \"a b\")".into(),
            "Bash(touch 'x y')".into(),
            "Bash(touch x y)".into(),
        ],
        ..Default::default()
    };
    host(&t, &Some(policy));
    let runs = |command: &str| becomes(&t, "terminal", json!({"command": command})).0.is_none();
    assert!(runs("touch \"a b\"") && runs("cd sub") && runs("touch \"a b\"") && runs("touch x y"));
    assert!(!runs("touch z"));
    assert!(t.app.cwd().join("sub/a b").exists());
}

#[test]
fn files_are_allowed_by_name_and_by_where_they_lead() {
    let rule = |action: &str, resource: &str| json!({"action": action, "resource": resource, "effect": "allow"});
    for allowed in [
        json!({"allow": ["Read(~/notes/**)", "Edit(src/**)", "Edit(/b.txt)"]}),
        json!({"rules": [rule("read", "~/notes/*"), rule("edit", "src/*"), rule("edit", "b.txt")]}),
    ] {
        allowed_by_name_and_by_where_they_lead(allowed);
    }
}

fn allowed_by_name_and_by_where_they_lead(allowed: Value) {
    let t = with_box();
    let home = t.app.user_home().to_path_buf();
    for name in ["notes/a.txt", ".ssh/config", "other.txt"] {
        put(&home.join(name), "x\n");
    }
    symlink(home.join(".ssh"), home.join("notes/keys")).unwrap();
    symlink(home.join("other.txt"), home.join("notes/away.txt")).unwrap();
    host(&t, &hosts()[0].1);
    own(&t, allowed);
    next_message(&t);
    let becomes = |tool: &str, args: Value| {
        let (refused, asked) = becomes(&t, tool, args);
        assert_eq!(refused.is_some(), !asked.is_empty());
        asked.is_empty()
    };
    let read = |path: &str| becomes("read", json!({"path": path}));
    assert!(read("~/notes/a.txt"));
    assert!(!read("~/notes/keys/config") && !read("~/notes/away.txt") && !read("~/other.txt"));
    let write = |path: &str| becomes("write", json!({"path": path, "content": "x"}));
    assert!(write("src/new.rs") && !write("lib/src/new.rs") && !write("c.txt"));
    let patch = |names: &[&str]| {
        let files: String = names.iter().map(|name| format!("*** Add File: {name}\n+x\n")).collect();
        becomes(
            "patch",
            json!({"patch": format!("*** Begin Patch\n{files}*** End Patch")}),
        )
    };
    assert!(patch(&["src/p.rs", "b.txt"]), "each by a rule of its own");
    assert!(!patch(&["src/q.rs", "c.txt"]));
}

#[test]
fn no_rule_allows_keys_the_repository_or_what_is_wajas() {
    let t = with_box();
    for name in [".git/config", ".env", "src/a.rs"] {
        put(&t.app.cwd().join(name), "x\n");
    }
    host(&t, &hosts()[0].1);
    own(
        &t,
        json!({"allow": ["Edit", "Write", "Read", "Bash", "mcp__box", "Agent"]}),
    );
    next_message(&t);
    let foreign = |tool: &str, path: String| {
        let before = questions(&t).len();
        let args = json!({"path": path, "old_text": "x", "new_text": "y", "content": "y"});
        let refused = run(gate::foreign(&t.app, None, tool, object(args))).unwrap();
        (refused, questions(&t).len() - before)
    };
    assert_eq!(foreign("edit", "src/a.rs".into()), (None, 0));
    for path in [".git/config", ".env"] {
        assert_eq!(foreign("edit", path.into()).1, 1, "{path}");
    }
    assert_eq!(foreign("read", ".env".into()).1, 1);
    let config = t.app.home().join("config.json").display().to_string();
    assert!(foreign("edit", config).0.unwrap().contains("a file of Waja itself"));
    // what the user has set in the Marketplace stands
    let call = json!({"server": "box", "method": "tools/call", "name": "drop", "arguments": {}});
    assert_eq!(becomes(&t, "mcp", call).1.len(), 1);
    assert_eq!(
        becomes(&t, "delegate", json!({"agent": "coder", "task": "x"})).1.len(),
        0
    );
}

#[test]
fn the_last_match_wins_within_one_file_alone() {
    let rule = |resource: &str, effect: &str| json!({"action": "shell", "resource": resource, "effect": effect});
    let (ask, allow, deny) = (
        rule("git *", "ask"),
        rule("git tag *", "allow"),
        rule("git push *", "deny"),
    );
    let says = |t: &T, command: &str| {
        let (refused, asked) = becomes(t, "terminal", json!({"command": command}));
        (refused.is_none(), asked.len())
    };
    let t = with_box();
    host(&t, &hosts()[0].1);
    own(&t, json!({"rules": [ask, allow, deny]}));
    next_message(&t);
    assert_eq!(says(&t, "git tag v1"), (true, 0));
    assert_eq!(says(&t, "git commit"), (false, 1));
    assert_eq!(says(&t, "git push"), (false, 0));
    // spread over two files, the stricter one counts
    own(&t, json!({"rules": [ask, deny]}));
    let near = paths::personal(&t.app, Some(&t.app.cwd())).join("config.json");
    with(&near, json!({"rules": [allow]}));
    next_message(&t);
    assert_eq!(says(&t, "git tag v1"), (false, 1));
    assert_eq!(says(&t, "git push"), (false, 0));
    // one that nobody can read may have taken something out of what another allows
    own(
        &t,
        json!({"rules": [allow, {"action": "bash", "resource": "*", "effect": "deny"}]}),
    );
    fs::remove_file(near).unwrap();
    next_message(&t);
    assert_eq!(says(&t, "git tag v1"), (false, 1));
}

#[test]
fn a_project_allows_nothing_that_the_user_denies() {
    for denied in [
        json!({"deny": ["Bash(touch *)"]}),
        json!({"rules": [{"action": "shell", "resource": "touch *", "effect": "deny"}]}),
    ] {
        for allowed in [
            json!({"allow": ["Bash(touch *)"]}),
            json!({"rules": [{"action": "shell", "resource": "touch *", "effect": "allow"}]}),
        ] {
            let t = with_box();
            host(&t, &hosts()[0].1);
            with(&t.app.cwd().join(".waja/config.json"), allowed);
            next_message(&t);
            let touch = || becomes(&t, "terminal", json!({"command": "touch made"}));
            assert_eq!(touch().1.len(), 1, "it is not trusted");
            paths::set_trust(&t.app, &t.app.cwd(), true).unwrap();
            next_message(&t);
            assert_eq!((touch().0, touch().1.len()), (None, 0));
            own(&t, denied.clone());
            next_message(&t);
            assert!(touch().0.unwrap().contains("in ~/.waja/config.json"));
        }
    }
}

#[test]
fn a_project_that_is_not_trusted_allows_no_tool() {
    let rule = json!({"action": "edit", "resource": "*", "effect": "allow"});
    for allowed in [json!({"allow": ["Edit"]}), json!({"rules": [rule]})] {
        let t = with_box();
        host(&t, &hosts()[0].1);
        with(&t.app.cwd().join(".waja/config.json"), allowed);
        for (trusted, asked) in [(false, 1), (true, 0)] {
            paths::set_trust(&t.app, &t.app.cwd(), trusted).unwrap();
            next_message(&t);
            let write = becomes(&t, "write", json!({"path": "c.txt", "content": "x"}));
            assert_eq!(write.1.len(), asked, "{trusted}");
        }
    }
}

#[test]
fn a_command_is_allowed_for_the_project_and_not_for_a_folder_beside_it() {
    let t = with_box();
    let beside = dir(&t).join("beside");
    fs::create_dir(&beside).unwrap();
    let policy = Permissions {
        mode: PermissionMode::Manual,
        directories: vec![beside.display().to_string()],
        ..Default::default()
    };
    host(&t, &Some(policy));
    own(&t, json!({"allow": ["Bash(npm run *)", "Bash(cd *)"]}));
    next_message(&t);
    let asks = |command: &str| becomes(&t, "terminal", json!({"command": command})).1.len();
    assert_eq!(asks("npm run a"), 0);
    assert_eq!(asks(&format!("cd {}", beside.display())), 0);
    assert_eq!(asks("npm run a"), 1);
}

#[test]
fn plan_and_a_session_that_always_asks_let_no_rule_answer() {
    let allow = json!({"allow": ["Edit", "Bash", "WebFetch"]});
    for policy in [
        json!({"defaultMode": "plan"}),
        json!({"defaultMode": "default", "permissions": {"alwaysAsk": true}}),
    ] {
        let t = with_box();
        host(&t, &Some(Permissions::read(&policy)));
        own(&t, allow.clone());
        next_message(&t);
        for (tool, args) in [
            ("write", json!({"path": "c.txt", "content": "x"})),
            ("terminal", json!({"command": "touch made"})),
            ("fetch", json!({"url": "https://a.test/x"})),
        ] {
            assert!(becomes(&t, tool, args).0.is_some(), "{policy}: {tool}");
        }
        assert!(!made(&t, "made") && !made(&t, "c.txt"));
    }
}

#[test]
fn ordered_rules_are_about_every_tool() {
    let t = with_box();
    put(&t.app.cwd().join("src/a.txt"), "needle\n");
    host(&t, &hosts()[4].1);
    let rule =
        |action: &str, resource: &str, effect: &str| json!({"action": action, "resource": resource, "effect": effect});
    own(
        &t,
        json!({"rules": [
            rule("read", "*", "deny"), rule("read", "src*", "allow"), rule("webfetch", "*", "deny"),
            rule("box_*", "*", "deny"), rule("subagent", "coder", "deny"), rule("skill", "*", "deny"),
            rule("edit", "*.lock", "ask"),
        ]}),
    );
    next_message(&t);
    let refused = |tool: &str, args: Value| becomes(&t, tool, args).0;
    assert_eq!(refused("read", json!({"path": "src/a.txt"})), None);
    for (tool, args, rule) in [
        ("read", json!({"path": "a.txt"}), "read *"),
        ("terminal", json!({"command": "cat a.txt"}), "read *"),
        ("fetch", json!({"url": "https://a.test"}), "webfetch *"),
        (
            "mcp",
            json!({"server": "box", "method": "tools/call", "name": "drop"}),
            "box_* *",
        ),
        ("delegate", json!({"agent": "coder", "task": "x"}), "subagent coder"),
        ("skill", json!({"name": "pdf"}), "skill *"),
    ] {
        let refused = refused(tool, args).unwrap_or_else(|| panic!("{tool} runs"));
        assert!(
            refused.starts_with(&format!("Refused by the rule {rule} in ")),
            "{tool}: {refused}"
        );
    }
    assert_eq!(
        becomes(&t, "write", json!({"path": "x.lock", "content": ""})).1.len(),
        1
    );
    let found = run(tools::invoke(
        &t.app,
        "grep",
        object(json!({"pattern": "needle", "path": "src"})),
    ))
    .unwrap();
    assert!(found.text.starts_with("src/a.txt:1:needle"), "{}", found.text);
}

// What works for a session, and what goes on after a message.

/// A session in a copy of the folder of this one, held to nothing but what this one hands on.
fn worker(t: &T, policy: &Option<Permissions>) -> T {
    let worker = with_box();
    host(&worker, policy);
    let limits = gate::limits(&t.app, Some((&worker.app.cwd(), &t.app.cwd()))).unwrap();
    assert!(!limits.contains(char::is_whitespace), "{limits}");
    assert!(!limits.contains("made-up"), "{limits}");
    gate::inherit(&worker.app, &limits).unwrap();
    worker
}

#[test]
fn a_worker_is_never_freer_than_who_it_works_for() {
    // of each mode the same: what is refused, and what is asked for
    let becomes = |t: &T, tool: &str, args: &Value| {
        let (refused, asked) = becomes(t, tool, args.clone());
        (refused, asked.len())
    };
    for (name, policy) in hosts() {
        let t = with_box();
        host(&t, &policy);
        for effect in ["deny", "ask"] {
            for (rule, tool, args, _) in calls() {
                claude(&t, json!({effect: [rule]}));
                let first = worker(&t, &policy);
                let second = worker(&first, &policy);
                let here = becomes(&t, tool, &args);
                assert!(here.0.is_some(), "{name}: {effect} {rule} for {tool}");
                for (which, worker) in [("first", &first), ("second", &second)] {
                    let there = becomes(worker, tool, &args);
                    let words = there
                        .0
                        .map(|text| text.replace(&worker.app.user_home().display().to_string(), "~"));
                    let same = here.0.as_ref().map(|text| text.replace("~/", ""));
                    let words = words.map(|text| {
                        let home = t.app.user_home().display().to_string();
                        text.replace(&format!("{home}/"), "").replace("~/", "")
                    });
                    assert_eq!(
                        (words, there.1),
                        (same, here.1),
                        "{name}: {effect} {rule} for {tool}, the {which}"
                    );
                }
                for t in [&first, &second] {
                    assert!(!made(t, "made"));
                    chat::end(&t.app).unwrap();
                }
            }
        }
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn a_rule_about_files_is_for_the_copy_and_for_what_it_was_made_of() {
    let t = with_box();
    let full = &hosts()[4].1;
    host(&t, full);
    let near = t.app.cwd().join(".claude/settings.local.json");
    with(&near, json!({"deny": ["Edit(/src/**)"], "ask": ["Read(/keys)"]}));
    own(
        &t,
        json!({"rules": [{"action": "edit", "resource": "docs/*", "effect": "deny"}], "allow": ["Edit"]}),
    );
    next_message(&t);
    let first = worker(&t, full);
    let second = worker(&first, full);
    for (which, worker) in [("first", &first), ("second", &second)] {
        for folder in [t.app.cwd(), first.app.cwd(), worker.app.cwd(), PathBuf::new()] {
            for (name, runs) in [("src/deep/a", false), ("docs/a", false), ("other/a", true)] {
                let path = folder.join(name);
                let args = json!({"path": path, "content": "x"});
                assert_eq!(
                    becomes(worker, "write", args).0.is_none(),
                    runs,
                    "{which}: {}",
                    path.display()
                );
                let command = json!({"command": format!("touch {}", path.display())});
                assert_eq!(
                    becomes(worker, "terminal", command).0.is_none(),
                    runs,
                    "{which}: {}",
                    path.display()
                );
            }
            let asked = becomes(worker, "read", json!({"path": folder.join("keys")})).1;
            assert_eq!(asked.len(), 1, "{which}: {}", folder.display());
        }
        // nor does it change the rules of the one it works for
        let args = json!({"path": near, "content": "{}"});
        assert_eq!(becomes(worker, "write", args).1.len(), 1, "{which}");
    }
}

#[test]
fn a_file_that_cannot_be_read_is_none_for_a_worker_either() {
    let t = with_box();
    let full = &hosts()[4].1;
    put(
        &t.app.cwd().join(".claude/settings.json"),
        "{\"permissions\": {\"deny\": made-up",
    );
    host(&t, full);
    next_message(&t);
    let worker = worker(&t, full);
    assert_eq!(
        becomes(&worker, "terminal", json!({"command": "touch made"})).1.len(),
        1
    );
    assert_eq!(gate::sources(&worker.app)[0].kind, Kind::Parent);
}

#[test]
fn a_worker_takes_only_limits_that_it_understands() {
    let t = with_box();
    claude(&t, json!({"deny": ["Bash(touch *)"], "ask": ["Read(a  b)"]}));
    own(
        &t,
        json!({"rules": [{"action": "edit", "resource": "a b", "effect": "ask"}]}),
    );
    next_message(&t);
    let limits = gate::limits(&t.app, None).unwrap();
    let whole: Value = serde_json::from_str(&limits).unwrap();
    assert!(whole.to_string().contains("Read(a  b)"), "{whole}");
    let change = |change: &dyn Fn(&mut Value)| {
        let mut other = whole.clone();
        change(&mut other);
        other.to_string()
    };
    for wrong in [
        String::new(),
        "made-up".into(),
        "{}".into(),
        limits[..limits.len() - 1].into(),
        change(&|limits| limits["v"] = json!(2)),
        change(&|limits| limits["more"] = json!("made-up")),
        change(&|limits| limits["from"][0]["more"] = json!("made-up")),
        change(&|limits| limits["from"][0]["at"]["more"] = json!("made-up")),
        change(&|limits| _ = limits["from"][0].as_object_mut().unwrap().remove("broken")),
        change(&|limits| limits["from"][0]["rules"] = json!([["allow", "Bash"]])),
        change(&|limits| limits["from"][0]["rules"] = json!([["deny", "MadeUp(x)"]])),
        change(&|limits| limits["from"][0]["ordered"] = json!([{"action": "edit"}])),
    ] {
        let worker = world();
        let told = gate::inherit(&worker.app, &wrong).unwrap_err().to_string();
        assert_eq!(told, "The limits of a worker cannot be read", "{wrong}");
        assert!(gate::sources(&worker.app).is_empty());
    }
    // more than one argument can hold
    let many: Vec<String> = (0..9000).map(|n| format!("Bash(made-up-{n} *)")).collect();
    claude(&t, json!({"deny": many}));
    let told = gate::limits(&t.app, None).unwrap_err().to_string();
    assert_eq!(told, "There are too many permission rules to hand them to a worker");
}

/// The functions of a shell were let through by the rules that it was begun under, and a new rule may be about them.
#[test]
fn a_shell_goes_on_after_a_message_and_not_after_a_new_rule() {
    let t = with_box();
    fs::create_dir(t.app.cwd().join("sub")).unwrap();
    host(&t, &hosts()[4].1);
    let says = |args: Value| match run(tools::invoke(&t.app, "terminal", object(args))) {
        Ok(said) => said.text,
        Err(error) => error.to_string(),
    };
    let line = |command: &str| says(json!({"command": command}));
    line("cd sub; f() { echo still here; }");
    assert!(line("f").contains("still here"));
    next_message(&t);
    assert!(line("f").contains("still here"));
    // one that runs is left alone, and it is told how it goes
    let behind = json!({"command": "echo begun; read x; echo got $x", "session": 1, "background": true});
    says(behind);
    claude(&t, json!({"deny": ["Bash(rm *)"]}));
    let gone = line("f; pwd");
    assert!(!gone.contains("still here") && gone.contains("/sub"), "{gone}");
    line("f() { echo here again; }");
    next_message(&t);
    assert!(line("f").contains("here again"));
    for args in [
        json!({"input": "yes", "session": 1}),
        json!({"command": "pwd", "session": 1}),
    ] {
        let told = says(args);
        assert!(
            told.starts_with("The permission rules have changed since session 1 began."),
            "{told}"
        );
    }
    let short = waja_pty::Timers {
        first: 1.0,
        between: 1.0,
        total: 2.0,
        dialog: 0.2,
        look: 60.0,
    };
    waja_ext::terminal::set_times(&t.app, short, short);
    let told = says(json!({"session": 1}));
    assert!(told.contains("begun") && !told.contains("got"), "{told}");
    let anew = says(json!({"command": "pwd", "session": 1, "reset": true}));
    assert!(
        anew.ends_with(t.app.cwd().file_name().unwrap().to_str().unwrap()),
        "{anew}"
    );
    chat::end(&t.app).unwrap();
}

#[test]
fn a_script_in_the_background_ends_with_a_new_rule() {
    fn setup(setup: &mut Setup) -> Result<()> {
        answering(setup)?;
        crate::workspace::hold_reads(setup)
    }
    for changes in [false, true] {
        let t = start(vec![], json!({"code_mode": {"full": true}}), Some(setup));
        host(&t, &hosts()[4].1);
        fs::write(t.app.cwd().join("seed"), "x").unwrap();
        next_message(&t);
        let code = "await Bun.file('seed').text(); await Bun.write('late','x'); 1";
        run(async {
            let begins = object(json!({"code": code, "background": true}));
            let begun = tools::invoke(&t.app, "execute", begins).await.unwrap();
            let begun: Value = serde_json::from_str(&begun.text).unwrap();
            if changes {
                own(&t, json!({"deny": ["Bash(rm *)"]}));
            }
            let _ = kernel::message(&t.app, "go on").await;
            fs::write(t.app.cwd().join("seed.ready"), "").unwrap();
            let _ = tools::invoke(&t.app, "wait", object(json!({"id": begun["id"]}))).await;
        });
        assert_eq!(made(&t, "late"), !changes);
        chat::end(&t.app).unwrap();
    }
}

mod around;
mod question;
