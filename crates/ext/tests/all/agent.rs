use std::cell::{Cell, RefCell};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use regex_lite::Regex;
use serde_json::{Value, json};
use tokio::time::{Instant, timeout};
use waja_ai::Transport;
use waja_ai_replay::{CassetteTransport, Reply, chat_text, chat_tool_calls, script, sse, status};
use waja_core::App;
use waja_core::boot::Table;
use waja_core::config::{self, Settings};
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_ext::agent::{self, CHANGED, ENDED, GONE, RELOADED};
use waja_ext::tools::{self, INTERRUPTED, Tool, ToolResult};
use waja_ext::{chat, commands, llm};
use waja_util::hash::sha256_hex;
use waja_util::{Error, Result};

use crate::support::{T, URL, again, run_paused, start};

// Tools and helpers, shared with the tests of `progress`.

pub(crate) fn tool(name: &str, run: tools::ToolFn) -> Tool {
    Tool {
        name: name.into(),
        description: format!("The tool {name}"),
        parameters: json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        run,
    }
}

fn shout_run(_app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let text = args.get("text").and_then(Value::as_str).unwrap_or_default();
        Ok(ToolResult::text(text.to_uppercase()))
    })
}

/// Sleeps `ms` milliseconds, then says so.
fn nap_run(_app: &App, args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        let ms = args.get("ms").and_then(Value::as_u64).unwrap_or_default();
        tokio::time::sleep(Duration::from_millis(ms)).await;
        Ok(ToolResult::text(format!("slept {ms}")))
    })
}

/// Waits until the turn is interrupted.
fn wait_run(app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        kernel::cancel(app).cancelled().await;
        Err(Error::Interrupted { partial: None })
    })
}

/// Ends badly, and says why on its second line.
fn fail_run(_app: &App, _args: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    Box::pin(async move {
        Ok(ToolResult {
            text: "\n  bad thing\nmore".into(),
            ok: Some(false),
            ..ToolResult::default()
        })
    })
}

/// Steps begun so far.
#[derive(Default)]
pub(crate) struct Steps {
    pub begun: Cell<u32>,
    pub ended: RefCell<Vec<String>>,
}

/// The tool `shout`, as every test of the agent registers it.
pub(crate) fn with_shout(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(tool("shout", shout_run)));
    Ok(())
}

/// `shout` and the other tools of these tests, with the steps counted.
pub(crate) fn with_tools(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    tools::register(setup, |_| Ok(tool("nap", nap_run)));
    tools::register(setup, |_| Ok(tool("wait", wait_run)));
    tools::register(setup, |_| Ok(tool("fail", fail_run)));
    setup.after(&tools::START, 0, |app, _| {
        let steps = app.state::<Steps>();
        steps.begun.set(steps.begun.get() + 1);
        Ok(())
    });
    setup.after(&tools::FINISH, 0, |app, call| {
        let output = call.args.0.output.borrow().clone();
        app.state::<Steps>().ended.borrow_mut().push(output);
        Ok(())
    });
    Ok(())
}

/// Turns that never ask the model, as the original's tests mock `agent.work`.
pub(crate) fn without_model(setup: &mut Setup) -> Result<()> {
    setup.before_async(&agent::TURN, 0, |_, call| {
        Box::pin(async move {
            call.result = Some(());
            Ok(())
        })
    });
    Ok(())
}

pub(crate) fn conversation(app: &App) -> Vec<Value> {
    agent::messages(app)
        .borrow()
        .iter()
        .cloned()
        .map(Value::Object)
        .collect()
}

/// A strict turn for `text`, run to its end.
pub(crate) async fn answer(app: &App, text: &str) -> Outcome {
    let turn = kernel::answer(app, text, true).await.expect("answer").expect("a turn");
    turn.wait().await
}

/// Waits until `check` holds, yielding to the other tasks meanwhile.
pub(crate) async fn until(check: impl Fn() -> bool) {
    timeout(Duration::from_secs(5), async {
        while !check() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("in time");
}

pub(crate) fn event(delta: Value, finish: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish}]})
}

fn request(t: &T, index: usize) -> Value {
    t.model.requests()[index].body.clone().expect("a body")
}

