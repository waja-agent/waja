//! The plugin `waja/pipe`: the pipe part of `tests/test_acp.py::AcpTest.test_pipe_steers_and_resumes`
//! (without `/message` and `/reasoning`), and the cases around it.

use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::time::timeout;
use waja_ai_replay::{Reply, chat_text, chat_tool_calls, status};
use waja_core::boot::Table;
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::kernel;
use waja_core::testing::run;
use waja_core::{App, ui};
use waja_ext::tools::{self, Tool, ToolResult};
use waja_ext::{agent, chat, session};
use waja_protocol::{FromWaja, decode_from};
use waja_util::{Error, Result};

use crate::support::{T, again, agent, start_with};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

const LIMIT: Duration = Duration::from_secs(10);

const REFUSED: &str = "Use --isolated [resume <id>] pipe with piped input";

fn piped(argv: &[&str], replies: Vec<Reply>, extra: Option<fn(&mut Setup) -> Result<()>>) -> T {
    start_with(&TABLE, argv, replies, json!({}), extra)
}

/// The output as JSON lines; every line must be one.
fn lines(t: &T) -> Vec<Value> {
    t.world
        .out
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("not a JSON line: {line:?}")))
        .collect()
}

/// Pushes `input`, closes it, and runs the program to its end.
fn run_closed(t: &T, input: &[&str]) -> i32 {
    for line in input {
        t.world.input.push(line);
    }
    t.world.input.close();
    run(async {
        timeout(LIMIT, kernel::run(&t.app, t.app.argv()))
            .await
            .expect("the program ends in time")
            .expect("run gives a code")
    })
}

/// Waits until `ready` holds.
async fn until(what: &str, ready: impl Fn() -> bool) {
    timeout(LIMIT, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("not within {LIMIT:?}: {what}"));
}

fn tool(name: &str, run: tools::ToolFn) -> Tool {
    Tool {
        name: name.into(),
        description: format!("The tool {name}"),
        parameters: json!({"type": "object", "properties": {}}),
        run,
    }
}

/// Waits until the turn is interrupted.
fn wait_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        kernel::cancel(app).cancelled().await;
        Err(Error::Interrupted { partial: None })
    })
}

/// Runs the command `exit`.
fn quit_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        waja_core::commands::run(app, "exit").await?;
        Ok(ToolResult::text("still here"))
    })
}

/// Runs the command `pipe` inside the turn, where nothing is captured, and returns what it said.
fn nested_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let said = match waja_core::commands::run(app, "pipe").await {
            Ok(()) => "ran".to_string(),
            Err(error) => error.to_string(),
        };
        Ok(ToolResult::text(said))
    })
}

fn with_tools(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(tool("wait", wait_run)));
    tools::register(setup, |_| Ok(tool("quit", quit_run)));
    tools::register(setup, |_| Ok(tool("nested", nested_run)));
    Ok(())
}

/// The tools, and every reply of the model also said through `ui::write`.
fn noisy(setup: &mut Setup) -> Result<()> {
    with_tools(setup)?;
    setup.after(&agent::SAY, 0, |app, call| {
        ui::write(app, &format!("said: {}", call.args))
    });
    Ok(())
}

fn has_line(t: &T, key: &str) -> bool {
    lines(t).iter().any(|line| line.get(key).is_some())
}

