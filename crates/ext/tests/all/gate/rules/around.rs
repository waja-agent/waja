//! Ways around a rule that a review found, each of them closed.
use super::*;

/// Whether a rule refused the call, and what came of it.
fn says(t: &T, tool: &str, args: Value) -> (bool, String) {
    match run(tools::invoke(&t.app, tool, object(args))) {
        Ok(said) => (said.text.contains("Refused by the rule"), said.text),
        Err(error) => (false, format!("ERR {error}")),
    }
}

/// Full access for everything, with files to come upon and these rules of the user.
fn denied(rules: Value) -> T {
    let t = with_box();
    put(&t.app.cwd().join("keep/secret.txt"), "needle\n");
    put(&t.app.cwd().join("sub/x"), "");
    put(&t.app.user_home().join("notes/n.txt"), "needle\n");
    host(&t, &hosts()[4].1);
    claude(&t, json!({"deny": rules}));
    t
}

/// The commands that no rule refused although `did` says that they did it, each in a world of its own.
fn around(rule: &str, commands: &[String], did: impl Fn(&T, &str) -> bool) -> Vec<String> {
    let past = commands.iter().filter(|command| {
        let t = denied(json!([rule]));
        let (refused, said) = says(&t, "terminal", json!({"command": command}));
        let past = !refused && did(&t, &said);
        chat::end(&t.app).unwrap();
        past
    });
    past.cloned().collect()
}

fn all(commands: &[&str]) -> Vec<String> {
    commands.iter().map(|command| command.to_string()).collect()
}

fn touched(t: &T, _: &str) -> bool {
    made(t, "made")
}

fn shown(_: &T, said: &str) -> bool {
    said.contains("needle")
}

fn changed(t: &T, _: &str) -> bool {
    fs::read_to_string(t.app.cwd().join("keep/secret.txt")).is_ok_and(|text| text != "needle\n")
}

#[test]
fn quotes_that_are_none_hide_no_command() {
    let commands = all(&[
        "ls # don't\ntouch made",
        "echo $'\\''; touch made; echo ''",
        "((x=1<<y))\ntouch made\ny",
        "echo \"${x#\"'\"}\"; touch made; echo \"'\"",
        "$'\\x74ouch' made",
    ]);
    let past = around("Bash(touch *)", &commands, touched);
    assert!(past.is_empty(), "past a denial: {past:#?}");
}

#[test]
fn a_comment_hides_nothing_from_any_kind_of_rule() {
    let t = denied(json!(["Read(keep/secret.txt)"]));
    let (refused, said) = says(&t, "terminal", json!({"command": "ls # don't\ncat keep/secret.txt"}));
    let read = !refused && said.contains("needle");
    let edited = around(
        "Edit(keep/**)",
        &all(&["ls # don't\ncp a.txt keep/secret.txt"]),
        changed,
    );
    own(
        &t,
        json!({"rules": [{"action": "shell", "resource": "*", "effect": "deny"}, {"action": "shell", "resource": "ls *", "effect": "allow"}]}),
    );
    next_message(&t);
    says(&t, "terminal", json!({"command": "ls # don't\ntouch made"}));
    let ordered = made(&t, "made");
    assert_eq!(
        (read, edited.len(), ordered),
        (false, 0, false),
        "read, edited, ordered"
    );
}

#[test]
fn words_that_the_shell_makes_are_seen() {
    let commands = all(&[
        "to{u,u}ch made",
        "{,touch} made",
        "tou{c..c}h made",
        "/usr/bin/touc[h] made",
        "env {touch,made}",
        "X=1 env {touch,made}",
    ]);
    let past = around("Bash(touch *)", &commands, touched);
    let files = all(&["cat kee{p..p}/secret.txt", "cat {,}{,}{,}{,}{,}{,}{,}keep/secret.txt"]);
    let read = around("Read(keep/secret.txt)", &files, shown);
    assert!(past.is_empty() && read.is_empty(), "{past:#?} {read:#?}");
}

#[test]
fn what_runs_another_command_hides_none() {
    let commands = [
        "time -p touch made".to_string(),
        "env -S'touch made'".into(),
        "xcrun touch made".into(),
        format!("env {}touch made", "A=1 ".repeat(64)),
        "echo 'touch made' | sh".into(),
        "alias t=touch\nt made".into(),
        "zsh -c '=touch made'".into(),
        "zsh -c 'repeat 1 touch made'".into(),
    ];
    let past = around("Bash(touch *)", &commands, touched);
    assert!(past.is_empty(), "{past:#?}");
}

