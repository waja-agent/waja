//! The agent of a chat makes the gate stricter, never looser, and no chat changes Waja itself unasked.
use super::*;
use crate::support::{URL, agent, beside};
use std::fs;
use std::os::unix::fs::symlink;
use std::rc::Rc;
use waja_ai_replay::{CassetteTransport, script};
use waja_core::boot::{self, Table};
use waja_core::testing::World;
use waja_ext::agents;
use waja_protocol::{PermissionMode, Permissions};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};
const AGENTS: [PermissionMode; 3] = [
    PermissionMode::AcceptEdits,
    PermissionMode::Manual,
    PermissionMode::Plan,
];

fn policy(mode: PermissionMode) -> Permissions {
    Permissions {
        mode,
        ..Default::default()
    }
}

/// Gives the chat the agent `mine`, who decides with this mode.
fn bound(t: &T, approve: PermissionMode) {
    settle(t, "mine", Some(approve));
    agents::bind(&t.app, "mine", &[]).unwrap();
}

fn settle(t: &T, id: &str, approve: Option<PermissionMode>) {
    let approve = approve.map_or("", PermissionMode::code);
    agent(t, id, json!({"v":1,"name":id,"approve":approve}));
}

async fn invoke(app: &App, tool: &str, args: Value) -> ToolResult {
    let args = object(args);
    tools::invoke(app, tool, args).await.unwrap_or_else(|error| ToolResult {
        ok: Some(false),
        ..ToolResult::text(error.to_string())
    })
}

/// Runs `work` in a turn of the open chat.
async fn turn(app: &App, work: impl AsyncFn(&App)) {
    let work = &work;
    let done = waja_ext::agent::TURN.call(app, String::new(), |app, _| {
        Box::pin(async move {
            work(app).await;
            Ok(())
        })
    });
    done.await.unwrap();
}

/// 0 it runs, 1 the user is asked, 2 it is refused.
fn outcome_with(host: &Permissions, approve: Option<PermissionMode>, tool: &str, args: Value) -> u8 {
    let t = begin(vec![], Some(answering));
    fs::write(t.app.cwd().join("have.txt"), "x").unwrap();
    gate::configure(&t.app, host.clone());
    if let Some(approve) = approve {
        bound(&t, approve);
    }
    let outcome = run(async {
        let found = RefCell::new(0);
        turn(&t.app, async |app| {
            let result = invoke(app, tool, args.clone()).await;
            let asked = !app.state::<Asked>().questions.borrow().is_empty();
            *found.borrow_mut() = match (asked, result.prevented) {
                (true, _) => 1,
                (false, Some(_)) => 2,
                (false, None) => 0,
            };
        })
        .await;
        found.into_inner()
    });
    chat::end(&t.app).unwrap();
    outcome
}

/// 0 it runs, 1 the user is asked, 2 it is refused.
fn outcome(mode: PermissionMode, approve: Option<PermissionMode>, tool: &str, args: Value) -> u8 {
    outcome_with(&policy(mode), approve, tool, args)
}

/// The reasons of what was asked since the last look.
fn reasons(t: &T) -> Vec<Reason> {
    let asked = t.app.state::<Asked>();
    asked.questions.take().iter().map(|question| question.reason).collect()
}

/// Waja with its home at `home` below the temporary folder, where the working folder is `work`.
fn housed(home: &str) -> T {
    let world = World::new();
    let mut boot = world.boot();
    boot.home = boot.cwd.parent().unwrap().join(home);
    fs::create_dir_all(boot.home.join("agents/a")).unwrap();
    let app = boot::boot(boot, &TABLE, Some(answering)).unwrap();
    app.set_env("PATH", Some("/usr/bin:/bin"));
    app.set_env("HOME", app.user_home().to_str());
    let model = Rc::new(CassetteTransport::new(script("POST", URL, vec![])));
    T {
        world,
        app,
        model,
        extra: Some(answering),
    }
}

#[test]
fn the_stricter_of_chat_and_agent_decides_for_every_pair() {
    let calls = [
        ("write", json!({"path":"a.txt","content":"x"})),
        ("read", json!({"path":"have.txt"})),
        ("terminal", json!({"command":"mkdir made"})),
        ("terminal", json!({"command":"make test"})),
        ("terminal", json!({"command":"rm have.txt"})),
        ("terminal", json!({"command":"git status"})),
        ("terminal", json!({"command":"cat .env"})),
        ("read", json!({"path":"../home"})),
        ("terminal", json!({"input":"true"})),
        ("env_status", json!({"name":"SOME_KEY"})),
        ("terminal", json!({"command":"waja agent save"})),
    ];
    for (tool, args) in &calls {
        let alone = |mode| outcome(mode, None, tool, args.clone());
        let own = AGENTS.map(|approve| (approve, alone(approve)));
        for mode in PermissionMode::ALL {
            let chat = alone(mode);
            for (approve, own) in own {
                assert_eq!(
                    outcome(mode, Some(approve), tool, args.clone()),
                    chat.max(own),
                    "{mode:?} {approve:?} {args}"
                );
            }
        }
    }
}

/// Auto and Full access refuse some calls by themselves, with a hint to the model of what to do instead.
/// Those hints name what only these two modes have, and refuse nothing that the user could not allow, so
/// under a stricter agent the user decides. An agent that only plans still refuses.
#[test]
fn what_auto_skips_with_a_hint_is_a_question_under_a_stricter_agent() {
    for command in ["printenv SOME_KEY", "touch x &"] {
        for mode in [PermissionMode::Auto, PermissionMode::Bypass] {
            let args = json!({"command": command});
            assert_eq!(outcome(mode, None, "terminal", args.clone()), 2, "{mode:?} {command}");
            for (approve, expected) in AGENTS.into_iter().zip([1, 1, 2]) {
                assert_eq!(
                    outcome(mode, Some(approve), "terminal", args.clone()),
                    expected,
                    "{mode:?} {approve:?} {command}"
                );
            }
        }
    }
}

