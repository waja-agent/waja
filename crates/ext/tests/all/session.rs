//! Launch options, commands run with their output captured, and one process per chat.

use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::time::timeout;
use waja_core::boot::{self, Table};
use waja_core::commands::{self, Command};
use waja_core::config::Settings;
use waja_core::testing::{World, run};
use waja_core::{App, Setup, config, kernel, paths, ui};
use waja_ext::{chat, session};
use waja_util::{Error, FileLock, Result};

use crate::support::{beside, lock_free, start};

const LIMIT: Duration = Duration::from_secs(5);
const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

fn ping(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { ui::write(app, &format!("pong {args}")) })
}

/// Writes whether the code that runs it is local to the session.
fn whose(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { ui::write(app, &format!("local {}", session::local(app))) })
}

fn pinged(setup: &mut Setup) -> Result<()> {
    for (name, run) in [("ping", ping as commands::Handler), ("whose", whose)] {
        commands::register(
            setup,
            Command {
                name,
                description: "A test command",
                run,
                aliases: &[],
                options: &[],
            },
        );
    }
    Ok(())
}

fn message(command: Value) -> Settings {
    let Value::Object(message) = json!({ "command": command }) else {
        unreachable!("an object")
    };
    message
}

fn boot_with(world: &World, argv: &[&str], env: &[(&str, &str)]) -> Result<std::rc::Rc<App>> {
    let mut boot = world.boot();
    boot.argv = argv.iter().map(ToString::to_string).collect();
    for (name, value) in env {
        boot.env.insert((*name).into(), (*value).into());
    }
    boot::boot(boot, &TABLE, None)
}

#[test]
fn the_session_option_is_refused() {
    let world = World::new();
    for argv in [&["--session=abc", "help"][..], &["help", "--session=abc"]] {
        match boot_with(&world, argv, &[]) {
            Err(Error::Runtime(why)) => assert_eq!(
                why,
                "--session needs a running session to connect to, which this version does not have"
            ),
            Err(other) => panic!("another error: {other}"),
            Ok(_) => panic!("booted with {argv:?}"),
        }
    }
}

