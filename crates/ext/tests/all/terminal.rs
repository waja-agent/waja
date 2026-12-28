//! The terminal tool in real shells, and background sessions that tell the agent when they end.
//! The tests run real time: waits are shortened with `terminal::set_times`, and every test ends
//! its shells.

use std::cell::Cell;
use std::process::{Command, Stdio};
use std::time::Duration;

use regex_lite::Regex;
use serde_json::{Value, json};
use tokio::time::Instant;
use waja_ai_replay::{Reply, chat_text, chat_tool_calls, status};
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_ext::terminal::{self, GRACE, HEAD, SHOWN};
use waja_ext::tools::{self, INTERRUPTED};
use waja_ext::{background, chat, statusline};
use waja_pty::{RUN, Timers, WAIT};
use waja_util::{Error, FileLock, Result};

use crate::agent::{answer, conversation};
use crate::support::{T, start};

const STILL: &str = "[A command is still running in this session: answer it with `input` alone, wait for it by calling without arguments, or reset.]";
const MOVED: &str = "[Running in the background. A message comes when it ends.]";
const NOTHING: &str = "[Nothing is running in this session.]";
const RESET: &str = "[The session was reset.]";

/// Waits of one second, two in all, a fifth of a second at a question.
const SHORT: Timers = Timers {
    first: 1.0,
    between: 1.0,
    total: 2.0,
    dialog: 0.2,
    look: 60.0,
};

/// Waja whose shells find their programs: the environment holds only what is set here.
fn begin(replies: Vec<Reply>, extra: Option<fn(&mut Setup) -> Result<()>>) -> T {
    let t = start(replies, json!({}), extra);
    t.app.set_env("PATH", Some("/usr/bin:/bin:/usr/sbin:/sbin"));
    t.app.set_env("BASH_SILENCE_DEPRECATION_WARNING", Some("1"));
    t
}

