//! The rooms: what the user says in them, the turns of their agents, and their boards. Whoever has the lock
//! of the rooms runs them, and nobody else writes their boards. A line is on the disk before anything comes
//! of it. The words of the user that a turn began with are read from the board, never from an agent.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use tokio::time::Instant;
use waja_core::App;
use waja_ext::agents::{AGENT, files as agents};
use waja_ext::{chat, schedule};
use waja_protocol::keeper::{Ceiling, FromKeeper, OpenChat, Rights, ToKeeper};
use waja_protocol::{
    AgentNow, BoardLine, Doing, Files, FromWaja, LineEnd, LineKind, RoomCause, RoomNow, RoomOrder, RoomTurn, ToWaja,
    Why, encode_to,
};
use waja_util::{Error, FileLock, Result};

use super::super::clock::AT_ONCE;
use super::{Chat, Doing as At, Host, KILLS, STOPS};
use crate::rooms::files::{self, Board, Room};
use crate::rooms::places::{self, Seat, Wish};
use crate::rooms::talk::{End, Go, Talk, Task};
use crate::rooms::tool;

const NO_ANSWER: &str = "It ended without an answer";
const STOPPED: &str = "Stopped before it had answered";
const TIME: &str = "Stopped: it had worked for as long as it may while Waja is closed";
const TOKENS: &str = "Stopped: it had used as many tokens as it may while Waja is closed";
const LEFT: &str = "It is not in the room any more";
const IN_THE_ROOM: &str = "Write in the room. What stands here only would be read by nobody else there";
const WRITES: &str = "Somebody changes files in the room now. Wait until that is done, or stop the room";
const NOT_YOURS: &str = "Only whoever runs the room says that";
/// The commands that the app may give in the chat of a room. Most others begin a turn, or ask the model: that
/// would go on beside the others, and nobody would read what comes of it.
const COMMANDS: [&str; 3] = ["stop", "terminals", "revert"];

