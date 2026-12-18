//! The order of `boot`, the plugin toggles, and the folders plugins bring.

use std::cell::RefCell;
use std::path::Path;

use waja_core::boot::{CONFIGURE, Table, boot};
use waja_core::testing::{World, run};
use waja_core::{App, Plugin, Setup, config, kernel, plugins};
use waja_util::{Error, Result};

/// What the hooks of a test saw, in order.
#[derive(Default)]
struct Order(RefCell<Vec<&'static str>>);

fn note(app: &App, tag: &'static str) {
    app.state::<Order>().0.borrow_mut().push(tag);
}

fn noted(app: &App) -> Vec<&'static str> {
    app.state::<Order>().0.borrow().clone()
}

fn at_start(setup: &mut Setup, tag: &'static str) {
    setup.before(&kernel::START, 0, move |app, _| {
        note(app, tag);
        Ok(())
    });
}

static MODULES: [Plugin; 1] = [Plugin {
    id: "module",
    setup: |setup| {
        at_start(setup, "module");
        Ok(())
    },
}];

static PLUGINS: [Plugin; 2] = [
    Plugin {
        id: "waja/x",
        setup: |setup| {
            note(setup.app(), "setup x");
            at_start(setup, "x");
            Ok(())
        },
    },
    Plugin {
        id: "waja/y",
        setup: |setup| {
            at_start(setup, "plugin");
            Ok(())
        },
    },
];

const TABLE: Table = Table {
    modules: &MODULES,
    plugins: &PLUGINS,
};

/// The user's global config root of the app a world boots.
fn global(world: &World) -> std::path::PathBuf {
    let root = world.boot().home.join("config/.waja");
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn last(setup: &mut Setup) -> Result<()> {
    at_start(setup, "extra");
    Ok(())
}

#[test]
fn modules_register_before_plugins_and_tests_last() {
    let world = World::new();
    let app = boot(world.boot(), &TABLE, Some(last)).unwrap();
    run(kernel::start(&app)).unwrap();
    assert_eq!(noted(&app), ["setup x", "module", "x", "plugin", "extra"]);
    assert!(
        app.home().join("app/0.0.0-test/config.json").is_file(),
        "the installation is made"
    );
}

#[test]
fn a_plugin_turned_off_brings_no_hooks() {
    let world = World::new();
    std::fs::write(global(&world).join("config.json"), r#"{"plugins": {"waja/x": false}}"#).unwrap();
    let app = boot(world.boot(), &TABLE, None).unwrap();
    run(kernel::start(&app)).unwrap();
    assert_eq!(noted(&app), ["module", "plugin"], "the setup of waja/x is not called");
    assert!(!plugins::on(&app, "waja/x").unwrap());
    assert!(plugins::on(&app, "waja/y").unwrap());
}

#[test]
fn broken_plugin_toggles_fail_the_boot() {
    let world = World::new();
    std::fs::write(global(&world).join("config.json"), r#"{"plugins": []}"#).unwrap();
    match boot(world.boot(), &TABLE, None) {
        Err(Error::Runtime(message)) => assert_eq!(message, "plugins must be a JSON object"),
        Err(other) => panic!("unexpected error {other}"),
        Ok(_) => panic!("boot succeeded"),
    }
}

fn takes_flag(setup: &mut Setup) -> Result<()> {
    setup.after(&CONFIGURE, 0, |_, call| {
        if let Some(rest) = call.result.as_mut() {
            rest.retain(|arg| arg != "--flag");
        }
        Ok(())
    });
    Ok(())
}

static FLAGS: [Plugin; 1] = [Plugin {
    id: "flags",
    setup: takes_flag,
}];

#[test]
fn configure_takes_its_arguments_out_of_argv() {
    let world = World::new();
    let mut start = world.boot();
    start.argv = vec!["--flag".into(), "help".into()];
    let table = Table {
        modules: &FLAGS,
        plugins: &[],
    };
    let app = boot(start, &table, None).unwrap();
    assert_eq!(app.argv(), ["help"]);
}

#[test]
fn run_loads_the_env_files_first() {
    let world = World::new();
    std::fs::write(global(&world).join(".env"), "WAJA_TEST_VALUE=from-file\n").unwrap();
    let mut start = world.boot();
    start.argv = vec!["nope".into()];
    let app = boot(start, &TABLE, None).unwrap();
    assert_eq!(app.env("WAJA_TEST_VALUE"), None);
    assert_eq!(run(kernel::run(&app, app.argv())).unwrap(), 1);
    assert_eq!(app.env("WAJA_TEST_VALUE").as_deref(), Some("from-file"));
}

fn write_plugin(root: &Path, name: &str, meta: &str) -> std::path::PathBuf {
    let folder = root.join("plugins").join(name);
    std::fs::create_dir_all(folder.join("prompts")).unwrap();
    std::fs::write(folder.join("plugin.json"), meta).unwrap();
    folder
}

#[test]
fn folder_plugins_that_are_on_bring_their_folders() {
    let world = World::new();
    let root = global(&world);
    let on = write_plugin(&root, "ann/on", r#"{"title": "On"}"#);
    std::fs::write(on.join("prompts/greeting.md"), "  hello from a plugin \n").unwrap();
    write_plugin(&root, "ann/off", r#"{"disabled": true}"#);
    write_plugin(&root, "bob/toggled", r#"{"disabled": true}"#);
    std::fs::write(root.join("config.json"), r#"{"plugins": {"bob/toggled": true}}"#).unwrap();
    let app = boot(world.boot(), &TABLE, None).unwrap();

    let found = plugins::found(&app);
    assert_eq!(found.keys().collect::<Vec<_>>(), ["ann/off", "ann/on", "bob/toggled"]);
    assert_eq!(found["ann/on"].path, on);
    assert_eq!(found["ann/on"].meta["title"], "On");
    let names = |list: Vec<plugins::Found>| list.into_iter().map(|p| p.name).collect::<Vec<_>>();
    assert_eq!(names(plugins::enabled(&app).unwrap()), ["ann/on", "bob/toggled"]);
    assert_eq!(names(plugins::loaded(&app)), ["ann/on", "bob/toggled"]);
    assert_eq!(
        plugins::folders(&app, "prompts"),
        [on.join("prompts"), root.join("plugins/bob/toggled/prompts")]
    );
    assert_eq!(config::prompt(&app, "greeting").unwrap(), "hello from a plugin");
}
