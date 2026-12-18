//! The session header: version, working directory, where the config comes from, context files
//! and skills. Also the helpers others call: short paths, the config roots and the version.

use std::path::{Path, PathBuf};

use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, config, kernel, paths, ui};
use waja_util::Result;

use crate::{context, skills};

pub const UNTRUSTED: &str = "Directory not trusted, run /trust to allow";

pub const PLUGIN: Plugin = Plugin { id: "header", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    setup.after(&kernel::START, 0, |app, _| {
        if !app.stdin().is_tty() {
            return Ok(());
        }
        ui::write(app, &format!("Waja {}", version(app)))?;
        for (key, value) in rows(app)? {
            ui::write(app, &format!("{key:<8} {value}"))?;
        }
        Ok(())
    });
    Ok(())
}

/// A path with the user's home as `~`.
pub fn short(app: &App, path: &Path) -> String {
    match path.strip_prefix(app.user_home()) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// A config root as the header shows it: `~` for the global one, the folder the user's own one is
/// for, or the path of one in a project.
pub fn name(app: &App, root: &Path) -> String {
    if root == paths::personal(app, None) {
        return "~".to_string();
    }
    let mirror = app.home().join("config");
    match root.parent().map(|folder| folder.strip_prefix(&mirror)) {
        Some(Ok(folder)) => short(app, &Path::new("/").join(folder)),
        _ => short(app, root),
    }
}

/// The config roots from the furthest to the closest; `full` with the installation. The one
/// settings are saved to is among them, also while it is not created yet.
pub fn shown(app: &App, full: bool) -> Vec<PathBuf> {
    let saved = config::closest(app);
    let install = paths::root(app);
    let mut roots: Vec<PathBuf> = paths::roots(app, None, false)
        .into_iter()
        .rev()
        .filter(|root| full || *root != install)
        .collect();
    if !roots.contains(&saved) {
        roots.push(saved);
    }
    roots
}

/// A row for each config root with what Waja does there: all are read, one is written to. `full`
/// gives paths in place of names.
pub fn hierarchy(app: &App, full: bool) -> Result<Vec<String>> {
    let saved = config::closest(app);
    Ok(shown(app, full)
        .into_iter()
        .map(|root| {
            let label = if full {
                root.display().to_string()
            } else {
                name(app, &root)
            };
            let access = if root == saved { "(read-write)" } else { "(read)" };
            format!("{label} {}", ui::paint(app, access, "muted", false))
        })
        .collect())
}

/// The version of this Waja.
pub fn version(app: &App) -> String {
    app.version().to_string()
}

/// What the header says under the name, by label, each value in its colors.
pub fn rows(app: &App) -> Result<Vec<(String, String)>> {
    let paint = |text: &str, color: &str, bold: bool| ui::paint(app, text, color, bold);
    let cwd = app.cwd();
    let saved = config::closest(app); // the config root settings are saved to is in bold
    let roots = shown(app, false);
    let files: Vec<String> = context::files(app, None)
        .iter()
        .rev()
        .map(|file| short(app, file))
        .collect();
    let own = paths::personal(app, Some(&cwd)).is_dir() || cwd.join(paths::DIR).is_dir();
    let hint = if own {
        String::new()
    } else {
        format!(
            "\n{}",
            paint("Run /init to give this folder a custom config", "muted", false)
        )
    };
    let install = paths::root(app);
    let all = skills::skills(app);
    let builtin = all.values().filter(|skill| skill.path.starts_with(&install)).count();
    let decided = paths::projects(app, None)
        .iter()
        .all(|project| paths::trust(app, project) == Some(true));
    let warning = if decided {
        String::new()
    } else {
        format!(
            "\n{}{}",
            paint("▲ ", "warning", false),
            paint(UNTRUSTED, "muted", false)
        )
    };
    let configs: Vec<String> = roots
        .iter()
        .map(|root| {
            let name = name(app, root);
            if *root == saved {
                paint(&name, "primary", true)
            } else {
                paint(&name, "muted", false)
            }
        })
        .collect();
    Ok(vec![
        (
            "CWD".into(),
            format!("{}{warning}", paint(&short(app, &cwd), "muted", false)),
        ),
        (
            "Configs".into(),
            format!("{}{hint}", configs.join(&paint(", ", "muted", false))),
        ),
        (
            "Context".into(),
            paint(
                &if files.is_empty() {
                    "none".to_string()
                } else {
                    files.join(", ")
                },
                "muted",
                false,
            ),
        ),
        (
            "Skills".into(),
            paint(
                &format!("{builtin} built-in, {} custom", all.len() - builtin),
                "muted",
                false,
            ),
        ),
    ])
}