fn object(value: Value) -> Settings {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// One call of the tool with these arguments: its text and how it went.
async fn call(t: &T, args: Value) -> (String, Option<bool>) {
    let result = tools::invoke(&t.app, "terminal", object(args))
        .await
        .expect("the call returns");
    (result.text, result.ok)
}

async fn text(t: &T, args: Value) -> String {
    call(t, args).await.0
}

/// Waits in short steps, ten seconds at most, until `check` holds.
async fn until(what: &str, check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !check() {
        assert!(Instant::now() < deadline, "not within 10 seconds: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The text of the status item `terminals`.
fn shown(t: &T) -> String {
    let items = statusline::items(&t.app).expect("items");
    let (_, item) = items
        .into_iter()
        .find(|(name, _)| name == "terminals")
        .expect("the item terminals");
    assert_eq!(item.title, "Running terminals");
    item.text
}

/// Whether a process with this id lives.
fn alive(pid: &str) -> bool {
    Command::new("/bin/sh")
        .env_clear()
        .args(["-c", &format!("kill -0 {pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("run sh")
        .success()
}

/// The text of a message's content, plain or in parts.
fn said(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn tool_results(t: &T) -> Vec<String> {
    conversation(&t.app)
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(said)
        .collect()
}

fn user_messages(t: &T, request: usize) -> Vec<String> {
    let body = t.model.requests()[request].body.clone().expect("a body");
    body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "user")
        .map(said)
        .collect()
}

#[test]
fn the_schema_is_the_original_one_with_a_time_to_wait() {
    let expected = json!({
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "Shell command or script, any length"},
            "input": {"type": "string", "description": "Text typed into running program, Enter added; \"\\n\" is Enter alone"},
            "reset": {"type": "boolean", "description": "End session and all in it first"},
            "session": {"type": "integer", "description": "Session number, default 0; other number is other shell"},
            "background": {"type": "boolean", "description": "Run command in background, or move running session to background without command"},
            "wait_seconds": {"type": "integer", "minimum": 1, "maximum": 540, "description": "Stay until command, or what runs in session, has ended, at most this long. Set it for a job of minutes. The first long wait comes back once after 60 with what was printed so far"},
        },
    });
    let parameters = terminal::parameters();
    assert_eq!(parameters, expected);
    assert_eq!(
        serde_json::to_string(&parameters).unwrap(),
        serde_json::to_string(&expected).unwrap(),
        "the same order"
    );
    assert!(parameters.get("required").is_none());
    let t = begin(Vec::new(), None);
    let listed = tools::list_tools(&t.app).unwrap();
    let tool = listed.iter().find(|tool| tool.name == "terminal").expect("the tool");
    assert!(
        tool.description
            .starts_with("persistent bash per session, starts in cwd")
    );
    assert_eq!(tool.parameters, expected);
}

#[test]
fn terminal_keeps_its_session_and_hands_control_back() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        let mut states = Vec::new();
        let mut ran = async |args: Value| {
            let (text, ok) = call(&t, args).await;
            states.push(ok);
            text
        };
        assert_eq!(ran(json!({"command": "cd /tmp\nX=5"})).await, "[no output]");
        assert_eq!(
            ran(json!({"command": "pwd; echo $X; printf 'no line break'"})).await,
            "/tmp\n5\nno line break"
        );
        assert!(
            ran(json!({"command": "echo 'never closed"}))
                .await
                .contains("unexpected EOF")
        );
        let missing = ran(json!({"command": "ls /nowhere"})).await;
        assert!(
            Regex::new(r"\[exit code [12]\]$").unwrap().is_match(&missing),
            "{missing}"
        ); // GNU ls ends with 2, BSD ls with 1
        assert_eq!(
            ran(json!({"command": "cat <<'END'\n$HOME \"quoted\"\nEND"})).await,
            "$HOME \"quoted\""
        );
        terminal::set_times(app, SHORT, SHORT);
        let asked = ran(json!({"command": "read -p 'Continue? ' answer; echo got $answer"})).await;
        assert!(asked.starts_with("Continue? \n[It seems to wait"), "{asked}");
        assert!(ran(json!({"command": "echo other"})).await.contains("still running"));
        assert_eq!(ran(json!({"input": "yes"})).await, "got yes");
        assert!(
            ran(json!({"command": "sleep 1.5; echo late"}))
                .await
                .contains("No output for 1s. Same session, omit command. Wait by default")
        );
        assert_eq!(ran(json!({})).await, "late");
        assert_eq!(ran(json!({})).await, NOTHING);
        let early = ran(json!({"command": "echo early; sleep 1.5; echo late; false", "session": 3})).await;
        assert!(early.contains("early\n[No new output for 1s. Same session"), "{early}");
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(ran(json!({"session": 3})).await, "late\n[exit code 1]"); // ended between calls, its output is still handed over
        terminal::set_times(app, RUN, WAIT);
        assert!(ran(json!({"command": "exit 3"})).await.contains("exited with code 3"));
        // from the question on; a call that finds nothing running is plain text (`Some(true)`)
        assert_eq!(
            states[5..],
            [
                None,
                Some(false),
                Some(true),
                None,
                Some(true),
                Some(true),
                None,
                Some(false),
                Some(false)
            ]
        );
        let title = |args: Value| tools::title(app, "terminal", &object(args)).unwrap();
        assert_eq!(title(json!({"command": "a", "session": 2})), "a");
        assert_eq!(title(json!({"input": "yes"})), "yes");
        assert_eq!(
            title(json!({"command": "", "input": "", "session": 1})),
            "Waiting for session 1"
        );
        assert_eq!(title(json!({"background": true, "session": 2})), "Background session 2");
        assert_eq!(title(json!({"reset": true})), "Reset session 0");
        assert_eq!(
            text(&t, json!({"command": "echo $X", "session": 1})).await,
            "[no output]"
        );
        assert_eq!(text(&t, json!({"command": "echo $X"})).await, "[no output]");
        assert_eq!(text(&t, json!({"reset": true})).await, RESET);
        let long_wait = Timers { dialog: 1.0, ..SHORT };
        terminal::set_times(app, long_wait, WAIT);
        let long = text(&t, json!({"command": "printf '%030000d' 0; false"})).await;
        assert!(long.contains("output shortened"));
        assert!(long.ends_with("[exit code 1]"));
        terminal::set_times(app, RUN, WAIT);
        assert_eq!(text(&t, json!({"command": "echo ready"})).await, "ready");
    });
    chat::end(app).unwrap();
    assert!(terminal::running(app).is_empty());
}

#[test]
fn repeating_a_pending_command_collects_its_result_without_restarting_it() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        let args =
            json!({"session": 3, "command": "echo once >> runs; while [ ! -f ready ]; do sleep 0.05; done; false"});
        assert_eq!(text(&t, json!({"session":3})).await, NOTHING);
        terminal::set_times(app, Timers { first: 0.1, ..SHORT }, SHORT);
        assert_eq!(call(&t, args.clone()).await.1, None);
        std::fs::write(app.cwd().join("ready"), "").unwrap();
        until("first call finished", || !terminal::running(app).contains(&3)).await;
        terminal::set_times(app, RUN, WAIT);
        let (output, status) = call(&t, args.clone()).await;
        assert_eq!(status, Some(false));
        assert!(
            output.contains("exit code 1") && output.contains("not started again"),
            "{output}"
        );
        assert_eq!(std::fs::read_to_string(app.cwd().join("runs")).unwrap(), "once\n");
        assert_eq!(call(&t, args).await.1, Some(false));
        assert_eq!(std::fs::read_to_string(app.cwd().join("runs")).unwrap(), "once\nonce\n");
    });
    chat::end(app).unwrap();
}

#[test]
fn waiting_after_a_silent_command_finishes_delivers_its_status_once() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        let brief = Timers { first: 0.1, ..SHORT };
        for (number, finish, ok, message) in [
            (3, "false", false, "[exit code 1]"),
            (4, "true", true, "[no output]"),
            (5, "exit 7", false, "shell exited with code 7"),
        ] {
            let wait = json!({"session":number});
            assert_eq!(text(&t, wait.clone()).await, NOTHING);
            terminal::set_times(app, brief, SHORT);
            let marker = format!("พร้อม ready {number}");
            // no program is started: on a busy Mac bash now and then prints "child setpgid" when it does
            let command = format!("until [ -f '{marker}' ]; do :; done; {finish}");
            let (notice, state) = call(&t, json!({"session": number, "command": command})).await;
            assert_eq!(state, None, "{notice}");
            std::fs::write(app.cwd().join(marker), "").unwrap();
            until("command finishes between terminal calls", || {
                !terminal::running(app).contains(&number)
            })
            .await;
            terminal::set_times(app, RUN, WAIT);
            let (output, state) = call(&t, wait.clone()).await;
            assert_eq!(state, Some(ok), "{finish}: {output}");
            assert!(output.contains(message), "{finish}: {output}");
            assert_eq!(text(&t, wait.clone()).await, NOTHING);
            assert!(notice.contains(&wait.to_string()), "{notice}");
        }
    });
    chat::end(app).unwrap();
}

