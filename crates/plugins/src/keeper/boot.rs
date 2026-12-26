//! What the app gives its link, and the link the keeper that it starts: one line through a pipe. It holds
//! the key and what the programs of the chats get as their environment, so it is in no argument, no
//! variable, no file and no error.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use waja_core::{App, ui};
use waja_protocol::keeper::{KeeperSettings, ToKeeper, decode_to_keeper};
use waja_util::{Error, Result};

use super::wire::Key;

pub struct Boot {
    /// All that the programs of the chats get.
    pub env: Vec<(String, String)>,
    /// The program of the app, which shows what there is to tell.
    pub app: Option<PathBuf>,
    pub settings: KeeperSettings,
    /// Whether the link ends as soon as the keeper is there.
    pub only_start: bool,
    pub times: Times,
    /// The version it says it has; a test may play another one.
    pub version: String,
    /// The line, for the keeper that is started with it.
    line: String,
}

/// What is wrong with the line is not said: it may hold the key.
fn unfit() -> Error {
    Error::Runtime("The first line is not what the app sends".into())
}

/// How long the keeper waits for this and that. Only a debug build takes others from the boot line.
#[derive(Clone, Copy)]
pub struct Times {
    /// Until a keeper with nothing to do ends, and until it asks again whether a command still runs.
    pub idle: Duration,
    /// Until a connection has to be proved.
    pub proof: Duration,
    /// How long what there is to tell is collected.
    pub notes: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(60),
            proof: Duration::from_secs(5),
            notes: Duration::from_secs(10),
        }
    }
}

impl Boot {
    /// Reads the first line of the input, with the key.
    pub async fn read(app: &App) -> Result<(Key, Self)> {
        let read = Self::first(app).await?;
        let read = read.and_then(|(line, value)| {
            let key = Key::from_hex(value["key"].as_str()?)?;
            Some((key, Self::of(line, &value, app.version())?))
        });
        read.ok_or_else(unfit)
    }

    /// The same for a program that is to have no key. A line with one is not for it.
    pub async fn without_key(app: &App) -> Result<Self> {
        let read = Self::first(app).await?.filter(|(_, value)| value.get("key").is_none());
        let read = read.and_then(|(line, value)| Self::of(line, &value, app.version()));
        read.ok_or_else(unfit)
    }

    async fn first(app: &App) -> Result<Option<(String, Value)>> {
        let line = ui::read_line(app).await?;
        Ok(line.and_then(|line| {
            let value = serde_json::from_str(&line).ok()?;
            Some((line, value))
        }))
    }

    fn of(line: String, value: &Value, version: &str) -> Option<Self> {
        let env = value["env"]
            .as_array()?
            .iter()
            .map(|pair| match pair.as_array()?.as_slice() {
                [Value::String(name), Value::String(value)] => Some((name.clone(), value.clone())),
                _ => None,
            });
        let test = &value["test"];
        let time = |name: &str, usual: Duration| match test[name].as_u64() {
            Some(shorter) if cfg!(debug_assertions) => Duration::from_millis(shorter),
            _ => usual,
        };
        let usual = Times::default();
        Some(Self {
            env: env.collect::<Option<_>>()?,
            app: value["app"].as_str().map(PathBuf::from),
            settings: match decode_to_keeper(&json!({"settings": value["settings"]}).to_string()) {
                Ok(ToKeeper::Settings(settings)) => settings,
                _ => KeeperSettings::default(),
            },
            only_start: value["only_start"].as_bool().unwrap_or_default(),
            times: Times {
                idle: time("idle", usual.idle),
                proof: time("proof", usual.proof),
                notes: time("notes", usual.notes),
            },
            version: match test["version"].as_str() {
                Some(other) if cfg!(debug_assertions) => other.into(),
                _ => version.into(),
            },
            line,
        })
    }

    pub fn line(&self) -> &str {
        &self.line
    }
}