fn wrong(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

/// What a chat is to a room.
pub(super) struct Part {
    pub room: Option<String>,
    pub thread: bool,
    /// The chat that a thread began from.
    pub parent: Option<String>,
    agent: String,
    turn: Option<Turn>,
    /// Whether its turn may change files.
    writes: bool,
    /// The commands of the app that go on there and may change files.
    commands: BTreeSet<u64>,
}

struct Turn {
    task: Task,
    /// The number that it was sent with.
    id: u64,
    begun: bool,
    stopped: bool,
    /// What the agent said last.
    said: Option<String>,
}

impl Part {
    /// `None` for a chat that is neither in a room nor a thread.
    pub fn of(app: &App, id: &str) -> Option<Part> {
        let meta = chat::stored(app, id).ok()?;
        let (room, began) = (chat::in_room(&meta), meta.get(chat::THREAD));
        if room.is_none() && began.is_none() {
            return None;
        }
        Some(Part {
            room,
            thread: began.is_some(),
            parent: began.and_then(|began| Some(began["chat"].as_str()?.to_string())),
            agent: meta.get(AGENT).and_then(Value::as_str).unwrap_or_default().into(),
            turn: None,
            writes: false,
            commands: BTreeSet::new(),
        })
    }

    /// Whether the keeper began a turn that goes on.
    pub fn works(&self) -> bool {
        self.turn.is_some()
    }
}

impl Chat {
    fn is_of(&self, room: &str) -> bool {
        self.part
            .as_ref()
            .is_some_and(|part| part.room.as_deref() == Some(room))
    }

    /// Whether the app does not look at it, so that it goes once it has nothing to do.
    pub(super) fn is_left(&self) -> bool {
        self.part.is_some() && self.number.is_none()
    }
}

/// A room that something was said in since the keeper began.
struct Live {
    room: Room,
    board: Board,
    talk: Talk,
    /// What came with each message of the user that something still comes of, by its line.
    rights: BTreeMap<u64, Rights>,
    /// The chats of its agents.
    chats: BTreeMap<String, String>,
    /// Whether the user was told that its board cannot be written.
    broken: bool,
    /// Whether somebody owes the user an answer, as far as that is known.
    owes: Option<bool>,
}

impl Live {
    fn open(app: &App, id: &str) -> Result<Live> {
        let room = files::load(app, id)?;
        Ok(Live {
            board: Board::open(app, id)?,
            talk: Talk::new(room.lead.clone()),
            room,
            rights: BTreeMap::new(),
            chats: BTreeMap::new(),
            broken: false,
            owes: None,
        })
    }

    /// What comes of this message of the user has these rights, and no others, whatever is said later.
    fn allows(&mut self, seq: u64, rights: &Rights) {
        if !self.talk.goes_on() {
            self.rights.clear();
        }
        self.rights.insert(seq, rights.clone());
    }

    /// The chat of an agent, which is looked for once: that reads the metas of all chats.
    fn chat_of(&mut self, app: &App, agent: &str) -> Result<String> {
        if let Some(id) = self.chats.get(agent)
            && chat::stored(app, id).is_ok()
        {
            return Ok(id.clone());
        }
        let id = files::chat_of(app, &self.room, agent)?;
        self.chats.insert(agent.into(), id.clone());
        Ok(id)
    }

    /// What it takes for a turn to begin. An agent that cannot be used says so here.
    fn wish(&mut self, app: &App, go: &Go) -> Result<Wish> {
        let writes = agents::load(app, &go.agent)?.settings.files == Files::Edit;
        Ok(Wish {
            room: self.room.id.clone(),
            chat: self.chat_of(app, &go.agent)?,
            agent: go.agent.clone(),
            writes,
            by_user: false,
        })
    }

    fn line(&self, app: &App, seq: u64) -> Result<BoardLine> {
        let line = files::lines(app, &self.room.id, seq, seq)?.pop();
        line.ok_or_else(|| wrong(format!("Line {seq} of the board is gone")))
    }

    /// What the agent is told of why it has a turn.
    fn turn(&self, app: &App, go: &Go, id: u64) -> Result<RoomTurn> {
        let request = self.line(app, go.request)?.text;
        let (text, from) = match go.cause {
            RoomCause::User => (request.clone(), None),
            RoomCause::Question => {
                let asked = *go.about.first().unwrap_or(&go.request);
                let asked = self.line(app, asked)?;
                (asked.text, asked.from)
            }
            _ => (String::new(), None),
        };
        Ok(RoomTurn {
            id,
            cause: go.cause,
            text,
            from,
            request,
            quote: None,
            about: go.about.clone(),
            upto: self.board.last(),
        })
    }

    fn owes(&mut self, app: &App) -> bool {
        let room = &self.room;
        *self.owes.get_or_insert_with(|| {
            let left = files::sum(app, &room.id).ok().and_then(|sum| sum.unanswered);
            left.is_some_and(|(_, left)| left.iter().any(|agent| room.agents.contains(agent)))
        })
    }
}

#[derive(Default)]
pub(super) struct Rooms {
    /// Held from the first thing that is said in a room until the keeper is gone.
    lock: Option<FileLock>,
    live: BTreeMap<String, Live>,
    /// Those that are told as closed once no chat of them is open.
    closes: BTreeSet<String>,
    /// The turns that wait for their begin, in the order in which they came.
    queue: Vec<(String, Task)>,
    waits: Vec<Wish>,
    /// Whether anything happened that may let somebody begin.
    pub look: bool,
    /// What the app is told of them.
    now: Vec<RoomNow>,
}

impl Rooms {
    pub fn is_closing(&self, room: &str) -> bool {
        self.closes.contains(room)
    }
}

impl Host {
    // ---- what the user wants ----

    pub(super) fn room_order(&mut self, line: ToKeeper) {
        let (room, done) = match line {
            ToKeeper::RoomSay { room, text, to, rights } => {
                let done = self.room_say(&room, text, to, &rights);
                (Some(room), done)
            }
            ToKeeper::RoomGoOn { room, rights } => {
                let done = self.room_goes_on(&room, &rights);
                (Some(room), done)
            }
            ToKeeper::RoomThread(thread) => (thread.room, Err(wrong("There are no threads yet"))),
            ToKeeper::RoomStop { room } => return self.stop_room(&room),
            ToKeeper::RoomClose { room } => return self.close_room(room),
            ToKeeper::RoomsChanged {} => return self.rooms_changed(),
            _ => return,
        };
        if let Err(error) = done {
            self.refuse(room, error.to_string());
        }
    }

    fn refuse(&self, room: Option<String>, text: String) {
        self.say(&FromKeeper::RoomRefused { room, text });
    }

    /// Whether this keeper runs the room, as it is saved by now. It does from here on.
    fn runs_room(&mut self, id: &str) -> Result<()> {
        if self.ends {
            return Err(wrong("The keeper is about to end"));
        }
        if self.rooms.closes.contains(id) {
            return Err(wrong("The room is about to close"));
        }
        if let Some(live) = self.rooms.live.get_mut(id) {
            live.broken = false; // what is lost of this order is news
            return self.read_room(id);
        }
        files::load(&self.app, id)?; // without a room there is no place for the lock
        if self.rooms.lock.is_none() {
            let lock = FileLock::try_exclusive(&files::root(&self.app).join(".lock"))?;
            self.rooms.lock = Some(lock.ok_or_else(|| wrong("Another Waja runs the rooms"))?);
        }
        // opening a board may write to it
        let live = Live::open(&self.app, id)?;
        self.rooms.live.insert(id.into(), live);
        Ok(())
    }

    fn room_say(&mut self, room: &str, text: String, to: Vec<String>, rights: &Rights) -> Result<()> {
        if text.trim().is_empty() {
            return Err(wrong("The message is empty"));
        }
        if text.len() > files::LINE {
            return Err(wrong(format!("A message has at most {} KB", files::LINE / 1024)));
        }
        self.runs_room(room)?;
        let live = self.rooms.live.get_mut(room).expect("it runs");
        let mut called: Vec<String> = Vec::new();
        let to = match to.is_empty() {
            true => live.room.lead.iter().cloned().collect(),
            false => to,
        };
        for agent in &to {
            if !live.room.agents.contains(agent) {
                return Err(wrong(format!("{agent} is not in the room any more")));
            }
            if !called.contains(agent) {
                called.push(agent.clone());
            }
        }
        if called.is_empty() {
            return Err(wrong("Nobody is in the room any more"));
        }
        let line = line(None, called.clone(), LineKind::Message, text);
        if let Some(seq) = self.put(room, line)
            && let Some(live) = self.rooms.live.get_mut(room)
        {
            live.allows(seq, rights);
            live.talk.user(seq, &called);
        }
        Ok(())
    }

    /// Those who still owe the user an answer begin again.
    fn room_goes_on(&mut self, room: &str, rights: &Rights) -> Result<()> {
        self.runs_room(room)?;
        let app = self.app.clone();
        let live = self.rooms.live.get_mut(room).expect("it runs");
        if live.talk.goes_on() {
            return Err(wrong("Somebody works in the room already"));
        }
        let owes = files::sum(&app, room)?.unanswered;
        let (seq, mut left) = owes.ok_or_else(|| wrong("Nobody in the room owes an answer"))?;
        left.retain(|agent| live.room.agents.contains(agent));
        if left.is_empty() {
            return Err(wrong("Who owes the answer is not in the room any more"));
        }
        live.allows(seq, rights);
        live.talk.user(seq, &left);
        self.rooms.look = true;
        Ok(())
    }

    /// Stops whoever works in a room, and wakes nobody any more.
    fn stop_room(&mut self, room: &str) {
        if let Some(live) = self.rooms.live.get_mut(room) {
            live.talk.stop();
        }
        let last = &mut self.last_command;
        for chat in self.chats.values_mut().filter(|chat| chat.is_of(room)) {
            stop(chat, last);
        }
        self.rooms.look = true;
    }

    /// The same, and ends the programs of its chats with their terminals.
    fn close_room(&mut self, room: String) {
        self.stop_room(&room);
        for chat in self.chats.values_mut().filter(|chat| chat.is_of(&room)) {
            if chat.there() {
                chat.stops(Instant::now() + STOPS + KILLS);
            }
        }
        self.rooms.closes.insert(room);
    }

    pub(super) fn stop_rooms(&mut self) {
        for live in self.rooms.live.values_mut() {
            live.talk.stop();
        }
    }

    fn rooms_changed(&mut self) {
        let rooms: Vec<String> = self.rooms.live.keys().cloned().collect();
        for room in rooms {
            match self.read_room(&room) {
                Ok(()) => {}
                Err(Error::Lookup(_)) => self.close_room(room),
                Err(error) => {
                    self.stop_room(&room);
                    self.refuse(Some(room), error.to_string());
                }
            }
        }
    }

    /// Reads who is in a room by now. What somebody who has left was to do is over.
    fn read_room(&mut self, id: &str) -> Result<()> {
        let room = files::load(&self.app, id)?;
        let Some(live) = self.rooms.live.get_mut(id) else {
            return Ok(());
        };
        live.talk.leads(room.lead.clone());
        let before = std::mem::replace(&mut live.room, room);
        live.owes = None;
        let mut gone = Vec::new();
        for agent in before.agents.iter().filter(|agent| !live.room.agents.contains(agent)) {
            gone.extend(
                live.talk
                    .of(agent)
                    .into_iter()
                    .map(|(task, works)| (agent.clone(), task, works)),
            );
        }
        for (agent, task, works) in gone {
            if !works {
                self.task_over(id, task, &agent, End::Stopped, Some(LEFT.into()));
                continue;
            }
            let last = &mut self.last_command;
            for chat in self.chats.values_mut().filter(|chat| chat.is_of(id)) {
                let own = chat.part.as_ref().and_then(|part| part.turn.as_ref());
                if own.is_some_and(|turn| turn.task == task) {
                    stop(chat, last);
                }
            }
        }
        self.rooms.look = true;
        Ok(())
    }

    /// Why the app may not say this to a chat of a room.
    pub(super) fn refuses(&self, number: u64, line: &ToWaja) -> Option<&'static str> {
        let mut chats = self.chats.values();
        let chat = chats.find(|chat| chat.number == Some(number) && chat.there())?;
        let part = chat.part.as_ref()?;
        match line {
            ToWaja::Message { .. } | ToWaja::Continue {} | ToWaja::Compact { .. } if !part.thread => Some(IN_THE_ROOM),
            ToWaja::Command { line, .. } if !COMMANDS.contains(&name(line)) => Some(IN_THE_ROOM),
            ToWaja::Command { line, .. } if changes(line) => {
                let room = part.room.as_deref()?;
                places::holder(room, &self.seats()).map(|_| WRITES)
            }
            ToWaja::Due {} | ToWaja::Room(_) | ToWaja::RoomResult { .. } => Some(NOT_YOURS),
            _ => None,
        }
    }

    // ---- what the chats say ----

    pub(super) fn room_heard(&mut self, key: u64, line: &FromWaja) {
        self.rooms.look |= matches!(
            line,
            FromWaja::Turn { .. }
                | FromWaja::Done {}
                | FromWaja::Error { .. }
                | FromWaja::Reply { .. }
                | FromWaja::Bad { .. }
                | FromWaja::Ask(_)
                | FromWaja::Asked { .. }
                | FromWaja::Choice { .. }
                | FromWaja::Chosen { .. }
        );
        let Some(chat) = self.chats.get_mut(&key) else { return };
        let limit = chat.limit;
        let Some(part) = &mut chat.part else { return };
        if let FromWaja::Reply { id, .. } | FromWaja::Bad { id: Some(id), .. } = line {
            part.commands.remove(id);
        }
        let ends = matches!(line, FromWaja::Done {} | FromWaja::Error { .. });
        if ends {
            chat.look = Instant::now() + self.times.idle;
        }
        let Some(turn) = &mut part.turn else { return };
        let (end, text) = match line {
            FromWaja::Bad { id: Some(id), text } if *id == turn.id => (End::Failed, Some(text.clone())),
            FromWaja::Turn { why: Why::Room, .. } => {
                turn.begun = true;
                return;
            }
            _ if !turn.begun => return,
            FromWaja::Assistant { text } => {
                if !text.trim().is_empty() {
                    turn.said = Some(text.clone());
                }
                return;
            }
            FromWaja::Room { id, order } => return self.room_asked(key, *id, order.clone()),
            // its words may be what it said while it waited for somebody who will not answer any more
            FromWaja::Done {} if turn.stopped => (End::Stopped, turn.said.take()),
            FromWaja::Done {} => (End::Said, turn.said.take()),
            FromWaja::Error { text } if text == "Interrupted" => {
                let why = limit.map(|limit| match limit {
                    Ceiling::Time => TIME.to_string(),
                    Ceiling::Tokens => TOKENS.to_string(),
                });
                (End::Stopped, why)
            }
            FromWaja::Error { text } => (End::Failed, Some(text.clone())),
            _ => return,
        };
        self.turn_over(key, end, text);
    }

    /// The turn of a chat is over: it gives the files back, and its words go to the board.
    fn turn_over(&mut self, key: u64, end: End, text: Option<String>) {
        let part = self.chats.get_mut(&key).and_then(|chat| chat.part.as_mut());
        let Some(part) = part else { return };
        part.writes = false;
        let (Some(turn), Some(room)) = (part.turn.take(), part.room.clone()) else {
            return;
        };
        let agent = part.agent.clone();
        self.look = Instant::now(); // a round may have waited for the place
        self.task_over(&room, turn.task, &agent, end, text);
        let quiet = self.rooms.live.get(&room).is_none_or(|live| !live.talk.goes_on());
        if quiet && self.link.is_none() && !self.ends {
            self.notes.done.insert(key);
        }
    }

    /// A program is gone. What it was to do has failed, unless it was to end.
    pub(super) fn room_ended(&mut self, chat: &mut Chat, said: Option<&str>) {
        self.rooms.look = true;
        let Some(part) = &mut chat.part else { return };
        let (Some(turn), Some(room)) = (part.turn.take(), &part.room) else {
            return;
        };
        let said = said.filter(|said| !said.trim().is_empty());
        let (end, text) = match self.ends || turn.stopped {
            true => (End::Stopped, None),
            false => (End::Failed, Some(said.unwrap_or("Its program has ended").to_string())),
        };
        self.task_over(room, turn.task, &part.agent, end, text);
    }

    /// Puts what became of a task on the board, and lets the others go on.
    fn task_over(&mut self, room: &str, task: Task, agent: &str, end: End, text: Option<String>) {
        self.rooms.look = true;
        let Some(live) = self.rooms.live.get_mut(room) else {
            return;
        };
        let (end, text) = match (end, text) {
            (End::Said, None) if live.talk.says(task, end).kind == LineKind::Message => {
                return live.talk.ended(task, end, None); // it waits for an answer, and has said nothing on the way
            }
            (End::Said, None) => (End::Failed, NO_ANSWER.to_string()),
            (end, text) => (end, text.unwrap_or_else(|| STOPPED.to_string())),
        };
        let says = live.talk.says(task, end);
        let line = BoardLine {
            about: says.about,
            end: match end {
                End::Said => None,
                End::Failed => Some(LineEnd::Failed),
                End::Stopped => Some(LineEnd::Stopped),
            },
            ..line(Some(agent), says.to, says.kind, text)
        };
        let seq = self.put(room, line);
        if let Some(live) = self.rooms.live.get_mut(room) {
            live.talk.ended(task, end, seq);
        }
    }

    /// Puts a line on the board and tells the app. When that fails the room stops: what is not on the board
    /// did not happen.
    fn put(&mut self, room: &str, line: BoardLine) -> Option<u64> {
        let live = self.rooms.live.get_mut(room)?;
        live.owes = None;
        match live.board.write(line) {
            Ok(mut line) => {
                live.broken = false;
                self.rooms.look = true;
                line.on = Some(schedule::clock(line.at));
                let seq = line.seq;
                self.say(&FromKeeper::RoomLine {
                    room: room.into(),
                    line,
                });
                Some(seq)
            }
            Err(error) => {
                if !std::mem::replace(&mut live.broken, true) {
                    let why = format!("The board of the room cannot be written, so the room stops: {error}");
                    self.refuse(Some(room.into()), why);
                }
                self.stop_room(room);
                None
            }
        }
    }

    // ---- what an agent wants ----

    fn room_asked(&mut self, key: u64, id: u64, order: RoomOrder) {
        let done = self.room_does(key, order);
        let (ok, text) = match done {
            Ok(text) => (true, text),
            Err(error) => (false, error.to_string()),
        };
        if let Some(chat) = self.chats.get(&key) {
            chat.program.send(encode_to(&ToWaja::RoomResult { id, ok, text }));
        }
    }

    fn room_does(&mut self, key: u64, order: RoomOrder) -> Result<String> {
        let part = self.chats.get(&key).and_then(|chat| chat.part.as_ref());
        let of = part.and_then(|part| Some((part.room.clone()?, part.agent.clone(), part.turn.as_ref()?)));
        let (room, agent, turn) = of.ok_or_else(|| wrong("This chat has no turn in a room"))?;
        if turn.stopped {
            return Err(wrong("The room was stopped"));
        }
        let task = turn.task;
        let live = self.rooms.live.get(&room).ok_or_else(|| wrong("The room is gone"))?;
        let missing = |to: &String| !live.room.agents.contains(to) || *to == agent;
        let unwritten = || wrong("The board of the room cannot be written");
        match order {
            RoomOrder::Ask { to, .. } if missing(&to) => Err(wrong(format!("{to} is not in the room any more"))),
            RoomOrder::Ask { to, text } => {
                let cut = live.talk.may_ask(task, &to).err();
                let kind = cut.map_or(LineKind::Question, |_| LineKind::Inform);
                let line = line(Some(&agent), vec![to.clone()], kind, text);
                let seq = self.put(&room, line).ok_or_else(unwritten)?;
                let live = self.rooms.live.get_mut(&room).ok_or_else(unwritten)?;
                match cut {
                    None => live.talk.asked(task, &to, seq),
                    Some(why) => live.talk.cut(why),
                }
                Ok(cut.map_or_else(|| tool::SENT.to_string(), tool::noted))
            }
            RoomOrder::Inform { to, text } => {
                if let Some(to) = to.iter().find(|to| missing(to)) {
                    return Err(wrong(format!("{to} is not in the room any more")));
                }
                let line = line(Some(&agent), to, LineKind::Inform, text);
                self.put(&room, line).ok_or_else(unwritten)?;
                Ok(tool::INFORMED.into())
            }
            RoomOrder::Thread { .. } => Err(wrong("There are no threads yet")),
        }
    }

    // ---- who comes next ----

    /// The turns that go on in the rooms.
    fn seats(&self) -> Vec<Seat> {
        let seat = |chat: &Chat| {
            let part = chat.part.as_ref()?;
            let changes = !part.commands.is_empty();
            (chat.log.goes_on() || changes).then_some(Seat {
                room: part.room.clone()?,
                agent: part.agent.clone(),
                chat: chat.open.chat.clone()?,
                writes: part.writes || changes || part.turn.is_none(),
                waits: chat.log.waiting() > 0,
                by_user: part.turn.is_none(),
            })
        };
        self.chats.values().filter_map(seat).collect()
    }

    /// Whether nothing stands in the way of a turn of this chat: its program is there and does nothing, or
    /// there is none.
    fn is_free(&self, id: &str) -> bool {
        let mut own = self.chats.values().filter(|chat| chat.open.chat.as_deref() == Some(id));
        own.all(|chat| chat.there() && !chat.log.busy())
    }

    pub(super) fn rooms_pass(&mut self) {
        if !std::mem::take(&mut self.rooms.look) {
            return;
        }
        if !self.ends {
            self.begin_turns();
            while std::mem::take(&mut self.rooms.look) {
                self.begin_turns(); // one could not begin, which may have woken another one
            }
        }
        for room in std::mem::take(&mut self.rooms.closes) {
            if self.chats.values().any(|chat| chat.is_of(&room)) {
                self.rooms.closes.insert(room);
                continue;
            }
            self.rooms.live.remove(&room);
            self.say(&FromKeeper::RoomClosed { room });
        }
        let now = self.rooms_now();
        if now != self.rooms.now {
            self.say(&FromKeeper::Rooms(now.clone()));
            self.rooms.now = now;
        }
    }

    /// What an app that has just come is told.
    pub(super) fn tell_rooms(&self) {
        if !self.rooms.now.is_empty() {
            self.say(&FromKeeper::Rooms(self.rooms.now.clone()));
        }
    }

    fn begin_turns(&mut self) {
        let app = self.app.clone();
        let (mut found, mut failed) = (Vec::new(), Vec::new());
        for (room, live) in &mut self.rooms.live {
            for go in live.talk.ready() {
                match live.wish(&app, &go) {
                    Ok(wish) => found.push((wish, go)),
                    Err(error) => failed.push((room.clone(), go, error)),
                }
            }
        }
        if !failed.is_empty() {
            for (room, go, error) in failed {
                self.task_over(&room, go.task, &go.agent, End::Failed, Some(error.to_string()));
            }
            return;
        }
        let key = |(wish, go): &(Wish, Go)| (wish.room.clone(), go.task);
        let queue = &mut self.rooms.queue;
        queue.retain(|one| found.iter().any(|new| key(new) == *one));
        for new in &found {
            if !queue.contains(&key(new)) {
                queue.push(key(new));
            }
        }
        found.sort_by_key(|new| queue.iter().position(|one| key(new) == *one));
        let (free, blocked): (Vec<_>, Vec<_>) = found.into_iter().partition(|(wish, _)| self.is_free(&wish.chat));
        let wishes: Vec<Wish> = free.iter().map(|(wish, _)| wish.clone()).collect();
        let rounds = self.chats.values().filter(|chat| {
            let works = chat.round.is_some() && chat.log.busy() && chat.log.waiting() == 0;
            chat.awaits || works
        });
        let places = AT_ONCE.saturating_sub(rounds.count());
        let begin = places::plan(&self.seats(), &wishes, places);
        self.rooms.waits = blocked.into_iter().map(|(wish, _)| wish).collect();
        for (at, (wish, go)) in free.into_iter().enumerate() {
            // one that began a moment ago may have been the last that may, or have stopped the room
            let live = self.rooms.live.get(&wish.room);
            let ready = live.is_some_and(|live| live.talk.ready().iter().any(|now| now.task == go.task));
            let begun = begin.contains(&at) && ready && self.begin_turn(&wish, &go);
            if !begun {
                self.rooms.waits.push(wish);
            }
        }
    }

    /// Whether the turn has begun, or has failed. One whose program has other rights waits until that is gone.
    fn begin_turn(&mut self, wish: &Wish, go: &Go) -> bool {
        match self.send_turn(wish, go) {
            Ok(begun) => begun,
            Err(error) => {
                self.task_over(&wish.room, go.task, &go.agent, End::Failed, Some(error.to_string()));
                true
            }
        }
    }

    fn send_turn(&mut self, wish: &Wish, go: &Go) -> Result<bool> {
        let id = self.last_command + 1;
        let live = self
            .rooms
            .live
            .get(&wish.room)
            .ok_or_else(|| wrong("The room is gone"))?;
        let turn = live.turn(&self.app, go, id)?;
        let rights = live.rights.get(&go.request);
        let rights = rights.ok_or_else(|| wrong("Nobody knows what it may do"))?;
        let rights = self.kept.narrowed(rights);
        let cwd = live.room.folder.display().to_string();
        let own = |chat: &&mut Chat| chat.open.chat.as_ref() == Some(&wish.chat);
        match self.chats.values_mut().find(own) {
            Some(chat) if chat.open.every != rights.every || chat.open.permissions != rights.permissions => {
                chat.close();
                return Ok(false);
            }
            Some(_) => {}
            None => {
                let open = OpenChat {
                    number: 0, // no app has one for it
                    chat: Some(wish.chat.clone()),
                    agent: None,
                    cwd,
                    every: rights.every,
                    permissions: rights.permissions,
                };
                self.start(open, false)?;
            }
        }
        let own = |chat: &&mut Chat| chat.open.chat.as_ref() == Some(&wish.chat);
        let chat = self.chats.values_mut().find(own).expect("it is open");
        chat.awaits = false;
        let part = chat
            .part
            .as_mut()
            .ok_or_else(|| wrong("The chat of the agent is in no room"))?;
        self.last_command = id;
        part.turn = Some(Turn {
            task: go.task,
            id,
            begun: false,
            stopped: false,
            said: None,
        });
        part.writes = wish.writes;
        let line = ToWaja::Room(turn);
        chat.log.sent(&line);
        chat.program.send(encode_to(&line));
        if let Some(live) = self.rooms.live.get_mut(&wish.room) {
            live.talk.began(go.task);
        }
        Ok(true)
    }

    fn rooms_now(&mut self) -> Vec<RoomNow> {
        let (seats, app) = (self.seats(), self.app.clone());
        let threads: BTreeSet<&String> = self
            .chats
            .values()
            .filter(|chat| chat.part.as_ref().is_some_and(|part| part.thread))
            .filter_map(|chat| chat.open.chat.as_ref())
            .collect();
        let waits = &self.rooms.waits;
        let mut now = Vec::new();
        for (room, live) in &mut self.rooms.live {
            let waits: Vec<&Wish> = waits.iter().filter(|wish| wish.room == *room).collect();
            let holder = places::holder(room, &seats);
            let held_up = waits.iter().filter(|wish| wish.writes).count() as u64;
            let mut agents: Vec<AgentNow> = Vec::new();
            for seat in seats.iter().filter(|seat| seat.room == *room) {
                agents.push(AgentNow {
                    agent: seat.agent.clone(),
                    chat: Some(seat.chat.clone()),
                    thread: threads.contains(&seat.chat),
                    doing: if seat.waits { Doing::Waits } else { Doing::Works },
                    behind: None,
                    holds_up: if seat.writes { held_up } else { 0 },
                });
            }
            for wish in waits {
                let behind = holder.filter(|_| wish.writes).map(|seat| seat.agent.clone());
                agents.push(AgentNow {
                    agent: wish.agent.clone(),
                    chat: Some(wish.chat.clone()),
                    thread: threads.contains(&wish.chat),
                    doing: Doing::Queued,
                    behind,
                    holds_up: 0,
                });
            }
            let quiet = agents.is_empty() && !live.talk.goes_on();
            let rests = quiet && live.owes(&app);
            if !quiet || rests {
                now.push(RoomNow {
                    room: room.clone(),
                    turns: live.talk.turns() as u64,
                    rests,
                    agents,
                });
            }
        }
        now
    }

    /// The user let a command go to a chat of a room that may change files: it has them until it is done.
    pub(super) fn room_command(chat: &mut Chat, line: &ToWaja) {
        if let (Some(part), ToWaja::Command { id, line }) = (&mut chat.part, line)
            && changes(line)
        {
            part.commands.insert(*id);
        }
    }

    /// A turn came to a ceiling: nobody else in its room goes on without the user.
    pub(super) fn rest_room(&mut self, room: &str, why: Ceiling) {
        self.stop_room(room);
        let why = match why {
            Ceiling::Time => TIME,
            Ceiling::Tokens => TOKENS,
        };
        self.refuse(Some(room.into()), why.into());
    }
}

/// Stops the turn of a chat that the keeper began, once.
fn stop(chat: &mut Chat, last: &mut u64) {
    let turn = chat.part.as_mut().and_then(|part| part.turn.as_mut());
    let again = turn.is_some_and(|turn| std::mem::replace(&mut turn.stopped, true));
    if !again && matches!(chat.doing, At::Holds | At::Asks(_)) && chat.log.goes_on() {
        Host::command(chat, last, "stop");
    }
}

/// Whether a command may change more than what it says of itself. The words are read as the program reads them.
fn changes(line: &str) -> bool {
    !["stop", "terminals"].contains(&name(line))
}

fn name(line: &str) -> &str {
    let name = line.split_whitespace().next().unwrap_or_default();
    name.trim_start_matches(['/', '-'])
}

fn line(from: Option<&str>, to: Vec<String>, kind: LineKind, text: String) -> BoardLine {
    BoardLine {
        seq: 0,
        at: 0,
        from: from.map(str::to_string),
        to,
        kind,
        text,
        about: None,
        thread: None,
        title: None,
        end: None,
        on: None,
    }
}