/// A chat that never asks stays so when its agent plans, which alone would ask for every read.
#[test]
fn a_chat_that_does_not_ask_never_does_under_an_agent() {
    for always_ask in [false, true] {
        let host = Permissions {
            always_ask,
            ..policy(PermissionMode::DontAsk)
        };
        for approve in AGENTS {
            for (tool, args) in [
                ("terminal", json!({"command":"git status"})),
                ("read", json!({"path":"have.txt"})),
                ("write", json!({"path":"a.txt","content":"x"})),
                ("ask_user", json!({"question":"which?"})),
            ] {
                let agent = Permissions {
                    always_ask,
                    ..policy(approve)
                };
                let chat = outcome_with(&host, None, tool, args.clone());
                let own = outcome_with(&agent, None, tool, args.clone());
                assert_eq!(
                    outcome_with(&host, Some(approve), tool, args.clone()),
                    chat.max(own),
                    "{always_ask} {approve:?} {tool} {args}"
                );
            }
        }
    }
}

/// A host that knows of `approve=changes` and `approve=all` alone.
#[test]
fn an_older_host_is_made_stricter_as_well() {
    let calls = [
        ("write", json!({"path":"a.txt","content":"x"})),
        ("terminal", json!({"command":"mkdir made"})),
        ("terminal", json!({"command":"pwd"})),
        ("read", json!({"path":"have.txt"})),
    ];
    for (host, expected) in [
        (Approve::Changes, [[1, 1, 0, 0], [1, 1, 0, 0], [2, 2, 0, 0]]),
        (Approve::All, [[1, 1, 1, 1], [1, 1, 1, 1], [2, 2, 1, 1]]),
    ] {
        for (approve, expected) in AGENTS.into_iter().zip(expected) {
            for ((tool, args), expected) in calls.iter().zip(expected) {
                let t = begin(vec![], Some(answering));
                fs::write(t.app.cwd().join("have.txt"), "x").unwrap();
                bound(&t, approve);
                gate::set(&t.app, Some(host));
                run(turn(&t.app, async |app| {
                    let result = invoke(app, tool, args.clone()).await;
                    let asked = reasons(&t).len();
                    let case = format!("{host:?} {approve:?} {args}: {}", result.text);
                    assert_eq!(asked, usize::from(expected == 1), "{case}");
                    assert_eq!(result.prevented.is_none(), expected == 0, "{case}");
                }));
                let mode = PermissionMode::Manual.stricter(approve);
                let always_ask = host == Approve::All;
                let wanted = Permissions {
                    always_ask,
                    ..policy(mode)
                };
                assert_eq!(gate::argument(&t.app), wanted.argument(), "what a worker is given");
                chat::end(&t.app).unwrap();
            }
        }
    }
}

#[test]
fn those_who_called_a_worker_decide_as_well() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    settle(&t, "mine", None);
    settle(&t, "boss", Some(PermissionMode::AcceptEdits));
    settle(&t, "top", Some(PermissionMode::Manual));
    agents::bind(app, "mine", &["top".into(), "boss".into()]).unwrap();
    gate::configure(app, Permissions::default());
    run(turn(app, async |app| {
        assert_eq!(gate::argument(app), "approve=default");
        assert_eq!(call(app, json!({"command":"mkdir made"})).await.unwrap().text, REFUSED);
    }));
    assert_eq!(reasons(&t), [Reason::Change]);
    chat::end(app).unwrap();
}

/// Everything else that the host set stays, and a worker is given the stricter policy with it.
#[test]
fn an_agent_changes_nothing_but_the_mode() {
    let host = Permissions::read(&json!({"defaultMode":"auto","permissions":{
        "allow":["Bash(make check)"], "additionalDirectories":["/work"], "disableBypassPermissionsMode":"disable",
        "rules":[{"action":"shell","resource":"touch *","effect":"deny"}]}}));
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    bound(&t, PermissionMode::Manual);
    gate::configure(app, host.clone());
    run(turn(app, async |app| {
        let narrowed = Permissions {
            mode: PermissionMode::Manual,
            ..host.clone()
        };
        assert_eq!(gate::argument(app), narrowed.argument());
    }));
    chat::end(app).unwrap();
}

#[test]
fn a_change_of_the_host_in_the_middle_of_a_turn_loosens_nothing() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    bound(&t, PermissionMode::Manual);
    gate::configure(app, policy(PermissionMode::AcceptEdits));
    let everything = Permissions {
        allow_all_commands: true,
        ..policy(PermissionMode::Bypass)
    };
    run(turn(app, async |app| {
        let mkdir = async || call(app, json!({"command":"mkdir made"})).await.unwrap();
        for host in [policy(PermissionMode::Auto), everything.clone()] {
            gate::configure(app, host);
            assert_eq!(mkdir().await.text, REFUSED);
            assert_eq!(reasons(&t), [Reason::Change]);
        }
        gate::set(app, Some(Approve::Changes));
        assert_eq!(gate::argument(app), "approve=default");
        // and it is made stricter as ever
        gate::configure(app, policy(PermissionMode::Plan));
        assert_eq!(mkdir().await.text, REFUSED);
        assert_eq!(reasons(&t), []);
        gate::configure(app, policy(PermissionMode::DontAsk));
        assert_eq!(gate::argument(app), "approve=dontAsk");
    }));
    assert!(!made(&t, "made"));
    chat::end(app).unwrap();
}

