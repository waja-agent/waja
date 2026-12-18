//! The session header. In this phase the helpers others call: short paths, the config roots and
//! the version.

use std::path::{Path, PathBuf};

use waja_core::hooks::Plugin;
use waja_core::{App, config, paths, ui};
use waja_util::Result;

pub const UNTRUSTED: &str = "Directory not trusted, run /trust to allow";

pub const PLUGIN: Plugin = Plugin {
    id: "header",
    setup: |_| Ok(()),
};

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