/// A silent job of minutes is one call. Without a time to wait each silence was a call of its own, and a model
/// asked again and again.
#[test]
fn a_call_that_says_how_long_to_wait_stays_through_silence_until_the_end() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        let hasty = Timers {
            first: 0.2,
            between: 0.2,
            total: 0.4,
            dialog: 0.2,
            look: 60.0,
        };
        assert_eq!(text(&t, json!({"session": 2})).await, NOTHING); // the first prompt is not timed
        terminal::set_times(app, hasty, hasty);
        let job = "echo begun; sleep 1; echo ended";
        assert_eq!(
            call(&t, json!({"command": job, "session": 2, "wait_seconds": 30})).await,
            ("begun\nended".to_string(), Some(true))
        );
        // one that a call left running, and one in the background, are waited for by session alone
        let left = text(&t, json!({"command": job, "session": 2})).await;
        assert!(left.contains("wait_seconds=540"), "it says how: {left}");
        assert_eq!(
            call(&t, json!({"session": 2, "wait_seconds": 30})).await,
            ("ended".to_string(), Some(true))
        );
        // it is not held longer than it said
        let began = Instant::now();
        let (notice, state) = call(&t, json!({"command": "sleep 20", "session": 2, "wait_seconds": 1})).await;
        assert!(notice.contains("Still running after 1s"), "{notice}");
        assert_eq!(state, None);
        assert!(began.elapsed() < Duration::from_secs(10));
        call(&t, json!({"session": 2, "reset": true})).await;
        // a question goes back at once, and is not waited at
        let ask = json!({"command": "read -p 'Continue? ' answer; echo got $answer", "session": 2, "wait_seconds": 30});
        assert!(text(&t, ask).await.contains("It seems to wait for an answer"));
        let again = tokio::time::timeout(
            Duration::from_secs(10),
            text(&t, json!({"session": 2, "wait_seconds": 30})),
        );
        assert!(again.await.is_ok(), "nobody else answers it");
        assert_eq!(
            text(&t, json!({"session": 2, "input": "yes", "wait_seconds": 30})).await,
            "got yes"
        );
    });
    chat::end(app).unwrap();
}

/// A model waited nine minutes for a script of its own that had said in its first line that it found nothing.
#[test]
fn a_long_wait_hands_over_once_what_was_printed_early() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        assert_eq!(text(&t, json!({"session": 2})).await, NOTHING); // the first prompt is not timed
        terminal::set_times(app, Timers { look: 0.5, ..RUN }, WAIT);
        let job = "echo first: null; until [ -f go ]; do sleep 0.05; done; echo ended";
        let began = Instant::now();
        let (early, state) = call(&t, json!({"command": job, "session": 2, "wait_seconds": 60})).await;
        assert!(began.elapsed() < Duration::from_secs(20));
        assert_eq!(state, None);
        assert!(early.starts_with("first: null\n[Still running after 0.5s. "), "{early}");
        assert!(
            early.contains("reset=true") && early.contains("wait_seconds=540"),
            "{early}"
        );
        // from then on it stays to the end
        let (rest, _) = tokio::join!(call(&t, json!({"session": 2, "wait_seconds": 60})), async {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            std::fs::write(app.cwd().join("go"), "").unwrap();
        });
        assert_eq!(rest, ("ended".to_string(), Some(true)));
        // the next command is looked at anew, and there is nothing to see in silence
        std::fs::remove_file(app.cwd().join("go")).unwrap();
        let silent = "sleep 1.5; echo late";
        assert_eq!(
            call(&t, json!({"command": silent, "session": 2, "wait_seconds": 60})).await,
            ("late".to_string(), Some(true))
        );
        // one that was begun in the background is looked at by the call that waits for it
        call(&t, json!({"command": job, "session": 2, "background": true})).await;
        let (early, state) = call(&t, json!({"session": 2, "wait_seconds": 60})).await;
        assert_eq!(state, None);
        assert!(early.starts_with("first: null\n[Still running after "), "{early}");
        call(&t, json!({"session": 2, "reset": true})).await;
    });
    chat::end(app).unwrap();
}

#[test]
fn a_time_to_wait_is_held_to_its_limits() {
    let t = begin(Vec::new(), None);
    run(async {
        for wrong in [json!(0), json!(541), json!(-1), json!(1.5)] {
            let args = json!({"command": "touch ran", "wait_seconds": wrong});
            let result = tools::invoke(&t.app, "terminal", object(args)).await;
            assert!(
                matches!(&result, Err(Error::Runtime(text)) if text.contains("1 to 540")),
                "{wrong}"
            );
        }
    });
    assert!(!t.app.cwd().join("ran").exists());
    chat::end(&t.app).unwrap();
}