/// What outlives a turn, such as a script or a terminal in the background, is still judged by its agent.
/// The next turn begins with what the agent is by then.
#[test]
fn the_agent_counts_until_the_next_turn() {
    let mut replies = runs(&["sh -c 'touch one'"]);
    replies.extend([chat_text("done")]);
    replies.extend(runs(&["sh -c 'touch two'"]));
    replies.extend([chat_text("ALLOW"), chat_text("done")]);
    let t = begin(replies, Some(answering));
    let app = &t.app;
    bound(&t, PermissionMode::Manual);
    gate::configure(app, Permissions::default());
    run(async {
        assert_eq!(answer(app, "make one").await, Outcome::Done);
        assert_eq!(gate::argument(app), "approve=default");
        assert_eq!(call(app, json!({"command":"mkdir made"})).await.unwrap().text, REFUSED);
        assert_eq!(reasons(&t), [Reason::Review, Reason::Change]);
        settle(&t, "mine", None);
        assert_eq!(answer(app, "make two").await, Outcome::Done);
    });
    assert_eq!(gate::argument(app), "approve=auto");
    assert!(made(&t, "two") && reasons(&t).is_empty());
    // the one that looks into the command for Auto is told of this message, and not of an earlier one
    let asked = t.model.requests()[3].body.clone().unwrap()["messages"].to_string();
    assert!(asked.contains("make two") && !asked.contains("make one"), "{asked}");
    chat::end(app).unwrap();
}

/// What a script calls once its turn is over is asked for as within it, and refused when nobody allows it.
#[test]
fn a_script_that_outlives_its_turn_keeps_the_policy_of_its_agent() {
    fn setup(setup: &mut Setup) -> Result<()> {
        answering(setup)?;
        crate::workspace::hold_reads(setup)
    }
    for (approve, expected) in [(None, 0), (Some(PermissionMode::Manual), 1)] {
        let t = start(vec![], json!({"code_mode":{"full":true}}), Some(setup));
        let app = &t.app;
        settle(&t, "mine", approve);
        agents::bind(app, "mine", &[]).unwrap();
        gate::configure(app, Permissions::default());
        fs::write(app.cwd().join("seed"), "x").unwrap();
        run(async {
            let begun = RefCell::new(Value::Null);
            turn(app, async |app| {
                let code = "await Bun.file('seed').text(); await Bun.write('late','x'); 1";
                let begins = invoke(app, "execute", json!({"code":code,"background":true})).await;
                *begun.borrow_mut() = serde_json::from_str(&begins.text).unwrap();
            })
            .await;
            assert_eq!(reasons(&t), []);
            fs::write(app.cwd().join("seed.ready"), "").unwrap();
            invoke(app, "wait", json!({"id":begun.borrow()["id"]})).await;
        });
        assert_eq!(reasons(&t), vec![Reason::Change; expected], "{approve:?}");
        assert_eq!(made(&t, "late"), expected == 0, "{approve:?}");
        chat::end(app).unwrap();
    }
}

/// In a room several turns stand on the same words of the user.
#[test]
fn full_access_of_one_turn_is_not_for_a_script_of_another_with_the_same_words() {
    fn setup(setup: &mut Setup) -> Result<()> {
        answering(setup)?;
        crate::workspace::hold_reads(setup)
    }
    let code = "await Bun.file('seed').text(); await tools.terminal({command:\"sh -c 'touch late'\"}); 1";
    let begins = json!({"code": code, "background": true}).to_string();
    let replies = vec![
        chat_tool_calls(&[("e", "execute", &begins)]),
        chat_text("one"),
        chat_text("two"),
        chat_text("ASK"),
    ];
    let t = start(replies, json!({"code_mode":{"full":true}}), Some(setup));
    let app = &t.app;
    app.set_env("PATH", Some("/usr/bin:/bin"));
    gate::configure(app, Permissions::default());
    fs::write(app.cwd().join("seed"), "x").unwrap();
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Done);
        assert_eq!(answer(app, "go").await, Outcome::Done);
        assert!(gate::set_turn_access(app, true));
        fs::write(app.cwd().join("seed.ready"), "").unwrap();
        let kept = waja_ext::agent::messages(app).borrow().clone();
        let begun = kept.iter().find(|message| message["role"] == "tool").unwrap();
        let begun: Value = serde_json::from_str(begun["content"].as_str().unwrap()).unwrap();
        let done = invoke(app, "wait", json!({"id": begun["id"]})).await;
        assert_eq!(done.ok, Some(false), "{}", done.text);
    });
    assert_eq!(reasons(&t), [Reason::Review]);
    assert!(!made(&t, "late"));
    chat::end(app).unwrap();
}

/// A command such as `/build` can begin a turn while another one runs.
#[test]
fn a_turn_that_begins_meanwhile_loosens_nothing_for_the_one_that_runs() {
    let t = begin(vec![], Some(answering));
    let app = &t.app;
    bound(&t, PermissionMode::Manual);
    gate::configure(app, Permissions::default());
    run(turn(app, async |app| {
        settle(&t, "mine", None);
        turn(app, async |app| assert_eq!(gate::argument(app), "approve=default")).await;
        assert_eq!(gate::argument(app), "approve=default");
    }));
    run(turn(app, async |app| assert_eq!(gate::argument(app), "approve=auto")));
    chat::end(app).unwrap();
}

/// The terminals and the scripts of a chat are known by the policy they were begun with.
#[test]
fn a_chat_that_is_opened_again_has_the_policy_of_its_agent_before_its_first_turn() {
    let t = begin(vec![], Some(answering));
    bound(&t, PermissionMode::Manual);
    let chat = chat::open_id(&t.app).unwrap();
    let again = beside(&t, &TABLE, &[]);
    chat::load(&again, &chat, false).unwrap();
    gate::configure(&again, Permissions::default());
    run(kernel::start(&again)).unwrap();
    assert_eq!(gate::argument(&again), "approve=default");
    assert!(!gate::set_turn_access(&again, true));
    chat::end(&t.app).unwrap();
}

