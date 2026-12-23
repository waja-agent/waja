use std::cell::RefCell;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::hooks::Setup;
use waja_core::{App, kernel};
use waja_ext::tools::{self, INTERRUPTED, LIMIT, Tool, ToolResult};
use waja_util::{Error, Result};

use crate::support::{run_paused, start};

fn object(value: Value) -> Settings {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

fn call(name: &str, arguments: &str) -> Value {
    json!({"function": {"name": name, "arguments": arguments}})
}

fn make(name: &str, run: tools::ToolFn) -> Tool {
    Tool {
        name: name.into(),
        description: format!("The tool {name}"),
        parameters: json!({"type": "object", "properties": {}}),
        run,
    }
}

/// What the steps of a test went through.
#[derive(Default)]
struct Log {
    started: RefCell<Vec<(String, String)>>,
    ended: RefCell<Vec<(Option<bool>, String)>>,
}

fn log_steps(setup: &mut Setup) -> Result<()> {
    setup.after(&tools::START, 0, |app, call| {
        app.state::<Log>().started.borrow_mut().push(call.args.clone());
        Ok(())
    });
    setup.before(&tools::FINISH, 0, |app, call| {
        let (step, ok) = &call.args;
        app.state::<Log>()
            .ended
            .borrow_mut()
            .push((*ok, step.output.borrow().clone()));
        Ok(())
    });
    Ok(())
}

fn shout_run(_app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        Ok(ToolResult::text(
            args.get("text").and_then(Value::as_str).unwrap_or("").to_uppercase(),
        ))
    })
}

fn shout(_app: &App) -> Result<Tool> {
    Ok(make("shout", shout_run))
}

fn setup_shout(setup: &mut Setup) -> Result<()> {
    log_steps(setup)?;
    tools::register(setup, shout);
    Ok(())
}

fn wait_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let cancel = kernel::cancel(app);
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(60)) => Ok(ToolResult::text("late")),
            () = cancel.cancelled() => Err(Error::Interrupted { partial: Some(json!("so far")) }),
        }
    })
}

fn much_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move { Ok(ToolResult::text("a".repeat(LIMIT) + &"b".repeat(LIMIT))) })
}

fn quiet_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let cancel = kernel::cancel(app);
        cancel.cancelled().await;
        Err(Error::Interrupted { partial: None })
    })
}

fn leave_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move { Err(Error::Exit(3)) })
}

fn write_run(_app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        Ok(ToolResult::text(format!(
            "wrote {}",
            args.get("path").and_then(Value::as_str).unwrap_or("")
        )))
    })
}

fn setup_many(setup: &mut Setup) -> Result<()> {
    log_steps(setup)?;
    tools::register(setup, |_| Ok(make("wait", wait_run)));
    tools::register(setup, |_| Ok(make("much", much_run)));
    tools::register(setup, |_| Ok(make("quiet", quiet_run)));
    tools::register(setup, |_| Ok(make("leave", leave_run)));
    Ok(())
}

#[test]
fn a_call_that_is_cut_off_or_returns_too_much_still_has_a_result() {
    let t = start(vec![], json!({}), Some(setup_many));
    run_paused(async {
        let app = t.app.clone();
        let running = tokio::task::spawn_local(async move { tools::run(&app, call("wait", "")).await });
        for _ in 0..3 {
            tokio::task::yield_now().await;
        }
        kernel::cancel(&t.app).cancel();
        let result = running.await.unwrap().unwrap();
        assert_eq!(result, format!("so far\n{INTERRUPTED}"));
        assert_eq!(INTERRUPTED, "[Interrupted by the user]");
        let ended = t.app.state::<Log>().ended.borrow().clone();
        assert_eq!(ended, vec![(Some(false), result)]);

        let result = tools::run(&t.app, call("much", "")).await.unwrap();
        assert!(result.starts_with("[read_output id="));
        assert!(result.contains("aaa\n[... output shortened ...]\nbbb"));
        assert!(result.ends_with(&"b".repeat(LIMIT / 2 - 100)));
        assert!(result.len() <= LIMIT);
    });
}