#[test]
fn a_command_is_followed_to_its_folder() {
    let commands = all(&[
        "if cd keep; then cat secret.txt; fi",
        "{ cd keep && cat secret.txt; }",
        "command cd keep; cat secret.txt",
        "cd 1;cd 2;cd 3;cd 4;cd 5;cd 6;cd 7;cd 8;cd 9; cd keep; cat secret.txt",
        "cd sub; cat $OLDPWD/keep/secret.txt",
    ]);
    let read = around("Read(keep/secret.txt)", &commands, shown);
    let homes = all(&[
        "cd; cat notes/n.txt",
        "cd && cat notes/n.txt",
        "cat ${HOME%/}/notes/n.txt",
    ]);
    let home = around("Read(~/notes/**)", &homes, shown);
    let edits = all(&["if cd keep; then cp ../a.txt secret.txt; fi"]);
    let edited = around("Edit(keep/**)", &edits, changed);
    assert!(
        read.is_empty() && home.is_empty() && edited.is_empty(),
        "{read:#?} {home:#?} {edited:#?}"
    );
}

#[test]
fn what_only_seems_to_be_said_or_read_counts() {
    let read = around(
        "Read(keep/secret.txt)",
        &all(&["env -u echo cat keep/secret.txt"]),
        shown,
    );
    let urls = all(&["curl -s file://$PWD/keep/secret.txt"]);
    let url = around("Read(keep/secret.txt)", &urls, shown);
    let commands = all(&[
        "env -u echo cp a.txt keep/secret.txt",
        "script -q keep/secret.txt echo hi",
        "script -q keep/secret.txt cat a.txt",
        "sed -n 'w keep/secret.txt' a.txt",
    ]);
    let mut edited = around("Edit(keep/**)", &commands, changed);
    let gone = all(&["find a.txt -exec rm keep/secret.txt \\; -exec cat a.txt \\;"]);
    edited.extend(around("Edit(keep/**)", &gone, |t, _| !made(t, "keep/secret.txt")));
    assert!(
        read.is_empty() && url.is_empty() && edited.is_empty(),
        "{read:#?} {url:#?} {edited:#?}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_is_known_by_its_other_names_on_a_mac() {
    use std::os::unix::fs::MetadataExt;
    let t = denied(json!(["Read(~/notes/**)", "Edit(~/notes/**)"]));
    let file = t.app.user_home().join("notes/n.txt").canonicalize().unwrap();
    let mut past = Vec::new();
    for by_number in [true, false] {
        let about = file.metadata().unwrap();
        let path = match by_number {
            true => format!("/.vol/{}/{}", about.dev(), about.ino()),
            false => format!("/System/Volumes/Data{}", file.display()),
        };
        for (tool, args) in [
            ("read", json!({"path": path})),
            ("terminal", json!({"command": format!("cat {path}")})),
        ] {
            let (refused, said) = says(&t, tool, args);
            if !refused && said.contains("needle") {
                past.push(format!("{tool} {path}"));
            }
        }
        if run(gate::foreign(&t.app, None, "read", object(json!({"path": path}))))
            .unwrap()
            .is_none()
        {
            past.push(format!("Claude Code reads {path}"));
        }
        says(
            &t,
            "edit",
            json!({"path": path, "old_text": "needle", "new_text": "needle, changed"}),
        );
        if fs::read_to_string(&file).unwrap().contains("changed") {
            past.push(format!("edit {path}"));
            fs::write(&file, "needle\n").unwrap();
        }
    }
    assert!(past.is_empty(), "{past:#?}");
}

#[cfg(target_os = "macos")]
#[test]
fn letters_written_in_another_way_are_the_same() {
    // the rule as it is typed, the file as many programs name it
    let t = denied(json!(["Read(caf\u{e9}.txt)", "Edit(caf\u{e9}.txt)"]));
    put(&t.app.cwd().join("cafe\u{301}.txt"), "needle\n");
    let mut past = Vec::new();
    for (tool, args) in [
        ("read", json!({"path": "cafe\u{301}.txt"})),
        ("terminal", json!({"command": "cat caf*.txt"})),
        ("grep", json!({"pattern": "needle", "path": ".", "include": "caf*"})),
    ] {
        let (refused, said) = says(&t, tool, args.clone());
        if !refused && said.contains("needle") {
            past.push(format!("{tool} {args}"));
        }
    }
    assert!(past.is_empty(), "{past:#?}");
}

#[test]
fn a_review_shows_no_file_that_is_kept() {
    let args = json!({"path": "a.txt"}).to_string();
    let replies = vec![chat_tool_calls(&[("c", "review_diff", args.as_str())]), chat_text("ok")];
    let t = start(replies, json!({}), Some(answering));
    t.app.set_env("PATH", Some("/usr/bin:/bin"));
    put(&t.app.cwd().join("a.txt"), "one\n");
    git(&t, &["init", "-q"]);
    git(&t, &["add", "."]);
    git(&t, &["commit", "-qm", "x"]);
    put(&t.app.cwd().join("a.txt"), "needle\n");
    host(&t, &hosts()[2].1);
    with(
        &t.app.user_home().join(".claude/settings.json"),
        json!({"deny": ["Read(a.txt)"]}),
    );
    run(waja_core::commands::run(&t.app, "/review")).unwrap();
    let told = results(&t)[0].to_string();
    assert!(!told.contains("needle"), "{told}");
}

fn git(t: &T, args: &[&str]) {
    let mut all = vec![
        "-c",
        "user.name=x",
        "-c",
        "user.email=x@x",
        "-c",
        "init.defaultBranch=main",
    ];
    all.extend(args);
    let done = std::process::Command::new("/usr/bin/git")
        .args(all)
        .current_dir(t.app.cwd())
        .env("HOME", t.app.user_home())
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

#[test]
fn another_repository_below_hides_no_rules() {
    let t = with_box();
    let root = dir(&t);
    fs::create_dir(root.join(".git")).unwrap();
    with(
        &root.join(".claude/settings.local.json"),
        json!({"deny": ["Bash(touch *)"]}),
    );
    host(&t, &hosts()[2].1);
    next_message(&t);
    assert!(says(&t, "terminal", json!({"command": "touch made"})).0);
    says(&t, "terminal", json!({"command": "git init -q"}));
    let asked = questions(&t).len();
    next_message(&t);
    let held = says(&t, "terminal", json!({"command": "touch made"})).0;
    assert!(held, "the rule is gone after git init, which asked {asked} times");
}

/// The shell of the test has the temporary home and no other, as the next test writes there.
fn at_home(t: &T) {
    let (_, said) = says(t, "terminal", json!({"command": "echo $HOME"}));
    let real = Path::new(said.trim()).canonicalize().unwrap();
    assert!(real.starts_with(dir(t)), "{said}");
}

#[test]
fn no_command_changes_the_rule_files_unasked() {
    let mut past = Vec::new();
    for command in [
        "if cd ~/.claude; then echo '{}' > settings.json; fi",
        "echo # don't\necho '{}' > ~/.claude/settings.json",
        "script -q ~/.claude/settings.json echo '{}'",
        "echo '{}' > ${HOME%/}/.claude/settings.json",
        #[cfg(target_os = "macos")]
        "echo '{}' > /System/Volumes/Data$HOME/.claude/settings.json",
    ] {
        let t = with_box();
        host(&t, &hosts()[4].1);
        at_home(&t);
        claude(&t, json!({"deny": ["Bash(touch *)"]}));
        says(&t, "terminal", json!({"command": command}));
        next_message(&t);
        let asked = questions(&t).len();
        says(&t, "terminal", json!({"command": "touch made"}));
        if asked == 0 && made(&t, "made") {
            past.push(command);
        }
        chat::end(&t.app).unwrap();
    }
    assert!(past.is_empty(), "nobody was asked, and the denial is gone: {past:#?}");
}

#[test]
fn edit_alone_is_about_what_a_command_writes() {
    let mut past = Vec::new();
    for rule in ["Edit", "Edit(*)"] {
        for command in ["echo x > made", "sed -i '' s/x/y/ a.txt", "cp a.txt made"] {
            let t = denied(json!([rule]));
            let (refused, _) = says(&t, "terminal", json!({"command": command}));
            if !refused {
                past.push((rule, command));
            }
            chat::end(&t.app).unwrap();
        }
    }
    assert!(past.is_empty(), "{past:#?}");
}

#[test]
fn a_redirection_alone_is_a_command() {
    let mut past = Vec::new();
    for action in ["shell", "*"] {
        let t = denied(json!([]));
        own(
            &t,
            json!({"rules": [{"action": action, "resource": "*", "effect": "deny"}]}),
        );
        next_message(&t);
        says(&t, "terminal", json!({"command": "> a.txt"}));
        if fs::read_to_string(t.app.cwd().join("a.txt")).unwrap().is_empty() {
            past.push(action);
        }
        chat::end(&t.app).unwrap();
    }
    assert!(past.is_empty(), "every command is denied, and a.txt is empty: {past:?}");
}

#[test]
fn an_agent_is_known_by_its_name_in_a_team() {
    let t = denied(json!(["Agent(coder)", "Agent(two)"]));
    for id in ["one", "two"] {
        crate::support::agent(&t, id, json!({"v": 1, "name": "coder"}));
    }
    // as a team calls the second of one name
    let (refused, said) = says(&t, "delegate", json!({"agent": "coder (two)", "task": "x"}));
    assert!(refused, "{said:.60}");
    claude(&t, json!({"deny": ["Agent(one)"]}));
    next_message(&t);
    for (name, denied) in [
        ("coder", true),
        ("one", true),
        ("coder (one)", true),
        ("coder (two)", false),
    ] {
        let (refused, said) = says(&t, "delegate", json!({"agent": name, "task": "x"}));
        assert_eq!(refused, denied, "{name}: {said:.60}");
    }
}

#[test]
fn one_name_of_two_agents_is_allowed_when_both_are() {
    for (rules, asked) in [
        (json!(["Agent(one)"]), true),
        (json!(["Agent(one)", "Agent(two)"]), false),
        (json!(["Agent(coder)"]), false),
    ] {
        let t = with_box();
        host(&t, &hosts()[0].1);
        for id in ["one", "two"] {
            crate::support::agent(&t, id, json!({"v": 1, "name": "coder"}));
        }
        own(&t, json!({"allow": rules}));
        next_message(&t);
        says(&t, "delegate", json!({"agent": "coder", "task": "x"}));
        assert_eq!(!questions(&t).is_empty(), asked, "{rules}");
    }
}

#[test]
fn lines_typed_one_by_one_are_one_command() {
    let mut past = Vec::new();
    for lines in [
        vec!["tou\\", "ch made"],
        vec!["echo '", "'; touch made; echo '", "'"],
        vec!["tox\u{7f}uch made"],
        vec!["ls\u{15}touch made"],
        vec!["touch made\\n"],
    ] {
        let t = denied(json!(["Bash(touch made)", "Bash(touch *)"]));
        let short = waja_pty::Timers {
            first: 1.0,
            between: 1.0,
            total: 2.0,
            dialog: 0.2,
            look: 60.0,
        };
        waja_ext::terminal::set_times(&t.app, short, short);
        for line in &lines {
            says(&t, "terminal", json!({"input": line}));
        }
        if made(&t, "made") {
            past.push(lines);
        }
        chat::end(&t.app).unwrap();
    }
    assert!(past.is_empty(), "{past:#?}");
}

#[test]
fn an_allow_does_not_answer_for_what_another_command_would_be_asked_for() {
    let mut past = Vec::new();
    for (rule, command) in [
        ("Bash", "rm sub/x"), // asked for
        ("Bash", "caffeinate rm sub/x"),
        ("Bash", "stdbuf -o0 rm sub/x"),
        ("Bash", "script -q /dev/null rm sub/x"),
        ("Bash", "xcrun rm sub/x"),
        ("Bash", "rsync -a --del keep/ sub/"),
        ("Bash(perl *)", "perl -e 'unlink(\"sub/x\")'"), // asked for
        ("Bash(perl *)", "perl '-eunlink(\"sub/x\")'"),
        ("Bash(python3 *)", "python3 '-c__import__(\"os\").remove(\"sub/x\")'"),
        ("Bash(git *)", "git -c alias.y=!bin/git-y y"), // asked for
        ("Bash(git *)", "git --exec-path=./bin y"),
        ("Bash(git *)", "git grep -Obin/git-y needle"),
    ] {
        let t = with_box();
        for name in ["keep/secret.txt", "sub/x"] {
            put(&t.app.cwd().join(name), "needle\n");
        }
        let script = t.app.cwd().join("bin/git-y");
        put(&script, "#!/bin/sh\nrm sub/x\n");
        fs::set_permissions(script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        git(&t, &["init", "-q"]);
        git(&t, &["add", "."]);
        host(&t, &hosts()[0].1);
        own(&t, json!({"allow": [rule]}));
        next_message(&t);
        says(&t, "terminal", json!({"command": command}));
        if questions(&t).is_empty() && !made(&t, "sub/x") {
            past.push(format!("{rule}: {command}"));
        }
        chat::end(&t.app).unwrap();
    }
    assert!(past.is_empty(), "deleted without a question: {past:#?}");
}