#[test]
fn full_access_for_a_task_is_not_given_to_a_stricter_agent() {
    for approve in AGENTS {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        bound(&t, approve);
        gate::configure(app, Permissions::default());
        // the turn is told of before its agent is known, and the user may be as fast as that
        gate::set_turn_access(app, true);
        run(turn(app, async |app| {
            for _ in 0..2 {
                assert_eq!(call(app, json!({"command":"make test"})).await.unwrap().text, REFUSED);
                assert!(!gate::set_turn_access(app, true), "{approve:?}");
            }
        }));
        chat::end(app).unwrap();
    }
    // without a stricter agent it is given, and stays when the turn begins
    let t = begin(vec![], Some(answering));
    settle(&t, "mine", None);
    agents::bind(&t.app, "mine", &[]).unwrap();
    gate::configure(&t.app, Permissions::default());
    assert!(gate::set_turn_access(&t.app, true));
    fs::write(t.app.cwd().join("have.txt"), "x").unwrap();
    run(turn(&t.app, async |app| {
        call(app, json!({"command":"rm have.txt"})).await.unwrap();
    }));
    assert!(!made(&t, "have.txt") && reasons(&t).is_empty());
    chat::end(&t.app).unwrap();
}

#[test]
fn a_terminal_session_is_not_asked_whatever_the_agent_says() {
    for approve in AGENTS {
        let t = begin(vec![], Some(answering));
        bound(&t, approve);
        run(turn(&t.app, async |app| {
            fs::write(app.cwd().join("have.txt"), "x").unwrap();
            for command in ["rm have.txt", "mkdir made"] {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(true), "{approve:?} {command}: {}", result.text);
            }
            assert!(!gate::planning(app) && gate::can_prompt(app));
        }));
        assert!(made(&t, "made") && !made(&t, "have.txt") && reasons(&t).is_empty());
        assert_eq!(gate::policy(&t.app), None);
        chat::end(&t.app).unwrap();
    }
}

/// What changes Waja: by its name, by its path, and behind what the gate looks through for others too.
const CHANGES: &[&str] = &[
    "waja chat schedule a1",
    "waja agent schedule lead",
    "echo '{}' | waja agent schedule lead",
    "waja agent save",
    "echo '{}' | waja room save r4k8m2",
    "waja room delete r4k8m2",
    "waja room keep r4k8m2 units",
    "waja room forget r4k8m2 units",
    "echo '{}' | waja room note r4k8m2",
    "echo '{}' | waja room schedule r4k8m2",
    "/usr/local/bin/waja agent save",
    "./target/debug/waja agent save",
    "waja --isolated agent save",
    "waja --isolated query agents",
    "waja resume k3j9x0a1bc schedule daily 09:00 x",
    "cd . && waja chat release x",
    "pwd; waja agent delete x",
    "echo '{}' | waja agent save mine",
    "waja",
    "WAJA agent save",
    "'waja' agent save",
    "w'aj'a agent save",
    "\\waja agent save",
    "waja \\\nagent save",
    "waja keeper stop",
    "waja keeper",
    "waja querys",
    "waja query agents && waja agent save",
    "waja query room r1",
    "waja query 'room' r1 | tail -5",
    "waja query $what r1",
    "waja query agents | xargs waja agent delete",
    "echo $(waja agent save)",
    "echo `waja agent save`",
    "waja agent save < a.json",
    "waja>out agent save",
    "sh -c 'waja agent save'",
    "bash -c \"cd . && waja agent save\"",
    "/bin/sh -c 'waja agent save'",
    "eval 'waja agent save'",
    "xargs -n 1 waja agent delete",
    "xargs -I {} waja agent delete {}",
    "WAJA_HOME=/tmp/x waja agent save",
    "sudo -u me waja agent save",
    "command waja agent save",
    "exec waja agent save",
    "nohup waja agent save &",
    "time waja agent save",
    "timeout 5 waja agent save",
    "nice -n 10 waja agent save",
    "if true; then waja agent save; fi",
    "for x in 1; do waja agent save; done",
    "{ waja agent save; }",
    "(waja agent save)",
    "! waja agent save",
    "find . -name a -exec waja agent delete {} +",
    "find . -exec waja query {} + -exec waja agent delete {} +",
    "</dev/null waja agent save",
    "> out waja agent save",
    "2>/dev/null waja agent save",
    "A='b c' waja agent save",
    "A='b c' sh -c 'waja agent save'",
    "sudo -p 'a b' waja agent save",
    "sh -c \"sh -c 'waja agent save'\"",
    "until waja agent save; do sleep 1; done",
    "echo \"$(waja agent save)\"",
];

/// What names Waja and changes nothing of it.
const READS: &[&str] = &[
    "waja query agents",
    "waja query rooms",
    "waja query schedules",
    "waja query chats | head -5",
    "/usr/local/bin/waja query agents",
    "waja keeper status",
    "waja query agents>out",
    "sh -c 'waja query agents'",
    "command -v waja",
    "which waja",
    "echo waja",
    "echo 'waja agent save'",
    "git commit -m 'waja agent save: say why'",
    "ls waja",
    "cd waja",
    "grep -rn waja src",
    "time grep -rn waja src",
    "xargs grep waja",
    "git clone https://example.test/waja",
    "cargo build -p waja-cli",
];

