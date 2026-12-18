use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use futures_util::stream::LocalBoxStream;
use futures_util::{FutureExt, StreamExt};
use waja_core::App;
use waja_core::testing::{World, run};

#[derive(Default)]
struct Counter(Cell<i32>);

#[test]
fn state_is_one_value_per_type() {
    let world = World::new();
    let app = App::new(world.boot());
    let first = app.state::<Counter>();
    first.0.set(7);
    let second = app.state::<Counter>();
    assert!(Rc::ptr_eq(&first, &second));
    assert_eq!(second.0.get(), 7);
    let other = App::new(world.boot());
    assert_eq!(other.state::<Counter>().0.get(), 0);
    assert!(Rc::ptr_eq(&app.rc(), &app));
}

#[test]
fn env_changes_leave_the_started_env_alone() {
    let world = World::new();
    let mut boot = world.boot();
    boot.env.insert("WAJA_A".into(), "1".into());
    boot.env.insert("WAJA_B".into(), "2".into());
    let app = App::new(boot);
    app.set_env("WAJA_A", Some("changed"));
    app.set_env("WAJA_B", None);
    app.set_env("WAJA_C", Some("3"));
    assert_eq!(app.env("WAJA_A").as_deref(), Some("changed"));
    assert_eq!(app.env("WAJA_B"), None);
    let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
    assert_eq!(app.envs(), [pair("WAJA_A", "changed"), pair("WAJA_C", "3")]);
    assert_eq!(app.started_env(), [pair("WAJA_A", "1"), pair("WAJA_B", "2")]);
}

#[test]
fn lines_wait_for_a_push_and_end_on_close() {
    let world = World::new();
    let app = App::new(world.boot());
    let stdin = app.stdin();
    assert!(!stdin.is_tty());
    world.input.set_tty(true);
    assert!(stdin.is_tty());
    assert!(stdin.read_line().now_or_never().is_none()); // nothing pushed yet: it waits
    let reader = async {
        let mut lines = Vec::new();
        while let Some(line) = stdin.read_line().await.unwrap() {
            lines.push(line);
        }
        lines
    };
    let writer = async {
        tokio::task::yield_now().await;
        world.input.push("first");
        tokio::task::yield_now().await;
        world.input.push("ไทย");
        world.input.close();
    };
    let (lines, ()) = run(async { tokio::join!(reader, writer) });
    assert_eq!(lines, ["first", "ไทย"]);
    assert_eq!(run(stdin.read_line()).unwrap(), None); // stays at end
}

/// The next item of `stream`, or `None` when none comes within a second.
async fn next_interrupt(stream: &mut LocalBoxStream<'static, ()>) -> Option<()> {
    tokio::time::timeout(Duration::from_secs(1), stream.next())
        .await
        .ok()
        .flatten()
}

#[test]
fn fire_reaches_every_stream() {
    let world = World::new();
    let first = App::new(world.boot());
    let second = App::new(world.boot());
    let mut one = first.take_interrupts().unwrap();
    let mut two = second.take_interrupts().unwrap();
    run(async {
        world.interrupt.fire();
        assert_eq!(next_interrupt(&mut one).await, Some(()));
        assert_eq!(next_interrupt(&mut two).await, Some(()));
        assert!(one.next().now_or_never().is_none()); // exactly one each
        assert!(two.next().now_or_never().is_none());
        world.interrupt.fire();
        world.interrupt.fire();
        for stream in [&mut one, &mut two] {
            assert_eq!(next_interrupt(stream).await, Some(()));
            assert_eq!(next_interrupt(stream).await, Some(()));
            assert!(stream.next().now_or_never().is_none());
        }
    });
}

#[test]
fn interrupts_are_taken_once() {
    let world = World::new();
    let app = App::new(world.boot());
    assert!(app.take_interrupts().is_some());
    assert!(app.take_interrupts().is_none());
}

#[test]
fn a_dropped_stream_does_not_block_the_others() {
    let world = World::new();
    let dropped = App::new(world.boot()).take_interrupts().unwrap();
    let mut kept = App::new(world.boot()).take_interrupts().unwrap();
    drop(dropped);
    run(async {
        world.interrupt.fire();
        assert_eq!(next_interrupt(&mut kept).await, Some(()));
    });
}

#[test]
fn terminal_stays_the_first_output_after_set_stdout() {
    let world = World::new();
    let app = App::new(world.boot());
    let other = waja_core::testing::Buffer::default();
    app.set_stdout(Rc::new(other.clone()));
    app.terminal().write("to the terminal");
    app.stdout().write("to the new output");
    assert_eq!(world.out.text(), "to the terminal");
    assert_eq!(other.text(), "to the new output");
}
