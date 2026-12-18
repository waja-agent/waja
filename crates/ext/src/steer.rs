//! Steering: here only the command `stop`.

use futures_util::future::LocalBoxFuture;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, kernel};
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin { id: "steer", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "stop",
            description: "Interrupt the answer that is being made",
            run: stop_command,
            aliases: &[],
            options: &[],
        },
    );
    Ok(())
}

fn stop_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if !kernel::interrupt(app) {
            return Err(Error::Runtime("No message is being answered".into()));
        }
        Ok(())
    })
}
