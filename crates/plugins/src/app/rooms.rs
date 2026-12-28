//! What a front end reads of the rooms and changes of them: `query rooms | room <id>` and `room …`. No
//! command says anything in a room: only an app does.

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::{App, ui};
use waja_ext::schedule;
use waja_protocol::{Query, RoomDetail, RoomItem, RoomSave, encode_query};
use waja_util::{Error, Result};

use super::agents::{as_read, given, noted};
use crate::rooms::files::{self, Room};
use crate::rooms::routines;

const USAGE: &str = "It is room save [<id>], which reads {\"name\":…,\"folder\":…,\"agents\":[…],\"lead\":…} on piped input, with title, instructions, look, no_reply, at_once, handoffs, browser, memory and folders as far as they change, room keep | forget <id> <key>, room note <id>, room schedule <id>, or room delete <id>";
const ROUTINE: &str = "It is {\"add\":{\"when\":\"daily 09:00\",\"text\":\"…\",\"to\":[…]}}, or remove with the same, on piped input. Without to it calls the lead";
/// How many lines of a board are told at once.
const PAGE: usize = 200;

fn item(app: &App, id: &str, room: Result<Room>) -> RoomItem {
    let sum = room.and_then(|room| Ok((files::sum(app, &room)?, room)));
    let (sum, room) = match sum {
        Ok(both) => both,
        Err(why) => {
            return RoomItem {
                id: id.into(),
                name: id.into(),
                broken: Some(why.to_string()),
                ..RoomItem::default()
            };
        }
    };
    let owes = sum.unanswered.map_or(Vec::new(), |(_, owes)| owes);
    RoomItem {
        id: id.into(),
        name: room.name,
        folder: room.folder.display().to_string(),
        updated: sum.updated.unwrap_or_default(),
        last: sum.last,
        rests: owes.iter().any(|agent| room.agents.contains(agent)),
        agents: room.agents,
        lead: room.lead,
        threads: sum.threads,
        rules: room.rules,
        since: room.since,
        broken: None,
    }
}

/// The one with the newest line first.
pub(super) fn all(app: &App) -> Vec<RoomItem> {
    let rooms = files::all(app).into_iter();
    let mut rooms: Vec<RoomItem> = rooms.map(|(id, room)| item(app, &id, room)).collect();
    rooms.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
    rooms
}

/// A room with the lines before the one with this number.
pub(super) fn detail(app: &App, id: &str, before: u64) -> Result<Query> {
    let room = files::load(app, id)?;
    let (mut lines, earlier) = files::page(app, &room, before, PAGE)?;
    for line in &mut lines {
        line.on = Some(schedule::clock(line.at));
    }
    // what cannot be read is told by the command that changes it; the board is there all the same
    let notes = files::notes(app, &room).and_then(|notes| notes.all());
    let mut routines = routines::all(app, id).unwrap_or_default();
    routines.sort_by_key(|routine| routine.next);
    for routine in &mut routines {
        routine.on = Some(schedule::clock(routine.next));
        if let Some(missed) = &mut routine.missed {
            missed.on = Some(schedule::clock(missed.at));
        }
    }
    Ok(Query::Room(Box::new(RoomDetail {
        notes: notes.unwrap_or_default(),
        routines,
        item: item(app, id, Ok(room)),
        lines,
        earlier,
    })))
}

pub(super) fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let words: Vec<&str> = args.split_whitespace().collect();
        let id = match words.as_slice() {
            ["save"] => None,
            ["save", id] => Some(*id),
            ["delete", id] => {
                delete(app, id)?;
                return ui::write(app, &encode_query(&Query::Ok {}));
            }
            ["keep", id, key] => {
                let room = files::load(app, id)?;
                files::notes(app, &room)?.keep(key, as_read(app).await?.as_ref())?;
                return told(app, id);
            }
            ["forget", id, key] => {
                let room = files::load(app, id)?;
                files::notes(app, &room)?.forget(key, true, as_read(app).await?.as_ref())?;
                return told(app, id);
            }
            ["note", id] => {
                let (key, value) = noted(app).await?;
                files::notes(app, &files::load(app, id)?)?.write(key.as_deref(), &value)?;
                return told(app, id);
            }
            ["schedule", id] => {
                schedule(app, &files::load(app, id)?, &given(app).await?)?;
                return told(app, id);
            }
            // no word is repeated: one of them may be what the user wrote
            _ => return Err(Error::Runtime(USAGE.into())),
        };
        let save = RoomSave::read(&given(app).await?).map_err(Error::Runtime)?;
        let room = files::save(app, id, &save)?;
        told(app, &room.id)
    })
}

/// The answer to what changes a room.
fn told(app: &App, id: &str) -> Result<()> {
    ui::write(app, &encode_query(&detail(app, id, u64::MAX)?))
}

/// Sets a message that comes to the board at its time, or takes one back.
fn schedule(app: &App, room: &Room, given: &Value) -> Result<()> {
    let wrong = || Error::Runtime(ROUTINE.into());
    let (adds, given) = match (given.get("add"), given.get("remove")) {
        (Some(given), None) => (true, given),
        (None, Some(given)) => (false, given),
        _ => return Err(wrong()),
    };
    let (Some(when), Some(text)) = (given["when"].as_str(), given["text"].as_str()) else {
        return Err(wrong());
    };
    let to: Option<Vec<String>> = match given.get("to") {
        None => Some(Vec::new()),
        Some(to) => serde_json::from_value(to.clone()).ok(),
    };
    let to = to.ok_or_else(wrong)?;
    match adds {
        true => routines::add(app, room, when, text, &to),
        false => routines::remove(app, room, when, text, &to),
    }
}

/// Deletes a room with the chats of its agents and its threads. Nothing is changed while one of them is
/// open. The files that they worked on stay.
fn delete(app: &App, id: &str) -> Result<()> {
    if let Err(error @ Error::Lookup(_)) = files::load(app, id) {
        return Err(error);
    }
    let chats = files::unused(app, id)?.into_iter().map(|(chat, _)| chat);
    files::remove(app, id)?;
    let left = files::discard(app, chats);
    match left.is_empty() {
        true => Ok(()),
        false => Err(Error::Runtime(format!("The room is deleted, but {}", left.join("; ")))),
    }
}
