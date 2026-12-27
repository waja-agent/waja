//! Agents of a team that do their work with the Claude Code of the user: the unmodified program that is
//! installed here, signed in by the user, under the gate of Waja. Of its files Waja reads the `permissions` of its
//! settings, see `gate::sources`, and nothing else.
//!
//! It is off until the user switches it on. The switch lies in the home alone, as the config of a project
//! that is trusted could turn it on too.

pub mod ask;
pub mod door;
pub(crate) mod kept;
pub(crate) mod talk;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, paths, ui};
use waja_protocol::{Query, encode_query};
use waja_util::fs::write_atomic;
use waja_util::{Error, Result};

const SWITCH: &str = "claude-code.json";

pub const PLUGIN: Plugin = Plugin {
    id: "waja/claude",
    setup,
};

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "claude",
            description: "Let agents work with the Claude Code of the user, or do not: claude on | off",
            run: command,
            aliases: &[],
            options: &[
                ("on", "Agents that are set so work with Claude Code"),
                ("off", "No agent starts Claude Code"),
            ],
        },
    );
    talk::setup(setup);
    Ok(())
}

/// Whether the user lets agents work with Claude Code.
pub fn allowed(app: &App) -> bool {
    let text = std::fs::read(app.home().join(SWITCH)).unwrap_or_default();
    serde_json::from_slice(&text).is_ok_and(|switch: Value| switch["on"] == true)
}

fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let on = match args.trim() {
            "on" => true,
            "off" => false,
            _ => return Err(Error::Runtime("It is claude on | off".into())),
        };
        {
            let _lock = paths::locked(app)?;
            let text = format!("{}\n", json!({"on": on}));
            write_atomic(&app.home().join(SWITCH), text.as_bytes())?;
        }
        ui::write(app, &encode_query(&Query::Ok {}))
    })
}
