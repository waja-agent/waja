//! Exit, reload and the shutdown and restart life cycle. No test here may reach `posix::exec`: it
//! would replace the test process.

use std::cell::RefCell;
use std::time::Duration;

use serde_json::json;
use tokio::time::timeout;
use waja_core::boot::Table;
use waja_core::testing::run;
use waja_core::{App, Setup, kernel, ui};
use waja_ext::commands::{self, RESTART, SHUTDOWN};
use waja_util::{Error, Result};

use crate::support::{again, start};

const LIMIT: Duration = Duration::from_secs(5);

/// What the hooks of a test saw, in order.
#[derive(Default)]
struct Seen(RefCell<Vec<String>>);

fn seen(app: &App) -> Vec<String> {
    app.state::<Seen>().0.borrow().clone()
}

fn note(app: &App, text: String) {
    app.state::<Seen>().0.borrow_mut().push(text);
}

fn restart_noted(setup: &mut Setup) -> Result<()> {
    setup.before(&RESTART, 0, |app, call| {
        note(app, format!("restart {:?} {}", call.args.argv, call.args.resume));
        call.result = Some(()); // in place of the main function: no exec
        Ok(())
    });
    setup.before(&SHUTDOWN, 0, |app, call| {
        note(app, format!("shutdown {}", call.args));
        Ok(())
    });
    Ok(())
}

#[test]
fn reload_restarts_with_its_text() {
    let t = start(Vec::new(), json!({}), Some(restart_noted));
    commands::reload(&t.app, "hi").unwrap();
    commands::reload(&t.app, "").unwrap();
    assert_eq!(seen(&t.app), [r#"restart ["hi"] true"#, "restart [] true"]);
}

fn shutdown_fails(setup: &mut Setup) -> Result<()> {
    setup.after(&SHUTDOWN, 0, |app, call| {
        note(app, format!("shutdown {}", call.args));
        call.error = Some(Error::Runtime("cannot shut down".into()));
        Ok(())
    });
    Ok(())
}

#[test]
fn restart_shuts_down_first_and_only_once() {
    let t = start(Vec::new(), json!({}), Some(shutdown_fails));
    match commands::restart(&t.app, Vec::new(), false) {
        Err(Error::Runtime(why)) => assert_eq!(why, "cannot shut down"),
        Err(other) => panic!("another error: {other}"),
        Ok(()) => panic!("restarted"),
    }
    assert_eq!(seen(&t.app), ["shutdown true"]);
    commands::shutdown(&t.app, false).unwrap();
    assert_eq!(seen(&t.app), ["shutdown true"], "no hook runs again");
}

#[test]
fn exit_ends_the_session_with_code_0() {
    let t = start(Vec::new(), json!({}), None);
    for name in ["exit", "quit"] {
        let code = run(async { timeout(LIMIT, kernel::run(&t.app, vec![name.into()])).await.unwrap() });
        assert_eq!(code.unwrap(), 0, "{name}");
    }
    let found = waja_core::commands::find(&t.app, "restart")
        .unwrap()
        .expect("reload by its alias");
    assert_eq!(
        (found.name, found.description),
        ("reload", "Restart Waja and load extensions again")
    );
    let exit = waja_core::commands::find(&t.app, "exit").unwrap().unwrap();
    assert_eq!(exit.description, "Exit Waja");
}

#[test]
fn cleanup_runs_its_hooks() {
    fn cleaned(setup: &mut Setup) -> Result<()> {
        setup.after(&commands::CLEANUP, 0, |app, call| {
            ui::write(app, &format!("cleaned {}", call.args))
        });
        Ok(())
    }
    let t = start(Vec::new(), json!({}), Some(cleaned));
    commands::cleanup(&t.app, 7).unwrap();
    // chat deletes its own old chats first: it registers before the test plugin
    assert_eq!(t.world.out.text(), "Chats deleted: 0\ncleaned 7\n");
}

fn shutdown_shown(setup: &mut Setup) -> Result<()> {
    // written to the world's output, which outlives the old app
    setup.before(&SHUTDOWN, 0, |app, call| {
        ui::write(app, &format!("shutdown {}", call.args))
    });
    Ok(())
}

#[test]
fn again_shuts_the_old_app_down_as_a_process_that_ended() {
    let t = start(Vec::new(), json!({}), Some(shutdown_shown));
    let table = Table {
        modules: waja_ext::MODULES,
        plugins: &[],
    };
    let t = again(t, &table, &[], Vec::new());
    assert_eq!(t.world.out.text(), "shutdown false\n");
}
