//! Commands: `/name args` in the interactive session, `waja name args` from a shell.

use std::collections::BTreeMap;

use futures_util::future::LocalBoxFuture;
use waja_util::{Error, Result};

use crate::app::App;
use crate::hooks::{Point, Setup};

/// What a command does: it receives the argument string. An exit code goes out as `Error::Exit`.
pub type Handler = for<'a> fn(&'a App, String) -> LocalBoxFuture<'a, Result<()>>;

#[derive(Clone)]
pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub run: Handler,
    pub aliases: &'static [&'static str],
    /// What its first argument may be, each with what it does: offered where a command is typed.
    pub options: &'static [(&'static str, &'static str)],
}

/// All commands by name. Modules add theirs to the result.
pub const LIST_COMMANDS: Point<(), BTreeMap<String, Command>> = Point::new("core.commands.list_commands");

/// Add `command` to [`LIST_COMMANDS`]; of two with one name, the later wins.
pub fn register(setup: &mut Setup, command: Command) {
    setup.after(&LIST_COMMANDS, 0, move |_, call| {
        if let Some(commands) = call.result.as_mut() {
            commands.insert(command.name.to_string(), command.clone());
        }
        Ok(())
    });
}

pub fn list_commands(app: &App) -> Result<BTreeMap<String, Command>> {
    LIST_COMMANDS.call(app, (), |_, ()| Ok(BTreeMap::new()))
}

/// The command with this name, else the first with this alias.
pub fn find(app: &App, name: &str) -> Result<Option<Command>> {
    let mut commands = list_commands(app)?;
    if let Some(command) = commands.remove(name) {
        return Ok(Some(command));
    }
    Ok(commands.into_values().find(|command| command.aliases.contains(&name)))
}

/// The first word of an argument string, and the rest behind it as it stands.
pub fn word(args: &str) -> (&str, &str) {
    match args.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (args, ""),
    }
}

tokio::task_local! {
    /// Dynamic commands share a handler, but keep the name typed by the user.
    pub static INVOKED: String;
}

/// Run a command line such as `help` or `/init`.
pub async fn run(app: &App, line: &str) -> Result<()> {
    let line = line.trim();
    let (name, args) = line.split_once(' ').unwrap_or((line, ""));
    let Some(command) = find(app, name.trim_start_matches(['/', '-']))? else {
        return Err(Error::Lookup(format!("Unknown command: {name}")));
    };
    INVOKED
        .scope(name.trim_start_matches(['/', '-']).into(), async {
            (command.run)(app, args.trim().to_string()).await
        })
        .await
}
