//! Port of the command test of `tests/test_core.py::ExtensionsTest`.

use futures_util::future::LocalBoxFuture;
use waja_core::boot::{Table, boot};
use waja_core::commands::{self, Command};
use waja_core::testing::{World, run};
use waja_core::{App, Setup, ui};
use waja_util::{Error, Result};

fn ping(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { ui::write(app, &format!("pong {args}")) })
}

fn pong(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { ui::write(app, &format!("second {args}")) })
}

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "ping",
            description: "Ping",
            run: ping,
            aliases: &["p"],
            options: &[],
        },
    );
    Ok(())
}

fn twice(setup: &mut Setup) -> Result<()> {
    self::setup(setup)?;
    commands::register(
        setup,
        Command {
            name: "ping",
            description: "Ping again",
            run: pong,
            aliases: &[],
            options: &[("x", "an option")],
        },
    );
    Ok(())
}

const NONE: Table = Table {
    modules: &[],
    plugins: &[],
};

#[test]
fn command_registers_and_resolves_aliases() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(setup)).unwrap();
    assert_eq!(commands::find(&app, "p").unwrap().unwrap().name, "ping");
    run(commands::run(&app, "/ping x")).unwrap();
    assert_eq!(world.out.take(), "pong x\n");
    assert!(commands::find(&app, "nope").unwrap().is_none());
    match run(commands::run(&app, "/nope")) {
        Err(Error::Lookup(message)) => assert_eq!(message, "Unknown command: /nope"),
        other => panic!("expected a lookup error, got {other:?}"),
    }
}

#[test]
fn a_later_command_of_one_name_replaces_the_earlier() {
    let world = World::new();
    let app = boot(world.boot(), &NONE, Some(twice)).unwrap();
    let all = commands::list_commands(&app).unwrap();
    assert_eq!(all.keys().collect::<Vec<_>>(), ["ping"]);
    assert_eq!(all["ping"].description, "Ping again");
    assert_eq!(all["ping"].options, [("x", "an option")]);
    assert!(commands::find(&app, "p").unwrap().is_none());
    run(commands::run(&app, "  -ping  a b  ")).unwrap();
    assert_eq!(world.out.take(), "second a b\n");
}
