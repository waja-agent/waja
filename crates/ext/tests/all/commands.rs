//! Exit, reload and the shutdown and restart life cycle. No test here may reach `posix::exec`: it
//! would replace the test process.

use std::cell::RefCell;
use std::fs::{self, File};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::json;
use tokio::time::timeout;
use waja_core::boot::Table;
use waja_core::testing::run;
use waja_core::{App, Setup, config, kernel, paths, ui};
use waja_ext::commands::{self, RESTART, SHUTDOWN};
use waja_ext::{chat, session};
use waja_util::{Error, Result};

use crate::support::{again, beside, start};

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

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

/// Runs a command line as the session does.
fn command(app: &App, line: &str) -> Result<()> {
    run(waja_core::commands::run(app, line))
}

/// The text of the `Error::Runtime` a command failed with.
fn refused(result: Result<()>) -> String {
    match result {
        Err(Error::Runtime(why)) => why,
        Err(other) => panic!("another error: {other}"),
        Ok(()) => panic!("the command did not fail"),
    }
}

#[test]
fn help_lists_every_command_with_its_aliases() {
    let t = start(Vec::new(), json!({"commands":{"inspect":"Inspect $ARGUMENTS"}}), None);
    command(&t.app, "help").unwrap();
    let out = t.world.out.text();
    assert!(out.starts_with("Launch options before the command\n"), "{out}");
    assert!(out.contains("  --isolated                   Save overrides, settings and secrets in the chat\n"));
    assert!(out.contains("  --config='{\"model\":\"...\"}'   Override settings for this process\n"));
    assert!(out.contains("  /clear, /new         "), "{out}");
    assert!(out.contains("  /help, /?            List commands\n"), "{out}");
    assert!(
        out.contains("  /init                Set up this directory or draft AGENTS.md [shared | agents]\n"),
        "{out}"
    );
    assert!(
        out.contains("  /inspect             Run a configured Waja prompt"),
        "{out}"
    );
    let rows: Vec<&str> = out.lines().skip(3).collect();
    let names: Vec<String> = rows
        .iter()
        .map(|row| {
            let first = row.trim_start().split([',', ' ']).next().unwrap();
            first.trim_start_matches('/').to_string()
        })
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "alphabetical order");
    assert!(names.len() >= 10, "{names:?}");
}

#[test]
fn help_paints_the_names_on_a_terminal() {
    let t = start(Vec::new(), json!({}), None);
    t.world.out.set_tty(true);
    command(&t.app, "help").unwrap();
    let painted = ui::paint(&t.app, &format!("{:<20}", "/help, /?"), "highlight", false);
    assert!(t.world.out.text().contains(&format!("  {painted} List commands")));
}

#[test]
fn init_gives_a_directory_its_own_config() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let cwd = app.cwd();
    let (mine, shared) = (paths::personal(app, Some(&cwd)), cwd.join(".waja"));
    assert_eq!(config::closest(app), paths::personal(app, None));
    command(app, "init").unwrap();
    assert!(mine.join("extensions").is_dir() && mine.join("skills").is_dir());
    assert!(!shared.exists(), "nothing in the project");
    assert_eq!(paths::trust(app, &cwd), None, "trust is not touched");
    assert!(!app.home().join("trust.json").exists());
    assert_eq!(config::closest(app), mine);
    let said = format!(
        "Directory specific configuration initialized for {c}.\nConfig files stored in {m}\nCurrent configs hierarchy:\n - ~ (read)\n - {c} (read-write)\n",
        c = cwd.display(),
        m = mine.display()
    );
    assert_eq!(t.world.out.take(), said);

    command(app, "init shared").unwrap();
    assert!(shared.join("extensions").is_dir() && shared.join("skills").is_dir());
    assert_eq!(paths::trust(app, &cwd), Some(true), "made by the user: no question");
    assert_eq!(paths::roots(app, None, false)[..2], [mine.clone(), shared.clone()]);
    let out = t.world.out.take();
    assert!(
        out.starts_with(&format!(
            "Directory specific configuration initialized for {c}.\nConfig files stored in {s}\n",
            c = cwd.display(),
            s = shared.display()
        )),
        "{out}"
    );
    assert!(out.contains(&format!(" - {} (read)\n", shared.display())), "{out}");
}