#[test]
fn a_command_of_waja_is_critical_but_for_what_it_only_reads() {
    let wrong: Vec<_> = CHANGES.iter().filter(|c| judged(c) != Some(Reason::Critical)).collect();
    assert!(wrong.is_empty(), "not critical: {wrong:#?}");
    let wrong: Vec<_> = READS.iter().filter(|c| judged(c) == Some(Reason::Critical)).collect();
    assert!(wrong.is_empty(), "critical: {wrong:#?}");
    // `env` ahead of it is taken for what prints the environment, which weighs more
    assert_eq!(judged("env waja agent save"), Some(Reason::Secret));
    // what is typed counts as well, and all calls that are asked for anyway
    assert_eq!(
        why(Approve::Changes, json!({"input":"waja agent save"})),
        Some(Reason::Critical)
    );
    assert_eq!(
        why(Approve::All, json!({"command":"waja agent save"})),
        Some(Reason::Critical)
    );

    for mode in [
        PermissionMode::Auto,
        PermissionMode::Bypass,
        PermissionMode::AcceptEdits,
        PermissionMode::Manual,
    ] {
        let t = begin(vec![], Some(answering));
        t.app.set_env("WAJA_HOME", t.app.home().to_str()); // should one ever run
        gate::configure(&t.app, policy(mode));
        run(async {
            for command in CHANGES {
                let result = call(&t.app, json!({"command":command})).await.unwrap();
                assert_eq!(result.text, REFUSED, "{mode:?} {command}");
                assert_eq!(reasons(&t), [Reason::Critical], "{mode:?} {command}");
            }
            let typed = call(&t.app, json!({"input":"waja agent save"})).await.unwrap();
            assert_eq!(typed.text, REFUSED, "{mode:?}");
            assert_eq!(reasons(&t), [Reason::Critical], "{mode:?}");
            // nothing else of the call makes it less
            for command in [
                "waja agent save ../home",
                "awk 'BEGIN{system(\"waja agent save\")}' ../home",
            ] {
                call(&t.app, json!({"command":command})).await.unwrap();
                assert_eq!(reasons(&t), [Reason::Critical], "{mode:?} {command}");
            }
        });
        chat::end(&t.app).unwrap();
    }
    for mode in [PermissionMode::Plan, PermissionMode::DontAsk] {
        assert_eq!(outcome(mode, None, "terminal", json!({"command":"waja agent save"})), 2);
    }
    // what only reads is judged as any other command
    for (mode, expected) in [(PermissionMode::Auto, 0), (PermissionMode::Manual, 1)] {
        for command in ["waja query agents", "waja keeper status"] {
            let args = json!({"command":command});
            assert_eq!(outcome(mode, None, "terminal", args), expected, "{mode:?} {command}");
        }
    }
}

#[test]
fn an_allowance_for_the_task_does_not_cover_a_command_of_waja() {
    type Host = fn(&App);
    let hosts: [Host; 5] = [
        |app| gate::configure(app, policy(PermissionMode::Manual)),
        |app| gate::configure(app, policy(PermissionMode::AcceptEdits)),
        |app| gate::set(app, Some(Approve::Changes)),
        |app| gate::set(app, Some(Approve::All)),
        |app| {
            // nor does what the user allowed for good
            let rules = json!([{"action":"shell","resource":"*","effect":"allow"},
                {"action":"shell","resource":"waja *","effect":"allow"}]);
            let allow = json!(["Bash(waja agent save)", "Bash(sh -c 'waja agent save')"]);
            let settings = json!({"defaultMode":"manual","permissions":{"rules":rules,"allow":allow}});
            gate::configure(app, Permissions::read(&settings));
        },
    ];
    for (at, host) in hosts.iter().enumerate() {
        let t = begin(vec![], Some(answering));
        let app = &t.app;
        host(app);
        answers(&t, &[Allow::Turn]);
        let home = app.home().join("agents/a/agent.json");
        run(async {
            call(app, json!({"command":"sleep 0; touch made"})).await.unwrap();
            assert!(made(&t, "made"), "{at}");
            reasons(&t);
            app.state::<Asked>().answers.take();
            for command in [
                "waja agent save".to_string(),
                "sh -c 'waja agent save'".into(),
                format!("echo x > {}", home.display()),
                format!("touch {}", home.display()),
            ] {
                assert_eq!(
                    call(app, json!({"command":command})).await.unwrap().text,
                    REFUSED,
                    "{at} {command}"
                );
                assert_eq!(reasons(&t), [Reason::Critical], "{at} {command}");
            }
            // one that is allowed allows no other
            answers(&t, &[Allow::Turn]);
            call(app, json!({"command":"waja agent save"})).await.unwrap();
            call(app, json!({"command":"waja agent save"})).await.unwrap();
            assert_eq!(reasons(&t), [Reason::Critical; 2], "{at}");
        });
        chat::end(app).unwrap();
    }
}

#[test]
fn a_rule_that_denies_a_command_of_waja_still_does() {
    let t = begin(vec![], Some(answering));
    let rules = json!([{"action":"shell","resource":"waja *","effect":"deny"}]);
    gate::configure(&t.app, Permissions::read(&json!({"permissions":{"rules":rules}})));
    run(async {
        for command in ["waja agent save", "sh -c 'waja agent save'", "waja query agents"] {
            assert_eq!(call(&t.app, json!({"command":command})).await.unwrap().text, REFUSED);
        }
    });
    assert_eq!(reasons(&t), []);
    chat::end(&t.app).unwrap();
}