fn object(value: Value) -> Settings {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// The scripted model of `t` answers with `replies` from now on, in pieces of `bytes` bytes.
fn script_chunked(t: &T, replies: Vec<Reply>, bytes: usize) -> Rc<CassetteTransport> {
    let model = Rc::new(CassetteTransport::new(script("POST", URL, replies)).chunked(bytes));
    llm::set_transport(&t.app, model.clone() as Rc<dyn Transport>);
    model
}

/// The byte where the first event of a reply ends.
fn first_event_end(reply: &Reply) -> usize {
    reply.body.find("\n\n").expect("an event") + 2
}

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

// The tests.

#[test]
fn explicit_goal_command_verifies_and_clears_a_paused_goal() {
    let t = start(
        vec![
            chat_text("hidden draft"),
            chat_text(r#"{"verdict":"paused","reason":"user stopped"}"#),
            chat_text("final answer"),
            chat_text(r#"{"verdict":"done","reason":"all present"}"#),
        ],
        json!({"tools":"text"}),
        None,
    );
    run(async {
        waja_core::commands::run(&t.app, "/goal do this").await.unwrap();
        assert_eq!(chat::meta(&t.app)["pending_goal"]["objective"], "do this");
        assert!(!agent::goal::active(&t.app));
        waja_core::commands::run(&t.app, "/goal resume").await.unwrap();
        assert!(!chat::meta(&t.app).contains_key("pending_goal"));
        assert!(waja_core::commands::run(&t.app, "/goal resume").await.is_err());
        let history = conversation(&t.app);
        assert_eq!(history.last().unwrap()["content"], "final answer");
        assert!(!json!(history).to_string().contains("hidden draft"));
    });
}

#[test]
fn stopping_during_goal_review_discards_the_verdict() {
    fn stop_on_review(setup: &mut Setup) -> Result<()> {
        setup.after(&agent::COUNT, 0, |app, _| {
            if agent::goal::REVIEWING.try_with(|_| ()).is_ok() {
                assert!(kernel::interrupt(app));
            }
            Ok(())
        });
        Ok(())
    }
    let t = start(
        vec![chat_text("draft"), chat_text(r#"{"verdict":"done","reason":"ok"}"#)],
        json!({}),
        Some(stop_on_review),
    );
    run(async {
        let result = waja_core::commands::run(&t.app, "/goal check").await;
        assert!(matches!(result, Err(Error::Interrupted { .. })));
        assert_eq!(conversation(&t.app).last().unwrap()["role"], "user");
        assert!(chat::meta(&t.app).contains_key("pending_goal"));
        waja_core::commands::run(&t.app, "/goal clear").await.unwrap();
        assert!(!chat::meta(&t.app).contains_key("pending_goal"));
        assert_eq!(t.model.requests().len(), 2);
    });
}

#[test]
fn model_calls_a_tool_by_function_calling_or_in_text() {
    let native = sse(&[
        event(json!({"reasoning": "why"}), Value::Null),
        event(json!({"content": "\n\n"}), Value::Null), // as some models send ahead of a call; neither is a reply
        event(
            json!({"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "shout", "arguments": "{\"text\""}}]}),
            Value::Null,
        ),
        event(
            json!({"tool_calls": [{"index": 0, "function": {"arguments": ": \"hi\"}"}}]}),
            Value::Null,
        ),
        event(json!({}), json!("tool_calls")),
    ]);
    let call = r#"{"name": "shout", "arguments": {"text": "hi"}}"#;
    let plain = sse(&[
        event(json!({"content": "On it. <tool"}), Value::Null),
        event(json!({"content": format!("_call>\n{call}\n</tool_call>")}), Value::Null),
        event(json!({}), json!("stop")),
    ]);
    let replies = vec![
        native,
        chat_text("it said HI"),
        status(400, "this model does not support tools"),
        plain,
        chat_text("it said <tool_response>\nHI\n</tool_response>"),
    ];
    let t = start(replies, json!({}), Some(with_shout));
    let app = &t.app;
    for model in ["native", "plain"] {
        config::save(app, object(json!({"model": model})), false).unwrap();
        agent::messages(app).borrow_mut().clear();
        t.world.out.take();
        assert_eq!(run(answer(app, "go")), Outcome::Done);
        let all = conversation(app);
        let [system, user, call, result, reply] = all.as_slice() else {
            panic!("five messages: {all:?}")
        };
        assert_eq!(
            (system["role"].as_str(), user["content"].as_str()),
            (Some("system"), Some("go"))
        );
        let arguments: Value =
            serde_json::from_str(call["tool_calls"][0]["function"]["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(arguments, json!({"text": "hi"}));
        assert_eq!(result["content"], "HI");
        assert_eq!(result["tool_call_id"], call["tool_calls"][0]["id"]);
        let ending = if model == "plain" { "HI\n</tool_response>" } else { "HI" };
        assert!(reply["content"].as_str().unwrap().ends_with(ending), "{reply}");
        assert_eq!(call["content"], if model == "plain" { "On it." } else { "" });
        let reasoning = call.get("_extras").and_then(|extras| extras.get("llm.reasoning"));
        assert_eq!(reasoning, (model == "native").then(|| json!("why")).as_ref());
        // replies and steps as they come, then the line
        let shown = t.world.out.take();
        let pattern = format!(r"^(On it\. ?\n)?⬢ hi\nit said [^✔]*\n✔ Done \d\d:\d\d {model} 0s ↻2\n$");
        assert!(Regex::new(&pattern).unwrap().is_match(&shown), "{shown:?}");
    }
    let last = request(&t, 4);
    let told = last["messages"].as_array().unwrap().last().unwrap()["content"].clone();
    assert!(told.as_str().unwrap().contains("<tool_response>\nHI"), "{told}");
    t.model.assert_exhausted();

    // a reply that breaks off is asked for again, whole
    let half = chat_text("Half");
    let cut = Reply {
        cut: Some(first_event_end(&half)),
        ..half
    };
    let t = again(t, &TABLE, &[], vec![cut, chat_text("Whole.")]);
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    let contents: Vec<Value> = conversation(&t.app)[1..].iter().map(|m| m["content"].clone()).collect();
    assert_eq!(contents, [json!("go"), json!("Whole.")]);
    let shown = t.world.out.text();
    assert!(
        Regex::new(r"Half\n.*connection lost.*Trying again.*\nWhole\.\n")
            .unwrap()
            .is_match(&shown),
        "{shown:?}"
    );
    let unknown = run(tools::run(
        &t.app,
        json!({"function": {"name": "none", "arguments": ""}}),
    ))
    .unwrap();
    assert!(unknown.contains("Unknown tool"), "{unknown}");
}

#[test]
fn tool_calls_of_one_reply_run_together_and_keep_their_order() {
    let calls = chat_tool_calls(&[("c1", "nap", r#"{"ms": 50}"#), ("c2", "nap", r#"{"ms": 0}"#)]);
    let t = start(vec![calls, chat_text("rested")], json!({}), Some(with_tools));
    let took = run_paused(async {
        let began = Instant::now();
        assert_eq!(answer(&t.app, "go").await, Outcome::Done);
        began.elapsed()
    });
    assert!(
        took >= Duration::from_millis(50) && took < Duration::from_millis(100),
        "{took:?}"
    );
    let results: Vec<(Value, Value)> = conversation(&t.app)
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| (m["tool_call_id"].clone(), m["content"].clone()))
        .collect();
    assert_eq!(
        results,
        [(json!("c1"), json!("slept 50")), (json!("c2"), json!("slept 0"))]
    );
    // the second ended first: they ran at the same time
    assert_eq!(*t.app.state::<Steps>().ended.borrow(), ["slept 0", "slept 50"]);
}

#[test]
fn a_tool_call_cut_short_still_gets_a_result() {
    let calls = chat_tool_calls(&[("c1", "shout", "{\"text\": \"h")]);
    let t = start(vec![calls, chat_text("ok")], json!({}), Some(with_shout));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    let all = conversation(&t.app);
    let result = all.iter().find(|m| m["role"] == "tool").expect("a result");
    assert!(result["content"].as_str().unwrap().starts_with("Error:"), "{result}");
    let sent = request(&t, 1)["messages"].clone();
    assert!(
        sent.as_array().unwrap().iter().any(|m| m["tool_call_id"] == "c1"),
        "{sent}"
    );
}

/// A hook on `tools::START` that refuses the tool `broken`, also the step of its error.
fn with_broken(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    tools::register(setup, |_| Ok(tool("broken", shout_run)));
    setup.before(&tools::START, 0, |_, call| {
        let (text, name) = &call.args;
        if text == "broken" || name == "broken" {
            return Err(Error::Runtime("no steps for broken".into()));
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn a_tool_that_fails_to_run_leaves_its_error_and_the_model_is_asked_again() {
    let calls = chat_tool_calls(&[("c1", "broken", "{}"), ("c2", "shout", r#"{"text": "hi"}"#)]);
    let t = start(vec![calls, chat_text("ok")], json!({}), Some(with_broken));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    let results: Vec<Value> = conversation(&t.app)
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].clone())
        .collect();
    assert_eq!(results, [json!("Error: no steps for broken"), json!("HI")]);
    assert_eq!(t.model.requests().len(), 2);
    assert_eq!(conversation(&t.app).last().unwrap()["content"], "ok");
}

#[test]
fn a_reply_cut_by_the_network_is_asked_again_three_times() {
    let whole = chat_text("partial");
    let cut = Reply {
        cut: Some(first_event_end(&whole)),
        ..whole
    };
    let t = start(
        vec![cut.clone(), cut.clone(), cut.clone(), cut],
        json!({}),
        Some(with_shout),
    );
    let outcome = run(answer(&t.app, "go"));
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    assert_eq!(t.model.requests().len(), 4);
    let shown = t.world.out.text();
    assert!(
        shown.contains("partial") && shown.contains("Trying again until it answers"),
        "{shown:?}"
    );
    let last = conversation(&t.app).last().cloned().unwrap();
    assert_eq!(
        (last["role"].as_str(), last["content"].as_str()),
        (Some("assistant"), Some("partial"))
    );
}

/// A reply of this text that the provider ends at the output limit.
fn cut_off(text: &str) -> Reply {
    sse(&[
        event(json!({"content": text}), Value::Null),
        event(json!({}), json!("length")),
    ])
}

/// A call of `shout` that the provider ends at the output limit, in the middle of its arguments.
fn call_cut_off(id: &str) -> Reply {
    let function = json!({"name": "shout", "arguments": "{\"text\": \"h"});
    sse(&[
        event(
            json!({"tool_calls": [{"index": 0, "id": id, "type": "function", "function": function}]}),
            Value::Null,
        ),
        event(json!({}), json!("length")),
    ])
}

/// What the assistant said in the conversation, without its calls.
fn replies_kept(app: &App) -> Vec<String> {
    conversation(app)
        .iter()
        .filter(|m| m["role"] == "assistant")
        .map(|m| m["content"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// The last message of a request: its role and its text.
fn last_sent(t: &T, index: usize) -> (String, String) {
    let sent = request(t, index)["messages"]
        .as_array()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    let text = |key: &str| sent[key].as_str().unwrap_or_default().to_string();
    (text("role"), text("content"))
}

#[test]
fn a_reply_cut_at_the_output_limit_goes_on_where_it_stopped() {
    let t = start(
        vec![cut_off("first half"), chat_text("second half")],
        json!({}),
        Some(with_shout),
    );
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(replies_kept(&t.app), ["first half", "second half"]);
    let (role, text) = last_sent(&t, 1);
    assert_eq!(role, "user");
    assert!(text.contains("output token limit"), "{text}");
    let sent = request(&t, 1)["messages"].to_string();
    assert!(sent.contains("first half"), "{sent}");
    let kept = json!(conversation(&t.app)).to_string();
    assert!(
        !kept.contains("output token limit"),
        "the user did not say that: {kept}"
    );
}

#[test]
fn a_reply_cut_at_the_output_limit_three_times_in_a_row_fails() {
    let replies = vec![cut_off("one"), cut_off("two"), cut_off("three"), chat_text("four")];
    let t = start(replies, json!({}), Some(with_shout));
    let outcome = run(answer(&t.app, "go"));
    assert!(
        matches!(&outcome, Outcome::Failed(why) if why.to_string().contains("output limit")),
        "{outcome:?}"
    );
    assert_eq!(t.model.requests().len(), 3);
    assert_eq!(replies_kept(&t.app), ["one", "two", "three"]);
}

#[test]
fn calls_cut_at_the_output_limit_three_times_in_a_row_fail_and_each_has_a_result() {
    let replies = vec![
        call_cut_off("c1"),
        call_cut_off("c2"),
        call_cut_off("c3"),
        chat_text("four"),
    ];
    let t = start(replies, json!({}), Some(with_shout));
    let outcome = run(answer(&t.app, "go"));
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    assert_eq!(t.model.requests().len(), 3);
    let (role, text) = last_sent(&t, 1);
    assert_eq!(role, "user");
    assert!(text.contains("output token limit"), "{text}");
    assert!(unanswered(&conversation(&t.app)).is_empty());
}

/// Runs of the tool `mark`, which needs no arguments.
#[derive(Default)]
struct Marks(Cell<u32>);

fn mark_run(app: &App, _: Settings) -> LocalBoxFuture<'_, Result<ToolResult>> {
    app.state::<Marks>().0.set(app.state::<Marks>().0.get() + 1);
    Box::pin(async { Ok(ToolResult::text("marked")) })
}

fn with_mark(setup: &mut Setup) -> Result<()> {
    tools::register(setup, |_| Ok(tool("mark", mark_run)));
    Ok(())
}

#[test]
fn a_call_cut_before_its_arguments_does_not_run_and_the_whole_ones_before_it_do() {
    let call = |index: u32, id: &str| {
        let function = json!({"name": "mark", "arguments": ""});
        json!({"index": index, "id": id, "type": "function", "function": function})
    };
    let calls = event(json!({"tool_calls": [call(0, "c1"), call(1, "c2")]}), Value::Null);
    let cut = sse(&[calls.clone(), event(json!({}), json!("length"))]);
    let whole = sse(&[calls, event(json!({}), json!("tool_calls"))]);
    for (reply, runs) in [(cut, 1), (whole, 2)] {
        let t = start(vec![reply, chat_text("ok")], json!({}), Some(with_mark));
        assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
        assert_eq!(t.app.state::<Marks>().0.get(), runs);
        let results: Vec<String> = conversation(&t.app)
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(results[0], "marked");
        assert_eq!(results[1].starts_with("Error:"), runs == 1, "{results:?}");
    }
}

#[test]
fn a_whole_step_between_replies_that_were_cut_starts_the_count_again() {
    let replies = vec![
        cut_off("one"),
        cut_off("two"),
        chat_tool_calls(&[("c1", "shout", r#"{"text": "hi"}"#)]),
        cut_off("three"),
        cut_off("four"),
        chat_text("five"),
    ];
    let t = start(replies, json!({}), Some(with_shout));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(t.model.requests().len(), 6);
    let (role, text) = last_sent(&t, 3);
    assert_eq!(
        (role.as_str(), text.as_str()),
        ("tool", "HI"),
        "no reminder after a whole step"
    );
}

/// Messages of the user that wait to join the turn.
#[derive(Default)]
struct Steering(RefCell<Vec<String>>);

/// `shout`, and one waiting message at a time joins behind a step.
fn with_steering(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.after_async(&agent::MORE, 0, |app, call| {
        Box::pin(async move {
            if let (Some(text), Some(more)) = (app.state::<Steering>().0.borrow_mut().pop(), call.result.as_mut()) {
                more.push(text);
            }
            Ok(())
        })
    });
    Ok(())
}

#[test]
fn a_message_that_joins_starts_the_count_of_cut_replies_again() {
    let replies = vec![
        cut_off("one"),
        cut_off("two"),
        cut_off("three"),
        cut_off("four"),
        chat_text("five"),
    ];
    let t = start(replies, json!({}), Some(with_steering));
    *t.app.state::<Steering>().0.borrow_mut() = vec!["b".into(), "a".into()];
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(t.model.requests().len(), 5);
    assert_eq!(last_sent(&t, 1), ("user".into(), "a".into()));
}

/// One whole call of `shout`.
fn shouting(id: &str) -> Reply {
    chat_tool_calls(&[(id, "shout", r#"{"text": "hi"}"#)])
}

#[test]
fn the_last_step_of_a_limited_turn_asks_for_a_report_and_offers_the_same_tools() {
    let t = start(
        vec![shouting("c1"), chat_text("what I did")],
        json!({"steps": 2}),
        Some(with_shout),
    );
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(last_sent(&t, 0), ("user".into(), "go".into()));
    let (role, text) = last_sent(&t, 1);
    assert_eq!(role, "user");
    assert!(text.contains("last step"), "{text}");
    assert_eq!(request(&t, 1)["tools"], request(&t, 0)["tools"]);
    assert!(!json!(conversation(&t.app)).to_string().contains("last step"));
}

#[test]
fn a_call_in_the_last_step_does_not_run_and_the_turn_says_why_it_stopped() {
    let t = start(
        vec![shouting("c1"), shouting("c2"), chat_text("more")],
        json!({"steps": 2}),
        Some(with_tools),
    );
    let outcome = run(answer(&t.app, "go"));
    assert!(
        matches!(&outcome, Outcome::Failed(why) if why.contains("limit of 2 steps")),
        "{outcome:?}"
    );
    assert_eq!(t.model.requests().len(), 2);
    assert_eq!(t.app.state::<Steps>().begun.get(), 1);
    let all = conversation(&t.app);
    assert!(unanswered(&all).is_empty());
    let last = all.last().unwrap()["content"].as_str().unwrap();
    assert!(
        last.starts_with("Error:") && last.contains("limit of 2 steps"),
        "{last}"
    );
}

#[test]
fn a_turn_without_a_limit_is_never_told_of_a_last_step() {
    // each says something else: a model that repeats itself is stopped for that
    let shout = |n: u32| chat_tool_calls(&[(&format!("c{n}"), "shout", &json!({"text": n.to_string()}).to_string())]);
    let mut replies: Vec<Reply> = (0..12).map(shout).collect();
    replies.push(chat_text("ok"));
    let t = start(replies, json!({}), Some(with_shout));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(t.model.requests().len(), 13);
    assert!((0..13).all(|n| !request(&t, n)["messages"].to_string().contains("last step")));
}

#[test]
fn a_message_that_joins_starts_the_count_of_steps_again() {
    let t = start(
        vec![chat_text("one"), chat_text("two")],
        json!({"steps": 1}),
        Some(with_steering),
    );
    *t.app.state::<Steering>().0.borrow_mut() = vec!["a".into()];
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(replies_kept(&t.app), ["one", "two"]);
}

#[test]
fn a_reply_cut_in_the_last_step_ends_the_turn_at_the_limit() {
    let t = start(
        vec![cut_off("half"), chat_text("rest")],
        json!({"steps": 1}),
        Some(with_shout),
    );
    let outcome = run(answer(&t.app, "go"));
    assert!(
        matches!(&outcome, Outcome::Failed(why) if why.contains("limit of 1 step")),
        "{outcome:?}"
    );
    assert_eq!(t.model.requests().len(), 1);
}

#[test]
fn a_limit_of_steps_that_is_no_whole_number_is_refused_before_a_request() {
    for wrong in [json!(0), json!(-1), json!("5"), json!(1.5)] {
        let t = start(vec![chat_text("ok")], json!({"steps": wrong}), Some(with_shout));
        let outcome = run(answer(&t.app, "go"));
        assert!(
            matches!(&outcome, Outcome::Failed(why) if why.contains("steps must be")),
            "{outcome:?}"
        );
        assert!(t.model.requests().is_empty());
    }
}

#[test]
fn a_role_has_its_own_limit_of_steps() {
    let config = json!({"steps": 9, "roles": {"brief": {"prompt": "be brief", "steps": 1}}});
    let t = start(vec![chat_text("ok"), chat_text("ok")], config, Some(with_shout));
    run(async {
        waja_core::commands::run(&t.app, "/role brief look").await.unwrap();
        waja_core::commands::run(&t.app, "/build go").await.unwrap();
    });
    assert!(last_sent(&t, 0).1.contains("last step"));
    assert!(!last_sent(&t, 1).1.contains("last step"));
}

#[test]
fn a_goal_that_reaches_the_limit_of_steps_stays_to_be_resumed() {
    let t = start(
        vec![
            chat_text("draft"),
            chat_text(r#"{"verdict":"continue","reason":"tests missing","next_step":"run them"}"#),
        ],
        json!({"steps": 1}),
        None,
    );
    run(async {
        let failed = waja_core::commands::run(&t.app, "/goal do this").await;
        assert!(failed.is_err_and(|e| e.to_string().contains("limit of 1 step")));
        t.world.out.take();
        waja_core::commands::run(&t.app, "/goal").await.unwrap();
    });
    assert!(t.world.out.text().contains("do this"));
    assert_eq!(t.model.requests().len(), 2);
}

#[test]
fn an_empty_reply_is_asked_for_again_and_leaves_nothing_behind() {
    let thought = sse(&[
        event(json!({"reasoning": "hm"}), Value::Null),
        event(json!({"content": "\n"}), json!("stop")),
    ]);
    let t = start(vec![thought, chat_text("here")], json!({}), Some(with_shout));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(replies_kept(&t.app), ["here"]);
    let (role, text) = last_sent(&t, 1);
    assert_eq!(role, "user");
    assert!(text.contains("no visible"), "{text}");
}

#[test]
fn an_empty_reply_three_times_in_a_row_fails() {
    let replies = vec![chat_text(""), chat_text(""), chat_text(""), chat_text("four")];
    let t = start(replies, json!({}), Some(with_shout));
    let outcome = run(answer(&t.app, "go"));
    assert!(
        matches!(&outcome, Outcome::Failed(why) if why.to_string().contains("empty")),
        "{outcome:?}"
    );
    assert_eq!(t.model.requests().len(), 3);
    assert!(replies_kept(&t.app).is_empty());
}

#[test]
fn a_draft_of_a_goal_cut_at_the_output_limit_is_not_reviewed() {
    let t = start(
        vec![
            cut_off("half a draft"),
            chat_text("whole answer"),
            chat_text(r#"{"verdict":"done","reason":"all present"}"#),
        ],
        json!({}),
        None,
    );
    run(async {
        waja_core::commands::run(&t.app, "/goal do this").await.unwrap();
    });
    assert_eq!(t.model.requests().len(), 3);
    assert_eq!(replies_kept(&t.app), ["whole answer"]);
    let (role, text) = last_sent(&t, 1);
    assert_eq!(role, "user");
    assert!(text.contains("discarded"), "{text}");
}

#[test]
fn an_interrupt_keeps_what_was_said_and_closes_every_call() {
    let calls = chat_tool_calls(&[("c1", "wait", "{}"), ("c2", "shout", r#"{"text": "hi"}"#)]);
    let t = start(vec![calls, chat_text("fine")], json!({}), Some(with_tools));
    let app = &t.app;
    run(async {
        let me = app.clone();
        let turn = tokio::task::spawn_local(async move { answer(&me, "go").await });
        until(|| app.state::<Steps>().begun.get() == 2).await;
        assert!(kernel::interrupt(app));
        assert_eq!(turn.await.unwrap(), Outcome::Interrupted);
    });
    let results: Vec<Value> = conversation(app)
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| m["content"].clone())
        .collect();
    assert_eq!(results, [json!(INTERRUPTED), json!("HI")]);
    assert_eq!(t.model.requests().len(), 1, "the model is not asked again");
    assert_eq!(run(answer(app, "next")), Outcome::Done);
    let sent = request(&t, 1)["messages"].as_array().unwrap().clone();
    let answered: Vec<&Value> = sent.iter().filter_map(|m| m.get("tool_call_id")).collect();
    for message in &sent {
        for call in message["tool_calls"].as_array().into_iter().flatten() {
            assert!(answered.contains(&&call["id"]), "{call} has no result");
        }
    }
}

/// Interrupts the turn as soon as a piece of a reply arrives.
fn interrupt_on_stream(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.after(&agent::STREAM, 0, |app, _| {
        kernel::interrupt(app);
        Ok(())
    });
    Ok(())
}

#[test]
fn a_reply_interrupted_while_it_streams_keeps_what_was_said() {
    let t = start(Vec::new(), json!({}), Some(interrupt_on_stream));
    let reply = sse(&[
        event(json!({"content": "so far"}), Value::Null),
        event(json!({"content": " and more"}), Value::Null),
        event(json!({}), json!("stop")),
    ]);
    let bytes = first_event_end(&reply);
    script_chunked(&t, vec![reply], bytes);
    assert_eq!(run(answer(&t.app, "go")), Outcome::Interrupted);
    let last = conversation(&t.app).last().cloned().unwrap();
    assert_eq!(
        (last["role"].as_str(), last["content"].as_str()),
        (Some("assistant"), Some("so far"))
    );
}

#[test]
fn chat_is_saved_with_the_first_message_and_loads_again_with_its_conversation() {
    let t = start(vec![chat_text("hi there")], json!({}), Some(with_shout));
    chat::new(&t.app, "").unwrap();
    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    assert_eq!(run(answer(&t.app, "hello")), Outcome::Done);
    let kept = conversation(&t.app);
    assert_eq!(kept.len(), 3);
    let file = chat::folder(&t.app, "").unwrap().join("messages.jsonl");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let t = again(t, &TABLE, &[], Vec::new());
    assert!(conversation(&t.app).is_empty());
    chat::load(&t.app, &id, false).unwrap();
    assert_eq!(conversation(&t.app), kept);
}

/// A chat on disk that is not open, with these lines as its `messages.jsonl`.
fn stored(t: &T, id: &str, text: &str) -> std::path::PathBuf {
    chat::write(&t.app, &chat::fresh(&t.app, id), &[], Some(&[])).unwrap();
    let file = chat::folder(&t.app, id).unwrap().join("messages.jsonl");
    fs::write(&file, text).unwrap();
    file
}

fn lines(messages: &[Value]) -> String {
    messages.iter().map(|m| format!("{m}\n")).collect()
}

#[test]
fn a_torn_last_line_is_dropped_on_resume() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let whole = [
        json!({"role": "system", "content": "s"}),
        json!({"role": "user", "content": "hi"}),
        json!({"role": "assistant", "content": "hello"}),
    ];
    let file = stored(&t, "torn", &format!("{}{{\"role\": \"assis", lines(&whole)));
    chat::load(&t.app, "torn", false).unwrap();
    assert_eq!(conversation(&t.app), whole);
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(text.lines().count(), 3);
}

#[test]
fn a_torn_last_line_is_no_error_for_check_and_nothing_changes() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let before = format!(
        "{}{{\"role\": \"assis",
        lines(&[json!({"role": "user", "content": "hi"})])
    );
    let file = stored(&t, "torn", &before);
    chat::load(&t.app, "torn", true).unwrap();
    assert_eq!(fs::read(&file).unwrap(), before.as_bytes());
    assert!(conversation(&t.app).is_empty());
}

#[test]
fn an_invalid_line_is_refused() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    for text in [
        "{\"role\": \"user\"}\n",
        "{\"content\": \"x\"}\n",
        "[1]\n",
        "{\"role\": \"user\", \"cont\n{\"role\": \"user\", \"content\": \"x\"}\n",
        "{\"role\": 1, \"content\": \"x\"}",
    ] {
        stored(&t, "bad", text);
        let error = chat::load(&t.app, "bad", true).unwrap_err();
        assert_eq!(error.to_string(), "Invalid messages for chat bad", "{text:?}");
    }
}

#[test]
fn a_call_left_without_a_result_gets_one_on_resume() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let calls = json!([
        {"id": "c1", "type": "function", "function": {"name": "shout", "arguments": "{}"}},
        {"id": "c2", "type": "function", "function": {"name": "shout", "arguments": "{}"}},
    ]);
    let stored_messages = [
        json!({"role": "system", "content": "s"}),
        json!({"role": "user", "content": "hi"}),
        json!({"role": "assistant", "content": "", "tool_calls": calls}),
        json!({"role": "tool", "tool_call_id": "c1", "content": "ONE"}),
        json!({"role": "user", "content": "and?"}),
    ];
    let file = stored(&t, "open", &lines(&stored_messages));
    chat::load(&t.app, "open", false).unwrap();
    let ended = json!({"role": "tool", "tool_call_id": "c2", "content": ENDED});
    let mut expected = stored_messages.to_vec();
    expected.insert(4, ended);
    assert_eq!(conversation(&t.app), expected);
    assert_eq!(fs::read_to_string(&file).unwrap(), lines(&expected));
    assert_eq!(ENDED, "[The session ended before this tool finished.]");
}

#[test]
fn idle_refuses_while_a_message_is_answered() {
    let calls = chat_tool_calls(&[("c1", "wait", "{}")]);
    let t = start(vec![calls], json!({}), Some(with_tools));
    let app = &t.app;
    run(async {
        let me = app.clone();
        let turn = tokio::task::spawn_local(async move { answer(&me, "go").await });
        until(|| app.state::<Steps>().begun.get() == 1).await;
        let refused = agent::idle(app).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "A message is being answered. Press Ctrl+C to interrupt it first."
        );
        assert!(matches!(refused, Error::Runtime(_)));
        kernel::interrupt(app);
        assert_eq!(turn.await.unwrap(), Outcome::Interrupted);
    });
    agent::idle(app).unwrap();
}

#[derive(Default)]
struct Gate(tokio::sync::Notify);

#[test]
fn idle_refuses_while_other_work_runs_and_ready_waits_for_it() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let app = &t.app;
    run(async {
        let me = app.clone();
        let work = tokio::task::spawn_local(async move {
            agent::work(&me, |app| {
                Box::pin(async move {
                    agent::idle(app)?; // the task that works may change the conversation
                    app.state::<Gate>().0.notified().await;
                    Ok(())
                })
            })
            .await
        });
        tokio::task::yield_now().await;
        let refused = agent::idle(app).unwrap_err();
        assert_eq!(refused.to_string(), "The agent is working on the conversation");
        let me = app.clone();
        let ready = tokio::task::spawn_local(async move { agent::ready(&me).await });
        tokio::task::yield_now().await;
        assert!(!ready.is_finished());
        app.state::<Gate>().0.notify_one();
        work.await.unwrap().unwrap();
        ready.await.unwrap().unwrap();
    });
    agent::idle(app).unwrap();
}

#[test]
fn go_on_needs_a_conversation_and_asks_the_model_again() {
    let t = start(vec![chat_text("again")], json!({}), Some(with_shout));
    let refused = run(agent::go_on(&t.app, "")).unwrap_err();
    assert_eq!(refused.to_string(), "There is no conversation to go on with");
    agent::keep(&t.app, object(json!({"role": "system", "content": "s"}))).unwrap();
    agent::keep(&t.app, object(json!({"role": "user", "content": "hi"}))).unwrap();
    run(async {
        waja_core::commands::run(&t.app, "/continue").await.unwrap();
        kernel::answered(&t.app).await.unwrap();
    });
    let all = conversation(&t.app);
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[2]["content"], "again");
}

/// The sections a test hands the agent, in order.
#[derive(Default)]
struct Parts(RefCell<Vec<(String, String)>>);

fn with_sections(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.after(&agent::SECTIONS, 0, |app, call| {
        let parts = app.state::<Parts>().0.borrow().clone();
        if let Some(list) = call.result.as_mut() {
            list.clear(); // only the sections of the test, not those of the bundled modules
            for (name, text) in parts {
                agent::put(list, &name, &text);
            }
        }
        Ok(())
    });
    Ok(())
}

#[test]
fn sections_that_change_are_told_once() {
    let replies = vec![chat_text("one"), chat_text("two"), chat_text("three")];
    let t = start(replies, json!({}), Some(with_sections));
    let app = &t.app;
    let set = |parts: &[(&str, &str)]| {
        *app.state::<Parts>().0.borrow_mut() = parts.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect();
    };
    set(&[("place", "old"), ("gone", "soon")]);
    assert_eq!(agent::sections(app).unwrap().len(), 2);
    chat::new(app, "").unwrap();
    assert_eq!(run(answer(app, "first")), Outcome::Done);
    let system = conversation(app)[0]["content"].as_str().unwrap().to_string();
    let prompt = config::prompt(app, "system").unwrap();
    assert_eq!(
        system,
        format!(
            "{prompt}{}{}",
            agent::section("place", "old"),
            agent::section("gone", "soon")
        )
    );
    assert_eq!(agent::section("a", "b"), "\n\n<a>\nb\n</a>");
    let sum = |text: &str| sha256_hex(text.as_bytes())[..16].to_string();
    assert_eq!(
        chat::meta(app)["sections"],
        json!({"place": sum("old"), "gone": sum("soon")})
    );

    set(&[("place", "new")]);
    assert_eq!(run(answer(app, "second")), Outcome::Done);
    let sent = request(&t, 1)["messages"].as_array().unwrap().clone();
    let changed = format!(
        "{}{}",
        CHANGED.replace("{name}", "place"),
        agent::section("place", "new")
    );
    let gone = GONE.replace("{name}", "gone");
    assert_eq!(
        sent.last().unwrap()["content"],
        json!([
            {"type": "text", "text": "second"},
            {"type": "text", "text": changed},
            {"type": "text", "text": gone},
        ])
    );
    let projected = sent[0]["content"].as_str().unwrap();
    assert!(projected.starts_with(&format!("{system}\n\n<model_identity>")));
    assert!(projected.contains("\n\n<tool_guidance>"));
    assert_eq!(
        sent[0],
        request(&t, 0)["messages"][0],
        "stable system and tool guidance"
    );
    assert_eq!(chat::meta(app)["sections"], json!({"place": sum("new")}));
    assert_eq!(
        CHANGED,
        "The <{name}> section of your system prompt changed. This replaces the earlier one:"
    );
    assert_eq!(GONE, "The <{name}> section of your system prompt no longer applies.");

    assert_eq!(run(answer(app, "third")), Outcome::Done);
    let sent = request(&t, 2)["messages"].as_array().unwrap().clone();
    assert_eq!(sent.last().unwrap()["content"], "third");
}

fn with_life(setup: &mut Setup) -> Result<()> {
    crate::chat::life(setup)?;
    with_tools(setup)
}

#[test]
fn a_reload_during_a_turn_closes_the_open_call_and_goes_on_afterwards() {
    let calls = chat_tool_calls(&[("c1", "wait", "{}")]);
    let t = start(vec![calls], json!({}), Some(with_life));
    let app = &t.app;
    chat::new(app, "").unwrap();
    let id = chat::meta(app)["id"].as_str().unwrap().to_string();
    run(async {
        let me = app.clone();
        let turn = tokio::task::spawn_local(async move { answer(&me, "go").await });
        until(|| app.state::<Steps>().begun.get() == 1).await;
        commands::reload(app, "").unwrap();
        kernel::interrupt(app);
        turn.await.unwrap();
    });
    assert_eq!(
        crate::chat::restarts(app),
        [vec!["resume".to_string(), id, "continue reloaded".to_string()]]
    );
    let closed = format!("[{RELOADED}. What the tools had running has ended.]");
    let first = conversation(app)
        .into_iter()
        .find(|m| m["role"] == "tool")
        .expect("a result");
    assert_eq!(first, json!({"role": "tool", "tool_call_id": "c1", "content": closed}));
    let file = chat::folder(app, "").unwrap().join("messages.jsonl");
    assert!(
        fs::read_to_string(file)
            .unwrap()
            .contains("What the tools had running has ended.")
    );
    assert!(t.world.out.text().contains(RELOADED));
    assert_eq!(
        RELOADED,
        "Waja was reloaded: extensions, skills, context files and settings are read again"
    );
}

#[test]
fn restart_keeps_the_old_file_and_note_tells_the_model() {
    let t = start(vec![chat_text("seen")], json!({}), Some(with_shout));
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::save(app).unwrap();
    agent::keep(app, object(json!({"role": "system", "content": "s"}))).unwrap();
    let start_with = vec![object(json!({"role": "system", "content": "fresh"}))];
    agent::restart(app, start_with.clone()).unwrap();
    agent::restart(app, start_with.clone()).unwrap();
    let folder = chat::folder(app, "").unwrap();
    assert_eq!(
        fs::read_to_string(folder.join("messages.1.jsonl")).unwrap(),
        lines(&[json!({"role": "system", "content": "s"})])
    );
    assert!(folder.join("messages.2.jsonl").is_file());
    assert_eq!(
        fs::read_to_string(folder.join("messages.jsonl")).unwrap(),
        lines(&[json!({"role": "system", "content": "fresh"})])
    );
    assert_eq!(conversation(app), [json!({"role": "system", "content": "fresh"})]);
    agent::note(app, "/thing", "\x1b[1mdone\x1b[0m ").unwrap(); // outside a session it is only answered
    assert!(t.world.out.text().contains("done"));
    assert_eq!(run(answer(app, "go")), Outcome::Done);
    let sent = request(&t, 0)["messages"].as_array().unwrap().clone();
    // the new conversation did not note the sections of the bundled modules: they are told now
    let content = sent.last().unwrap()["content"].as_array().unwrap().clone();
    assert_eq!(content[0], json!({"type": "text", "text": "go"}));
    let told: Vec<&str> = content[1..].iter().map(|part| part["text"].as_str().unwrap()).collect();
    assert_eq!(told.len(), 3, "{told:?}");
    for (told, name) in told.iter().zip(["cwd", "environment", "date"]) {
        assert!(told.starts_with(&CHANGED.replace("{name}", name)), "{told}");
    }
}

#[test]
fn a_note_in_the_session_is_told_with_the_next_message() {
    let t = start(vec![chat_text("seen")], json!({}), Some(with_shout));
    let app = &t.app;
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(app)).unwrap();
    agent::note(app, "/thing", "\x1b[1mdone\x1b[0m \n").unwrap();
    assert!(chat::events(app).contains(&chat::Event {
        kind: "in".into(),
        text: "/thing".into()
    }));
    assert_eq!(run(answer(app, "go")), Outcome::Done);
    let sent = request(&t, 0)["messages"].as_array().unwrap().clone();
    assert_eq!(
        sent.last().unwrap()["content"],
        json!([
            {"type": "text", "text": "go"},
            {"type": "text", "text": "The user ran `/thing`:\ndone"},
        ])
    );
}

#[test]
fn a_complete_last_line_without_a_line_feed_stays_and_gets_one() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let whole = [
        json!({"role": "system", "content": "s"}),
        json!({"role": "user", "content": "hi"}),
    ];
    let text = lines(&whole);
    let file = stored(&t, "nofeed", text.trim_end_matches('\n'));
    chat::load(&t.app, "nofeed", false).unwrap();
    assert_eq!(conversation(&t.app), whole);
    assert_eq!(fs::read_to_string(&file).unwrap(), text);
}

/// Fails once, the first time it is asked to.
#[derive(Default)]
struct Once(Cell<bool>);

fn once(app: &App) -> Result<()> {
    if app.state::<Once>().0.replace(true) {
        Ok(())
    } else {
        Err(Error::Runtime("refused once".into()))
    }
}

fn fail_quiet_state(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.after(
        &agent::STATE,
        0,
        |app, call| if call.args.is_empty() { once(app) } else { Ok(()) },
    );
    Ok(())
}

fn fail_group(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.before(&tools::GROUP, 0, |app, _| once(app));
    Ok(())
}

/// The calls of the conversation without a result.
fn unanswered(messages: &[Value]) -> Vec<Value> {
    let answered: Vec<&Value> = messages.iter().filter_map(|m| m.get("tool_call_id")).collect();
    messages
        .iter()
        .flat_map(|m| m["tool_calls"].as_array().cloned().unwrap_or_default())
        .filter(|call| !answered.contains(&&call["id"]))
        .collect()
}

#[test]
fn a_step_that_ends_early_still_answers_every_call() {
    for extra in [fail_quiet_state as fn(&mut Setup) -> Result<()>, fail_group] {
        let calls = chat_tool_calls(&[("c1", "shout", r#"{"text": "a"}"#), ("c2", "shout", r#"{"text": "b"}"#)]);
        let t = start(vec![calls, chat_text("fine")], json!({}), Some(extra));
        assert_eq!(run(answer(&t.app, "go")), Outcome::Failed("refused once".into()));
        let results: Vec<Value> = conversation(&t.app)
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].clone())
            .collect();
        assert_eq!(results, [json!("Error: refused once"), json!("Error: refused once")]);
        assert_eq!(run(answer(&t.app, "next")), Outcome::Done);
        let sent = request(&t, 1)["messages"].as_array().unwrap().clone();
        assert!(unanswered(&sent).is_empty(), "{sent:?}");
    }
}

fn fail_first_result(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.before(&agent::KEEP, 0, |app, call| {
        if call.args.get("tool_call_id") == Some(&json!("c1")) {
            once(app)
        } else {
            Ok(())
        }
    });
    Ok(())
}

#[test]
fn a_result_that_cannot_be_kept_stops_no_other() {
    let calls = chat_tool_calls(&[("c1", "shout", r#"{"text": "a"}"#), ("c2", "shout", r#"{"text": "b"}"#)]);
    let t = start(vec![calls], json!({}), Some(fail_first_result));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Failed("refused once".into()));
    let results: Vec<(Value, Value)> = conversation(&t.app)
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(|m| (m["tool_call_id"].clone(), m["content"].clone()))
        .collect();
    assert_eq!(results, [(json!("c1"), json!("A")), (json!("c2"), json!("B"))]);
}

/// A chat on disk with these bytes as its `messages.jsonl`.
fn stored_bytes(t: &T, id: &str, bytes: &[u8]) -> std::path::PathBuf {
    let file = stored(t, id, "");
    fs::write(&file, bytes).unwrap();
    file
}

fn refused_and_left_as_it_is(t: &T, id: &str, bytes: &[u8]) {
    let file = stored_bytes(t, id, bytes);
    for check in [true, false] {
        let error = chat::load(&t.app, id, check).unwrap_err().to_string();
        assert_eq!(error, format!("Invalid messages for chat {id}"));
        assert_eq!(fs::read(&file).unwrap(), bytes, "check {check}");
    }
    assert!(conversation(&t.app).is_empty());
}

#[test]
fn bytes_that_are_no_text_in_the_middle_of_a_file_are_refused_and_it_stays() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let first = lines(&[json!({"role": "system", "content": "s"})]);
    let last = lines(&[json!({"role": "user", "content": "hi"})]);
    let bad = b"{\"role\":\"user\",\"content\":\"a\xff\xfeb\"}\n";
    let join = |parts: &[&[u8]]| parts.concat();
    // a whole file
    refused_and_left_as_it_is(&t, "whole", &join(&[first.as_bytes(), bad, last.as_bytes()]));
    // with a last line that is torn too
    let torn = b"{\"role\": \"assis";
    refused_and_left_as_it_is(&t, "torn", &join(&[first.as_bytes(), bad, last.as_bytes(), torn]));
    // with a call that has no result, which a load would repair by writing the file again
    let call = lines(&[json!({"role": "assistant", "content": "", "tool_calls": [
        {"id": "c1", "type": "function", "function": {"name": "shout", "arguments": "{}"}}]})]);
    refused_and_left_as_it_is(&t, "call", &join(&[first.as_bytes(), call.as_bytes(), bad]));
    refused_and_left_as_it_is(&t, "calls", &join(&[first.as_bytes(), bad, call.as_bytes()]));
}

#[test]
fn a_last_line_torn_inside_a_character_is_left_out() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    let whole = [
        json!({"role": "system", "content": "s"}),
        json!({"role": "user", "content": "hi"}),
    ];
    let mut bytes = lines(&whole).into_bytes();
    bytes.extend_from_slice(b"{\"role\":\"user\",\"content\":\"");
    bytes.extend_from_slice(&"ก".as_bytes()[..2]);
    let file = stored_bytes(&t, "cut", &bytes);
    chat::load(&t.app, "cut", false).unwrap();
    assert_eq!(conversation(&t.app), whole);
    assert_eq!(fs::read_to_string(&file).unwrap(), lines(&whole));
}

#[test]
fn a_continue_is_told_as_what_the_user_ran() {
    let t = start(vec![chat_text("again")], json!({}), Some(with_shout));
    let app = &t.app;
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(kernel::start(app)).unwrap();
    agent::keep(app, object(json!({"role": "system", "content": "s"}))).unwrap();
    agent::keep(app, object(json!({"role": "user", "content": "hi"}))).unwrap();
    run(async {
        waja_core::commands::run(app, "/continue").await.unwrap();
        kernel::answered(app).await.unwrap();
        until(|| !t.model.requests().is_empty()).await;
    });
    let sent = request(&t, 0)["messages"].as_array().unwrap().clone();
    let told = sent.last().unwrap()["content"][0].clone(); // the sections that changed come behind it
    assert_eq!(told, json!({"type": "text", "text": "The user ran `/continue`:"}));
    assert_eq!(agent::ran("/continue", ""), "The user ran `/continue`:");
    assert_eq!(
        agent::ran("/thing", "\x1b[1mdone\x1b[0m \n"),
        "The user ran `/thing`:\ndone"
    );
}
