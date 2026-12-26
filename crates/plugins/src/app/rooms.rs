//! What a front end reads of the rooms and changes of them: `query rooms | room <id>` and `room …`. No
//! command says anything in a room: only an app does.

use futures_util::future::LocalBoxFuture;
use waja_core::{App, ui};
use waja_ext::{chat, schedule, session};
use waja_protocol::{Query, RoomDetail, RoomItem, RoomSave, encode_query};
use waja_util::{Error, Result};

use super::agents::given;
use crate::rooms::files::{self, Room};

const USAGE: &str = "It is room save [<id>], which reads {\"name\":…,\"folder\":…,\"agents\":[…],\"lead\":…} on piped input, or room delete <id>";
/// How many lines of a board are told at once.
const PAGE: usize = 200;

fn item(app: &App, id: &str, room: Result<Room>) -> RoomItem {
    let sum = room.and_then(|room| Ok((files::sum(app, id)?, room)));
    let (sum, room) = match sum {
        Ok(both) => both,
        Err(why) => {
            return RoomItem {
                id: id.into(),
                name: id.into(),
                folder: String::new(),
                agents: Vec::new(),
                lead: None,
                updated: 0,
                last: 0,
                rests: false,
                threads: Vec::new(),
                broken: Some(why.to_string()),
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
    let (mut lines, earlier) = files::page(app, id, before, PAGE)?;
    for line in &mut lines {
        line.on = Some(schedule::clock(line.at));
    }
    Ok(Query::Room(Box::new(RoomDetail {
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
            _ => return Err(Error::Runtime(USAGE.into())),
        };
        let save = RoomSave::read(&given(app).await?).map_err(Error::Runtime)?;
        let room = files::save(app, id, &save)?;
        ui::write(app, &encode_query(&detail(app, &room.id, u64::MAX)?))
    })
}

/// Deletes a room with the chats of its agents and its threads. Nothing is changed while one of them is
/// open. The files that they worked on stay.
fn delete(app: &App, id: &str) -> Result<()> {
    if let Err(error @ Error::Lookup(_)) = files::load(app, id) {
        return Err(error);
    }
    let chats = files::chats(app, id);
    for (chat, _) in &chats {
        if session::held(app, chat)? {
            return Err(Error::Runtime(format!(
                "The chat {chat} of this room is open. Stop the room first"
            )));
        }
    }
    files::remove(app, id)?;
    let mut left = Vec::new();
    for (chat, _) in chats {
        // one that was opened since stays, and says so; the others go
        let gone = session::lock(app, &chat).and_then(|_lock| chat::discard(app, &chat));
        match gone {
            Ok(None) => {}
            Ok(Some(what)) => left.push(what),
            Err(error) => left.push(format!("the chat {chat} stays: {error}")),
        }
    }
    match left.is_empty() {
        true => Ok(()),
        false => Err(Error::Runtime(format!("The room is deleted, but {}", left.join("; ")))),
    }
}