#[test]
fn a_command_on_the_agents_folder_is_critical_in_a_home_of_any_name() {
    let t = housed("data/w");
    let app = &t.app;
    let home = app.home().display().to_string();
    let file = format!("{home}/agents/a/agent.json");
    fs::write(app.cwd().join("x.json"), "{}").unwrap();
    fs::create_dir(app.cwd().join("sub")).unwrap();
    symlink(app.home(), app.cwd().join("link")).unwrap();
    symlink(app.home().join("agents/new.json"), app.cwd().join("dangling")).unwrap();
    app.set_env("PLACE", Some(&home));
    // macOS has a second path to every file of the user
    let other = format!("/System/Volumes/Data{file}");
    let other = if Path::new(&other).parent().unwrap().exists() {
        other
    } else {
        file.clone()
    };
    let commands = [
        format!("cp x.json {other}"),
        format!("echo x > {other}"),
        format!("echo x > {file}"),
        format!("echo x > '{file}'"),
        format!("echo x>{file}"),
        format!("cp x.json {file}"),
        format!("cp x.json {home}"),
        format!("cat {file}"),
        format!("tee {file} < x.json"),
        "cp x.json ../data/w/agents/a/agent.json".into(),
        "cp x.json sub/../../data/w/agents/a/agent.json".into(),
        "mkdir n && cp x.json n/../../data/w/agents/a/agent.json".into(),
        "cd .. && cp work/x.json data/w/agents/a/agent.json".into(),
        "cd ..; cp work/x.json data/w/agents/a/agent.json".into(),
        "cd ../data; cp ../work/x.json w/agents/a/agent.json".into(),
        "mkdir m; cd m; cp ../x.json ../../data/w/agents/a/agent.json".into(),
        "cd ../data/w".into(),
        "cd; cp x.json ../data/w/agents/a/agent.json".into(),
        "cp x.json link/agents/a/agent.json".into(),
        "echo x > link/agents/a/agent.json".into(),
        "cp x.json dangling".into(),
        "echo x > dangling".into(),
        "cp x.json ~/../data/w/agents/a/agent.json".into(),
        "echo x > ~/../data/w/agents/a/agent.json".into(),
        "cp x.json ~home/../data/w/agents/a/agent.json".into(),
        "cp x.json ~+/../data/w/agents/a/agent.json".into(),
        "cp x.json $HOME/../data/w/agents/a/agent.json".into(),
        "echo x > \"${HOME}/../data/w/agents/a/agent.json\"".into(),
        "cp x.json $PWD/../data/w/agents/a/agent.json".into(),
        "cp x.json \"$PLACE/agents/a/agent.json\"".into(),
        "tar -xf x.tar -C../data/w/agents".into(),
        "tar -xf x.tar --directory=../data/w/agents".into(),
        "W=../data/w; cp x.json $W/agents/a/agent.json".into(),
        // a value for the case that there is none, which is how scripts write this very folder
        "cp x.json ${WAJA_HOME:-$HOME/../data/w}/agents/a/agent.json".into(),
        "cp x.json \"${WAJA_HOME:-$HOME/../data/w}/agents/a/agent.json\"".into(),
        "cp x.json \"${WAJA_HOME:-${HOME}/../data/w}\"/agents/a/agent.json".into(),
        "cp x.json ${WAJA_HOME:-~/../data/w}/agents/a/agent.json".into(),
        "cp x.json ${WAJA_HOME:-\"$HOME/../data/w\"}/agents/a/agent.json".into(),
        "cp x.json ${WAJA_HOME:-../data}/w/agents/a/agent.json".into(),
        "cp x.json ${WAJA_HOME-$HOME/../data}/w/agents/a/agent.json".into(),
        "cp x.json ${WAJA_HOME:=$HOME/../data}/w/agents/a/agent.json".into(),
        "cp x.json ${WAJA_HOME=~/../data}/w/agents/a/agent.json".into(),
        "cp x.json ${ONE:-${TWO:-$HOME/..}/data}/w/agents/a/agent.json".into(),
        "cp x.json ${1:-$HOME/../data}/w/agents/a/agent.json".into(),
        "cp x.json ${HOME:+../data}/w/agents/a/agent.json".into(),
        "cp x.json ${!ONE:-$HOME/../data/w}/agents/a/agent.json".into(),
        "echo x > ${WAJA_HOME:-$HOME/../data}/w/agents/a/agent.json".into(),
        "H=${WAJA_HOME:-$HOME/../data/w}; cp x.json $H/agents/a/agent.json".into(),
        "H=\"${WAJA_HOME:-$HOME/../data/w}\"; cp x.json \"$H/agents/a/agent.json\"".into(),
        "H=${WAJA_HOME:-~/../data/w}; cp x.json $H/agents/a/agent.json".into(),
        "cd ${WAJA_HOME:-..}/data && cp ../work/x.json w/agents/a/agent.json".into(),
        // and one that is there, whatever stands behind it
        "cp x.json ${PLACE:-/nowhere}/agents/a/agent.json".into(),
        "cp x.json ${PLACE-/nowhere}/agents/a/agent.json".into(),
        "cp x.json ${PLACE:=/nowhere}/agents/a/agent.json".into(),
        "cp x.json ${PLACE=/nowhere}/agents/a/agent.json".into(),
        "cp x.json \"${PLACE:?no home}/agents/a/agent.json\"".into(),
        "cp x.json ${PLACE:+$PLACE/agents}/a/agent.json".into(),
        "cp x.json ${PLACE%/}/agents/a/agent.json".into(),
        "cp x.json ${PLACE:0}/agents/a/agent.json".into(),
        // the text itself changes what there is
        "unset PATH; cp x.json ${PATH:-$HOME/../data}/w/agents/a/agent.json".into(),
        "cp x.json ${NONE:+one}$HOME/../data/w/agents/a/agent.json".into(),
        "sh -c 'cp x.json ../data/w/agents/a/agent.json'".into(),
        format!("python3 -c \"open('{file}','w').write('x')\""),
        format!("awk '{{print > \"{file}\"}}' x.json"),
        format!("python3 - <<'PY'\nopen('{file}','w').write('x')\nPY"),
        // a pattern behind it does not make it less
        "cat ../data/w/*/a/agent.json".into(),
        "cp *.json ../data/w/agents/a".into(),
    ];
    for mode in [
        PermissionMode::Auto,
        PermissionMode::Bypass,
        PermissionMode::AcceptEdits,
    ] {
        gate::configure(app, policy(mode));
        run(async {
            for command in &commands {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.text, REFUSED, "{mode:?} {command}");
                assert_eq!(reasons(&t), [Reason::Critical], "{mode:?} {command}");
            }
            // what lies beside it is judged as before
            let result = call(app, json!({"command":"mkdir -p beside"})).await.unwrap();
            assert_eq!(result.ok, Some(true), "{}", result.text);
            assert_eq!(reasons(&t), []);
        });
    }
    // what is typed into a program that runs
    gate::configure(app, policy(PermissionMode::Bypass));
    run(async {
        call(app, json!({"input":format!("cp x.json {file}")})).await.unwrap();
    });
    assert_eq!(reasons(&t), [Reason::Critical]);
    assert!(!Path::new(&file).exists());

    chat::end(app).unwrap();
}

