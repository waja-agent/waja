//! Configuration: the `config.json` and `.env` files of all config roots, merged, the closest
//! root winning. An app keeps its settings. An optional local layer receives both settings and
//! secrets.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;
use waja_util::fs::{read_optional, set_private, write_atomic};
use waja_util::{Error, Result};

use crate::hooks::Point;
use crate::{App, paths, plugins};

/// One `config.json`, or the merged settings.
pub type Settings = serde_json::Map<String, Value>;

/// The config of an app as one object, the caller's own.
pub const LOAD: Point<(), Settings> = Point::new("core.config.load");

/// The files as the app read them once, farthest root first, kept so that forgetting a setting
/// reveals the next layer.
type Layers = Vec<(PathBuf, Settings)>;

#[derive(Default)]
struct State {
    layers: RefCell<Option<Layers>>,
    settings: RefCell<Settings>,
    local: RefCell<Option<PathBuf>>,
}

/// Put new values into base, going into objects that both have.
pub fn merge(base: &mut Settings, new: Settings) {
    for (key, value) in new {
        match (value, base.get_mut(&key)) {
            (Value::Object(new), Some(Value::Object(old))) => merge(old, new),
            (value, _) => {
                base.insert(key, value);
            }
        }
    }
}

/// Read one JSON object, naming its source on failure.
pub fn parse(text: &str, source: &str) -> Result<Settings> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(values)) => Ok(values),
        Ok(_) => Err(Error::Runtime(format!("Expected a JSON object in {source}"))),
        Err(error) => Err(Error::Runtime(format!("{source}: {error}"))),
    }
}

/// A settings file, empty if absent.
pub fn read(file: &Path) -> Result<Settings> {
    match read_optional(file)? {
        Some(text) => parse(&text, &file.display().to_string()),
        None => Ok(Settings::new()),
    }
}

/// The local layer, a config root of its own that wins over all others.
pub fn local(app: &App) -> Option<PathBuf> {
    app.state::<State>().local.borrow().clone()
}

pub fn set_local(app: &App, root: Option<PathBuf>) {
    *app.state::<State>().local.borrow_mut() = root;
}

/// The config root settings are saved to: the local layer or the user's own for the closest
/// folder that has any root, else the global one.
pub fn closest(app: &App) -> PathBuf {
    if let Some(local) = local(app) {
        return local;
    }
    let roots = paths::roots(app, None, false);
    match roots.first() {
        Some(first) if *first != paths::root(app) => {
            if *first == paths::global(app) || first.starts_with(app.home().join("config")) {
                first.clone()
            } else {
                paths::personal(app, first.parent())
            }
        }
        _ => paths::personal(app, None),
    }
}

/// What to do to a layer: change it and say whether the file needs writing.
type Edit<'a> = &'a dyn Fn(&mut Settings) -> bool;

fn layer<'a>(layers: &'a mut Layers, file: &Path) -> &'a mut Settings {
    let at = layers.iter().position(|(path, _)| path == file).unwrap_or_else(|| {
        layers.push((file.to_path_buf(), Settings::new()));
        layers.len() - 1
    });
    &mut layers[at].1
}

/// Merge the layers at startup and after local edits. Apply edits separately to the latest file
/// on disk.
fn update(app: &App, edit: Option<Edit>, persist: bool) -> Result<()> {
    let state = app.state::<State>();
    let cached = state.layers.borrow().clone();
    let mut layers = match cached {
        Some(layers) => layers,
        None => {
            let mut layers = Layers::new();
            for root in paths::roots(app, None, false).iter().rev() {
                let file = root.join("config.json");
                let values = read(&file)?;
                layers.push((file, values));
            }
            layers
        }
    };
    if let Some(local) = local(app) {
        let file = local.join("config.json");
        if !layers.iter().any(|(path, _)| *path == file) {
            layers.push((file.clone(), read(&file)?));
        }
    }
    let file = closest(app).join("config.json");
    if let Some(edit) = edit {
        edit(layer(&mut layers, &file));
    }
    let mut merged = Settings::new();
    for (_, values) in &layers {
        merge(&mut merged, values.clone());
    }
    *state.layers.borrow_mut() = Some(layers);
    *state.settings.borrow_mut() = merged;
    if let (Some(edit), true) = (edit, persist) {
        let _lock = paths::locked(app)?;
        let mut current = read(&file)?;
        if edit(&mut current) {
            let text = serde_json::to_string_pretty(&current)?;
            write_atomic(&file, format!("{text}\n").as_bytes())?;
        }
    }
    Ok(())
}

/// The config of this app as one object, the caller's own: the files as it read them once, and
/// what it changed since.
pub fn load(app: &App) -> Result<Settings> {
    LOAD.call(app, (), |app, ()| {
        let state = app.state::<State>();
        if state.layers.borrow().is_none() {
            update(app, None, false)?;
        }
        let copy = state.settings.borrow().clone();
        Ok(copy)
    })
}