#[test]
fn launch_options_come_before_the_first_command_word() {
    let world = World::new();
    for argv in [&["--config"][..], &["--isolated=yes"], &["--isolated", "--config"]] {
        match boot_with(&world, argv, &[]) {
            Err(Error::Runtime(why)) => assert_eq!(why, "Use --isolated or --config='{...}'"),
            Err(other) => panic!("another error: {other}"),
            Ok(_) => panic!("booted with {argv:?}"),
        }
    }
    for bad in ["[]", "{"] {
        let Err(error) = boot_with(&world, &["--isolated", &format!("--config={bad}")], &[]) else {
            panic!("booted with the config {bad}");
        };
        assert!(error.to_string().contains("--config"), "{error}");
    }
    // a rule that is not read is not taken without a word
    let Err(error) = boot_with(&world, &[r#"--config={"permissions":{"deny":["Bash"]}}"#], &[]) else {
        panic!("booted with a rule in --config");
    };
    let why = error.to_string();
    assert!(
        why.starts_with("Permission rules cannot be given with --config"),
        "{why}"
    );
    assert!(why.ends_with("config.json"), "{why}");
    let app = boot_with(
        &world,
        &[
            "--config={\"model\":\"a\"}",
            "--config={\"model\":\"b\"}",
            "help",
            "--isolated",
            "--config",
        ],
        &[("WAJA_SESSION", "parent")],
    )
    .unwrap();
    assert_eq!(
        app.argv(),
        ["help", "--isolated", "--config"],
        "after the command word all is the command"
    );
    assert_eq!(config::load(&app).unwrap()["model"], "b");
    assert!(!chat::isolated(&app));
    assert_eq!(
        app.env("WAJA_SESSION"),
        None,
        "a waja started in a session is a process of its own"
    );
    let app = boot_with(&world, &["x", "--isolated"], &[]).unwrap();
    assert!(!chat::isolated(&app));
    let app = boot_with(&world, &["--isolated"], &[]).unwrap();
    assert!(chat::isolated(&app));
    assert!(app.argv().is_empty());
    assert!(!app.home().join("chats").exists(), "launch creates no folder");
}

#[test]
fn receive_returns_what_the_command_wrote() {
    let t = start(Vec::new(), json!({}), Some(pinged));
    let answer = run(session::receive(&t.app, message(json!("/ping x")))).unwrap();
    assert_eq!(answer, json!({"output": "pong x\n", "code": 0}));
    assert_eq!(t.world.out.text(), "");
    let answer = run(session::receive(&t.app, message(json!("nope")))).unwrap();
    assert_eq!(answer, json!({"output": "Error: Unknown command: nope\n", "code": 1}));
    for bad in [Settings::new(), message(json!(7))] {
        let answer = run(session::receive(&t.app, bad)).unwrap();
        assert_eq!(
            answer,
            json!({"output": "Error: The message has no command\n", "code": 1})
        );
    }
    assert_eq!((t.world.out.text(), t.world.err.text()), (String::new(), String::new()));
    assert!(!session::captured(), "only inside receive");
}

#[test]
fn captured_output_has_no_marks_and_no_colors() {
    fn painted(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
        Box::pin(async move {
            let text = format!("{}{}", ui::paint(app, "red", "error", true), ui::CUT);
            ui::write_with(
                app,
                ui::Write {
                    text,
                    error: true,
                    end: "!\n".into(),
                    mark: "md".into(),
                },
            )
        })
    }
    fn setup(setup: &mut Setup) -> Result<()> {
        commands::register(
            setup,
            Command {
                name: "painted",
                description: "Writes in color",
                run: painted,
                aliases: &[],
                options: &[],
            },
        );
        Ok(())
    }
    let t = start(Vec::new(), json!({}), Some(setup));
    t.world.out.set_tty(true);
    ui::set_marked(&t.app, true);
    let answer = run(session::receive(&t.app, message(json!("painted")))).unwrap();
    assert_eq!(answer, json!({"output": "red!\n", "code": 0}));
    assert_eq!((t.world.out.text(), t.world.err.text()), (String::new(), String::new()));
}

#[test]
fn receive_lets_an_exit_through() {
    let t = start(Vec::new(), json!({}), None);
    match run(session::receive(&t.app, message(json!("exit")))) {
        Err(Error::Exit(code)) => assert_eq!(code, 0),
        Err(other) => panic!("another error: {other}"),
        Ok(answer) => panic!("answered: {answer}"),
    }
}

#[test]
fn local_is_a_terminal_session_and_not_a_command_from_outside() {
    let t = start(Vec::new(), json!({}), Some(pinged));
    assert!(!session::local(&t.app));
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    run(async {
        timeout(LIMIT, kernel::start(&t.app)).await.unwrap().unwrap();
        assert!(session::local(&t.app));
        let answer = session::receive(&t.app, message(json!("whose"))).await.unwrap();
        assert_eq!(answer["output"], "local false\n");
    });
}

#[test]
fn claim_holds_one_chat_per_app_until_it_leaves() {
    let t = start(Vec::new(), json!({}), None);
    let other = beside(&t, &TABLE, &[]);
    session::claim(&t.app, "first", false).unwrap();
    session::claim(&t.app, "first", false).expect("an id this app holds");
    session::claim(&t.app, "first", true).expect("checking an id this app holds");
    match session::claim(&other, "first", false) {
        Err(Error::Runtime(why)) => assert_eq!(why, "The chat first is open in another session"),
        Err(error) => panic!("another error: {error}"),
        Ok(()) => panic!("claimed twice"),
    }
    assert!(session::claim(&other, "first", true).is_err(), "a check fails too");
    session::claim(&other, "second", true).unwrap();
    assert!(lock_free(&t.app, "second"), "a check keeps nothing");
    match session::claim(&t.app, "../x", false) {
        Err(Error::Lookup(why)) => assert_eq!(why, "No chat with the id '../x'"),
        Err(error) => panic!("another error: {error}"),
        Ok(()) => panic!("claimed an invalid id"),
    }
    // one lock at a time: the new one is taken, then the old one released
    session::claim(&t.app, "second", false).unwrap();
    assert!(lock_free(&t.app, "first"));
    assert!(session::claim(&other, "second", false).is_err());
    chat::end(&t.app).unwrap();
    session::claim(&other, "second", false).expect("free again after leave");
    assert!(t.app.home().join("locks/first.lock").is_file(), "lock files stay");
}

#[test]
fn a_lock_stands_beside_the_chat_this_app_holds() {
    let t = start(Vec::new(), json!({}), None);
    let other = beside(&t, &TABLE, &[]);
    session::claim(&t.app, "mine", false).unwrap();
    let lock = session::lock(&t.app, "another").unwrap();
    let refused = |app: &App, id: &str| match session::lock(app, id) {
        Err(Error::Runtime(why)) => assert_eq!(why, format!("The chat {id} is open in another session")),
        other => panic!("{id}: {other:?}"),
    };
    for id in ["mine", "another"] {
        refused(&other, id);
        assert!(session::claim(&other, id, false).is_err(), "{id}");
    }
    drop(lock);
    session::claim(&other, "another", false).expect("free once the lock is gone");
    refused(&t.app, "another");
    assert!(
        session::claim(&other, "mine", false).is_err(),
        "the app still holds its own chat"
    );
    match session::lock(&t.app, "../x") {
        Err(Error::Lookup(why)) => assert_eq!(why, "No chat with the id '../x'"),
        other => panic!("{other:?}"),
    }
    assert!(!t.app.home().join("x.lock").exists());
}

#[test]
fn a_running_session_holds_its_chat_and_says_so_in_the_environment() {
    let t = start(Vec::new(), json!({}), None);
    chat::new(&t.app, "").unwrap();
    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    run(async { timeout(LIMIT, kernel::start(&t.app)).await.unwrap().unwrap() });
    assert_eq!(t.app.env("WAJA_SESSION").as_deref(), Some(id.as_str()));
    assert_eq!(t.app.env("WAJA"), Some(paths::command(&t.app)));
    assert!(!lock_free(&t.app, &id));
    chat::end(&t.app).unwrap();
    assert_eq!(t.app.env("WAJA_SESSION"), None);
    assert!(lock_free(&t.app, &id));

    // without a chat, the session has an id of its own
    let t = start(Vec::new(), json!({}), None);
    run(async { timeout(LIMIT, kernel::start(&t.app)).await.unwrap().unwrap() });
    let id = t.app.env("WAJA_SESSION").expect("a session id");
    assert_eq!(id.len(), 10);
    assert!(!lock_free(&t.app, &id));
}

#[test]
fn a_chat_off_a_terminal_is_not_saved_unless_isolated() {
    for (argv, saved) in [(&[][..], false), (&["--isolated"][..], true)] {
        let world = World::new();
        world.input.push("hello");
        world.input.close();
        let mut boot = world.boot();
        boot.argv = argv.iter().map(ToString::to_string).collect();
        let app = boot::boot(boot, &TABLE, Some(crate::agent::without_model)).unwrap(); // no model is set
        let code = run(async { timeout(LIMIT, kernel::run(&app, Vec::new())).await.unwrap() });
        assert_eq!(code.unwrap(), 0);
        assert_eq!(app.home().join("chats").exists(), saved, "{argv:?}");
        assert_eq!(world.err.text(), "");
    }
}

fn lock_path(app: &App, id: &str) -> std::path::PathBuf {
    app.home().join("locks").join(format!("{id}.lock"))
}

#[test]
fn a_look_at_a_chat_does_not_see_another_look() {
    let t = start(Vec::new(), json!({}), None);
    let other = beside(&t, &TABLE, &[]);
    session::claim(&other, "mine", false).unwrap();
    assert!(session::held(&t.app, "mine").unwrap(), "a chat that is open is held");
    assert!(
        !session::held(&t.app, "nobody").unwrap(),
        "no lock file: nobody held it"
    );
    // another look, going on right now, is not an owner
    let look = FileLock::try_shared(&lock_path(&t.app, "peeked"))
        .unwrap()
        .expect("free");
    assert!(!session::held(&t.app, "peeked").unwrap());
    drop(look);
    assert!(!session::held(&t.app, "peeked").unwrap());
}

#[test]
fn a_look_leaves_the_chat_free_to_open() {
    let t = start(Vec::new(), json!({}), None);
    let other = beside(&t, &TABLE, &[]);
    drop(FileLock::try_exclusive(&lock_path(&t.app, "c")).unwrap());
    assert!(!session::held(&t.app, "c").unwrap());
    session::claim(&other, "c", false).unwrap();
}

#[test]
fn a_claim_waits_a_moment_for_a_look_that_ends() {
    // the look is held when the claim begins and let go from another thread; on a busy machine
    // the thread may be late, so the scene is tried again, while code that does not wait fails
    // every time
    let t = start(Vec::new(), json!({}), None);
    let mut claimed = false;
    for _ in 0..10 {
        let look = FileLock::try_shared(&lock_path(&t.app, "late")).unwrap().expect("free");
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            drop(look);
        });
        claimed = session::claim(&t.app, "late", false).is_ok();
        ends.join().unwrap();
        if claimed {
            break;
        }
    }
    assert!(claimed, "the look was over in a moment");
}

#[test]
fn a_claim_of_a_chat_that_is_really_held_is_refused() {
    let t = start(Vec::new(), json!({}), None);
    let held = FileLock::try_exclusive(&lock_path(&t.app, "taken"))
        .unwrap()
        .expect("free");
    match session::claim(&t.app, "taken", false) {
        Err(Error::Runtime(why)) => assert_eq!(why, "The chat taken is open in another session"),
        other => panic!("{other:?}"),
    }
    drop(held);
    session::claim(&t.app, "taken", false).unwrap();
}