#[test]
fn background_terminal_returns_at_once_and_tells_the_agent_when_it_ends() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        assert_eq!(
            call(&t, json!({"command": "echo quick", "background": true})).await,
            ("quick".to_string(), Some(true))
        ); // ended at once: answered at once
        assert_eq!(
            (background::ended(app).await.unwrap(), shown(&t)),
            (vec![], String::new())
        );
        // the shell of session 5 is started first: its first prompt is not timed
        assert_eq!(text(&t, json!({"session": 5})).await, NOTHING);
        let began = Instant::now();
        let started = call(
            &t,
            json!({"command": "sleep 2; echo done; false", "session": 5, "background": true}),
        )
        .await;
        let took = began.elapsed();
        assert!(took >= GRACE && took < GRACE + Duration::from_millis(700), "{took:?}");
        assert_eq!((started, shown(&t)), ((MOVED.to_string(), None), "❯ 1".to_string()));
        assert_eq!(terminal::background(app), [5]);
        until("session 5 ends", || !terminal::running(app).contains(&5)).await;
        assert_eq!(
            background::ended(app).await.unwrap(),
            ["[system] Background session 5 has finished\ndone\n[exit code 1]"]
        );
        assert!(
            !t.world.out.text().contains("Background session"),
            "during a turn the screen stays quiet"
        );
        assert_eq!(
            (background::ended(app).await.unwrap(), shown(&t)),
            (vec![], String::new())
        ); // told once
        assert!(terminal::background(app).is_empty());
        call(
            &t,
            json!({"command": "sleep 1.5; echo read", "session": 6, "background": true}),
        )
        .await;
        assert_eq!(call(&t, json!({"session": 6})).await, ("read".to_string(), Some(true))); // a call that waited for it got the output: no message
        assert_eq!(background::ended(app).await.unwrap(), Vec::<String>::new());

        let quick = Timers {
            first: 0.3,
            between: 1.0,
            total: 2.0,
            dialog: 1.0,
            look: 60.0,
        };
        let patient = Timers {
            first: 1.0,
            between: 1.0,
            total: 0.1,
            dialog: 1.0,
            look: 60.0,
        };
        terminal::set_times(app, quick, patient);
        call(&t, json!({"command": "sleep 10", "session": 9})).await;
        assert!(
            text(&t, json!({"session": 9}))
                .await
                .contains("Still running after 0.1s. Same session")
        );
        assert!(
            text(&t, json!({"command": "sleep 3; echo moved\necho more", "session": 8}))
                .await
                .contains("background=true to notify on completion, reset=true to kill session")
        );
        terminal::set_times(app, RUN, WAIT);
        assert_eq!(
            call(&t, json!({"session": 8, "background": true})).await,
            (MOVED.to_string(), None)
        ); // one that runs is moved
        let table = terminal::listing(app).join("\n");
        let expected = r"^#   BG  Time      Command\n8   Y   \ds        sleep 3; echo moved echo more\n9   N   \ds        sleep 10$";
        assert!(Regex::new(expected).unwrap().is_match(&table), "{table}");
        until("session 8 ends", || !terminal::running(app).contains(&8)).await;
        assert_eq!(
            background::ended(app).await.unwrap(),
            ["[system] Background session 8 has finished\nmoved\nmore"]
        );
        assert_eq!(
            call(&t, json!({"session": 8, "background": true})).await,
            (NOTHING.to_string(), Some(true))
        );
        let refused = waja_core::commands::run(app, "terminals kill 8").await;
        assert!(
            matches!(&refused, Err(Error::Runtime(text)) if text == "Give a session that runs a command: terminals kill <session>|all"),
            "{refused:?}"
        );
        call(
            &t,
            json!({"command": "sh -c 'trap \"touch hung; exit\" HUP; sleep 5 & wait'", "session": 10, "background": true}),
        )
        .await;
        waja_core::commands::run(app, "terminals kill all").await.unwrap();
        assert!(terminal::listing(app).is_empty());
        assert!(terminal::running(app).is_empty());
        assert!(t.world.out.text().ends_with("Ended terminal sessions 9, 10\n"));
        waja_core::commands::run(app, "terminals kill all").await.unwrap(); // with none left it says so, and is no error
        assert!(t.world.out.text().ends_with("No running terminals\n"));
        let hung = app.cwd().join("hung");
        until("what ran in a killed session is told to hang up", || hung.exists()).await;
    });
    chat::end(app).unwrap();
}

