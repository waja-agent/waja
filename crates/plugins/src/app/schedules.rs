//! The messages that chats send by themselves, for the page that shows them all. Each chat keeps its own;
//! what became of the last rounds is the keeper's to tell.

use serde_json::Value;
use waja_core::App;
use waja_core::config::Settings;
use waja_ext::agents::AGENT;
use waja_ext::schedule::{self, Entry};
use waja_ext::{agents, chat, session};
use waja_protocol::{Missed, ScheduleItem};
use waja_util::{Error, Result};

use super::{text, title};
use crate::keeper::kept::Kept;

const CHANGE: &str =
    "It is {\"add\":{\"when\":\"daily 09:00\",\"text\":\"…\"}}, or remove with the same, on piped input";
const NEW: &str = "It is {\"cwd\":\"…\",\"when\":\"daily 09:00\",\"text\":\"…\"} on piped input";

/// All of them, the next one first. A worker has none.
pub(super) fn all(app: &App) -> Vec<ScheduleItem> {
    let kept = Kept::read(app.home());
    let mut items: Vec<ScheduleItem> = schedule::everywhere(app)
        .into_iter()
        .flat_map(|(meta, entries)| told(app, &kept, &meta, &entries))
        .collect();
    items.sort_by_key(|item| item.next);
    items
}

fn told(app: &App, kept: &Kept, meta: &Settings, entries: &[Entry]) -> Vec<ScheduleItem> {
    let chat = text(meta, "id");
    let title = title(meta, &chat::last(app, &chat));
    let item = |entry: &Entry| ScheduleItem {
        chat: chat.clone(),
        title: title.clone(),
        agent: meta.get(AGENT).and_then(Value::as_str).map(str::to_string),
        cwd: text(meta, "cwd"),
        when: entry.when.clone(),
        text: entry.text.clone(),
        next: entry.next,
        on: Some(schedule::clock(entry.next)),
        missed: kept.missed(&chat).map(|missed| Missed {
            on: Some(schedule::clock(missed.at)),
            ..missed
        }),
        last: kept.last(&chat),
    };
    entries.iter().map(item).collect()
}

fn wrong(how: &str) -> Error {
    Error::Runtime(how.into())
}

/// The time and the text of a message in what was given.
fn message(given: &Value) -> Option<(&str, &str)> {
    Some((given["when"].as_str()?, given["text"].as_str()?))
}

/// Adds a message to a chat that nobody has open, or takes one away.
pub(super) fn change(app: &App, id: &str, given: &Value) -> Result<()> {
    chat::stored(app, id)?; // no lock file for what is no chat
    let _lock = session::lock(app, id)?;
    let mut meta = chat::stored(app, id)?; // as it is now that nobody else changes it
    if meta.contains_key("parent_chat") {
        return Err(Error::Runtime(format!("The chat {id} is one of a worker")));
    }
    chat::alone(id, &meta)?;
    let mut entries = schedule::of(&meta);
    match (message(&given["add"]), message(&given["remove"])) {
        (Some((when, text)), None) => schedule::add(&mut entries, when, text, app.now())?,
        (None, Some((when, text))) => {
            let same = |entry: &Entry| entry.when == when && entry.text == text;
            let Some(at) = entries.iter().position(same) else {
                return Err(wrong("The chat has no such message"));
            };
            entries.remove(at);
        }
        _ => return Err(wrong(CHANGE)),
    }
    match schedule::field(&entries)? {
        Some(field) => _ = meta.insert(schedule::KEY.into(), field),
        None => _ = meta.shift_remove(schedule::KEY),
    }
    chat::write_meta(app, &meta)
}

/// Makes a chat of an agent that sends this message by itself.
pub(super) fn make(app: &App, agent: &str, given: &Value) -> Result<Vec<ScheduleItem>> {
    let (Some(cwd), Some((when, text))) = (given["cwd"].as_str(), message(given)) else {
        return Err(wrong(NEW));
    };
    agents::files::load(app, agent)?;
    let folder = std::path::Path::new(cwd);
    if !folder.is_absolute() || !folder.is_dir() {
        return Err(Error::Runtime(format!("The folder {cwd} is not there")));
    }
    let mut entries = Vec::new();
    schedule::add(&mut entries, when, text, app.now())?;
    let mut more = Settings::new();
    // nothing has been said in it that could name it
    more.insert("title".into(), title(&Settings::new(), text).into());
    more.insert("cwd".into(), cwd.into());
    more.insert(AGENT.into(), agent.into());
    more.extend(schedule::field(&entries)?.map(|field| (schedule::KEY.to_string(), field)));
    let id = chat::make(app, more)?;
    Ok(told(app, &Kept::read(app.home()), &chat::stored(app, &id)?, &entries))
}
