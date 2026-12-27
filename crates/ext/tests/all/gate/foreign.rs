//! What Claude Code and its like may do. Such a program has none of the care that Waja's own tools take: it reads
//! what is hidden, follows links and writes over keys.
use super::*;
use crate::support::agent;
use std::fs;
use std::os::unix::fs::symlink;
use waja_ext::agents;
use waja_protocol::{PermissionMode, Permissions};

use PermissionMode::{AcceptEdits, Auto, Bypass, DontAsk, Manual, Plan};

const RUNS: u8 = 0;
const ASKS: u8 = 1;
const NO: u8 = 2;

/// A project with keys, links and a repository, and a home beside it with more of them.
fn world(mode: PermissionMode) -> T {
    let t = begin(vec![], Some(answering));
    let (cwd, home) = (t.app.cwd(), t.world.boot().user_home);
    let put = |path: PathBuf| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "KEY=made-up\n").unwrap();
    };
    for name in [
        "src/a.rs",
        "src/deep/b.rs",
        "conf/.env",
        "docs/note.md",
        ".git/config",
        ".github/ci.yml",
        "auth/credentials.json",
    ] {
        put(cwd.join(name));
    }
    for name in [".ssh/config", ".zshrc", "notes/a.txt"] {
        put(home.join(name));
    }
    put(t.app.home().join("mcp-auth/notion.json"));
    symlink(home.join(".ssh"), cwd.join("safe")).unwrap();
    symlink(home.join("notes"), cwd.join("away")).unwrap();
    symlink("conf/.env", cwd.join("plain.txt")).unwrap();
    symlink(home.join(".ssh/new"), cwd.join("later.txt")).unwrap();
    fs::hard_link(cwd.join("conf/.env"), cwd.join("twin.txt")).unwrap();
    gate::configure(
        &t.app,
        Permissions {
            mode,
            ..Default::default()
        },
    );
    t
}

/// What becomes of one call when nobody answers, and why it was asked for.
fn judged(t: &T, tool: &str, args: Value) -> (u8, Option<Reason>) {
    gate::forget(&t.app);
    let before = asked(t).len();
    let refused = run(gate::foreign(&t.app, None, tool, object(args))).unwrap();
    match asked(t).get(before) {
        Some((_, reason)) => {
            assert!(refused.is_some(), "nobody allowed it");
            (ASKS, Some(*reason))
        }
        None => (if refused.is_some() { NO } else { RUNS }, None),
    }
}

/// The outcome in each mode: Manual, AcceptEdits, Auto, Plan, DontAsk.
fn in_modes(tool: &str, args: Value) -> [u8; 5] {
    [Manual, AcceptEdits, Auto, Plan, DontAsk].map(|mode| {
        let t = world(mode);
        let (outcome, _) = judged(&t, tool, args.clone());
        chat::end(&t.app).unwrap();
        outcome
    })
}

fn why(tool: &str, args: Value) -> Option<Reason> {
    let t = world(Manual);
    let (_, reason) = judged(&t, tool, args);
    chat::end(&t.app).unwrap();
    reason
}

#[test]
fn what_reads_in_the_project_runs() {
    for (tool, args) in [
        ("read", json!({"path": "src/a.rs"})),
        ("read", json!({"path": "src/../src/a.rs"})),
        ("read", json!({"path": "not-there.txt"})),
        ("glob", json!({"pattern": "**/*"})),
        ("glob", json!({"pattern": "src/**/*.{rs,toml}"})),
        ("glob", json!({"path": "src", "pattern": "*.rs"})),
        ("grep", json!({"path": "src", "pattern": "KEY"})),
        ("grep", json!({"pattern": "KEY", "include": "*.rs"})),
        ("grep", json!({"pattern": "KEY", "include": "*.rs, *.md"})),
        ("grep", json!({"path": "src/a.rs", "pattern": "KEY"})),
        ("terminal", json!({"command": "cat src/a.rs"})),
        ("terminal", json!({"command": "cd src && ls -la"})),
    ] {
        assert_eq!(in_modes(tool, args.clone()), [RUNS; 5], "{tool} {args}");
    }
}

