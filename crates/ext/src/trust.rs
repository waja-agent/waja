//! Trust: use project instructions, config and skills only with the user's consent.

use futures_util::future::LocalBoxFuture;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Setup};
use waja_core::ui::{self, Write};
use waja_core::{App, kernel, paths};
use waja_util::{Error, Result};

use crate::{commands as life, input};

pub const PLUGIN: Plugin = Plugin { id: "trust", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    // behind the session that takes a command sent to it
    setup.before(&kernel::RUN, 1, |app, call| {
        let first = call.args.first().map_or("", |arg| arg.trim_start_matches(['/', '-']));
        // `query` is asked for often by a front end, which reads only its answer: it says nothing
        if call.result.is_some() || first == "trust" || first == "query" {
            return Ok(());
        }
        ask(app)
    });
    commands::register(
        setup,
        Command {
            name: "trust",
            description: "Use this project's AGENTS.md, .waja and .agents/skills",
            run: trust_command,
            aliases: &[],
            options: &[("off", "Take the trust back")],
        },
    );
    Ok(())
}

/// Names the project folders that were not decided on yet. It asks nothing and changes no trust:
/// the user answers with the command `trust`.
fn ask(app: &App) -> Result<()> {
    let new: Vec<String> = paths::projects(app, None)
        .into_iter()
        .filter(|project| paths::trust(app, project).is_none())
        .map(|project| project.display().to_string())
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let text = format!(
        "Not trusted yet, so not used: {}. `{} trust` accepts.",
        new.join(", "),
        paths::command(app)
    );
    ui::write_with(
        app,
        Write {
            text,
            error: true,
            end: "\n".to_string(),
            mark: String::new(),
        },
    )
}

fn trust_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { trust(app, &args) })
}

fn trust(app: &App, args: &str) -> Result<()> {
    if !matches!(args, "" | "off") {
        return Err(Error::Runtime("It is trust, or trust off".into()));
    }
    let projects = paths::projects(app, None);
    if projects.is_empty() {
        return Err(Error::Lookup(
            "No AGENTS.md, .waja or .agents/skills here or in a folder above".into(),
        ));
    }
    let on = args.is_empty();
    for project in &projects {
        paths::set_trust(app, project, on)?;
        let said = if on { "Trusted" } else { "Not trusted" };
        ui::write(app, &format!("{said}: {}", project.display()))?;
    }
    if input::in_session(app) {
        life::reload(app, "")?; // it starts again with what changed
    }
    Ok(())
}
