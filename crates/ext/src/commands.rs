//! Built-in commands of the life cycle: `exit` (`quit`), `reload` (`restart`), and the shutdown
//! and restart they go through.

use std::cell::Cell;

use futures_util::future::LocalBoxFuture;
use waja_core::App;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Point, Setup};
use waja_util::{Error, Result, posix};

/// How to start again: the arguments, and whether to go on with the current session.
#[derive(Clone)]
pub struct Restart {
    pub argv: Vec<String>,
    pub resume: bool,
}

/// Releases what the process holds, at exit and before a restart replaces it. The argument says
/// whether it is a restart.
pub const SHUTDOWN: Point<bool, ()> = Point::new("extensions.commands.shutdown");
pub const RESTART: Point<Restart, ()> = Point::new("extensions.commands.restart");
pub const RELOAD: Point<String, ()> = Point::new("extensions.commands.reload");
/// Deletes what Waja keeps and nobody used for this many days. Empty: whoever keeps files deletes
/// its own in an after-hook, and says what it deleted.
pub const CLEANUP: Point<u64, ()> = Point::new("extensions.commands.cleanup");

pub const PLUGIN: Plugin = Plugin { id: "commands", setup };

#[derive(Default)]
struct State {
    shut: Cell<bool>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "reload",
            description: "Restart Waja and load extensions again",
            run: reload_command,
            aliases: &["restart"],
            options: &[],
        },
    );
    commands::register(
        setup,
        Command {
            name: "exit",
            description: "Exit Waja",
            run: exit_command,
            aliases: &["quit"],
            options: &[],
        },
    );
    Ok(())
}

fn reload_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { reload(app, &args) })
}

fn exit_command(_app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async { Err(Error::Exit(0)) })
}

/// Releases process resources, once per process: a later call, after a hook failed too, does
/// nothing.
pub fn shutdown(app: &App, reloading: bool) -> Result<()> {
    if app.state::<State>().shut.replace(true) {
        return Ok(());
    }
    SHUTDOWN.call(app, reloading, |_, _| Ok(()))
}

/// Replaces the process by a new one with these arguments, in the environment it started with;
/// `resume` goes on with the current session. Returns only with the error that kept it.
pub fn restart(app: &App, argv: Vec<String>, resume: bool) -> Result<()> {
    RESTART.call(app, Restart { argv, resume }, |app, restart| {
        shutdown(app, true)?;
        Err(posix::exec(
            app.program(),
            &restart.argv,
            &app.started_env(),
            &app.cwd(),
        ))
    })
}

/// Restarts with `args` as one argument, going on with the session.
pub fn reload(app: &App, args: &str) -> Result<()> {
    RELOAD.call(app, args.to_string(), |app, args| {
        let argv = if args.is_empty() { Vec::new() } else { vec![args] };
        restart(app, argv, true)
    })
}

/// Deletes what Waja keeps and nobody used for `days` days. Nothing here.
pub fn cleanup(app: &App, days: u64) -> Result<()> {
    CLEANUP.call(app, days, |_, _| Ok(()))
}
