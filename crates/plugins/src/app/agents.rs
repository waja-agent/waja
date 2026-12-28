//! What a front end reads of the agents and changes of them: `query agents | agent <id> | skills`,
//! `agent …` and `chat release`. What the user wrote comes on the input, never as an argument.

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::config::Settings;
use waja_core::{App, paths, ui};
use waja_ext::agents::files::{self, Origin};
use waja_ext::agents::notes;
use waja_ext::{chat, schedule, session, skills};
use waja_protocol::{AgentDetail, AgentItem, AgentSave, Query, SkillItem, encode_query};
use waja_util::{Error, Result};

use super::schedules;
use crate::rooms::files as rooms;

const USAGE: &str = "It is agent save [<id>], agent delete | reset | hide | show <id>, agent keep | forget <id> <key>, agent remember <id>, or agent schedule <id>";

/// The line of the input that a command reads. A terminal would show what is typed there, and the
/// input of a session is not one command's.
pub(super) async fn line(app: &App) -> Result<String> {
    if super::input_taken(app) || app.stdin().is_tty() {
        return Err(Error::Runtime("Give it on piped input".into()));
    }
    let line = ui::read_line(app).await?;
    line.ok_or_else(|| Error::Runtime("The input is empty".into()))
}

fn item(app: &App, id: &str, agent: Result<files::Agent>) -> AgentItem {
    let builtin = files::BUILTIN.contains(&id);
    let (settings, edited, broken) = match agent {
        Ok(agent) => (agent.settings, agent.origin == Origin::Edited, None),
        // only files of the user can be wrong, so a broken one of Waja was edited
        Err(why) => (files::readable(app, id), builtin, Some(why.to_string())),
    };
    let waiting = notes::all(app, id).map_or(0, |notes| notes.iter().filter(|note| note.waiting).count());
    AgentItem {
        settings,
        builtin,
        edited,
        hidden: files::hidden(app).is_ok_and(|hidden| hidden.contains(id)),
        waiting: waiting as u64,
        broken,
        id: id.into(),
    }
}

pub(super) fn all(app: &App) -> Vec<AgentItem> {
    let all = files::all(app).into_iter();
    all.map(|(id, agent)| item(app, &id, agent)).collect()
}

/// The metas of the saved chats of the agent `id`, those of workers too.
fn chats_of(app: &App, id: &str) -> Vec<(String, Settings)> {
    let chats = chat::folders(app).into_iter();
    chats
        .filter_map(|chat| {
            let meta = chat::stored(app, &chat).ok()?;
            (meta.get("agent").and_then(Value::as_str) == Some(id)).then_some((chat, meta))
        })
        .collect()
}

fn worker(meta: &Settings) -> bool {
    meta.contains_key("parent_chat")
}

/// Whether it stands in the list of the user: no worker has it, and no room.
pub(super) fn listed(meta: &Settings) -> bool {
    !worker(meta) && chat::alone("", meta).is_ok()
}

pub(super) fn detail(app: &App, id: &str) -> Result<AgentDetail> {
    let agent = files::load(app, id);
    if let Err(error @ Error::Lookup(_)) = agent {
        return Err(error);
    }
    let (instructions, hash) = match &agent {
        Ok(agent) => (agent.instructions.clone(), agent.hash.clone()),
        // an empty hash saves over nothing: what cannot be hashed cannot be told apart
        Err(_) => (files::instructions(app, id), files::hash(app, id).unwrap_or_default()),
    };
    let own: Vec<_> = chats_of(app, id).into_iter().filter(|(_, meta)| listed(meta)).collect();
    let (leads, rooms) = rooms::of(app, id);
    let later = |meta: &Settings| meta.get(schedule::KEY).and_then(Value::as_array).map_or(0, Vec::len);
    Ok(AgentDetail {
        item: item(app, id, agent),
        instructions,
        hash,
        notes: notes::all(app, id).unwrap_or_default(),
        chats: own.len() as u64,
        schedules: own.iter().map(|(_, meta)| later(meta) as u64).sum(),
        rooms: rooms as u64,
        leads,
        folder: files::folder(app, id)?.display().to_string(),
    })
}

/// The skills that are on, whichever agent may use them.
pub(super) fn skills(app: &App) -> Vec<SkillItem> {
    let own = paths::personal(app, None).join("skills");
    let skills = skills::skills(app).into_iter();
    skills
        .map(|(name, skill)| SkillItem {
            name,
            title: skill.title,
            description: skill.description,
            yours: skill.path.starts_with(&own),
        })
        .collect()
}

pub(super) fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let words: Vec<&str> = args.split_whitespace().collect();
        match words.as_slice() {
            ["save"] => return save(app, None).await,
            ["save", id] => return save(app, Some(id)).await,
            ["schedule", id] => {
                let made = schedules::make(app, id, &given(app).await?)?;
                return ui::write(app, &encode_query(&Query::Schedules(made)));
            }
            ["delete", id] => delete(app, id)?,
            ["reset", id] => files::reset(app, id)?,
            ["hide", id] => files::set_hidden(app, id, true)?,
            ["show", id] => files::set_hidden(app, id, false)?,
            ["keep", id, key] => notes::keep(app, id, key, as_read(app).await?.as_ref())?,
            ["forget", id, key] => notes::forget(app, id, key, true, as_read(app).await?.as_ref())?,
            ["remember", id] => remember(app, id).await?,
            // no word is repeated: one of them may be what the user wrote
            _ => return Err(Error::Runtime(USAGE.into())),
        }
        ui::write(app, &encode_query(&Query::Ok {}))
    })
}