#[test]
fn an_interrupt_without_anything_so_far_gives_the_marker_alone() {
    let t = start(vec![], json!({}), Some(setup_many));
    run_paused(async {
        kernel::cancel(&t.app).cancel();
        let result = tools::run(&t.app, call("quiet", "{}")).await.unwrap();
        assert_eq!(result, INTERRUPTED);
        assert_eq!(t.app.state::<Log>().ended.borrow()[0].0, Some(false));
    });
}

#[test]
fn exit_from_a_tool_leaves_run_without_a_result_or_a_finished_step() {
    let t = start(vec![], json!({}), Some(setup_many));
    run_paused(async {
        let result = tools::run(&t.app, call("leave", "")).await;
        assert!(matches!(result, Err(Error::Exit(3))), "got {result:?}");
        assert_eq!(t.app.state::<Log>().started.borrow().len(), 1);
        assert!(t.app.state::<Log>().ended.borrow().is_empty());
    });
}

fn setup_write(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(make("write", write_run)));
    setup.before(&tools::INVOKE, 0, |_, call| {
        if call.args.1.get("path").and_then(Value::as_str) == Some("/") {
            return Err(Error::Runtime(format!("{} may not go there", call.args.0)));
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn an_extension_stands_between_the_model_and_a_tool() {
    let t = start(vec![], json!({}), Some(setup_write));
    run_paused(async {
        let run = |path: &str| tools::run(&t.app, call("write", &json!({"path": path}).to_string()));
        assert_eq!(run("/").await.unwrap(), "Error: write may not go there");
        assert_eq!(run("/tmp").await.unwrap(), "wrote /tmp");
    });
}

#[test]
fn control_characters_are_made_visible() {
    assert_eq!(tools::flat("a\r\n\x1b[1mb\u{200b}\x7f"), "a ^[[1mb^?");
    assert_eq!(tools::flat("สวัสดี  ครับ"), "สวัสดี ครับ");
    assert_eq!(tools::flat("x\u{9b}y\x03z"), "x\\x9by^Cz");
    assert_eq!(tools::flat("a\x1cb\u{a0}c\u{3000}d"), "a b c d");
    assert_eq!(tools::flat("ก่\u{ad}ำ\u{feff}"), "ก่ำ");
    assert_eq!(tools::flat("  \t\n "), "");
}

#[test]
fn an_unknown_tool_and_broken_arguments_are_answered_not_raised() {
    let t = start(vec![], json!({}), Some(setup_shout));
    run_paused(async {
        let result = tools::run(&t.app, call("nope", "")).await.unwrap();
        assert_eq!(
            result,
            "Error: Unknown tool 'nope'. The tools are: terminal, shout, read, glob, grep, write, edit, patch, revert, read_output, memory, session_search, session_read, execute"
        );
        let started = t.app.state::<Log>().started.borrow().clone();
        assert_eq!(started, vec![("nope".to_string(), String::new())]);
        assert_eq!(t.app.state::<Log>().ended.borrow()[0].0, Some(false));

        let result = tools::run(&t.app, call("shout", "{\"text\"")).await.unwrap();
        assert!(result.starts_with("Error:"), "got {result}");
        let result = tools::run(&t.app, call("shout", "[1]")).await.unwrap();
        assert!(result.starts_with("Error:"), "got {result}");
        let log = t.app.state::<Log>();
        assert_eq!(log.started.borrow().len(), 3);
        assert_eq!(log.started.borrow()[1], ("shout".to_string(), "shout".to_string()));
        assert!(log.ended.borrow().iter().all(|(ok, _)| *ok == Some(false)));

        let result = tools::run(&t.app, call("shout", "")).await.unwrap();
        assert_eq!(result, "");
    });
}

#[test]
fn a_call_that_works_is_a_step_with_its_output() {
    let t = start(vec![], json!({}), Some(setup_shout));
    run_paused(async {
        let result = tools::run(&t.app, call("shout", "{\"text\": \"hé\\nyo\"}"))
            .await
            .unwrap();
        assert_eq!(result, "HÉ\nYO");
        let log = t.app.state::<Log>();
        assert_eq!(*log.started.borrow(), vec![("hé\nyo".to_string(), "shout".to_string())]);
        assert_eq!(*log.ended.borrow(), vec![(Some(true), "HÉ\nYO".to_string())]);
    });
}

/// The user sees what was to be done with which file, though nothing of it ran.
#[test]
fn a_call_with_wrong_arguments_is_still_a_call_of_its_tool() {
    let t = start(vec![], json!({}), Some(setup_shout));
    let wrong = r#"{"path":"a.txt","content":"b","cwd":"/tmp"}"#;
    run_paused(async {
        for (name, arguments, wanted) in [
            ("write", wrong, ("write a.txt", "write")),
            ("write_file", wrong, ("write a.txt", "write")),
            ("write", "no json", ("write", "write")),
            ("nothing", "{}", ("nothing", "")),
        ] {
            let said = tools::run(&t.app, call(name, arguments)).await.unwrap();
            assert!(said.starts_with("Error: "), "{said}");
            let started = t.app.state::<Log>().started.borrow_mut().pop().unwrap();
            assert_eq!((started.0.as_str(), started.1.as_str()), wanted);
        }
    });
}

#[test]
fn the_title_is_made_of_the_string_arguments() {
    let t = start(vec![], json!({}), Some(setup_shout));
    let args = object(json!({"text": "hi", "n": 2, "empty": "", "more": "there"}));
    assert_eq!(tools::title(&t.app, "shout", &args).unwrap(), "hi there");
    let args = object(json!({"n": 2, "empty": ""}));
    assert_eq!(tools::title(&t.app, "shout", &args).unwrap(), "shout");
}

#[test]
fn schemas_have_the_function_shape() {
    let t = start(vec![], json!({}), Some(setup_shout));
    let schemas = tools::schemas(&t.app).unwrap();
    assert_eq!(schemas[0]["function"]["name"], "terminal"); // bundled
    assert_eq!(
        schemas[1..2],
        vec![json!({"type": "function", "function": {
            "name": "shout", "description": "The tool shout", "parameters": {"type": "object", "properties": {}}}})]
    );
}

fn setup_twice(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(make("shout", shout_run)));
    tools::register(setup, |_| Ok(make("write", write_run)));
    tools::register(setup, |_| {
        let mut again = make("shout", write_run);
        again.description = "Second".into();
        Ok(again)
    });
    Ok(())
}

#[test]
fn a_tool_registered_twice_keeps_its_place_and_runs_the_second() {
    let t = start(vec![], json!({}), Some(setup_twice));
    let names: Vec<String> = tools::list_tools(&t.app)
        .unwrap()
        .into_iter()
        .map(|tool| tool.name)
        .collect();
    assert_eq!(
        names,
        [
            "terminal",
            "shout",
            "write",
            "read",
            "glob",
            "grep",
            "edit",
            "patch",
            "revert",
            "read_output",
            "memory",
            "session_search",
            "session_read",
            "execute"
        ]
    ); // the bundled terminal first
    let schemas = tools::schemas(&t.app).unwrap();
    assert_eq!(schemas[1]["function"]["description"], "Second");
    assert_eq!(schemas[2]["function"]["name"], "write");
    run_paused(async {
        let result = tools::run(&t.app, call("shout", "{\"path\": \"p\"}")).await.unwrap();
        assert_eq!(result, "wrote p");
    });
}

#[test]
fn finish_sets_took_and_ok() {
    let t = start(vec![], json!({}), None);
    run_paused(async {
        let step = tools::start(&t.app, "a\nb", "tool").unwrap();
        assert_eq!(
            (step.text.as_str(), step.tool.as_str(), step.ok.get(), step.took.get()),
            ("a b", "tool", None, None)
        );
        tokio::time::advance(Duration::from_secs(3)).await;
        tools::finish(&t.app, &step, Some(true)).unwrap();
        assert_eq!(
            (step.ok.get(), step.took.get()),
            (Some(true), Some(Duration::from_secs(3)))
        );
        tools::group(&t.app, 2).unwrap();
    });
}

#[test]
fn a_tool_result_says_it_went_well_unless_told_otherwise() {
    assert_eq!(ToolResult::text("x").ok, Some(true));
    assert_eq!(ToolResult::default().ok, None);
}

#[test]
fn start_is_an_error_when_a_hook_ends_it_with_nothing() {
    fn setup(setup: &mut Setup) -> Result<()> {
        setup.before(&tools::START, 0, |_, call| {
            call.result = Some(None);
            Ok(())
        });
        Ok(())
    }
    let t = start(vec![], json!({}), Some(setup));
    assert!(tools::start(&t.app, "x", "y").is_err());
}

/// What the hook of `INVOKE` learned about the step of each call.
#[derive(Default)]
struct Seen(RefCell<Vec<(String, u64)>>);

fn setup_steps(setup: &mut Setup) -> Result<()> {
    log_steps(setup)?;
    tools::register(setup, |_| Ok(make("a", shout_run)));
    tools::register(setup, |_| Ok(make("b", shout_run)));
    setup.before(&tools::INVOKE, 0, |app, call| {
        let id = tools::step().expect("a call has its step").id;
        app.state::<Seen>().0.borrow_mut().push((call.args.0.clone(), id));
        Ok(())
    });
    Ok(())
}

#[test]
fn steps_are_numbered_from_one() {
    let t = start(vec![], json!({}), Some(setup_steps));
    run_paused(async {
        tools::run(&t.app, call("a", "{}")).await.unwrap();
        tools::run(&t.app, call("b", "{}")).await.unwrap();
        let seen = t.app.state::<Seen>().0.borrow().clone();
        assert_eq!(seen, vec![("a".to_string(), 1), ("b".to_string(), 2)]);
    });
    // another app in the same process starts over
    let other = start(vec![], json!({}), Some(setup_steps));
    run_paused(async {
        tools::run(&other.app, call("b", "{}")).await.unwrap();
        assert_eq!(other.app.state::<Seen>().0.borrow()[0], ("b".to_string(), 1));
    });
}

/// Reads its step, lets the other call begin, and reads it again.
fn look_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let read = || tools::step().expect("a call has its step").id;
        let before = read();
        for _ in 0..3 {
            tokio::task::yield_now().await;
        }
        Ok(ToolResult::text(format!("{before} {}", read())))
    })
}

