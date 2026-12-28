//! What the user has set a time for in a room. When that has come, and nothing goes on in the room, the message
//! stands on its board as one of the user, once.

use tokio::time::Instant;
use waja_ext::schedule::LATE;
use waja_protocol::RoomRoutine;
use waja_protocol::keeper::Rights;
use waja_util::{Error, FileLock, Result};

use super::Host;
use super::rooms::{NOBODY, wrong};
use crate::rooms::{files, routines};

/// The key under which the rights of a room are kept, beside those of the chats. No id of a chat is like it.
pub(super) fn key(room: &str) -> String {
    format!("room:{room}")
}

/// The room of such a key.
pub(super) fn room_of(key: &str) -> Option<&str> {
    key.strip_prefix("room:")
}

impl Host {
    /// Reads what is to come in the rooms, and says when that is next as far as time alone decides it.
    pub(super) fn read_routines(&mut self, time: i64) -> Option<i64> {
        self.rooms.routines = routines::everywhere(&self.app);
        self.rooms.routines.sort_by_key(|(_, routine)| routine.next);
        let times = self.rooms.routines.iter().map(|(_, routine)| routine.next);
        times.filter(|at| *at > time).min()
    }

    /// From here on nobody else runs the rooms. Refused when another Waja does, which is their clock then.
    pub(super) fn lock_rooms(&mut self) -> Result<()> {
        if self.rooms.lock.is_none() {
            let lock = FileLock::try_exclusive(&files::root(&self.app).join(".lock"))?;
            self.rooms.lock = Some(lock.ok_or_else(|| wrong("Another Waja runs the rooms"))?);
            // what the user has deleted goes now, where that was cut off
            for room in files::all(&self.app).into_iter().filter_map(|(_, room)| room.ok()) {
                files::finish(&self.app, &room);
            }
        }
        Ok(())
    }

    /// Says what is due in the rooms where nothing goes on. In the others it waits, and is looked at again with
    /// all that happens there.
    pub(super) fn send_routines(&mut self) {
        let time = self.app.now();
        let due = self.rooms.routines.iter().filter(|(_, routine)| routine.next <= time);
        let due: Vec<(String, RoomRoutine)> = due.cloned().collect();
        for (room, routine) in due {
            let is_closed = self.rooms.is_closing(&room) || self.rooms.closed.contains(&room);
            if is_closed || self.works_in(&room) || self.lock_rooms().is_err() {
                continue;
            }
            self.rooms
                .routines
                .retain(|known| (&known.0, &known.1) != (&room, &routine));
            // what cannot be written is tried again with the next look, and nothing was said
            if let Ok(true) = self.send_routine(&room, &routine, time) {
                self.look = Instant::now(); // it has another time now
            }
        }
    }

    /// Whether it had its time, also when it was passed over.
    fn send_routine(&mut self, room: &str, routine: &RoomRoutine, time: i64) -> Result<bool> {
        let ready = match time - routine.next > LATE {
            true => Err(wrong("late")),
            false => self.runs_room(room).and_then(|()| self.called(room, &routine.to)),
        };
        let called = match ready {
            Ok(called) => called,
            Err(Error::Lookup(_)) => return Ok(false), // the room is gone with all it had
            Err(why) => return routines::comes(&self.app, room, routine, Some(&why.to_string())),
        };
        if !routines::comes(&self.app, room, routine, None)? {
            return Ok(true); // it is another one by now
        }
        let (every, permissions) = self.kept.used(&key(room));
        let rights = Rights { every, permissions };
        if !self.says(room, &called, routine.text.clone(), &rights, true) {
            routines::failed(&self.app, room, routine, "The board of the room cannot be written")?;
        }
        Ok(true)
    }

    /// Whom a message calls: who has left since is left out, and the lead stands in when nobody is left.
    fn called(&self, room: &str, to: &[String]) -> Result<Vec<String>> {
        let room = &self.rooms.runs(room)?.room;
        let there: Vec<String> = to.iter().filter(|agent| room.agents.contains(agent)).cloned().collect();
        let called = match there.is_empty() {
            true => room.lead.iter().cloned().collect(),
            false => there,
        };
        match called.is_empty() {
            true => Err(wrong(NOBODY)),
            false => Ok(called),
        }
    }
}
