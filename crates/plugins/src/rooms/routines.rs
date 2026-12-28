//! Messages that come to the board of a room at a set time, in its `routines.json`. The user alone sets one: a
//! model that could would give itself work that nobody watches. Whoever runs the rooms is their clock.

use std::path::PathBuf;

use serde_json::{Value, json};
use waja_core::{App, paths};
use waja_ext::schedule::{self, Entry};
use waja_protocol::{Missed, RoomRoutine};
use waja_util::fs::{set_private, write_atomic};
use waja_util::{Error, Result};

use super::files::{self, Room};

const FILE: &str = "routines.json";
/// The most messages of a room.
const MOST: usize = 20;
/// The most bytes of the file: each message with every sign of it escaped.
const SIZE: u64 = 1024 * 1024;

fn wrong(why: impl std::fmt::Display) -> Error {
    Error::Runtime(format!("{FILE} cannot be used: {why}"))
}

/// Those of a room, in the order in which they were set. One that a later Waja wrote is an error, so it is never
/// written over.
pub fn all(app: &App, room: &str) -> Result<Vec<RoomRoutine>> {
    let Some(text) = files::own(app, room, FILE, SIZE)? else {
        return Ok(Vec::new());
    };
    let value: Value = serde_json::from_slice(&text).map_err(wrong)?;
    if value["v"].as_f64().is_some_and(|v| v > 1.0) {
        return Err(wrong("it was written by a newer Waja"));
    }
    match (value["v"] == 1, value["routines"].as_array()) {
        (true, Some(all)) => all.iter().map(|one| RoomRoutine::read(one).map_err(wrong)).collect(),
        _ => Err(wrong("it is no file of Waja")),
    }
}

/// Those of every room whose time is still to come, each with its room.
pub fn everywhere(app: &App) -> Vec<(String, RoomRoutine)> {
    let rooms = files::all(app).into_iter();
    let all = rooms.flat_map(|(room, _)| {
        let routines = all(app, &room).unwrap_or_default().into_iter();
        routines.map(move |routine| (room.clone(), routine))
    });
    all.filter(|(_, routine)| is_to_come(routine)).collect()
}

/// One that comes once and was missed stays, for the user to see, and never comes.
fn is_to_come(routine: &RoomRoutine) -> bool {
    routine.missed.as_ref().is_none_or(|missed| missed.at != routine.next)
}

/// Reads, changes and writes the file while no other process does. An error leaves it as it was.
fn change<T>(app: &App, room: &str, how: impl FnOnce(&mut Vec<RoomRoutine>) -> Result<T>) -> Result<T> {
    let _lock = paths::locked(app)?;
    files::load(app, room)?; // it may have been deleted since
    let mut routines = all(app, room)?;
    let before = routines.clone();
    let done = how(&mut routines)?;
    if routines != before {
        let list: Vec<Value> = routines.iter().map(RoomRoutine::value).collect();
        let file: PathBuf = files::folder(app, room)?.join(FILE);
        write_atomic(&file, json!({"v": 1, "routines": list}).to_string().as_bytes())?;
        set_private(&file)?;
    }
    Ok(done)
}

/// Sets a message, by the rules of the command `schedule`. It calls these agents, or the lead when there is none.
pub fn add(app: &App, room: &Room, when: &str, text: &str, to: &[String]) -> Result<()> {
    if let Some(gone) = to.iter().find(|agent| !room.agents.contains(agent)) {
        return Err(Error::Runtime(format!("{gone} is not in the room")));
    }
    let mut set = Vec::new();
    schedule::add(&mut set, when, text, app.now())?;
    change(app, &room.id, |routines| {
        if routines.len() >= MOST {
            return Err(Error::Runtime(format!(
                "Up to {MOST} messages can be scheduled in a room"
            )));
        }
        routines.extend(set.into_iter().map(|Entry { when, text, next }| RoomRoutine {
            when,
            text,
            to: to.to_vec(),
            next,
            on: None,
            missed: None,
        }));
        Ok(())
    })
}

/// Whether both are the same message, whenever it comes next.
fn is_same(one: &RoomRoutine, other: &RoomRoutine) -> bool {
    (&one.when, &one.text, &one.to) == (&other.when, &other.text, &other.to)
}

/// Takes back the message that was set like this.
pub fn remove(app: &App, room: &Room, when: &str, text: &str, to: &[String]) -> Result<()> {
    change(app, &room.id, |routines| {
        let same = |one: &RoomRoutine| one.when == when && one.text == text && one.to == to;
        let at = routines.iter().position(same);
        routines.remove(at.ok_or_else(|| Error::Runtime("There is no such message in the room any more".into()))?);
        Ok(())
    })
}

/// The time of a message has come. From here on it waits for its next time, and one that comes once is gone:
/// that is written before anybody hears of it, so that nothing comes twice. With `missed` it does not come, and
/// that is why. `false` when the user has taken it back or changed it since.
pub fn comes(app: &App, room: &str, routine: &RoomRoutine, missed: Option<&str>) -> Result<bool> {
    change(app, room, |routines| {
        let Some(at) = routines.iter().position(|one| one == routine) else {
            return Ok(false);
        };
        let entry = Entry {
            when: routine.when.clone(),
            text: String::new(),
            next: routine.next,
        };
        let again = entry.again(app.now().max(routine.next));
        if again.is_none() && missed.is_none() {
            routines.remove(at);
            return Ok(true);
        }
        let one = &mut routines[at];
        one.missed = missed.map(|why| passed(routine, why));
        one.next = again.unwrap_or(one.next);
        Ok(true)
    })
}

/// It was to come, and could not. It is not made up for, but the user sees it.
pub fn failed(app: &App, room: &str, routine: &RoomRoutine, why: &str) -> Result<()> {
    change(app, room, |routines| {
        let missed = Some(passed(routine, why));
        match routines.iter_mut().find(|one| is_same(one, routine)) {
            Some(one) => one.missed = missed,
            None => routines.push(RoomRoutine {
                missed,
                ..routine.clone()
            }),
        }
        Ok(())
    })
}

fn passed(routine: &RoomRoutine, why: &str) -> Missed {
    Missed {
        at: routine.next,
        why: why.into(),
        on: None,
    }
}