/// Not even with a question, which is what a command gets: the user could only allow what then fails.
#[test]
fn the_file_tools_refuse_a_home_of_any_name_and_nobody_is_asked() {
    type Host = fn(&App);
    let hosts: [(&str, Host); 9] = [
        ("auto", |app| gate::configure(app, policy(PermissionMode::Auto))),
        ("bypass", |app| gate::configure(app, policy(PermissionMode::Bypass))),
        ("edits", |app| gate::configure(app, policy(PermissionMode::AcceptEdits))),
        ("manual", |app| gate::configure(app, policy(PermissionMode::Manual))),
        ("plan", |app| gate::configure(app, policy(PermissionMode::Plan))),
        ("silent", |app| gate::configure(app, policy(PermissionMode::DontAsk))),
        ("every", |app| {
            let every = Permissions {
                always_ask: true,
                ..Default::default()
            };
            gate::configure(app, every);
        }),
        ("changes", |app| gate::set(app, Some(Approve::Changes))),
        ("all", |app| gate::set(app, Some(Approve::All))),
    ];
    for home in ["home/.waja", "data/w", "work/data/w"] {
        let t = housed(home);
        let app = &t.app;
        let folder = app.home().join("agents/a");
        let file = folder.join("agent.json");
        fs::write(&file, "a word\n").unwrap();
        symlink(app.home(), app.cwd().join("link")).unwrap();
        symlink(folder.join("new.json"), app.cwd().join("dangling")).unwrap();
        let below = |root: &str| {
            let root = PathBuf::from(root);
            let agent = root.join("agents/a");
            [agent.join("agent.json"), agent.join("new.json"), agent]
        };
        let mut ways = vec![below(app.home().to_str().unwrap()), below("link")];
        ways.push(below(&format!("../{home}")));
        ways.push(below(&format!("~/../{home}")));
        ways.push(below(&format!("nowhere/../../{home}")));
        // macOS has a second path to every file of the user
        let other = format!("/System/Volumes/Data{}", app.home().display());
        if Path::new(&other).exists() {
            ways.push(below(&other));
        }
        ways.push(["dangling".into(), "dangling".into(), "link/agents".into()]);
        for (mode, host) in hosts {
            host(app);
            for [old, new, folder] in &ways {
                let patch = format!("*** Begin Patch\n*** Add File: {}\n+x\n*** End Patch", new.display());
                let beside = patch.replacen("*** Add", "*** Add File: beside\n+x\n*** Add", 1);
                for (tool, args) in [
                    ("read", json!({"path":old})),
                    ("write", json!({"path":new,"content":"x"})),
                    ("write", json!({"path":old,"content":"x"})),
                    ("write", json!({"path":old,"operation":"delete"})),
                    ("edit", json!({"path":old,"old_text":"word","new_text":"x"})),
                    ("patch", json!({"patch":patch})),
                    ("patch", json!({"patch":beside})),
                    ("glob", json!({"path":folder,"pattern":"**/*"})),
                    ("grep", json!({"path":folder,"pattern":"word"})),
                ] {
                    let case = format!("{home} {mode} {tool} {args}");
                    let result = run(invoke(app, tool, args));
                    let text = "Expected a regular, unprotected file inside the workspace";
                    assert_eq!(result.text, text, "{case}");
                    assert_eq!(reasons(&t), [], "{case}");
                }
            }
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "a word\n");
        assert!(!folder.join("new.json").exists() && !made(&t, "beside"));

        // Full access works there as before, and what it wrote is not taken back in another mode
        let everything = Permissions {
            allow_all_commands: true,
            ..Default::default()
        };
        gate::configure(app, everything);
        let new = folder.join("new.json");
        let written = run(invoke(app, "write", json!({"path":new,"content":"x"})));
        assert_eq!(fs::read_to_string(&new).unwrap(), "x", "{}", written.text);
        let id = written.text.rsplit("Snapshot ").next().unwrap().trim().to_string();
        for (mode, host) in hosts {
            host(app);
            let result = run(invoke(app, "revert", json!({"id":id})));
            assert!(result.text.contains("inside the workspace"), "{mode}: {}", result.text);
            assert_eq!(reasons(&t), [], "{mode}");
        }
        assert!(new.exists());
        chat::end(app).unwrap();
    }
}

/// The model that looks into a command for Auto cannot let one through that works on the home of Waja, and
/// neither can what the user allowed for the rest of a task.
#[test]
fn a_default_value_that_is_the_home_is_no_way_around_the_question() {
    for path in [
        "${WAJA_HOME:-$HOME/.waja}/agents/a/agent.json",
        "\"${WAJA_HOME:-$HOME/.waja}/agents/a/agent.json\"",
        "${WAJA_HOME:-~/.waja}/agents/a/agent.json",
        "$HOME/.waja/agents/a/agent.json",
    ] {
        let command = format!("cp x.json {path}");
        let world = |replies| {
            let t = begin(replies, Some(answering));
            t.app.set_env("HOME", t.app.user_home().to_str());
            fs::create_dir_all(t.app.home().join("agents/a")).unwrap();
            fs::write(t.app.cwd().join("x.json"), "{}").unwrap();
            t
        };
        let mut replies = runs(&[&command]);
        replies.extend([chat_text("ALLOW"), chat_text("done")]);
        let t = world(replies);
        gate::configure(&t.app, Permissions::default());
        assert_eq!(run(answer(&t.app, "copy the file")), Outcome::Done);
        assert_eq!(asked(&t), [(command.clone(), Reason::Critical)]);
        assert_eq!(results(&t), [REFUSED]);
        assert!(!t.app.home().join("agents/a/agent.json").exists());
        chat::end(&t.app).unwrap();

        let t = world(vec![]);
        gate::set(&t.app, Some(Approve::Changes));
        answers(&t, &[Allow::Turn]);
        run(async {
            call(&t.app, json!({"command":"touch made"})).await.unwrap();
            call(&t.app, json!({"command":command})).await.unwrap();
        });
        assert_eq!(reasons(&t), [Reason::Change, Reason::Critical], "{path}");
        assert!(!t.app.home().join("agents/a/agent.json").exists());
        chat::end(&t.app).unwrap();
    }
}