#[test]
fn goal_wait_uses_a_real_background_terminal_and_consumes_the_result_once() {
    fn release_after_review(setup: &mut Setup) -> Result<()> {
        setup.after(&waja_ext::agent::STATE, 0, |app, call| {
            if call.args == "Waiting for a goal result" {
                std::fs::write(app.cwd().join("release"), "go")?;
            }
            Ok(())
        });
        Ok(())
    }
    // The loop starts no program: on a busy Mac bash now and then prints "child setpgid" when it does.
    let replies = vec![
        chat_tool_calls(&[(
            "c1",
            "terminal",
            r#"{"command":"until [ -f release ]; do :; done; echo complete","session":4,"background":true}"#,
        )]),
        chat_text("provisional"),
        chat_text(r#"{"verdict":"wait","session":4,"reason":"need output"}"#),
        chat_text("verified"),
        chat_text(r#"{"verdict":"done","reason":"the terminal reported complete"}"#),
    ];
    let t = begin(replies, Some(release_after_review));
    run(async {
        tokio::time::timeout(
            Duration::from_secs(10),
            waja_core::commands::run(&t.app, "/goal check job"),
        )
        .await
        .unwrap()
        .unwrap();
        let all = conversation(&t.app);
        assert_eq!(all.last().unwrap()["content"], "verified");
        assert_eq!(
            all.iter()
                .filter(|m| m["content"] == "[system] Background session 4 has finished\ncomplete")
                .count(),
            1,
            "{all:?}"
        );
        assert!(terminal::background(&t.app).is_empty());
    });
    chat::end(&t.app).unwrap();
    t.model.assert_exhausted();
}

/// A background command ends during a turn and between turns. Each command waits for a file of the
/// test, which so says what ends when. The loops start no program: on a busy Mac bash now and then
/// prints "child setpgid" when it does.
#[test]
fn a_background_session_tells_the_agent_during_a_turn_and_between_turns() {
    let moved = chat_tool_calls(&[
        (
            "c1",
            "terminal",
            r#"{"command": "until [ -f one ]; do :; done; echo during", "session": 1, "background": true}"#,
        ),
        (
            "c2",
            "terminal",
            r#"{"command": "until [ -f three ]; do :; done; echo after", "session": 3, "background": true}"#,
        ),
    ]);
    let waits = chat_tool_calls(&[(
        "c3",
        "terminal",
        r#"{"command": "until [ -f two ]; do :; done", "session": 2}"#,
    )]);
    let replies = vec![moved, waits, chat_text("seen"), chat_text("noted")];
    let t = begin(replies, None);
    let app = &t.app;
    let release = |name: &str| std::fs::write(app.cwd().join(name), "").unwrap();
    run(async {
        let (outcome, ()) = tokio::join!(answer(app, "go"), async {
            until("all three run", || terminal::running(app).len() == 3).await;
            release("one");
            until("session 1 ends", || !terminal::running(app).contains(&1)).await;
            release("two");
        });
        assert_eq!(outcome, Outcome::Done);
        assert_eq!(tool_results(&t), [MOVED, MOVED, "[no output]"]);
        let joined = user_messages(&t, 2);
        assert_eq!(
            joined.last().map(String::as_str),
            Some("[system] Background session 1 has finished\nduring")
        ); // through `agent::MORE`, behind the step
        assert!(
            !t.world.out.text().contains("Background session 1"),
            "the screen stays quiet in a turn"
        );
        assert_eq!(terminal::background(app), [3]);
        release("three");
        until("the watch starts a turn", || t.model.requests().len() == 4).await;
        until("that turn ends", || !kernel::busy(app)).await;
        let told = user_messages(&t, 3);
        assert_eq!(
            told.last().map(String::as_str),
            Some("[system] Background session 3 has finished\nafter")
        );
        assert!(
            t.world
                .out
                .text()
                .contains("[system] Background session 3 has finished\n")
        );
        assert!(terminal::background(app).is_empty());
    });
    chat::end(app).unwrap();
    t.model.assert_exhausted();
}

/// Whether the first call was interrupted already.
#[derive(Default)]
struct Interrupted(Cell<bool>);

/// Interrupts the turn of the first call as soon as the terminal runs its command.
fn interrupt_when_running(setup: &mut Setup) -> Result<()> {
    setup.after(&tools::START, 0, |app, _| {
        if app.state::<Interrupted>().0.replace(true) {
            return Ok(());
        }
        let app = app.rc();
        tokio::task::spawn_local(async move {
            until("the command runs", || terminal::running(&app) == [0]).await;
            // as a user would, a moment later: a Ctrl+C between `echo` and `sleep` could reach
            // bash before `sleep` starts, which then runs on
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert!(kernel::interrupt(&app));
        });
        Ok(())
    });
    Ok(())
}

#[test]
fn ctrl_c_during_a_command_is_recorded_and_the_session_lives_on() {
    let first = chat_tool_calls(&[("c1", "terminal", r#"{"command": "X=kept; echo begun; sleep 30"}"#)]);
    let second = chat_tool_calls(&[("c2", "terminal", r#"{"command": "echo ok $X"}"#)]);
    let t = begin(vec![first, second, chat_text("done")], Some(interrupt_when_running));
    let app = &t.app;
    run(async {
        let began = Instant::now();
        assert_eq!(answer(app, "go").await, Outcome::Interrupted);
        assert!(began.elapsed() < Duration::from_secs(10));
        let results = tool_results(&t);
        assert!(results[0].ends_with(INTERRUPTED), "{results:?}");
        assert!(results[0].starts_with("begun"), "what it printed is kept: {results:?}");
        until("the command stops", || !terminal::running(app).contains(&0)).await;
        assert_eq!(answer(app, "again").await, Outcome::Done);
        assert_eq!(tool_results(&t)[1], "ok kept"); // the same shell
    });
    chat::end(app).unwrap();
}

/// Interrupts every turn whose command says with the file `up` that it runs.
fn interrupt_when_up(setup: &mut Setup) -> Result<()> {
    setup.after(&tools::START, 0, |app, _| {
        let app = app.rc();
        tokio::task::spawn_local(async move {
            let up = app.cwd().join("here/up");
            while !up.exists() && kernel::busy(&app) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            kernel::interrupt(&app);
        });
        Ok(())
    });
    Ok(())
}

#[test]
fn a_stop_ends_the_whole_command_and_keeps_the_shell() {
    let calls = |command: &str| {
        let args = json!({"command": command}).to_string();
        chat_tool_calls(&[("c", "terminal", args.as_str())])
    };
    let commands = [
        "cd here; X=kept; touch up; sleep 30; touch later",
        "touch up; for i in 1 2 3; do sleep 30; touch later; done",
        "f() {\n  touch up\n  sleep 30 | cat\n  touch later\n}\nf\ntouch later",
    ];
    let mut replies: Vec<Reply> = commands.iter().map(|command| calls(command)).collect();
    replies.extend([calls("echo $X in ${PWD##*/}"), chat_text("done")]);
    let t = begin(replies, Some(interrupt_when_up));
    let here = t.app.cwd().join("here");
    std::fs::create_dir(&here).unwrap();
    run(async {
        for command in commands {
            assert_eq!(answer(&t.app, "go").await, Outcome::Interrupted, "{command}");
            until("the shell is ready", || terminal::running(&t.app).is_empty()).await;
            assert!(!here.join("later").exists(), "{command}");
            std::fs::remove_file(here.join("up")).unwrap();
        }
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
    });
    assert_eq!(tool_results(&t).last().unwrap(), "kept in here");
    chat::end(&t.app).unwrap();
}

#[test]
fn two_calls_on_one_session_run_one_after_the_other() {
    let calls = chat_tool_calls(&[
        ("c1", "terminal", r#"{"command": "sleep 0.5; touch first; echo one"}"#),
        ("c2", "terminal", r#"{"command": "test -e first && echo two"}"#),
    ]);
    let t = begin(vec![calls, chat_text("both")], None);
    let app = &t.app;
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Done);
    });
    assert_eq!(tool_results(&t), ["one", "two"]);
    chat::end(app).unwrap();
}

#[test]
fn the_shell_starts_in_the_working_directory_with_the_app_environment() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        kernel::start(app).await.unwrap(); // the session is served: its id is in the environment
        let id = app.env("WAJA_SESSION").expect("a session id");
        let found = text(&t, json!({"command": "pwd; echo $WAJA_SESSION"})).await;
        assert_eq!(found, format!("{}\n{id}", app.cwd().display()));
    });
    chat::end(app).unwrap();
}

/// A script removes the folder that it unpacked something in, and the shell is still in there.
#[test]
fn a_shell_whose_folder_is_gone_goes_on_in_the_working_directory() {
    let t = begin(Vec::new(), None);
    let cwd = t.app.cwd().canonicalize().unwrap();
    run(async {
        text(&t, json!({"command": "keep=pear; mkdir gone; cd gone"})).await;
        text(&t, json!({"command": "rmdir ../gone"})).await;
        let found = text(&t, json!({"command": "echo \"[$keep] $(pwd -P)\"; touch here"})).await;
        assert!(found.ends_with(&format!("[pear] {}", cwd.display())), "{found}");
        assert!(found.contains("The folder of this session is gone"), "{found}");
        assert!(cwd.join("here").exists());
        let found = text(&t, json!({"command": "pwd -P"})).await;
        assert_eq!(found, cwd.to_string_lossy(), "it is told once");
        // another folder in its place is not the one that the shell is in
        text(&t, json!({"command": "mkdir gone; cd gone"})).await;
        text(&t, json!({"command": "rmdir ../gone; mkdir ../gone"})).await;
        let found = text(&t, json!({"command": "touch there && pwd -P"})).await;
        assert!(found.contains("The folder of this session is gone"), "{found}");
        assert!(cwd.join("there").exists(), "{found}");
    });
    chat::end(&t.app).unwrap();
}

#[test]
fn shells_end_with_the_chat() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    let pids = run(async {
        let first = text(&t, json!({"command": "echo $$"})).await;
        let second = text(&t, json!({"command": "echo $$", "session": 1})).await;
        let moved = call(&t, json!({"command": "sleep 30", "session": 1, "background": true})).await;
        assert_eq!(moved, (MOVED.to_string(), None));
        assert_eq!(terminal::running(app), [1]);
        [first, second]
    });
    assert!(pids.iter().all(|pid| alive(pid)), "{pids:?}");
    chat::end(app).unwrap();
    assert!(terminal::running(app).is_empty());
    assert!(terminal::background(app).is_empty());
    for pid in &pids {
        assert!(!alive(pid), "the shell {pid} still lives");
    }
}

/// Runs a program in these sessions that ignores what a closing terminal may send, each with its
/// shell. Gives the ids of the programs.
async fn deaf(t: &T, sessions: &[i64]) -> Vec<String> {
    let mut pids = Vec::new();
    for session in sessions {
        let file = t.app.cwd().join(format!("pid{session}"));
        let command = format!(
            "trap '' INT HUP TERM; sh -c 'echo $$ > pid{session}.new; mv pid{session}.new pid{session}; exec sleep 30'"
        );
        call(t, json!({"command": command, "session": session, "background": true})).await;
        until("the program runs", || file.exists()).await;
        pids.push(std::fs::read_to_string(&file).expect("the id").trim().to_string());
    }
    pids
}

#[test]
fn the_chat_is_free_only_once_its_programs_have_ended() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    let pids = run(async {
        kernel::start(app).await.unwrap();
        deaf(&t, &[0, 1, 2]).await
    });
    assert!(pids.iter().all(|pid| alive(pid)), "{pids:?}");
    let id = app.env("WAJA_SESSION").expect("a session");
    let file = app.home().join("locks").join(format!("{id}.lock"));
    assert!(FileLock::try_exclusive(&file).unwrap().is_none(), "the chat is held");
    let others = pids.clone();
    let other = std::thread::spawn(move || {
        // another process that waits to open the chat
        while FileLock::try_exclusive(&file).expect("look at the lock").is_none() {
            std::thread::sleep(Duration::from_millis(1));
        }
        others.iter().filter(|pid| alive(pid)).count()
    });
    chat::end(app).unwrap();
    assert_eq!(other.join().unwrap(), 0, "programs of the chat still ran");
}

#[test]
fn all_terminals_are_killed_together() {
    let t = begin(Vec::new(), None);
    run(async {
        let pids = deaf(&t, &[1, 2, 3, 4, 5, 6]).await;
        let began = Instant::now();
        waja_core::commands::run(&t.app, "terminals kill all").await.unwrap();
        let took = began.elapsed();
        assert!(
            took < Duration::from_secs(5),
            "one after another, a second each: {took:?}"
        );
        assert_eq!(pids.iter().filter(|pid| alive(pid)).count(), 0);
    });
    assert!(
        t.world
            .out
            .take()
            .contains("Ended terminal sessions 1, 2, 3, 4, 5, 6\n")
    );
    chat::end(&t.app).unwrap();
}

#[test]
fn a_command_while_another_runs_is_refused_and_input_answers() {
    let replies = vec![
        chat_tool_calls(&[("c1", "terminal", r#"{"command": "read x; echo got $x"}"#)]),
        chat_tool_calls(&[("c2", "terminal", r#"{"command": "echo other"}"#)]),
        chat_tool_calls(&[("c3", "terminal", r#"{"input": "yes"}"#)]),
        chat_text("fine"),
    ];
    let t = begin(replies, None);
    let app = &t.app;
    terminal::set_times(app, SHORT, SHORT);
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Done);
        let results = tool_results(&t);
        assert!(results[0].starts_with("[No output for 1s."), "{results:?}");
        assert_eq!(results[1..], [STILL, "got yes"]);
        assert!(
            t.world.out.text().contains(&format!("▲ {STILL}\n")),
            "the refused call is a failed row"
        );
        assert_eq!(
            call(&t, json!({"command": "echo again"})).await,
            ("again".to_string(), Some(true))
        );
        assert_eq!(call(&t, json!({})).await, (NOTHING.to_string(), Some(true)));
        let before = text(&t, json!({"command": "echo $$"})).await;
        assert_eq!(call(&t, json!({"reset": true})).await, (RESET.to_string(), Some(true)));
        let after = text(&t, json!({"command": "echo $$"})).await;
        assert_ne!(before, after, "a new shell");
    });
    chat::end(app).unwrap();
}

#[test]
fn terminals_lists_and_kills_what_runs() {
    let t = begin(vec![chat_text("ok")], None);
    let app = &t.app;
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(async {
        kernel::start(app).await.unwrap(); // in the session: a kill is told to the agent
        t.world.out.take(); // the header
        waja_core::commands::run(app, "terminals").await.unwrap();
        assert_eq!(t.world.out.take(), "No running terminals\n");
        let long = format!("sleep 30 # {}", "x".repeat(120));
        call(&t, json!({"command": "sleep 30", "session": 2, "background": true})).await;
        call(&t, json!({"command": long, "session": 3, "background": true})).await;
        waja_core::commands::run(app, "/terminal").await.unwrap();
        let out = t.world.out.take();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 3, "{out}");
        assert_eq!(lines[0], HEAD);
        assert!(
            lines[1].starts_with("2   Y   ") && lines[1].ends_with(" sleep 30"),
            "{out}"
        );
        let cut: String = long.chars().take(SHOWN).collect();
        assert!(
            lines[2].starts_with("3   Y   ") && lines[2].ends_with(&format!(" {cut}…")),
            "{out}"
        );
        let refused = waja_core::commands::run(app, "terminals kill 7").await;
        assert!(
            matches!(&refused, Err(Error::Runtime(text)) if text == "Give a session that runs a command: terminals kill <session>|all"),
            "{refused:?}"
        );
        waja_core::commands::run(app, "terminals kill all").await.unwrap();
        assert!(t.world.out.take().contains("Ended terminal sessions 2, 3\n"));
        assert!(terminal::running(app).is_empty());
        assert_eq!(answer(app, "go").await, Outcome::Done);
        let body = serde_json::to_string(&t.model.requests()[0].body).unwrap();
        assert!(
            body.contains("The user ran `/terminals kill all`:\\nEnded terminal sessions 2, 3"),
            "{body}"
        );
    });
    chat::end(app).unwrap();
}

#[test]
fn arguments_may_come_as_text() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        assert_eq!(text(&t, json!({"command": "echo hi", "session": "1"})).await, "hi");
        assert_eq!(text(&t, json!({"session": " 1 ", "reset": "True"})).await, RESET);
        assert_eq!(
            call(&t, json!({"command": "echo $$", "session": 1, "background": "TRUE"}))
                .await
                .1,
            Some(true)
        );
        let refused = tools::run(
            app,
            json!({"function": {"name": "terminal", "arguments": r#"{"session": "x"}"#}}),
        )
        .await
        .unwrap();
        assert_eq!(refused, "Error: Invalid session number 'x'");
    });
    chat::end(app).unwrap();
}

#[test]
fn the_status_item_counts_what_runs() {
    let t = begin(Vec::new(), None);
    let app = &t.app;
    run(async {
        assert_eq!(shown(&t), "");
        call(&t, json!({"command": "sleep 30", "background": true})).await;
        assert_eq!(shown(&t), "❯ 1");
        waja_core::commands::run(app, "terminals kill 0").await.unwrap();
        assert_eq!(shown(&t), "");
    });
    chat::end(app).unwrap();
}

/// Whether the long call was interrupted already.
#[derive(Default)]
struct Stopped(Cell<bool>);

/// Interrupts the turn once session 2 runs its command, a moment and a grace later.
fn interrupt_session_2(setup: &mut Setup) -> Result<()> {
    setup.after(&tools::START, 0, |app, _| {
        if app.state::<Stopped>().0.replace(true) {
            return Ok(());
        }
        let app = app.rc();
        tokio::task::spawn_local(async move {
            until("session 2 runs", || terminal::running(&app).contains(&2)).await;
            tokio::time::sleep(GRACE + Duration::from_millis(500)).await;
            assert!(kernel::interrupt(&app));
        });
        Ok(())
    });
    Ok(())
}

#[test]
fn a_background_session_is_watched_after_an_interrupted_turn() {
    let calls = chat_tool_calls(&[
        (
            "c1",
            "terminal",
            r#"{"command": "sleep 3; echo after", "session": 1, "background": true}"#,
        ),
        ("c2", "terminal", r#"{"command": "sleep 30", "session": 2}"#),
    ]);
    let t = begin(vec![calls, chat_text("noted")], Some(interrupt_session_2));
    let app = &t.app;
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Interrupted);
        assert_eq!(terminal::background(app), [1]);
        until("the watch starts a turn", || t.model.requests().len() == 2).await;
        until("that turn ends", || !kernel::busy(app)).await;
        assert_eq!(
            user_messages(&t, 1).last().map(String::as_str),
            Some("[system] Background session 1 has finished\nafter")
        );
    });
    chat::end(app).unwrap();
    t.model.assert_exhausted();
}

#[test]
fn a_background_session_is_watched_after_a_failed_turn() {
    let calls = chat_tool_calls(&[(
        "c1",
        "terminal",
        r#"{"command": "sleep 2; echo after", "session": 1, "background": true}"#,
    )]);
    let t = begin(vec![calls, status(401, "denied"), chat_text("noted")], None);
    let app = &t.app;
    run(async {
        assert!(matches!(answer(app, "go").await, Outcome::Failed(_)));
        assert_eq!(terminal::background(app), [1]);
        until("the watch starts a turn", || t.model.requests().len() == 3).await;
        until("that turn ends", || !kernel::busy(app)).await;
        assert_eq!(
            user_messages(&t, 2).last().map(String::as_str),
            Some("[system] Background session 1 has finished\nafter")
        );
    });
    chat::end(app).unwrap();
    t.model.assert_exhausted();
}

#[test]
fn a_call_waiting_for_its_session_runs_nothing_once_interrupted() {
    let calls = chat_tool_calls(&[
        ("c1", "terminal", r#"{"command": "sleep 30", "session": 2}"#),
        ("c2", "terminal", r#"{"command": "touch mark", "session": 2}"#),
    ]);
    let again = chat_tool_calls(&[("c3", "terminal", r#"{"command": "echo ok", "session": 2}"#)]);
    let t = begin(vec![calls, again, chat_text("done")], Some(interrupt_session_2));
    let app = &t.app;
    run(async {
        assert_eq!(answer(app, "go").await, Outcome::Interrupted);
        let results = tool_results(&t);
        assert_eq!(results.len(), 2);
        assert!(results.iter().all(|text| text.ends_with(INTERRUPTED)), "{results:?}");
        until("the command stops", || !terminal::running(app).contains(&2)).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!app.cwd().join("mark").exists(), "the waiting call ran its command");
        assert_eq!(answer(app, "again").await, Outcome::Done);
        assert_eq!(tool_results(&t)[2], "ok"); // the session lives on
    });
    chat::end(app).unwrap();
}
