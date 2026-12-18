//! Line input in this phase: reading on a terminal, the trace of a command, Ctrl+C.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::json;
use tokio::time::timeout;
use waja_core::commands::{self, Command};
use waja_core::kernel::{self, Outcome};
use waja_core::testing::run;
use waja_core::{App, Setup, ui};
use waja_ext::input::{self, Dialog, NO_DIALOG};
use waja_util::{Error, Result};

use crate::support::{T, start};

const LIMIT: Duration = Duration::from_secs(5);

/// The calls of `TRACE` and `ECHO`, in order.
#[derive(Default)]
struct Seen(RefCell<Vec<String>>);

fn seen(app: &App) -> Vec<String> {
    app.state::<Seen>().0.borrow().clone()
}

fn show(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { ui::write(app, &format!("shown {args}")) })
}

fn watch(setup: &mut Setup) -> Result<()> {
    setup.before(&input::TRACE, 0, |app, call| {
        app.state::<Seen>().0.borrow_mut().push(format!("trace {}", call.args));
        Ok(())
    });
    setup.before(&input::ECHO, 0, |app, call| {
        app.state::<Seen>().0.borrow_mut().push(format!("echo {}", call.args));
        Ok(())
    });
    // a turn writes, then waits until it is interrupted
    setup.before_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move {
            ui::write(app, &format!("turn {}", call.args))?;
            kernel::cancel(app).cancelled().await;
            Err(Error::Interrupted { partial: None })
        })
    });
    commands::register(
        setup,
        Command {
            name: "show",
            description: "Show its arguments",
            run: show,
            aliases: &[],
            options: &[],
        },
    );
    Ok(())
}

fn terminal(extra: Option<fn(&mut Setup) -> Result<()>>) -> T {
    let t = start(Vec::new(), json!({}), extra);
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    t
}

async fn read(app: &App) -> Option<String> {
    timeout(LIMIT, ui::read(app)).await.unwrap().unwrap()
}