/// Merge values into this app and, by default, its writable `config.json`.
pub fn save(app: &App, values: Settings, persist: bool) -> Result<()> {
    let edit = |layer: &mut Settings| {
        merge(layer, values.clone());
        true
    };
    update(app, Some(&edit), persist)
}

/// Take the value under this path of keys out of this app's config and the saved `config.json`,
/// so the further roots decide it again.
pub fn forget(app: &App, keys: &[&str]) -> Result<()> {
    let Some((last, parents)) = keys.split_last() else {
        return Ok(());
    };
    let remove = |layer: &mut Settings| {
        let mut at = layer;
        for key in parents {
            match at.get_mut(*key) {
                Some(Value::Object(next)) => at = next,
                _ => return false,
            }
        }
        at.remove(*last).is_some()
    };
    update(app, Some(&remove), true)
}

/// Name and value of a `.env` line such as `NAME=value` or `export NAME="value"`; an empty name
/// for any other.
fn variable(line: &str) -> (&str, &str) {
    let line = line.trim();
    let line = line.strip_prefix("export ").unwrap_or(line);
    match line.split_once('=') {
        Some((name, value)) if !name.starts_with('#') => (name.trim(), value.trim().trim_matches(['"', '\''])),
        _ => ("", ""),
    }
}

/// The variables of one root.
pub fn variables(root: &Path) -> Result<BTreeMap<String, String>> {
    let file = root.join(".env");
    let Some(text) = read_optional(&file)? else {
        return Ok(BTreeMap::new());
    };
    parsed(&text).ok_or_else(|| Error::Runtime(format!("Invalid environment in {}", file.display())))
}

/// The variables in the text of a `.env` file; `None` for a text that is no environment.
fn parsed(text: &str) -> Option<BTreeMap<String, String>> {
    let found = text
        .lines()
        .map(variable)
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, value)| (name.to_string(), value.to_string()));
    (!text.contains('\0')).then(|| found.collect())
}

/// The variables in the `.env` files of all config roots, the closest winning, then the local
/// layer.
pub fn env(app: &App) -> Result<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    for root in paths::roots(app, None, false).iter().rev() {
        found.extend(variables(root)?);
    }
    if let Some(local) = local(app) {
        found.extend(variables(&local)?);
    }
    Ok(found)
}

/// Set a variable for this app and keep it in the `.env` of the local or global root, readable
/// by the user only. One that would not be read back the same, as a value in quotation marks, is
/// refused, and the error does not repeat the value. For a program that starts later, a variable
/// that is set in its environment, or in the `.env` of a closer root, wins over the one kept here.
pub fn set_env(app: &App, name: &str, value: &str) -> Result<()> {
    let line = format!("{name}={value}");
    if parsed(&line) != Some(BTreeMap::from([(name.to_string(), value.to_string())])) {
        return Err(Error::Runtime(format!(
            "The value for {name} cannot be kept: it would not be read back the same, as one in quotation marks"
        )));
    }
    app.set_env(name, Some(value));
    let mut file = local(app).unwrap_or_else(|| paths::personal(app, None)).join(".env");
    let _lock = paths::locked(app)?;
    if file.is_symlink() {
        // the file it leads to is written: the link stays, and nothing old is kept behind it
        file = std::fs::canonicalize(&file).map_err(|error| Error::Runtime(format!("{}: {error}", file.display())))?;
    }
    let mut lines = Vec::new();
    if file.exists() {
        set_private(&file)?;
        let text = read_optional(&file)?.unwrap_or_default();
        lines.extend(text.lines().filter(|line| variable(line).0 != name).map(str::to_string));
    }
    lines.push(line);
    write_atomic(&file, format!("{}\n", lines.join("\n")).as_bytes())
}

/// Variables from `.env` files join the app's environment at boot; one that is already set stays.
pub fn load_env(app: &App) -> Result<()> {
    for (name, value) in env(app)? {
        if app.env(&name).is_none() {
            app.set_env(&name, Some(&value));
        }
    }
    Ok(())
}

/// The text of `prompts/<name>.md` of the closest config root that has it, else of the first
/// loaded plugin that brings it.
pub fn prompt(app: &App, name: &str) -> Result<String> {
    let roots = paths::roots(app, None, false)
        .into_iter()
        .map(|root| root.join("prompts"));
    for folder in roots.chain(plugins::folders(app, "prompts")) {
        if let Some(text) = read_optional(&folder.join(format!("{name}.md")))? {
            return Ok(text.trim().to_string());
        }
    }
    Err(Error::Lookup(format!("No prompt named {name}")))
}

/// A config value as it is meant: `$NAME` stands for the environment variable NAME.
pub fn resolve(app: &App, value: &str) -> String {
    match value.strip_prefix('$') {
        Some(name) => app.env(name).unwrap_or_default(),
        None => value.to_string(),
    }
}
