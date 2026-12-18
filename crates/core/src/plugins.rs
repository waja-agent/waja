//! Plugins: the `plugins/<author>/<repo>/` folders of all config roots and which of them are on,
//! and the toggles of the plugins built into the program.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use waja_util::{Error, Result};

use crate::app::App;
use crate::config::{self, Settings};
use crate::paths;

/// A plugin folder.
#[derive(Clone, Debug)]
pub struct Found {
    /// `<author>/<repo>`, as its folder is named.
    pub name: String,
    pub path: PathBuf,
    /// Its `plugin.json`: title, description, version, dependencies, disabled.
    pub meta: Settings,
}

#[derive(Default)]
struct State {
    /// The plugins that are on, as boot found them: fixed until the process starts again.
    loaded: RefCell<Vec<Found>>,
}

/// The `<author>/<repo>` folders under `plugins` of a root, in no particular order.
fn folders_of(root: &Path) -> Vec<PathBuf> {
    let visible = |path: &PathBuf| {
        path.is_dir()
            && path
                .file_name()
                .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
    };
    let children = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|entries| entries.flatten().map(|entry| entry.path()).filter(visible).collect())
            .unwrap_or_default()
    };
    children(&root.join("plugins"))
        .iter()
        .flat_map(|author| children(author))
        .collect()
}

/// All plugins by name; of one that several roots have, the closest root's. `meta` reads each
/// `plugin.json`.
fn scan(app: &App, meta: impl Fn(&Path) -> Result<Settings>) -> Result<BTreeMap<String, Found>> {
    let mut plugins = BTreeMap::new();
    for root in paths::roots(app, None, false).iter().rev() {
        for folder in folders_of(root) {
            let (Some(repo), Some(author)) = (folder.file_name(), folder.parent().and_then(Path::file_name)) else {
                continue;
            };
            let name = format!("{}/{}", author.to_string_lossy(), repo.to_string_lossy());
            let meta = meta(&folder.join("plugin.json"))?;
            plugins.insert(
                name.clone(),
                Found {
                    name,
                    path: folder,
                    meta,
                },
            );
        }
    }
    Ok(plugins)
}

/// All plugins by name, in alphabetical order. A `plugin.json` that cannot be read counts as empty
/// here; [`enabled`] reports it.
pub fn found(app: &App) -> BTreeMap<String, Found> {
    scan(app, |file| Ok(config::read(file).unwrap_or_default())).unwrap_or_default()
}

/// The `plugins` object of the config: on or off by name.
fn toggles(app: &App) -> Result<Settings> {
    match config::load(app)?.remove("plugins") {
        None => Ok(Settings::new()),
        Some(Value::Object(toggles)) => Ok(toggles),
        Some(_) => Err(Error::Runtime("plugins must be a JSON object".into())),
    }
}

/// Python's truth of a JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(on) => *on,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
    }
}

/// The plugin folders that are on: `plugins` in the config says so by name, and the plugin's own
/// `disabled` where it does not.
pub fn enabled(app: &App) -> Result<Vec<Found>> {
    let toggles = toggles(app)?;
    let all = scan(app, config::read)?;
    Ok(all
        .into_values()
        .filter(|plugin| match toggles.get(&plugin.name) {
            Some(toggle) => truthy(toggle),
            None => !plugin.meta.get("disabled").is_some_and(truthy),
        })
        .collect())
}

/// Whether the built-in plugin `id` is on: `plugins` in the config says so, else it is.
pub fn on(app: &App, id: &str) -> Result<bool> {
    Ok(toggles(app)?.get(id).is_none_or(truthy))
}

/// The plugin folders that are on, as boot found them.
pub fn loaded(app: &App) -> Vec<Found> {
    app.state::<State>().loaded.borrow().clone()
}

pub(crate) fn set_loaded(app: &App, plugins: Vec<Found>) {
    *app.state::<State>().loaded.borrow_mut() = plugins;
}

/// The folders of this name that the loaded plugins bring, such as `skills` or `prompts`.
pub fn folders(app: &App, name: &str) -> Vec<PathBuf> {
    loaded(app)
        .into_iter()
        .map(|plugin| plugin.path.join(name))
        .filter(|folder| folder.is_dir())
        .collect()
}