#[test]
fn calls_at_the_same_time_each_know_their_own_step() {
    let t = start(vec![], json!({}), Some(setup_steps));
    run_paused(async {
        let (first, second) =
            futures_util::future::join(tools::run(&t.app, call("a", "{}")), tools::run(&t.app, call("b", "{}"))).await;
        first.unwrap();
        second.unwrap();
        let seen = t.app.state::<Seen>().0.borrow().clone();
        assert_eq!(seen, vec![("a".to_string(), 1), ("b".to_string(), 2)]);
    });
    // each still sees its own step after the other began
    let t = start(vec![], json!({}), Some(setup_looking));
    run_paused(async {
        let (first, second) =
            futures_util::future::join(tools::run(&t.app, call("a", "{}")), tools::run(&t.app, call("b", "{}"))).await;
        assert_eq!(first.unwrap(), "1 1");
        assert_eq!(second.unwrap(), "2 2");
    });
}

fn setup_looking(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(make("a", look_run)));
    tools::register(setup, |_| Ok(make("b", look_run)));
    Ok(())
}

#[test]
fn there_is_no_step_outside_a_call() {
    assert!(tools::step().is_none());
    let t = start(vec![], json!({}), Some(setup_steps));
    run_paused(async {
        tools::run(&t.app, call("a", "{}")).await.unwrap();
        assert!(tools::step().is_none());
    });
}
