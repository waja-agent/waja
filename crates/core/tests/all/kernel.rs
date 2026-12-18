//! Port of the kernel test of `tests/test_core.py::ExtensionsTest`, plus the Rust-only contracts
//! of turns, interrupts and quitting.

use std::cell::RefCell;
use std::time::Duration;

use tokio::time::{sleep, timeout};
use waja_core::boot::{Table, boot};
use waja_core::kernel::{self, Outcome};
use waja_core::testing::{World, run};
use waja_core::{App, Setup};
use waja_util::{Error, Result};

const NONE: Table = Table {
    modules: &[],
    plugins: &[],
};

const LIMIT: Duration = Duration::from_secs(5);

/// What the hooks of a test saw, in order.
#[derive(Default)]
struct Order(RefCell<Vec<String>>);

fn note(app: &App, tag: String) {
    app.state::<Order>().0.borrow_mut().push(tag);
}

fn noted(app: &App) -> Vec<String> {
    app.state::<Order>().0.borrow().clone()
}

fn slow(setup: &mut Setup) -> Result<()> {
    setup.after_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move {
            note(app, format!("start {}", call.args));
            sleep(Duration::from_millis(10)).await;
            note(app, format!("end {}", call.args));
            Ok(())
        })
    });
    Ok(())
}

#[test]
fn messages_are_answered_one_at_a_time() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(slow)).unwrap();
    run(async {
        let both = async { tokio::join!(kernel::answer(&app, "a", false), kernel::answer(&app, "b", true)) };
        let (a, b) = timeout(LIMIT, both).await.unwrap(); // the second waits for the first
        let (a, b) = (a.unwrap().unwrap(), b.unwrap().unwrap());
        assert_eq!((a.wait().await, b.wait().await), (Outcome::Done, Outcome::Done));
        assert!(a.is_done() && b.is_done());
    });
    assert_eq!(noted(&app), ["start a", "end a", "start b", "end b"]);
    assert!(!kernel::busy(&app));
}

fn waits_for_cancel(setup: &mut Setup) -> Result<()> {
    setup.before_async(&kernel::MESSAGE, 0, |app, _call| {
        Box::pin(async move {
            assert!(kernel::in_turn());
            kernel::cancel(app).cancelled().await;
            Err(Error::Interrupted { partial: None })
        })
    });
    Ok(())
}

#[test]
fn interrupt_ends_the_turn_as_interrupted() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(waits_for_cancel)).unwrap();
    assert!(!kernel::in_turn());
    assert!(!kernel::interrupt(&app), "nothing to interrupt");
    run(async {
        let answering = {
            let app = app.clone();
            tokio::task::spawn_local(async move { kernel::answer(&app, "hi", true).await })
        };
        timeout(LIMIT, async {
            while !kernel::busy(&app) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(kernel::interrupt(&app));
        let turn = timeout(LIMIT, answering).await.unwrap().unwrap().unwrap().unwrap();
        assert_eq!(timeout(LIMIT, turn.wait()).await.unwrap(), Outcome::Interrupted);
    });
    assert!(!kernel::busy(&app));
    assert!(!kernel::cancel(&app).is_cancelled(), "reset when the turn ends");
    assert!(kernel::turn(&app).unwrap().is_done());
}

fn fails(setup: &mut Setup) -> Result<()> {
    setup.before(&kernel::MESSAGE, 0, |_, call| match call.args.as_str() {
        "bad" => Err(Error::Runtime("no luck".into())),
        "bye" => Err(Error::Exit(3)),
        _ => Ok(()),
    });
    Ok(())
}

#[test]
fn a_turn_reports_how_it_ended() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(fails)).unwrap();
    run(async {
        let strict = kernel::answer(&app, "bad", true).await.unwrap().unwrap();
        assert_eq!(strict.wait().await, Outcome::Failed("no luck".into()));
        let lenient = kernel::answer(&app, "bad", false).await.unwrap().unwrap();
        assert_eq!(lenient.wait().await, Outcome::Done, "attempt reports it");
        assert_eq!(world.err.take(), "Error: no luck\n");
        kernel::answer(&app, "bye", false).await.unwrap().unwrap();
        // an exit in a turn quits: a run ends with its code at once
        assert_eq!(timeout(LIMIT, kernel::run(&app, Vec::new())).await.unwrap().unwrap(), 3);
    });
}

fn breaks_off(setup: &mut Setup) -> Result<()> {
    setup.before_async(&kernel::MESSAGE, 0, |app, _call| {
        Box::pin(async move {
            kernel::cancel(app).cancel(); // as if the user had stopped it a moment before
            panic!("a bug in a hook");
        })
    });
    Ok(())
}

#[test]
fn a_turn_that_panics_has_failed_and_ends_the_program() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(breaks_off)).unwrap();
    run(async {
        let turn = kernel::answer(&app, "hi", true);
        let turn = timeout(LIMIT, turn).await.expect("the turn ends").unwrap().unwrap();
        assert_eq!(turn.wait().await, Outcome::Failed(kernel::BROKEN.into()));
        assert!(!kernel::busy(&app));
        assert!(!kernel::cancel(&app).is_cancelled(), "reset when the turn ends");
        assert!(kernel::quitting(&app));
        // whoever runs ends at once: the conversation is put in order when the chat is opened again
        assert_eq!(timeout(LIMIT, kernel::run(&app, Vec::new())).await.unwrap().unwrap(), 1);
    });
    assert!(!kernel::BROKEN.contains("a bug"), "the panic itself is told on stderr");
}

#[test]
fn a_failed_command_is_reported_and_gives_exit_code_1() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, None).unwrap();
    let code = run(async { timeout(LIMIT, kernel::run(&app, vec!["nope".into()])).await.unwrap() });
    assert_eq!(code.unwrap(), 1);
    assert!(
        world.err.text().contains("Error: Unknown command: nope"),
        "{}",
        world.err.text()
    );
}

#[test]
fn quit_ends_a_waiting_run_with_its_code() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, None).unwrap();
    run(async {
        assert!(!kernel::quitting(&app));
        let quitting = async {
            sleep(Duration::from_millis(10)).await;
            kernel::quit(&app, 130);
        };
        let (code, ()) = timeout(LIMIT, async { tokio::join!(kernel::run(&app, Vec::new()), quitting) })
            .await
            .unwrap();
        assert_eq!(code.unwrap(), 130);
        assert!(kernel::quitting(&app));
        // latched: a run that starts after the quit ends at once
        assert_eq!(
            timeout(LIMIT, kernel::run(&app, Vec::new())).await.unwrap().unwrap(),
            130
        );
    });
}

fn records(setup: &mut Setup) -> Result<()> {
    setup.before(&kernel::START, 0, |app, _| {
        note(app, "start".into());
        Ok(())
    });
    setup.before(&kernel::MESSAGE, 0, |app, call| {
        note(app, format!("message {}", call.args));
        Ok(())
    });
    Ok(())
}

#[test]
fn a_session_starts_then_answers_messages_and_runs_commands() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(records)).unwrap();
    world.input.push("hello");
    world.input.push("/nope");
    world.input.push("there");
    world.input.close();
    let code = run(async { timeout(LIMIT, kernel::run(&app, Vec::new())).await.unwrap() });
    assert_eq!(code.unwrap(), 0);
    assert_eq!(noted(&app), ["start", "message hello", "message there"]);
    assert_eq!(world.err.take(), "Error: Unknown command: /nope\n");
}
