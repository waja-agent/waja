//! What the user does with all that was said in a room: they begin a new conversation, have each agent keep a
//! summary of the old one, or delete it. Each of these is refused while anything goes on there.

use std::collections::{BTreeSet, VecDeque};

use tokio::time::Instant;
use waja_ext::agents::files as agents;
use waja_protocol::keeper::{FromKeeper, Rights};
use waja_protocol::{FromWaja, Inference, ToWaja, encode_to};
use waja_util::Result;

use super::super::clock::AT_ONCE;
use super::rooms::wrong;
use super::{Chat, Host, KILLS, STOPS};
use crate::rooms::files;
use crate::rooms::places::Seat;

const WORKS: &str = "Somebody works in the room. Stop the room first";
const NOTHING: &str = "Nobody in the room has a conversation that could be shorter";

/// What is left to do of making the chats of a room shorter.
pub(super) struct Shortens {
    rights: Rights,
    /// The agents whose turn has not come, each with its chat.
    waits: VecDeque<(String, String)>,
    /// The same of those that are at it.
    works: Vec<(String, String)>,
    all: usize,
    /// Those that could not, each with why.
    failed: Vec<(String, String)>,
}

impl Shortens {
    /// How many are done, and how many there are.
    pub fn told(&self) -> (u64, u64) {
        let left = self.waits.len() + self.works.len();
        ((self.all - left) as u64, self.all as u64)
    }
}

impl Host {
    /// Refuses a room in which something goes on, in a thread too, or waits for the user.
    fn is_quiet(&mut self, room: &str) -> Result<()> {
        self.runs_room(room)?;
        match self.works_in(room) {
            true => Err(wrong(WORKS)),
            false => Ok(()),
        }
    }

    pub(super) fn works_in(&self, room: &str) -> bool {
        let live = self.rooms.runs(room);
        live.is_ok_and(|live| live.talk.goes_on() || live.shortens.is_some())
            || self
                .rooms
                .begins
                .iter()
                .any(|begin| begin.thread.room.as_deref() == Some(room))
            || self.chats.values().any(|chat| chat.is_of(room) && !chat.rests())
    }

    fn room_is_another(&mut self, room: &str) {
        self.rooms.forget(room);
        self.say(&FromKeeper::RoomChanged { room: room.into() });
    }

    /// The agents get new chats with the next thing that is said. The old ones stay with the room, and what still
    /// runs in their terminals ends: nobody could reach it any more.
    pub(super) fn room_begins_anew(&mut self, room: &str) -> Result<()> {
        self.is_quiet(room)?;
        files::renew(&self.app, room)?;
        let own = |chat: &&mut Chat| chat.is_of(room) && chat.part.as_ref().is_some_and(|part| part.thread.is_none());
        for chat in self.chats.values_mut().filter(own).filter(|chat| chat.there()) {
            chat.stops(Instant::now() + STOPS + KILLS);
        }
        self.room_is_another(room);
        Ok(())
    }

    // ---- none any more ----

    /// Nothing is deleted while a chat of the room is open, so all of them end first.
    pub(super) fn room_forgets(&mut self, room: &str) -> Result<()> {
        self.is_quiet(room)?;
        let own = self.chats.values().filter_map(|chat| chat.open.chat.clone());
        files::unused_beside(&self.app, room, &own.collect())?; // before anything ends for it
        self.end_chats(room);
        self.rooms.clears.insert(room.into());
        self.rooms.look = true;
        Ok(())
    }

    pub(super) fn clear_rooms(&mut self) {
        let rooms: BTreeSet<String> = std::mem::take(&mut self.rooms.clears);
        for room in rooms {
            if self.chats.values().any(|chat| chat.is_of(&room)) {
                self.rooms.clears.insert(room);
                continue;
            }
            let left = files::clear(&self.app, &room);
            self.room_is_another(&room); // also when that failed: whoever asked waits for an answer
            let why = match left {
                Ok(left) if left.is_empty() => continue,
                Ok(left) => format!("What was said is deleted, but {}", left.join("; ")),
                Err(error) => error.to_string(),
            };
            self.refuse(Some(room), why);
        }
    }

    // ---- shorter ones ----

    pub(super) fn room_shortens(&mut self, room: &str, rights: Rights) -> Result<()> {
        self.is_quiet(room)?;
        let waits = files::talks(&self.app, &self.rooms.runs(room)?.room);
        if waits.is_empty() {
            return Err(wrong(NOTHING));
        }
        let shortens = Shortens {
            rights,
            all: waits.len(),
            waits: waits.into(),
            works: Vec::new(),
            failed: Vec::new(),
        };
        if let Some((_, live)) = self.rooms.all().find(|(id, _)| *id == room) {
            live.shortens = Some(shortens);
        }
        self.rooms.look = true;
        Ok(())
    }