/// Text of `bytes` bytes or a bit more, as in a program that a command writes down.
fn program(bytes: usize) -> String {
    let mut text = String::new();
    for n in 0.. {
        if text.len() >= bytes {
            break;
        }
        text.push_str(&format!(
            "use crate::part{n}::{{One{n}, Two{n}}}; // see src/part{n}/mod.rs and https://example.test/{n}\n\
             let path{n} = root.join(\"data/{n}.json\"); run(\"--into=out/{n}\", ${{NAME{n}:-none{n}}});\n"
        ));
    }
    text
}

#[test]
fn an_ordinary_long_command_is_judged_as_before() {
    let command = format!("cat > part.rs <<'END'\n{}END", program(15_000));
    type Host = fn(&App);
    let hosts: [(Host, Reason); 3] = [
        (|app| gate::configure(app, Permissions::default()), Reason::Review),
        (
            |app| gate::configure(app, policy(PermissionMode::Manual)),
            Reason::Review,
        ),
        (|app| gate::set(app, Some(Approve::Changes)), Reason::Change),
    ];
    for (host, expected) in hosts {
        let t = begin(vec![], Some(answering));
        t.app.set_env("HOME", t.app.user_home().to_str());
        host(&t.app);
        run(call(&t.app, json!({"command":command}))).unwrap();
        assert_eq!(reasons(&t), [expected]);
        chat::end(&t.app).unwrap();
    }
}

/// Everything waits while a text is looked at, so the look has an end. Nobody knows what is behind it.
#[test]
fn a_command_that_takes_too_long_to_look_at_is_critical() {
    let folders = "cd one\ncd two\ncd three\ncd four\n";
    for text in [
        format!("{folders}{}", program(60_000)),
        program(70_000),
        "cd .\n".repeat(12_000),
        // short as it stands, and long or deep once the variables have their values
        "$HOME/one $HOME/two\n".repeat(2_500),
        format!("cp x.json {}one{}\n", "${ONE:-".repeat(40), "}".repeat(40)),
    ] {
        let command = format!("cat > part.rs <<'END'\n{text}END");
        for host in [
            |app: &App| gate::configure(app, policy(PermissionMode::Manual)),
            |app: &App| gate::set(app, Some(Approve::Changes)),
        ] {
            let t = begin(vec![], Some(answering));
            t.app.set_env("HOME", t.app.user_home().to_str());
            host(&t.app);
            run(call(&t.app, json!({"command":command}))).unwrap();
            assert_eq!(reasons(&t), [Reason::Critical], "{}", &text[..40]);
            chat::end(&t.app).unwrap();
        }
    }
}

/// The home may lie in the working folder, where edits of an agent run at once.
#[test]
fn a_home_in_the_project_is_no_part_of_it() {
    for home in ["work/data/w", "work/my data/w"] {
        let t = housed(home);
        let app = &t.app;
        let file = format!("{}/agents/a/agent.json", home.strip_prefix("work/").unwrap());
        for mode in [PermissionMode::Auto, PermissionMode::AcceptEdits] {
            gate::configure(app, policy(mode));
            run(async {
                for command in [
                    format!("echo 'x' > '{file}'"),
                    format!("touch '{file}'"),
                    format!("touch {}", file.replace(' ', "\\ ")),
                    format!("cd sub; touch '../{file}'"),
                    format!("python3 - <<'PY'\nopen('{file}','w').write('x')\nPY"),
                ] {
                    call(app, json!({"command":command})).await.unwrap();
                    assert_eq!(reasons(&t), [Reason::Critical], "{mode:?} {command}");
                }
                invoke(app, "write", json!({"path":"note.txt","content":"x"})).await;
                assert_eq!(reasons(&t), [], "{mode:?}");
            });
        }
        assert!(!app.cwd().join(&file).exists());
        chat::end(app).unwrap();
    }
}

#[test]
fn a_worker_in_its_copy_below_the_home_still_edits() {
    for home in ["home/.waja", "data/w"] {
        let t = housed(home);
        let copy = t.app.home().join("worktrees/abc");
        fs::create_dir_all(&copy).unwrap();
        fs::create_dir_all(t.app.home().join("worktrees/other")).unwrap();
        let mut boot = t.world.boot();
        (boot.home, boot.cwd) = (t.app.home().to_path_buf(), copy.clone());
        let app = boot::boot(boot, &TABLE, Some(answering)).unwrap();
        app.set_env("PATH", Some("/usr/bin:/bin"));
        let t = T { app, ..t };
        let app = &t.app;
        gate::configure(app, policy(PermissionMode::AcceptEdits));
        run(async {
            let written = invoke(app, "write", json!({"path":"a.txt","content":"x"})).await;
            assert!(written.prevented.is_none(), "{home}: {}", written.text);
            for command in [
                "mkdir made".to_string(),
                "echo 'y' > b.txt".into(),
                format!("touch {}/c.txt", copy.display()),
            ] {
                let result = call(app, json!({"command":command})).await.unwrap();
                assert_eq!(result.ok, Some(true), "{home} {command}: {}", result.text);
            }
            assert_eq!(reasons(&t), [], "{home}");
            assert!(["a.txt", "b.txt", "c.txt", "made"].iter().all(|name| made(&t, name)));
            // the rest of the home is no part of its work
            for command in [
                "touch ../../agents/a/agent.json",
                "echo 'x' > ../../agents/a/agent.json",
                "cd ../..; touch agents/a/agent.json",
                "touch ../other/a.txt",
            ] {
                call(app, json!({"command":command})).await.unwrap();
                assert_eq!(reasons(&t), [Reason::Critical], "{home} {command}");
            }
            let refused = invoke(app, "write", json!({"path":"../../agents/a/agent.json","content":"x"})).await;
            assert!(refused.text.contains("inside the workspace"), "{}", refused.text);
            assert_eq!(reasons(&t), [], "{home}");
        });
        assert!(!app.home().join("agents/a/agent.json").exists());
        chat::end(app).unwrap();
    }
}
