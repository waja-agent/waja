//! The keeper: a waja that owns the chats of the app, so that work goes on when the app is gone. The app
//! talks with it through a link of its own, see [`link`]; `waja keeper` asks it what needs no key. An app
//! that has no keeper gets its rooms run by a child of its own, see [`inside`].

mod boot;
pub mod clock;
mod door;
pub mod host;
pub mod inside;
pub mod kept;
mod lines;
pub mod link;
pub mod log;
pub mod meter;
mod program;
pub mod wire;

use futures_util::future::LocalBoxFuture;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, ui};
use waja_protocol::keeper::{FromKeeper, ToKeeper};
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin {
    id: "waja/keeper",
    setup,
};

const NONE: &str = "The keeper is not running";

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "keeper",
            description: "What goes on while the app is closed: keeper status|stop",
            run: keeper_command,
            aliases: &[],
            options: &[
                ("status", "How many chats work, and how many questions wait"),
                ("stop", "Stop all of them, with their terminals, and end the keeper"),
            ],
        },
    );
    Ok(())
}

fn keeper_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let what = match args.as_str() {
            "status" => ToKeeper::Status {},
            "stop" => ToKeeper::StopAll {},
            _ => return Err(Error::Runtime("Use keeper status or keeper stop".into())),
        };
        let said = match link::ask(app.home(), &what).await? {
            None => NONE.into(),
            Some(FromKeeper::Status {
                version,
                working,
                waiting,
            }) => format!("Waja keeper {version}: {working} working, {waiting} waiting"),
            Some(FromKeeper::Stopped {}) => "The keeper has ended".into(),
            Some(_) => return Err(Error::Runtime("The keeper gives no answer to that".into())),
        };
        ui::write(app, &said)
    })
}