#[test]
fn init_in_wajas_own_folder_uses_the_global_config() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    app.set_cwd(app.user_home().to_path_buf()); // where `<cwd>/.waja` is the home
    command(app, "init").unwrap();
    let global = paths::personal(app, None);
    assert!(t.world.out.text().ends_with(&format!(
        "Config files stored in {}\nCurrent configs hierarchy:\n - ~ (read-write)\n",
        global.display()
    )));
    assert!(global.join("skills").is_dir());
    let why = refused(command(app, "init shared"));
    assert_eq!(
        why,
        format!(
            "{} is Waja's own folder. Config files of this directory are stored in {}",
            app.home().display(),
            global.display()
        )
    );
    assert!(!paths::personal(app, Some(&app.cwd())).exists());
    assert!(!app.home().join("skills").exists());
    assert_eq!(paths::trust(app, &app.cwd()), None);
}

#[test]
fn init_takes_nothing_else() {
    let t = start(Vec::new(), json!({}), None);
    assert_eq!(
        refused(command(&t.app, "init nonsense")),
        "Use init, init shared or init agents"
    );
    assert!(!paths::personal(&t.app, Some(&t.app.cwd())).exists());
}

fn age(path: &std::path::Path, seconds: u64) {
    let time = UNIX_EPOCH + Duration::from_secs(seconds);
    File::open(path).and_then(|file| file.set_modified(time)).unwrap();
}

/// A chat on disk whose files and folders were last changed `days` days ago.
fn old_chat(app: &App, days: u64) -> std::path::PathBuf {
    let id = chat::identifier();
    chat::write(app, &chat::fresh(app, &id), &[], Some(&[])).unwrap();
    let folder = chat::folder(app, &id).unwrap();
    fs::create_dir(folder.join("uploads")).unwrap();
    let then = u64::try_from(app.now()).unwrap() - days * 86400;
    for entry in fs::read_dir(&folder).unwrap() {
        age(&entry.unwrap().path(), then);
    }
    age(&folder, then);
    folder
}

#[test]
fn cleanup_deletes_the_chats_nothing_was_written_to_for_the_days_given() {
    let t = start(Vec::new(), json!({}), None);
    let app = &t.app;
    let folders: Vec<_> = [40, 20, 10, 0].map(|days| old_chat(app, days)).into();
    chat::new(app, "").unwrap();
    chat::save(app).unwrap(); // the open chat stays however old it is
    age(&chat::folder(app, "").unwrap().join("scrollback.jsonl"), 0);
    let other = beside(&t, &TABLE, &[]);
    let id = |at: usize| folders[at].file_name().unwrap().to_str().unwrap().to_string();
    session::claim(&other, &id(1), false).unwrap(); // open in another session
    let exist = || folders.iter().map(|folder| folder.exists()).collect::<Vec<_>>();

    command(app, "/cleanup 15").unwrap();
    assert_eq!(exist(), [false, true, true, true], "it deletes without asking");
    command(app, "cleanup").unwrap();
    assert_eq!(exist(), [false, true, false, true], "7 days by default");
    assert_eq!(t.world.out.text(), "Chats deleted: 1\nChats deleted: 1\n");
    assert!(chat::folder(app, "").unwrap().exists());
}

#[test]
fn cleanup_wants_days_made_of_digits() {
    let t = start(Vec::new(), json!({}), None);
    let folder = old_chat(&t.app, 40);
    for bad in ["x", "soon", "-3", "1.5", "99999999999999999999999"] {
        assert_eq!(
            refused(command(&t.app, &format!("cleanup {bad}"))),
            "It is cleanup, or cleanup <days>",
            "{bad}"
        );
    }
    assert!(folder.exists());
    assert_eq!(t.world.out.text(), "");
}
