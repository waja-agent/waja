//! Built-in commands: `help`, `init`, `cleanup`, and those of the life cycle: `exit` (`quit`),
//! `reload` (`restart`), with the shutdown and restart they go through.

use std::cell::Cell;

use futures_util::future::LocalBoxFuture;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Point, Setup};
use waja_core::{App, kernel, paths, ui};
use waja_util::{Error, Result, posix};

use crate::{agent, header};

const LAUNCH_OPTIONS: &str = "Launch options before the command
  --config='{\"model\":\"...\"}'   Override settings for this process
  --isolated                   Save overrides, settings and secrets in the chat";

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
            name: "help",
            description: "List commands",
            run: help_command,
            aliases: &["?"],
            options: &[],
        },
    );
    commands::register(
        setup,
        Command {
            name: "init",
            description: "Set up this directory or draft AGENTS.md",
            run: init_command,
            aliases: &[],
            options: &[
                (
                    "shared",
                    "Put the config into the dir itself, to share with the project",
                ),
                ("agents", "Draft or update project instructions with the current agent"),
            ],
        },
    );
    commands::register(
        setup,
        Command {
            name: "cleanup",
            description: "Delete old Waja files such as chats: cleanup <days>, 7 by default",
            run: cleanup_command,
            aliases: &[],
            options: &[],
        },
    );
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

fn help_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        ui::write(app, LAUNCH_OPTIONS)?;
        for (name, command) in commands::list_commands(app)? {
            let names = std::iter::once(name.as_str())
                .chain(command.aliases.iter().copied())
                .map(|name| format!("/{name}"))
                .collect::<Vec<_>>()
                .join(", ");
            let options: Vec<&str> = command.options.iter().map(|(name, _)| *name).collect();
            let options = if options.is_empty() {
                String::new()
            } else {
                format!(" [{}]", options.join(" | "))
            };
            let names = ui::paint(app, &format!("{names:<20}"), "highlight", false);
            ui::write(app, &format!("  {names} {}{options}", command.description))?;
        }
        Ok(())
    })
}

fn init_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args == "agents" {
            return kernel::message(app, "Inspect the project and create or update AGENTS.md with verified build, test, structure and development instructions. Preserve existing project rules. Use native workspace tools.").await;
        }
        init(app, &args)
    })
}

/// Gives the working directory its own config: the user's own, or with `shared` one in the
/// directory itself.
fn init(app: &App, args: &str) -> Result<()> {
    if !matches!(args, "" | "shared") {
        return Err(Error::Runtime("Use init, init shared or init agents".into()));
    }
    let cwd = app.cwd();
    let shared = cwd.join(paths::DIR);
    let own = paths::is_home(app, &shared); // the home folder: its config is the global one
    if !args.is_empty() && paths::is_a_home(app, &shared) {
        return Err(Error::Runtime(format!(
            "{} is Waja's own folder. Config files of this directory are stored in {}",
            shared.display(),
            paths::personal(app, if own { None } else { Some(&cwd) }).display()
        )));
    }
    let root = if args.is_empty() {
        paths::personal(app, if own { None } else { Some(&cwd) })
    } else {
        shared
    };
    for name in ["extensions", "skills"] {
        std::fs::create_dir_all(root.join(name))?;
    }
    if !args.is_empty() {
        paths::set_trust(app, &cwd, true)?; // the user's own folder needs no question
    }
    let mut rows = vec![
        format!("Directory specific configuration initialized for {}.", cwd.display()),
        format!("Config files stored in {}", root.display()),
        "Current configs hierarchy:".to_string(),
    ];
    rows.extend(
        header::hierarchy(app, false)?
            .into_iter()
            .map(|row| format!(" - {row}")),
    );
    agent::note(app, format!("/init {args}").trim(), &rows.join("\n"))
}

fn cleanup_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let days = if args.is_empty() {
            Some(7)
        } else if args.bytes().all(|byte| byte.is_ascii_digit()) {
            args.parse::<u64>().ok()
        } else {
            None
        };
        let days = days.ok_or_else(|| Error::Runtime("It is cleanup, or cleanup <days>".into()))?;
        cleanup(app, days)
    })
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