    /// Whether this chat has yet to be made shorter. What is said meanwhile waits for that.
    pub(super) fn is_to_shorten(&self, room: &str, chat: &str) -> bool {
        let live = self.rooms.runs(room).ok();
        let shortens = live.and_then(|live| live.shortens.as_ref());
        shortens.is_some_and(|shortens| shortens.waits.iter().any(|(_, id)| id == chat))
    }

    /// Has as many chats begin as may at once.
    pub(super) fn shorten_next(&mut self) {
        let seats = self.seats();
        let takes = |seat: &&Seat| !seat.by_user && !seat.waits;
        let mut places = AT_ONCE.saturating_sub(seats.iter().filter(takes).count());
        let mut next = Vec::new();
        for (room, live) in self.rooms.all() {
            let Some(shortens) = &mut live.shortens else { continue };
            // who has left since keeps its chat as it is
            let own = &live.room.agents;
            shortens.waits.retain(|(agent, _)| own.contains(agent));
            let taken = seats.iter().filter(takes).filter(|seat| seat.room == *room).count();
            let most = (live.room.rules.at_once as usize).saturating_sub(taken);
            for (_, chat) in shortens.waits.iter().take(most.min(places)) {
                let cwd = live.room.folder.display().to_string();
                next.push((room.clone(), chat.clone(), cwd, shortens.rights.clone()));
            }
            places = places.saturating_sub(most.min(shortens.waits.len()));
        }
        for (room, chat, cwd, rights) in next {
            let begun = self.shorten(&chat, cwd, &rights);
            if matches!(begun, Ok(false)) {
                continue; // a program with other rights has it, whose end is heard
            }
            let live = self.rooms.all().find(|(id, _)| **id == room);
            let Some(shortens) = live.and_then(|(_, live)| live.shortens.as_mut()) else {
                continue;
            };
            if let Some(at) = shortens.waits.iter().position(|(_, id)| *id == chat) {
                shortens.works.extend(shortens.waits.remove(at));
            }
            if let Err(error) = begun {
                self.shorter(&room, &chat, Some(error.to_string()));
            }
        }
        self.shortens_end();
    }

    fn shorten(&mut self, chat: &str, cwd: String, rights: &Rights) -> Result<bool> {
        let Some(chat) = self.opened(chat, cwd, rights)? else {
            return Ok(false);
        };
        let part = chat.part.as_mut();
        let part = part.ok_or_else(|| wrong("The chat of the agent is in no room"))?;
        (part.shortens, part.writes, part.by_user) = (true, false, false);
        let line = ToWaja::Compact {
            inference: Inference::default(), // what the agent has by itself
            context_window: None,
        };
        chat.log.sent(&line);
        chat.program.send(encode_to(&line));
        Ok(true)
    }

    /// What a chat says while it is made shorter.
    pub(super) fn shortened(&mut self, key: u64, line: &FromWaja) {
        let why = match line {
            FromWaja::Done {} => None,
            FromWaja::Error { text } | FromWaja::Bad { id: None, text } => Some(text.clone()),
            _ => return,
        };
        let Some(chat) = self.chats.get_mut(&key) else { return };
        let Some(part) = &mut chat.part else { return };
        part.shortens = false;
        if let (Some(room), Some(id)) = (part.room.clone(), chat.open.chat.clone()) {
            self.shorter(&room, &id, why);
        }
    }

    /// A chat of a room is done, or says why it is not. Nobody asks for that once the room was stopped.
    pub(super) fn shorter(&mut self, room: &str, chat: &str, why: Option<String>) {
        self.rooms.look = true;
        let live = self.rooms.all().find(|(id, _)| *id == room);
        let Some(shortens) = live.and_then(|(_, live)| live.shortens.as_mut()) else {
            return;
        };
        if let Some(at) = shortens.works.iter().position(|(_, id)| id == chat) {
            let (agent, _) = shortens.works.remove(at);
            shortens.failed.extend(why.map(|why| (agent, why)));
        }
    }

    /// Tells of those that could not once all are through.
    fn shortens_end(&mut self) {
        let mut over = Vec::new();
        for (room, live) in self.rooms.all() {
            let is_over = |shortens: &mut Shortens| shortens.waits.is_empty() && shortens.works.is_empty();
            if let Some(shortens) = live.shortens.take_if(is_over) {
                over.push((room.clone(), shortens.failed));
            }
        }
        for (room, failed) in over.into_iter().filter(|(_, failed)| !failed.is_empty()) {
            let name =
                |id: &String| agents::load(&self.app, id).map_or_else(|_| id.clone(), |agent| agent.settings.name);
            let failed: Vec<String> = failed
                .iter()
                .map(|(agent, why)| format!("{}: {}", name(agent), why.trim_end_matches('.')))
                .collect();
            let why = format!("Some conversations are as long as before. {}.", failed.join("; "));
            self.refuse(Some(room), why);
        }
    }
}