#[test]
fn one_turn_over_json_lines() {
    let t = piped(&["--isolated", "pipe"], vec![chat_text("On it.")], None);
    let code = run_closed(&t, &[r#"{"message": "hi"}"#]);
    assert_eq!(code, 0);
    let lines = lines(&t);
    let id = lines[0]["session"].as_str().expect("the session line comes first");
    assert_eq!(id.len(), 10, "{id}");
    assert_eq!(id, chat::meta(&t.app)["id"]);
    assert_eq!(
        lines[1..],
        [
            json!({"code": 0}),
            json!({"delta": "On it."}),
            json!({"assistant": "On it."}),
            json!({"done": true}),
        ]
    );
    let err = t.world.err.text();
    assert!(!err.contains("Error"), "{err:?}");
    t.model.assert_exhausted();
}

#[test]
fn stop_ends_the_turn_as_interrupted() {
    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "wait", "{}")])],
        Some(with_tools),
    );
    let code = run(async {
        let program = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        t.world.input.push(r#"{"message": "wait"}"#);
        until("the tool runs", || has_line(&t, "tool")).await;
        t.world.input.push(r#"{"command": "/stop"}"#);
        timeout(LIMIT, program).await.expect("ends in time").unwrap().unwrap()
    });
    assert_eq!(code, 0);
    let lines = lines(&t);
    assert_eq!(lines[lines.len() - 3], json!({"tool": "wait"}));
    assert_eq!(
        lines[lines.len() - 2..],
        [json!({"output": "", "code": 0}), json!({"error": "Interrupted"})]
    );
    t.model.assert_exhausted();
}

#[test]
fn a_failed_turn_is_an_error_line() {
    let t = piped(&["--isolated", "pipe"], vec![status(400, "bad")], None);
    let code = run_closed(&t, &[r#"{"message": "hi"}"#]);
    assert_eq!(code, 0);
    let lines = lines(&t);
    assert_eq!(lines.last(), Some(&json!({"error": "test answered 400: bad"})));
    assert!(!lines.contains(&json!({"done": true})), "{lines:?}");
}

#[test]
fn pipe_needs_isolation_and_piped_input() {
    let t = piped(&["pipe"], Vec::new(), None);
    assert_eq!(run_closed(&t, &[]), 1);
    assert!(t.world.err.text().contains(REFUSED), "{:?}", t.world.err.text());
    assert_eq!(t.world.out.text(), "");

    let t = piped(&["--isolated", "pipe"], Vec::new(), None);
    t.world.input.set_tty(true);
    assert_eq!(run_closed(&t, &[]), 1);
    assert!(t.world.err.text().contains(REFUSED), "{:?}", t.world.err.text());
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn check_names_the_protocol() {
    let t = piped(&["pipe", "--check"], Vec::new(), None);
    assert_eq!(run_closed(&t, &[]), 0);
    assert_eq!(t.world.out.text(), "waja pipe 2\n");
    let pipe = waja_core::commands::find(&t.app, "pipe").unwrap().unwrap();
    assert_eq!(
        pipe.description,
        "One steerable turn over JSON lines: --isolated [resume <id>] pipe"
    );
}

#[test]
fn keeper_is_refused_outside_pipe_two() {
    let t = piped(&["--isolated", "pipe", "keeper"], Vec::new(), None);
    assert_eq!(run_closed(&t, &[]), 1);
    assert_eq!(t.world.out.text(), "");
    assert!(
        t.world.err.text().contains("keeper needs pipe 2"),
        "{:?}",
        t.world.err.text()
    );
    let t = piped(&["--isolated", "pipe", "2", "keeper", "keeper"], Vec::new(), None);
    assert_eq!(run_closed(&t, &[]), 1);
    assert!(
        t.world.err.text().contains("keeper is given twice"),
        "{:?}",
        t.world.err.text()
    );
}

#[test]
fn pipe_two_serves_the_keeper() {
    let t = piped(&["--isolated", "pipe", "2", "keeper", "approve=all"], vec![], None);
    assert_eq!(run_closed(&t, &[]), 0, "{}", t.world.err.text());
    assert_eq!(session_of(&t).1, None);
}

#[test]
fn pipe_two_refuses_an_option_it_does_not_know() {
    let message = r#"{"message": {"id": 1, "text": "never read"}}"#;
    for option in ["approve=maybe", "approve", "approve=", "agents=x", "3"] {
        let t = piped(&["--isolated", "pipe", "2", option], Vec::new(), None);
        assert_eq!(run_closed(&t, &[message]), 1, "{option}");
        assert_eq!(t.world.out.text(), "", "{option}");
        assert!(t.world.err.text().contains(option), "{:?}", t.world.err.text());
    }
    for second in ["approve=changes", "approve=all"] {
        let t = piped(&["--isolated", "pipe", "2", "approve=all", second], Vec::new(), None);
        assert_eq!(run_closed(&t, &[message]), 1, "{second}");
        assert_eq!(t.world.out.text(), "", "{second}");
        let said = t.world.err.text();
        assert!(said.contains("twice") && said.contains(second), "{said:?}");
    }
    let t = piped(&["pipe", "2"], Vec::new(), None);
    assert_eq!(run_closed(&t, &[message]), 1);
    assert!(t.world.err.text().contains(REFUSED), "{:?}", t.world.err.text());
    assert_eq!(t.world.out.text(), "");
}

/// The agent of the session that `pipe 2` tells of first, and the id of its chat.
fn session_of(t: &T) -> (String, Option<String>) {
    let out = t.world.out.take();
    match decode_from(out.lines().next().expect("a first line")) {
        Ok(FromWaja::Session { id, agent, .. }) => (id, agent),
        other => panic!("the session comes first: {other:?}"),
    }
}

#[test]
fn pipe_opens_a_chat_of_an_agent_and_says_so() {
    let options = ["within=lead,analyst", "approve=all", "agent=reads"];
    let t = piped(&[&["--isolated", "pipe", "2"][..], &options].concat(), vec![], None);
    agent(&t, "reads", json!({"v":1,"name":"a","files":"read"}));
    assert_eq!(run_closed(&t, &[]), 0, "{}", t.world.err.text());
    let (id, whose) = session_of(&t);
    assert_eq!(whose.as_deref(), Some("reads"));
    let file = chat::folder(&t.app, &id).unwrap().join("meta.json");
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        (&meta["agent"], &meta["within"]),
        (&json!("reads"), &json!(["lead", "analyst"]))
    );
    assert!(
        !tools::list_tools(&t.app)
            .unwrap()
            .iter()
            .any(|tool| tool.name == "write")
    );

    // it stays with its agent, also when that is gone, and takes no other
    std::fs::remove_dir_all(t.app.home().join("agents/reads")).unwrap();
    t.world.input.reopen();
    let t = again(
        t,
        &TABLE,
        &["--isolated", "resume", &id, "pipe", "2"],
        vec![chat_text("never")],
    );
    let code = run_closed(&t, &[r#"{"message": {"id": 1, "text": "go on"}}"#]);
    assert_eq!(code, 0, "{}", t.world.err.text());
    assert!(t.model.requests().is_empty(), "the model is not asked");
    let said = t.world.out.text();
    assert_eq!(session_of(&t).1.as_deref(), Some("reads"));
    assert!(
        said.contains("The agent reads of this chat is gone. Run waja chat release"),
        "{said}"
    );
    t.world.input.reopen();
    let t = again(
        t,
        &TABLE,
        &["--isolated", "resume", &id, "pipe", "2", "agent=lead"],
        vec![],
    );
    assert_eq!(run_closed(&t, &[]), 1);
    assert!(
        t.world.err.text().contains("An agent requires a fresh chat"),
        "{}",
        t.world.err.text()
    );

    let t = piped(&["--isolated", "pipe", "2"], vec![], None);
    assert_eq!(run_closed(&t, &[]), 0);
    assert_eq!(session_of(&t).1, None);
}

#[test]
fn pipe_two_opens_nothing_for_an_agent_it_cannot_bind() {
    let message = r#"{"message": {"id": 1, "text": "never read"}}"#;
    for (options, why) in [
        (vec!["agent=nobody"], "Unknown agent: nobody"),
        (vec!["agent="], "Unknown agent: "),
        (vec!["agent=lead", "within=nobody"], "Unknown agent: nobody"),
        (vec!["agent=lead", "within="], "Unknown agent: "),
        (vec!["agent=lead", "within=analyst,"], "Unknown agent: "),
        (vec!["within=lead"], "within=lead needs agent=<id>"),
        (
            vec!["agent=lead", "agent=analyst"],
            "agent is given twice, the second is agent=analyst",
        ),
        (
            vec!["agent=lead", "within=lead", "within=analyst"],
            "within is given twice, the second is within=analyst",
        ),
        (vec!["limits=nonsense"], "The limits of a worker cannot be read"),
        (vec!["limits="], "The limits of a worker cannot be read"),
        (
            vec![
                "limits={\"v\":1,\"files\":[],\"from\":[]}",
                "limits={\"v\":1,\"files\":[],\"from\":[]}",
            ],
            "limits is given twice",
        ),
        (
            vec!["limits={\"v\":1,\"files\":[],\"from\":[]}", "permissions=nonsense"],
            "Invalid permission settings",
        ),
    ] {
        let t = piped(&[&["--isolated", "pipe", "2"][..], &options].concat(), vec![], None);
        assert_eq!(run_closed(&t, &[message]), 1, "{options:?}");
        assert_eq!(t.world.out.text(), "", "{options:?}");
        assert!(t.world.err.text().contains(why), "{options:?}: {}", t.world.err.text());
        assert!(!chat::meta(&t.app).contains_key("agent"), "{options:?}");
        assert!(t.model.requests().is_empty());
    }
}

#[test]
fn a_resumed_chat_does_not_read_the_lines_of_a_refused_pipe_two_as_messages() {
    let t = piped(&["--isolated", "pipe"], vec![chat_text("a")], None);
    assert_eq!(run_closed(&t, &[r#"{"message": "hi"}"#]), 0);
    let id = lines(&t)[0]["session"].as_str().unwrap().to_string();
    t.world.input.reopen();
    let argv = ["--isolated", "resume", id.as_str(), "pipe", "2", "approve=maybe"];
    let t = again(t, &TABLE, &argv, vec![chat_text("not asked for")]);
    t.world.out.take();
    let code = run_closed(&t, &[r#"{"message": {"id": 1, "text": "rm -r ."}}"#]);
    assert_eq!(code, 1);
    assert!(t.model.requests().is_empty(), "nothing is sent to the model");
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn the_end_of_input_before_any_message_ends_the_pipe() {
    let t = piped(&["--isolated", "pipe"], Vec::new(), None);
    assert_eq!(run_closed(&t, &[]), 0);
    let lines = lines(&t);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0]["session"].is_string(), "{lines:?}");
}

#[test]
fn a_bad_line_ends_the_pipe_with_its_error() {
    let parse = serde_json::from_str::<Value>("nope").unwrap_err().to_string();
    let long = "x".repeat(session::LIMIT + 1); // built once
    let cases: [(&str, &str); 4] = [
        ("nope", &parse),
        ("[1, 2]", "A request is a JSON object"),
        (r#"{"message": 5}"#, "A message is text"),
        (&long, "Line too long"),
    ];
    for (line, error) in cases {
        let t = piped(&["--isolated", "pipe"], Vec::new(), None);
        assert_eq!(run_closed(&t, &[line, r#"{"message": "never read"}"#]), 0);
        let lines = lines(&t);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[1], json!({"error": error}));
        assert!(t.model.requests().is_empty());
    }
}

#[test]
fn a_second_message_while_the_turn_runs_is_received_as_a_command() {
    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "wait", "{}")])],
        Some(with_tools),
    );
    run(async {
        let program = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        t.world.input.push(r#"{"message": "first"}"#);
        until("the tool runs", || has_line(&t, "tool")).await;
        t.world.input.push(r#"{"message": "second"}"#);
        until("the second message is answered", || has_line(&t, "output")).await;
        assert!(kernel::busy(&t.app), "the turn goes on");
        t.world.input.push(r#"{"command": "/stop"}"#);
        assert_eq!(timeout(LIMIT, program).await.unwrap().unwrap().unwrap(), 0);
    });
    let lines = lines(&t);
    let answers: Vec<&Value> = lines.iter().filter(|line| line.get("output").is_some()).collect();
    assert_eq!(
        answers,
        [
            &json!({"output": "Error: The message has no command\n", "code": 1}),
            &json!({"output": "", "code": 0}),
        ]
    );
    assert_eq!(lines.last(), Some(&json!({"error": "Interrupted"})));
    let said = serde_json::to_string(&agent::messages(&t.app).borrow().clone()).unwrap();
    assert!(!said.contains("second"), "{said}");
}

#[test]
fn a_turn_a_received_command_starts_is_not_captured_into_its_output() {
    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "wait", "{}")])],
        Some(noisy),
    );
    run(async {
        let program = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        t.world.input.push(r#"{"message": "wait"}"#);
        until("the tool runs", || has_line(&t, "tool")).await;
        t.world.input.push(r#"{"command": "/stop"}"#);
        timeout(LIMIT, program).await.unwrap().unwrap().unwrap();
    });
    let id = lines(&t)[0]["session"].as_str().unwrap().to_string();
    assert_eq!(lines(&t).last(), Some(&json!({"error": "Interrupted"})));

    t.world.input.reopen();
    let argv = ["--isolated", "resume", id.as_str(), "pipe"];
    let t = again(t, &TABLE, &argv, vec![chat_text("resumed")]);
    t.world.out.take(); // what the first program wrote, its farewell too
    t.world.err.take();
    run(async {
        let program = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        t.world.input.push(r#"{"command": "/continue"}"#);
        until("the turn of /continue ends", || {
            kernel::turn(&t.app).is_some_and(|turn| turn.is_done())
        })
        .await;
        t.world.input.close();
        assert_eq!(timeout(LIMIT, program).await.unwrap().unwrap().unwrap(), 0);
    });
    assert_eq!(
        lines(&t),
        [
            json!({"session": id}),
            json!({"output": "", "code": 0}),
            json!({"delta": "resumed"}),
            json!({"assistant": "resumed"}),
        ]
    );
    let err = t.world.err.text();
    assert!(
        err.contains("said: resumed\n"),
        "what the turn wrote is not lost: {err:?}"
    );
    t.model.assert_exhausted();
}

#[test]
fn an_exit_inside_the_turn_ends_the_program_with_no_further_line() {
    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "quit", "{}")])],
        Some(with_tools),
    );
    let code = run_closed(&t, &[r#"{"message": "go"}"#]);
    assert_eq!(code, 0);
    let lines = lines(&t);
    assert_eq!(lines.last(), Some(&json!({"tool": "quit"})), "{lines:?}");
    assert!(!lines.contains(&json!({"done": true})), "{lines:?}");
}

#[test]
fn a_received_exit_ends_the_program_unanswered() {
    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "wait", "{}")])],
        Some(with_tools),
    );
    let code = run(async {
        let program = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        t.world.input.push(r#"{"message": "wait"}"#);
        until("the tool runs", || has_line(&t, "tool")).await;
        t.world.input.push(r#"{"command": "/exit"}"#);
        timeout(LIMIT, program).await.unwrap().unwrap().unwrap()
    });
    assert_eq!(code, 0);
    let lines = lines(&t);
    assert_eq!(lines.last(), Some(&json!({"tool": "wait"})), "{lines:?}");
}

#[test]
fn pipe_inside_captured_output_or_an_open_pipe_is_refused() {
    let t = piped(&["--isolated", "help"], Vec::new(), None);
    let answer = run(session::receive(
        &t.app,
        json!({"command": "/pipe"}).as_object().unwrap().clone(),
    ))
    .unwrap();
    assert_eq!(answer, json!({"output": format!("Error: {REFUSED}\n"), "code": 1}));

    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "nested", "{}")]), chat_text("ok")],
        Some(with_tools),
    );
    assert_eq!(run_closed(&t, &[r#"{"message": "go"}"#]), 0);
    let second = t.model.requests()[1].body.clone().unwrap();
    let last = second["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (last["role"].as_str(), last["content"].as_str()),
        (Some("tool"), Some(REFUSED))
    );
    assert_eq!(lines(&t).last(), Some(&json!({"done": true})));
}

#[test]
fn only_protocol_lines_reach_the_output() {
    let t = piped(&["--isolated", "pipe"], vec![chat_text("On it.")], Some(noisy));
    let code = run_closed(&t, &[r#"{"command": "/help"}"#, r#"{"message": "hi"}"#]);
    assert_eq!(code, 0);
    let lines = lines(&t); // every line of the output is JSON
    assert!(lines[1]["output"].as_str().unwrap().contains("/stop"), "{lines:?}");
    assert_eq!(lines.last(), Some(&json!({"done": true})));
    let err = t.world.err.text();
    assert!(err.contains("said: On it.\n"), "{err:?}");
    assert!(!t.world.out.text().contains("said:"));
}

#[test]
fn a_bad_line_while_the_turn_runs_ends_the_pipe_with_one_error_line() {
    let t = piped(
        &["--isolated", "pipe"],
        vec![chat_tool_calls(&[("c1", "wait", "{}")])],
        Some(with_tools),
    );
    let code = run(async {
        let program = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, app.argv()).await })
        };
        t.world.input.push(r#"{"message": "wait"}"#);
        until("the tool runs", || has_line(&t, "tool")).await;
        assert!(kernel::busy(&t.app));
        t.world.input.push("nope");
        timeout(LIMIT, program).await.unwrap().unwrap().unwrap()
    });
    assert_eq!(code, 0);
    let lines = lines(&t);
    let errors: Vec<&Value> = lines.iter().filter(|line| line.get("error").is_some()).collect();
    let parse = serde_json::from_str::<Value>("nope").unwrap_err().to_string();
    assert_eq!(errors, [&json!({"error": parse})], "{lines:?}");
    assert_eq!(
        lines.last(),
        Some(&json!({"error": parse})),
        "nothing after it: {lines:?}"
    );
    assert!(!lines.iter().any(|line| line.get("done").is_some()), "{lines:?}");
}

#[test]
fn a_refused_pipe_leaves_no_chat_behind() {
    let options = [
        &["agent=nobody"][..],
        &["agent=broken"],
        &["agent=lead", "within=nobody"],
        &["within=lead"],
        &["approve=maybe"],
    ];
    for option in options {
        let t = piped(&[&["--isolated", "pipe", "2"][..], option].concat(), Vec::new(), None);
        agent(&t, "broken", json!({"v":1}));
        assert_eq!(run_closed(&t, &[]), 1, "{option:?}");
        assert_eq!(chat::folders(&t.app), Vec::<String>::new(), "{option:?}");
    }
}
