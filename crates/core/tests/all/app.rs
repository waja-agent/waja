use std::cell::Cell;
use std::rc::Rc;

use futures_util::FutureExt;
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