/// Starts a turn of `text` in a task of its own and returns once it runs.
async fn turn_of(app: &Rc<App>, text: &str) {
    let (app, text) = (app.clone(), text.to_string());
    let busy = app.clone();
    tokio::task::spawn_local(async move { kernel::answer(&app, &text, true).await });
    timeout(LIMIT, async {
        while !kernel::busy(&busy) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[test]
fn a_line_typed_on_a_terminal_is_remembered() {
    let t = terminal(None);
    t.world.input.push("hello");
    run(async {
        kernel::start(&t.app).await.unwrap();
        assert_eq!(read(&t.app).await.as_deref(), Some("hello"));
    });
    assert!(input::on_terminal(&t.app));
    assert!(input::in_session(&t.app));
    assert_eq!(input::history(&t.app), ["hello"]);
    assert!(
        t.world.out.text().contains(input::PROMPT_TEXT),
        "{:?}",
        t.world.out.text()
    );
    input::set_history(&t.app, vec!["a".into(), "b".into()]);
    assert_eq!(input::history(&t.app), ["a", "b"]);
}

#[test]
fn off_a_terminal_lines_are_read_plainly() {
    let t = start(Vec::new(), json!({}), None);
    t.world.out.set_tty(true); // the output alone is not a terminal session
    t.world.input.push("hello");
    run(async {
        kernel::start(&t.app).await.unwrap();
        assert_eq!(read(&t.app).await.as_deref(), Some("hello"));
    });
    assert!(!input::on_terminal(&t.app));
    assert!(!input::in_session(&t.app));
    assert!(input::history(&t.app).is_empty());
    assert!(!t.world.out.text().contains("> "), "{:?}", t.world.out.text());
}

#[test]
fn an_empty_line_is_skipped_and_the_end_of_input_ends_the_session() {
    let t = terminal(Some(watch));
    for line in ["", "   ", "hi"] {
        t.world.input.push(line);
    }
    run(async {
        assert_eq!(read(&t.app).await.as_deref(), Some("hi"));
        assert_eq!(t.world.out.text().matches(input::PROMPT_TEXT).count(), 3, "asked again");
        assert_eq!(input::history(&t.app), ["hi"]);
        assert_eq!(seen(&t.app), ["echo hi"], "a message is echoed at once");
        t.world.input.close();
        assert_eq!(read(&t.app).await, None);
        let code = timeout(LIMIT, kernel::run(&t.app, Vec::new())).await.unwrap();
        assert_eq!(code.unwrap(), 0);
    });
}

#[test]
fn a_command_leaves_a_trace_only_when_it_shows_something() {
    let t = terminal(Some(watch));
    let app = &t.app;
    run(async {
        t.world.input.push("/show x");
        assert_eq!(read(app).await.as_deref(), Some("/show x"));
        turn_of(app, "meanwhile").await; // a turn writes in its own task: not the command's output
        assert!(t.world.out.text().contains("turn meanwhile"));
        assert!(seen(app).is_empty(), "{:?}", seen(app));
        ui::write(app, "its output").unwrap();
        ui::write(app, "more").unwrap();
        assert_eq!(seen(app), ["trace /show x"], "once, at the first output");
        kernel::interrupt(app);
        let ended = kernel::turn(app).unwrap();
        assert_eq!(timeout(LIMIT, ended.wait()).await.unwrap(), Outcome::Interrupted);

        t.world.input.push("/show y"); // a command that echoes its call itself
        read(app).await;
        input::echo(app, "/show y chosen").unwrap();
        ui::write(app, "after the echo").unwrap();

        t.world.input.push("/show z"); // a command that cleared the screen
        read(app).await;
        ui::clear(app).unwrap();
        ui::write(app, "after the clear").unwrap();

        t.world.input.push("/nope"); // no such command: echoed at once
        read(app).await;
        ui::write(app, "Error: Unknown command: /nope").unwrap();
    });
    assert_eq!(
        seen(app),
        ["trace /show x", "echo /show y chosen", "echo /nope"],
        "nothing else is traced"
    );
    assert_eq!(input::history(app), ["/show x", "/show y", "/show z", "/nope"]);
}

#[test]
fn a_message_typed_during_a_turn_waits_for_it_and_a_command_does_not() {
    let t = terminal(Some(watch));
    let app = &t.app;
    run(async {
        turn_of(app, "long").await;
        t.world.input.push("/show now");
        assert_eq!(
            read(app).await.as_deref(),
            Some("/show now"),
            "a command is taken at once"
        );
        t.world.input.push("next");
        let reading = {
            let app = app.clone();
            tokio::task::spawn_local(async move { ui::read(&app).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!reading.is_finished(), "the message waits for the turn");
        assert!(kernel::interrupt(app));
        let line = timeout(LIMIT, reading).await.unwrap().unwrap().unwrap();
        assert_eq!(line.as_deref(), Some("next"));
        assert!(!kernel::busy(app));
    });
}

#[test]
fn dialogs_are_refused() {
    let t = terminal(None);
    assert!(!input::asking(&t.app).unwrap());
    let dialog = Dialog {
        label: "Provider".into(),
        choices: vec![("a".into(), "first".into())],
    };
    match run(input::run(&t.app, dialog)) {
        Err(Error::Runtime(why)) => assert_eq!(why, NO_DIALOG),
        Err(other) => panic!("another error: {other}"),
        Ok(answer) => panic!("answered: {answer:?}"),
    }
    input::refresh(&t.app).unwrap();
}

fn waits_for_cancel(setup: &mut Setup) -> Result<()> {
    setup.before_async(&kernel::MESSAGE, 0, |app, _call| {
        Box::pin(async move {
            kernel::cancel(app).cancelled().await;
            Err(Error::Interrupted { partial: None })
        })
    });
    Ok(())
}

#[test]
fn ctrl_c_stops_a_turn_and_ends_an_idle_session() {
    let t = start(Vec::new(), json!({}), Some(waits_for_cancel));
    t.world.input.push("hi");
    run(async {
        let running = {
            let app = t.app.clone();
            tokio::task::spawn_local(async move { kernel::run(&app, Vec::new()).await })
        };
        timeout(LIMIT, async {
            while !kernel::busy(&t.app) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        t.world.interrupt.fire();
        let turn = kernel::turn(&t.app).unwrap();
        assert_eq!(timeout(LIMIT, turn.wait()).await.unwrap(), Outcome::Interrupted);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!running.is_finished(), "the session goes on");
        t.world.interrupt.fire();
        let code = timeout(LIMIT, running).await.unwrap().unwrap();
        assert_eq!(code.unwrap(), 130);
    });
}

#[test]
fn replay_writes_inputs_behind_the_prompt_and_output_as_it_was() {
    let t = start(Vec::new(), json!({}), None);
    input::replay(&t.app, "in", "question").unwrap();
    input::replay(&t.app, "out", "answer\nmore").unwrap();
    assert_eq!(t.world.out.text(), "> question\nanswer\nmore");
}
