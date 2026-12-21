use serde_json::{Value, json};
use waja_ai_replay::{chat_text, chat_tool_calls, sse};
use waja_core::hooks::Setup;
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_ext::progress::{self, BEGIN, WIDE};
use waja_util::Result;
use waja_util::time::local_time;

use crate::agent::{Steps, answer, event, until, with_shout, with_tools};
use crate::support::{run_paused, start};

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

#[test]
fn a_turn_is_shown_as_plain_lines() {
    let calls = chat_tool_calls(&[("c1", "shout", r#"{"text": "hi"}"#)]);
    let t = start(vec![calls, chat_text("done")], json!({}), Some(with_shout));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    let shown = t.world.out.text();
    let shown = lines(&shown);
    assert!(shown.contains(&"⬢ hi"), "{shown:?}");
    assert!(shown.contains(&"done"), "{shown:?}");
    assert!(shown.last().unwrap().starts_with("✔ Done"), "{shown:?}");
}

fn skip_begin(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.before(&BEGIN, 0, |_, call| {
        call.result = Some(());
        Ok(())
    });
    Ok(())
}

#[test]
fn nothing_is_shown_when_begin_is_skipped() {
    let calls = chat_tool_calls(&[("c1", "shout", r#"{"text": "hi"}"#)]);
    let t = start(vec![calls, chat_text("done")], json!({}), Some(skip_begin));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn spans_read_as_minutes_and_seconds() {
    assert_eq!(progress::span(42.9), "42s");
    assert_eq!(progress::span(125.0), "2m 5s");
    assert_eq!(progress::span(0.0), "0s");
    assert_eq!(WIDE, 400);
}

#[test]
fn a_failed_tool_shows_its_row() {
    let calls = chat_tool_calls(&[("c1", "fail", "{}")]);
    let t = start(vec![calls, chat_text("so")], json!({}), Some(with_tools));
    assert_eq!(run(answer(&t.app, "go")), Outcome::Done);
    let shown = t.world.out.text();
    let shown = lines(&shown);
    assert!(shown.contains(&"⬢ fail"), "{shown:?}");
    assert!(shown.contains(&"▲ bad thing"), "{shown:?}");
}

#[test]
fn an_interrupted_turn_ends_with_its_line() {
    let calls = chat_tool_calls(&[("c1", "wait", "{}")]);
    let t = start(vec![calls], json!({}), Some(with_tools));
    let app = &t.app;
    run(async {
        let me = app.clone();
        let turn = tokio::task::spawn_local(async move { answer(&me, "go").await });
        until(|| app.state::<Steps>().begun.get() == 1).await;
        kernel::interrupt(app);
        assert_eq!(turn.await.unwrap(), Outcome::Interrupted);
    });
    let shown = t.world.out.text();
    assert!(lines(&shown).last().unwrap().starts_with("■ Interrupted"), "{shown:?}");
    assert!(!shown.contains('▲'), "{shown:?}");
}

#[test]
fn a_failed_turn_ends_with_its_line() {
    let t = start(Vec::new(), json!({}), Some(with_shout));
    assert!(matches!(run(answer(&t.app, "go")), Outcome::Failed(_)));
    let shown = t.world.out.text();
    assert!(lines(&shown).last().unwrap().starts_with("▲ Failed"), "{shown:?}");
}

#[test]
fn the_line_tells_the_time_the_model_the_span_and_the_tokens() {
    let usage = |sent: u64, received: u64| json!({"choices": [], "usage": {"prompt_tokens": sent, "completion_tokens": received}});
    let nap = sse(&[
        event(
            json!({"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "nap", "arguments": "{\"ms\": 65000}"}}]}),
            Value::Null,
        ),
        event(json!({}), json!("tool_calls")),
        usage(1000, 20),
    ]);
    let done = sse(&[
        event(json!({"content": "ok"}), Value::Null),
        event(json!({}), json!("stop")),
        usage(1234, 36),
    ]);
    let t = start(vec![nap, done], json!({"model": "org/big"}), Some(with_tools));
    assert_eq!(run_paused(answer(&t.app, "go")), Outcome::Done);
    let when = local_time(t.app.now());
    let expected = format!("✔ Done {:02}:{:02} big 1m 5s ↻2 ↑2.2K ↓56", when.hour, when.minute);
    let shown = t.world.out.text();
    assert_eq!(lines(&shown).last().copied(), Some(expected.as_str()), "{shown:?}");
}

/// Fails once, the first time it is asked to.
#[derive(Default)]
struct Once(std::cell::Cell<bool>);

fn once(app: &waja_core::App) -> Result<()> {
    if app.state::<Once>().0.replace(true) {
        Ok(())
    } else {
        Err(waja_util::Error::Runtime("refused once".into()))
    }
}

fn fail_work_once(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.before(&waja_ext::agent::WORK, 0, |app, _| once(app));
    Ok(())
}

fn fail_begin_once(setup: &mut Setup) -> Result<()> {
    with_shout(setup)?;
    setup.before(&BEGIN, 0, |app, _| once(app));
    Ok(())
}

#[test]
fn a_work_that_failed_before_it_began_leaves_the_next_turn_shown() {
    for extra in [fail_work_once as fn(&mut Setup) -> Result<()>, fail_begin_once] {
        let calls = chat_tool_calls(&[("c1", "shout", r#"{"text": "hi"}"#)]);
        let t = start(vec![calls, chat_text("done")], json!({}), Some(extra));
        assert!(matches!(run(answer(&t.app, "first")), Outcome::Failed(_)));
        t.world.out.take();
        assert_eq!(run(answer(&t.app, "second")), Outcome::Done);
        let shown = t.world.out.text();
        let shown = lines(&shown);
        assert!(shown.contains(&"⬢ hi") && shown.contains(&"done"), "{shown:?}");
        assert!(shown.last().unwrap().starts_with("✔ Done"), "{shown:?}");
    }
}