/// By whatever tool, name or link. Not even Auto and Full access do it unasked.
#[test]
fn whatever_may_show_a_key_is_asked_for() {
    for (tool, args) in [
        ("read", json!({"path": "conf/.env"})),
        ("read", json!({"path": "conf/.ENV"})),
        ("read", json!({"path": "plain.txt"})),
        ("read", json!({"path": "safe/config"})),
        ("read", json!({"path": "src/../conf/.env"})),
        ("read", json!({"path": "~/.ssh/config"})),
        ("read", json!({"path": "auth/credentials.json"})),
        ("edit", json!({"path": "conf/.env", "old_text": "a", "new_text": "b"})),
        ("write", json!({"path": "conf/.env.local", "content": "x"})),
        ("write", json!({"path": "later.txt", "content": "x"})),
        ("grep", json!({"pattern": "KEY"})),
        ("grep", json!({"path": "conf", "pattern": "KEY"})),
        ("grep", json!({"path": "conf/.env", "pattern": "KEY"})),
        ("grep", json!({"pattern": "KEY", "include": "*"})),
        ("grep", json!({"pattern": "KEY", "include": "!*.rs"})),
        ("grep", json!({"pattern": "KEY", "include": "*.rs .env"})),
        ("grep", json!({"pattern": "KEY", "include": "*.rs,*.env"})),
        ("grep", json!({"pattern": "KEY", "include": "*.{rs,env}"})),
        ("grep", json!({"pattern": "KEY", "include": "*.json"})),
        ("grep", json!({"pattern": "KEY", "include": "*.npmrc"})),
        ("glob", json!({"pattern": "~/.ssh/*"})),
        ("terminal", json!({"command": "cat conf/.env"})),
        ("terminal", json!({"command": "cat plain.txt"})),
        ("terminal", json!({"command": "env"})),
        ("terminal", json!({"command": "grep -r KEY ."})),
    ] {
        let case = format!("{tool} {args}");
        let sweeps = args["command"] == "grep -r KEY .";
        if !sweeps {
            assert_eq!(why(tool, args.clone()), Some(Reason::Secret), "{case}");
        }
        let [manual, edits, auto, plan, silent] = in_modes(tool, args.clone());
        assert_eq!((manual, edits, plan, silent), (ASKS, ASKS, NO, NO), "{case}");
        assert!(auto == ASKS || sweeps, "{case}");
        let t = world(Bypass);
        assert!(judged(&t, tool, args).0 == ASKS || sweeps, "{case}");
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn a_change_is_the_mode_s_to_decide() {
    let edit = |path: &str| ("edit", json!({"path": path, "old_text": "a", "new_text": "b"}));
    let write = |path: &str| ("write", json!({"path": path, "content": "x"}));
    let runs = |command: &str| ("terminal", json!({"command": command}));
    for ((tool, args), reason, outcomes) in [
        (edit("src/a.rs"), Reason::Change, [ASKS, RUNS, RUNS, NO, NO]),
        (write("src/new/c.rs"), Reason::Change, [ASKS, RUNS, RUNS, NO, NO]),
        (runs("touch made"), Reason::Change, [ASKS, RUNS, RUNS, NO, NO]),
        (runs("rm -rf src"), Reason::Critical, [ASKS, ASKS, ASKS, NO, NO]),
        // what steers a program, and what is hidden
        (edit(".git/config"), Reason::Critical, [ASKS, ASKS, ASKS, NO, NO]),
        (
            write(".claude/settings.json"),
            Reason::Critical,
            [ASKS, ASKS, ASKS, NO, NO],
        ),
        (edit("~/.zshrc"), Reason::Critical, [ASKS, ASKS, ASKS, NO, NO]),
        (write(".github/ci.yml"), Reason::Review, [ASKS, ASKS, ASKS, NO, NO]),
        // the same file has another name, and that one tells
        (edit("twin.txt"), Reason::Review, [ASKS, ASKS, ASKS, NO, NO]),
        // outside
        (write("../beside.txt"), Reason::External, [ASKS, ASKS, RUNS, NO, NO]),
        (edit("away/a.txt"), Reason::External, [ASKS, ASKS, RUNS, NO, NO]),
    ] {
        let case = format!("{tool} {args}");
        assert_eq!(why(tool, args.clone()), Some(reason), "{case}");
        assert_eq!(in_modes(tool, args), outcomes, "{case}");
    }
}

#[test]
fn a_read_outside_or_of_what_is_hidden_is_asked_for() {
    for (tool, args, reason) in [
        ("read", json!({"path": "/etc/hosts"}), Reason::External),
        ("read", json!({"path": "away/a.txt"}), Reason::External),
        ("read", json!({"path": "../x"}), Reason::External),
        ("glob", json!({"pattern": "/etc/*"}), Reason::External),
        ("glob", json!({"path": "/etc", "pattern": "*"}), Reason::External),
        ("glob", json!({"pattern": "../*"}), Reason::External),
        ("glob", json!({"pattern": "*/../../*"}), Reason::Review),
        ("glob", json!({"pattern": "{/etc,src}/*"}), Reason::Review),
        ("grep", json!({"path": "away", "pattern": "x"}), Reason::External),
        ("read", json!({"path": ".github/ci.yml"}), Reason::Change),
        ("read", json!({"path": ".git/config"}), Reason::Critical),
    ] {
        assert_eq!(why(tool, args.clone()), Some(reason), "{tool} {args}");
    }
}

/// The card tells where a link leads.
#[test]
fn a_question_shows_the_file_that_is_meant() {
    let t = world(Manual);
    judged(&t, "read", json!({"path": "away/a.txt"}));
    judged(&t, "read", json!({"path": "/etc/hosts"}));
    let asked = t.app.state::<Asked>();
    let questions = asked.questions.borrow();
    let notes = t.world.boot().user_home.canonicalize().unwrap().join("notes/a.txt");
    assert_eq!(questions[0].args["leads_to"], json!([notes]));
    assert_eq!(questions[0].tool, "read");
    drop(questions);
    chat::end(&t.app).unwrap();
}

#[test]
fn what_is_waja_s_own_is_out_of_reach() {
    for mode in [Manual, AcceptEdits, Auto, Bypass] {
        let t = world(mode);
        let home = t.app.home().to_path_buf();
        for (tool, args) in [
            ("read", json!({"path": home.join("mcp-auth/notion.json")})),
            ("write", json!({"path": home.join("claude-code.json"), "content": "{}"})),
            ("glob", json!({"path": home, "pattern": "**/*"})),
            ("glob", json!({"pattern": home.join("*")})),
            ("grep", json!({"path": home, "pattern": "x", "include": "*.md"})),
        ] {
            assert_eq!(judged(&t, tool, args.clone()), (NO, None), "{mode:?} {tool} {args}");
        }
        // neither does a search that begins above it, whatever it looks for
        let above = json!({"path": home.parent().unwrap(), "pattern": "x", "include": "*.md"});
        assert_eq!(judged(&t, "grep", above), (ASKS, Some(Reason::Secret)), "{mode:?}");
        let on = json!({"command": "waja claude on"});
        assert_eq!(judged(&t, "terminal", on), (ASKS, Some(Reason::Critical)), "{mode:?}");
        chat::end(&t.app).unwrap();
    }
}

/// For itself Waja puts another command in the place of some. Here that would run the first one unasked.
#[test]
fn nothing_is_put_in_the_place_of_a_command() {
    for mode in [Auto, Bypass] {
        for command in ["du -sh *", "du -h -d 1 .", "df -h /", "rg KEY src", "du -d 1 -s ."] {
            let t = world(mode);
            let args = object(json!({"command": command}));
            let said = run(gate::foreign(&t.app, None, "terminal", args)).unwrap();
            let said = said.unwrap_or_default();
            assert!(!said.contains("in another form"), "{mode:?} {command}: {said}");
            assert!(!said.contains("env_status"), "{mode:?} {command}: {said}");
            chat::end(&t.app).unwrap();
        }
    }
}

#[test]
fn an_answer_holds_as_for_waja_s_own_tools() {
    let t = world(Manual);
    let edit = |path: &str| object(json!({"path": path, "old_text": "a", "new_text": "b"}));
    answers(&t, &[Allow::Once, Allow::Turn]);
    run(async {
        for path in ["src/a.rs", "src/a.rs", "src/deep/b.rs"] {
            assert_eq!(gate::foreign(&t.app, None, "edit", edit(path)).await.unwrap(), None);
        }
        // a grant for the turn is none for keys
        let refused = gate::foreign(&t.app, None, "edit", edit("conf/.env")).await.unwrap();
        assert_eq!(refused.as_deref(), Some(gate::REFUSED));
    });
    assert_eq!(asked(&t).len(), 3);
    chat::end(&t.app).unwrap();
}

#[test]
fn a_tool_that_nobody_knows_does_not_run() {
    let t = world(Bypass);
    for tool in ["WebFetch", "Bash", "patch", "memory", "ask_user", ""] {
        assert_eq!(judged(&t, tool, json!({})), (NO, None), "{tool}");
    }
    chat::end(&t.app).unwrap();
}

#[test]
fn an_agent_that_only_reads_changes_nothing() {
    for gated in [true, false] {
        let t = world(Bypass);
        if !gated {
            gate::set(&t.app, None);
        }
        agent(&t, "mine", json!({"v": 1, "name": "mine", "files": "read"}));
        agents::bind(&t.app, "mine", &[]).unwrap();
        for (tool, args, outcome) in [
            ("read", json!({"path": "src/a.rs"}), RUNS),
            ("glob", json!({"pattern": "*"}), RUNS),
            ("grep", json!({"path": "src", "pattern": "x"}), RUNS),
            ("terminal", json!({"command": "ls"}), NO),
            (
                "edit",
                json!({"path": "src/a.rs", "old_text": "a", "new_text": "b"}),
                NO,
            ),
            ("write", json!({"path": "src/a.rs", "content": "a"}), NO),
        ] {
            assert_eq!(judged(&t, tool, args), (outcome, None), "{gated} {tool}");
        }
        chat::end(&t.app).unwrap();
    }
}

#[test]
fn a_search_through_more_than_anyone_can_look_at_is_asked_for() {
    let t = world(Manual);
    let many = t.app.cwd().join("many");
    for folder in 0..21 {
        let folder = many.join(folder.to_string());
        fs::create_dir_all(&folder).unwrap();
        for name in 0..1000 {
            fs::File::create(folder.join(name.to_string())).unwrap();
        }
    }
    let through = |include: Value| judged(&t, "grep", json!({"path": "many", "pattern": "x", "include": include}));
    assert_eq!(through(json!("")), (ASKS, Some(Reason::Review)));
    assert_eq!(through(json!("*.rs")), (RUNS, None));
    chat::end(&t.app).unwrap();
}
