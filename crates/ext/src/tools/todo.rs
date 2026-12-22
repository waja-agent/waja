//! The plan of the model for a longer task, turned on with `"todo": true` in the config. It lives
//! in the meta of the chat, so it comes back with it, and a summary carries it along.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use waja_core::{
    App,
    config::{self, Settings},
};
use waja_util::{Error, Result};

use super::ToolResult;
use crate::chat;

const KEY: &str = "todo";
const ITEMS: usize = 50;
const LENGTH: usize = 500;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    text: String,
    status: Status,
}

pub(super) fn enabled(app: &App) -> Result<bool> {
    Ok(!chat::meta(app).contains_key("parent_chat") && config::load(app)?.get(KEY) == Some(&Value::Bool(true)))
}

fn items(value: Option<&Value>) -> Option<Vec<Item>> {
    let items: Vec<Item> = serde_json::from_value(value?.clone()).ok()?;
    let fits = |item: &Item| !item.text.trim().is_empty() && item.text.chars().count() <= LENGTH;
    (items.len() <= ITEMS && items.iter().all(fits)).then_some(items)
}

/// How many are done, of those that were not given up.
fn count(items: &[Item]) -> (usize, usize) {
    let with = |status| items.iter().filter(|item| item.status == status).count();
    (with(Status::Completed), items.len() - with(Status::Cancelled))
}

fn lines(items: &[Item]) -> String {
    let line = |item: &Item| {
        let mark = match item.status {
            Status::Pending => ' ',
            Status::InProgress => '>',
            Status::Completed => 'x',
            Status::Cancelled => '-',
        };
        format!("[{mark}] {}", super::flat(&item.text))
    };
    items.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// The call in a few words: how far the work is and what is being done.
pub(super) fn title(args: &Settings) -> Option<String> {
    let items = items(args.get("items"))?;
    let (done, all) = count(&items);
    let now = items.iter().find(|item| item.status == Status::InProgress);
    let now = now.map(|item| format!(" {}", item.text)).unwrap_or_default();
    Some(format!("todo {done}/{all}{now}"))
}

pub(super) fn run(app: &App, args: &Settings) -> Result<ToolResult> {
    let Some(items) = items(args.get("items")) else {
        return Err(Error::Runtime(format!(
            "Expected items: up to {ITEMS} of {{text, status}}, a text of 1 to {LENGTH} characters and a status of pending, in_progress, completed or cancelled. The list is unchanged."
        )));
    };
    if items.is_empty() {
        chat::update(app, KEY, None)?;
        return Ok(ToolResult::text("The list is empty"));
    }
    chat::update(app, KEY, Some(serde_json::to_value(&items)?))?;
    let (done, all) = count(&items);
    Ok(ToolResult::text(format!("{done} of {all} done\n{}", lines(&items))))
}

/// The list as it is now, for the message that follows a summary. Empty without one.
pub(crate) fn current(app: &App) -> String {
    if !enabled(app).unwrap_or_default() {
        return String::new();
    }
    items(chat::meta(app).get(KEY)).map_or_else(String::new, |items| lines(&items))
}
