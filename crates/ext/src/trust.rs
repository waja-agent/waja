//! Trust: use project instructions, config and skills only with the user's consent.

use std::fs;
use std::path::PathBuf;

use futures_util::future::LocalBoxFuture;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Setup};
use waja_core::ui::{self, Write};
use waja_core::{App, kernel, paths};
use waja_util::{Error, Result};

use crate::{commands as life, gate, session};

pub const PLUGIN: Plugin = Plugin { id: "trust", setup };

/// The commands that say nothing of what is not decided on, of permission rules that are not used, nor of what is
/// left of the move of the config: `trust` decides, and the others are asked often by a front end, which reads only
/// their answer and shows stderr as the error.
const QUIET: &[&str] = &["trust", "query", "chat", "key"];
/// What a front end reads when one folder was decided: the answer `ok` of `waja_protocol::Query`.
const OK: &str = r#"{"ok":{}}"#;

fn setup(setup: &mut Setup) -> Result<()> {
    // behind the session that takes a command sent to it
    setup.before(&kernel::RUN, 1, |app, call| {
        let first = call.args.first().map_or("", |arg| arg.trim_start_matches(['/', '-']));
        if call.result.is_some() || QUIET.contains(&first) {
            return Ok(());
        }
        if let Some(text) = paths::left(app) {
            warn(app, text)?;
        }
        rules(app)?;
        ask(app)
    });
    commands::register(
        setup,
        Command {
            name: "trust",
            description: "Use this project's AGENTS.md, .waja and .agents/skills",
            run: trust_command,
            aliases: &[],
            options: &[
                ("off", "Take the trust back"),
                ("only", "Decide one folder alone: only <folder>, or off only <folder>"),
            ],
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
    warn(app, text)
}

/// Tells of the permission rules that are not used, and of the files that could not be read: one line for each file.
fn rules(app: &App) -> Result<()> {
    // the words are those of a file that anybody may have written
    let clean = |text: &str| -> String {
        let plain = text.chars().map(|c| if c.is_control() { ' ' } else { c });
        plain.take(120).collect()
    };
    for source in gate::sources(app).iter() {
        let mut said = Vec::new();
        if let Some(why) = &source.broken {
            said.push(format!(
                "cannot be read ({why}), so every call has to be allowed by the user"
            ));
        }
        if let Some((rule, why)) = source.skipped.first() {
            let of = match source.skipped.len() {
                1 => "hold a rule that is not used".to_owned(),
                many => format!("hold {many} rules that are not used, the first"),
            };
            said.push(format!("{of}: {} ({})", clean(rule), clean(why)));
        }
        if !said.is_empty() {
            let text = format!(
                "The permissions in {} {}. `{} query permissions` tells more.",
                clean(&source.name(app)),
                said.join(", and "),
                paths::command(app)
            );
            warn(app, text)?;
        }
    }
    Ok(())
}

/// One line on stderr.
fn warn(app: &App, text: String) -> Result<()> {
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

/// `trust` and `trust off` decide every project folder from here upward, with `only <folder>` that
/// one alone. A terminal session starts again with what changed. A program that was asked from
/// outside, as by a front end, goes on: the `AGENTS.md` and the prompts of the folder are looked up
/// for each message, and its skills, settings and plugins count from the next program on.
fn trust(app: &App, args: &str) -> Result<()> {
    let (on, rest) = match commands::word(args) {
        ("off", rest) => (false, rest),
        _ => (true, args),
    };
    let only = match commands::word(rest) {
        ("", _) => None,
        ("only", "") => {
            return Err(Error::Runtime(
                "It is trust only <folder>, or trust off only <folder>".into(),
            ));
        }
        ("only", folder) => Some(folder),
        _ => return Err(Error::Runtime("It is trust, or trust off".into())),
    };
    let mut projects = paths::projects(app, None);
    if projects.is_empty() {
        return Err(Error::Lookup(
            "No AGENTS.md, .waja or .agents/skills here or in a folder above".into(),
        ));
    }
    if let Some(folder) = only {
        projects = named(app, projects, folder)?;
    }
    paths::set_trust_all(app, &projects, on)?;
    if only.is_some() {
        ui::write(app, OK)?;
    } else {
        let said = if on { "Trusted" } else { "Not trusted" };
        for project in &projects {
            ui::write(app, &format!("{said}: {}", project.display()))?;
        }
    }
    if session::local(app) {
        life::reload(app, "")?; // it starts again with what changed
    }
    Ok(())
}

/// Those of `projects` that are the folder the user named, as the same folder on disk: one, or
/// more when the working directory goes through it by a link too.
fn named(app: &App, projects: Vec<PathBuf>, folder: &str) -> Result<Vec<PathBuf>> {
    let wanted = fs::canonicalize(app.cwd().join(folder)).ok();
    let found: Vec<PathBuf> = projects
        .into_iter()
        .filter(|project| wanted.is_some() && fs::canonicalize(project).ok() == wanted)
        .collect();
    if found.is_empty() {
        return Err(Error::Lookup(format!("No project folder here or above: {folder}")));
    }
    Ok(found)
}
