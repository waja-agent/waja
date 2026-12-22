//! The working directory and what surrounds it: in the system prompt, and `/cwd` to move the session.

use futures_util::future::LocalBoxFuture;
use waja_core::commands::{self, Command};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, config};
use waja_util::{Error, Result};

use crate::statusline::{self, Item};
use crate::{agent, commands as life, header};

pub const PLUGIN: Plugin = Plugin { id: "cwd", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    // ahead of what depends on it
    setup.after(&agent::SECTIONS, -1, |app, call| {
        let text = config::prompt(app, "cwd")?.replace("{cwd}", &app.cwd().display().to_string());
        if let Some(sections) = call.result.as_mut() {
            agent::put(sections, "cwd", &text);
            agent::put(sections, "environment", &environment(app));
        }
        Ok(())
    });
    setup.after(&statusline::ITEMS, -5, |app, call| {
        let item = Item {
            text: header::short(app, &app.cwd()),
            title: "Working directory".into(),
            ..Item::default()
        };
        if let Some(items) = call.result.as_mut() {
            items.push(("cwd".into(), item));
        }
        Ok(())
    });
    commands::register(
        setup,
        Command {
            name: "cwd",
            description: "Show the working directory, or move the session to another: cwd [path]",
            run: cwd_command,
            aliases: &[],
            options: &[],
        },
    );
    Ok(())
}

/// What a model would otherwise ask the shell for, or guess.
fn environment(app: &App) -> String {
    let system = if cfg!(target_os = "macos") { "macOS" } else { "Linux" };
    let machine = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    let cwd = app.cwd();
    // a worktree has a file of that name
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists());
    let root = root.map_or_else(|| "none".to_string(), |dir| dir.display().to_string());
    let temporary = app.env("TMPDIR").filter(|dir| !dir.is_empty());
    let temporary = temporary.unwrap_or_else(|| "/tmp".to_string());
    format!(
        "Platform: {system} {machine}\nGit repository: {root}\nTemporary files go outside the project, in {temporary}"
    )
}

fn cwd_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { cwd(app, &args) })
}

fn cwd(app: &App, args: &str) -> Result<()> {
    if args.is_empty() {
        return agent::note(app, "/cwd", &app.cwd().display().to_string());
    }
    let typed = if args == "~" {
        app.user_home().to_path_buf()
    } else if let Some(rest) = args.strip_prefix("~/") {
        app.user_home().join(rest.trim_start_matches('/'))
    } else {
        app.cwd().join(args)
    };
    let dir = std::fs::canonicalize(typed)
        .ok()
        .filter(|dir| dir.is_dir())
        .ok_or_else(|| Error::Runtime(format!("No such directory: {args}")))?;
    app.set_cwd(dir.clone());
    agent::note(
        app,
        &format!("/cwd {args}"),
        &format!("Working directory changed to {}", dir.display()),
    )?;
    // Config roots, extensions and shells belong to the directory: all of it starts again there.
    life::reload(app, "")
}
