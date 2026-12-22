//! Formatters of the personal config. One gets the text on its standard input before the file is
//! written and never touches the file, so a snapshot holds exactly what was written. A project
//! cannot name one: it would run a program of its own after every edit.
use std::path::Path;
use std::time::Duration;

use serde_json::Value;
use waja_core::{App, config, kernel, paths};
use waja_util::{Error, Result, child};

use super::files;

const PATIENCE: Duration = Duration::from_secs(10);

/// Held from the reading of a file to its writing. Calls of one reply run at the same time, and
/// an edit that waits for its formatter must not be overtaken by another one of the same file.
#[derive(Default)]
pub(super) struct Turn(pub tokio::sync::Mutex<()>);

/// The text as the first formatter for this kind of file leaves it, and what the model should
/// know of it. A formatter that fails changes nothing.
pub(super) async fn shape(app: &App, path: &Path, text: String) -> Result<(String, Vec<String>)> {
    let mut notes = Vec::new();
    let settings = config::read(&paths::personal(app, None).join("config.json"))?;
    let kind = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    for (name, spec) in settings
        .get("formatter")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let words = |key: &str| -> Option<Vec<&str>> { spec[key].as_array()?.iter().map(Value::as_str).collect() };
        let (Some(command), Some(kinds)) = (words("command").filter(|c| !c.is_empty()), words("extensions")) else {
            notes.push(format!(
                "Formatter {name} did not run: it needs command and extensions as lists of words"
            ));
            continue;
        };
        if !kinds.iter().any(|k| k.trim_start_matches('.') == kind) {
            continue;
        }
        let command: Vec<String> = command
            .iter()
            .map(|word| word.replace("$FILE", &path.to_string_lossy()))
            .collect();
        match run(app, &command, &text).await {
            Ok(shaped) if shaped == text => return Ok((text, notes)),
            Ok(shaped) => {
                notes.push(format!(
                    "Formatted by {name}: the file differs from what you sent. Read it before you edit it again."
                ));
                return Ok((shaped, notes));
            }
            Err(Error::Interrupted { partial }) => return Err(Error::Interrupted { partial }),
            Err(why) => notes.push(format!("Formatter {name} failed, the text is as you sent it: {why}")),
        }
    }
    Ok((text, notes))
}

async fn run(app: &App, command: &[String], text: &str) -> Result<String> {
    let cwd = app.cwd();
    let cancel = kernel::cancel(app);
    let output = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        output = tokio::time::timeout(PATIENCE, child::filter(command, &cwd, app.started_env(), text, files::FILE_LIMIT)) =>
            output.map_err(|_| Error::Runtime(format!("no answer within {} seconds", PATIENCE.as_secs())))??,
    };
    if output.text.len() > files::FILE_LIMIT {
        return Err(Error::Runtime("it returned more than 1 MiB".into()));
    }
    if !output.ok {
        let why = super::flat(&output.errors);
        return Err(Error::Runtime(if why.is_empty() { output.status } else { why }));
    }
    let shaped = String::from_utf8(output.text).map_err(|_| Error::Runtime("it returned no UTF-8 text".into()))?;
    if shaped.is_empty() && !text.is_empty() {
        return Err(Error::Runtime("it returned nothing".into()));
    }
    files::check(&shaped)?;
    Ok(shaped)
}