/// The JSON that a command reads.
pub(super) async fn given(app: &App) -> Result<Value> {
    json_line(&line(app).await?)
}

fn json_line(line: &str) -> Result<Value> {
    serde_json::from_str(line).map_err(|_| Error::Runtime("The input is not JSON".into()))
}

/// The note as a front end showed it, on the input. `None` where nobody gives one, as in a terminal.
pub(super) async fn as_read(app: &App) -> Result<Option<notes::Read>> {
    if super::input_taken(app) || app.stdin().is_tty() {
        return Ok(None);
    }
    let Some(line) = ui::read_line(app).await? else {
        return Ok(None);
    };
    let input = json_line(&line)?;
    match (input["value"].as_str(), input["waiting"].as_bool()) {
        (Some(value), Some(waiting)) => Ok(Some(notes::Read {
            value: value.into(),
            waiting,
        })),
        _ => Err(Error::Runtime(
            "A note as it was read has a value, a text, and waiting, true or false".into(),
        )),
    }
}

async fn save(app: &App, id: Option<&str>) -> Result<()> {
    let form = AgentSave::read(&json_line(&line(app).await?)?).map_err(Error::Runtime)?;
    let saved = files::save(app, id, &form)?;
    let answer = Query::Agent(Box::new(detail(app, &saved.id)?));
    ui::write(app, &encode_query(&answer))
}

async fn remember(app: &App, id: &str) -> Result<()> {
    let (key, value) = noted(app).await?;
    notes::write(app, id, key.as_deref(), &value)
}

/// A note that the user writes: its key, if it has one, and its text.
pub(super) async fn noted(app: &App) -> Result<(Option<String>, String)> {
    let input = given(app).await?;
    // a key that is no text is refused, not taken for none, which would make a new note
    match (input.get("key"), input.get("value").and_then(Value::as_str)) {
        (None, Some(value)) => Ok((None, value.into())),
        (Some(Value::String(key)), Some(value)) => Ok((Some(key.clone()), value.into())),
        _ => Err(Error::Runtime(
            "A note has a value and may have a key, both texts".into(),
        )),
    }
}

/// Deletes an agent with its memory and the schedules of its chats, and takes it out of its rooms. The
/// chats stay, to be read. Nothing is changed while one of them is open, or while it is the one of others
/// that answers what calls nobody.
fn delete(app: &App, id: &str) -> Result<()> {
    files::removable(app, id)?;
    let (leads, _) = rooms::of(app, id);
    if !leads.is_empty() {
        return Err(Error::Runtime(format!(
            "Choose who else answers in {} first",
            leads.join(", ")
        )));
    }
    let open = |chat: &str| Error::Runtime(format!("The chat {chat} of this agent is open. Close it first"));
    let chats = chats_of(app, id);
    for (chat, _) in &chats {
        if session::held(app, chat)? {
            return Err(open(chat));
        }
    }
    // the schedules first: an agent that stays without them does less than before, not more. One
    // lock at a time, as a lock holds a file and an agent may have any number of chats.
    for (chat, _) in &chats {
        let _lock = session::lock(app, chat).map_err(|error| match error {
            Error::Runtime(_) => open(chat), // opened since it was asked
            other => other,
        })?;
        // as it is now that nobody else changes it; another program may have deleted it
        let mut meta = match chat::stored(app, chat) {
            Err(Error::Lookup(_)) => continue,
            stored => stored?,
        };
        if meta.shift_remove(schedule::KEY).is_some() {
            chat::write_meta(app, &meta)?;
        }
    }
    rooms::without(app, id)?;
    files::remove(app, id)
}

/// Makes a chat whose agent is gone or cannot be used one of Waja. Its messages stay as they are.
/// Its schedules go: the user agrees to talk on, not to unattended work with the rights of Waja.
pub(super) fn release(app: &App, chat_id: &str) -> Result<()> {
    if chat::open_id(app).as_deref() == Some(chat_id) {
        return Err(Error::Runtime(format!("The chat {chat_id} is open here")));
    }
    chat::stored(app, chat_id)?; // no lock file for what is no chat
    let _lock = session::lock(app, chat_id)?;
    let mut meta = chat::stored(app, chat_id)?;
    if worker(&meta) {
        return Err(Error::Runtime(format!(
            "The chat {chat_id} is one of a worker and is not released"
        )));
    }
    chat::alone(chat_id, &meta)?;
    let Some(own) = meta.get("agent") else {
        return Err(Error::Runtime(format!("The chat {chat_id} has no agent")));
    };
    // the agent and those who called it: the chat runs only with all of them
    let callers = match meta.get("within") {
        None => Some(&[][..]),
        Some(list) => list.as_array().map(Vec::as_slice),
    };
    let usable = |id: &Value| id.as_str().is_some_and(|id| files::load(app, id).is_ok());
    if callers.is_some_and(|callers| std::iter::once(own).chain(callers).all(usable)) {
        let own = own.as_str().unwrap_or_default();
        return Err(Error::Runtime(format!(
            "The agent {own} is there. Release is for a chat whose agent is gone"
        )));
    }
    for field in [schedule::KEY, "agent", "within", "agent_told"] {
        meta.shift_remove(field);
    }
    chat::write_meta(app, &meta)
}
