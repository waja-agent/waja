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
    AgentNow, BoardLine, Doing, Files, FromWaja, LineEnd, LineKind, RoomCause, RoomNow, RoomOrder, RoomRoutine,
    RoomTurn, ToWaja, Why, encode_to,
};
use waja_util::{Error, FileLock, Result};

use super::super::clock::AT_ONCE;
use super::fresh::Shortens;
use super::routines;
use super::threads::{Begin, New, Thread};
use super::{Chat, Doing as At, Host, KILLS, STOPS};
use crate::rooms::files::{self, Board, Room};
use crate::rooms::places::{self, Seat, Wish};
use crate::rooms::talk::{End, Go, Talk, Task};
use crate::rooms::tool;

pub(super) const NO_ANSWER: &str = "It ended without an answer";
pub(super) const STOPPED: &str = "Stopped before it had answered";
const TIME: &str = "Stopped: it had worked for as long as it may while Waja is closed";
const TOKENS: &str = "Stopped: it had used as many tokens as it may while Waja is closed";
pub(super) const LEFT: &str = "It is not in the room any more";
const IN_THE_ROOM: &str = "Write in the room. What stands here only would be read by nobody else there";
const IN_A_THREAD: &str = "This command begins a turn, or asks the model. Write in the thread instead";
const WRITES: &str = "Somebody changes files in the room now. Wait until that is done, or stop the room";
const UNKNOWN: &str = "Nobody knows what it may do";
pub(super) const NOBODY: &str = "Nobody is in the room any more";
const NOT_AWAITED: &str = "Nobody waits for its answer any more";
const NOT_YOURS: &str = "Only whoever runs the room says that";
/// The commands that the app may give in the chat of a room. Most others begin a turn, or ask the model: that
/// would go on beside the others, and nobody would read what comes of it.
const COMMANDS: [&str; 3] = ["stop", "terminals", "revert"];

pub(super) fn wrong(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

/// What a chat is to a room.
pub(super) struct Part {
    pub room: Option<String>,
    pub thread: Option<Thread>,
    agent: String,
    turn: Option<Turn>,
    /// Whether its turn may change files.
    pub writes: bool,
    /// Whether the user wrote what its turn is for in the thread itself, or began that.
    pub by_user: bool,
    /// What the user wrote in a thread that waits for the files.
    pub said: Vec<ToWaja>,
    /// Whether the room was stopped while a thread went on. What waits in it would have a turn of its own
    /// otherwise.
    pub halts: bool,
    /// The commands of the app that go on there and may change files.
    commands: BTreeSet<u64>,
    /// Whether it is being made shorter, which is no turn of the room.
    pub shortens: bool,
}

#[derive(Default)]
struct Turn {
    /// `None` in a thread.
    task: Option<Task>,
    /// The message of the user that the task began with.
    request: u64,
    /// The number that it was sent with. `None` for one that the user wrote in a thread.
    id: Option<u64>,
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
            thread: Thread::of(id, &meta),
            agent: meta.get(AGENT).and_then(Value::as_str).unwrap_or_default().into(),
            turn: None,
            writes: false,
            by_user: false,
            said: Vec::new(),
            halts: false,
            commands: BTreeSet::new(),
            shortens: false,
        })
    }

    /// Whether a turn goes on that takes a place.
    pub fn works(&self) -> bool {
        self.turn.is_some() && !self.by_user || self.shortens
    }
}

impl Chat {
    pub(super) fn is_of(&self, room: &str) -> bool {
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
pub(super) struct Live {
    pub room: Room,
    pub board: Board,
    pub talk: Talk,
    /// What is left to do of making the chats of its agents shorter.
    pub shortens: Option<Shortens>,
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
        files::finish(app, &room); // of a delete that was cut off. What stays now goes the next time
        let mut talk = Talk::new(room.lead.clone());
        talk.rules(room.rules.handoffs as usize, room.rules.no_reply);
        Ok(Live {
            board: Board::open(app, id)?,
            talk,
            shortens: None,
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

    pub fn line(&self, app: &App, seq: u64) -> Result<BoardLine> {
        let line = files::lines(app, &self.room, seq, seq)?.pop();
        line.ok_or_else(|| wrong(format!("Line {seq} of the board is gone")))
    }

    /// The line that a thread is to be about.
    pub fn begin_from(&self, app: &App, seq: u64) -> Result<BoardLine> {
        if seq <= self.room.since {
            return Err(wrong(format!("Line {seq} is of a conversation that is over")));
        }
        self.line(app, seq)
    }

    /// What the agent is told of why it has a turn.
    fn turn(&self, app: &App, go: &Go) -> Result<RoomTurn> {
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
            id: 0, // it gets one when it is sent
            cause: go.cause,
            text,
            from,
            request,
            quote: None,
            about: go.about.clone(),
            upto: self.board.last(),
        })
    }

    /// The turn of this task, when it can begin.
    fn ready(&self, task: Task) -> Option<Go> {
        self.talk.ready().into_iter().find(|go| go.task == task)
    }

    fn owes(&mut self, app: &App) -> bool {
        let room = &self.room;
        *self.owes.get_or_insert_with(|| {
            let left = files::sum(app, room).ok().and_then(|sum| sum.unanswered);
            left.is_some_and(|(_, left)| left.iter().any(|agent| room.agents.contains(agent)))
        })
    }
}

/// What somebody waits for their turn with.
#[derive(Clone, PartialEq, Eq)]
enum Next {
    Task(String, Task),
    /// The first turn in the chat of a thread.
    Thread(String),
    /// What the user wrote in a thread, by the key of its chat.
    Said(u64),
}

/// Who could begin, and who cannot, with why.
type Found = Vec<(Wish, Next)>;
type Failed = Vec<(Next, String)>;

/// A turn that the keeper has a chat begin.
pub(super) struct Send {
    pub chat: String,
    pub cwd: String,
    pub rights: Rights,
    /// The task that it is for, and the message of the user that this began with.
    pub task: Option<(Task, u64)>,
    pub writes: bool,
    pub by_user: bool,
    pub turn: RoomTurn,
}

/// Refuses what the board of a room has no line for.
pub(super) fn written(text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(wrong("The message is empty"));
    }
    if text.len() > files::LINE {
        return Err(wrong(format!("A message has at most {} KB", files::LINE / 1024)));
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Rooms {
    /// Held from the first thing that is said in a room until the keeper is gone.
    pub lock: Option<FileLock>,
    live: BTreeMap<String, Live>,
    /// Those that are told as closed once no chat of them is open.
    closes: BTreeSet<String>,
    /// Those that were told as closed: they may be deleted by now. Nothing begins there by itself until the
    /// user does something there, or something else has changed.
    pub closed: BTreeSet<String>,
    /// Those whose history is deleted once no chat of them is open.
    pub clears: BTreeSet<String>,
    /// What is to come at its time, each with its room, as it was read last. The next one is first.
    pub routines: Vec<(String, RoomRoutine)>,
    /// The first turns of the threads that have not begun.
    pub begins: Vec<Begin>,
    /// What waits for its begin, in the order in which it came.
    queue: Vec<Next>,
    waits: Vec<Wish>,
    /// Whether anything happened that may let somebody begin.
    pub look: bool,
    /// What the app is told of them.
    now: Vec<RoomNow>,
}

impl Rooms {
    pub fn is_closing(&self, room: &str) -> bool {
        self.closes.contains(room) || self.clears.contains(room)
    }

    /// Those that this keeper runs, with their ids.
    pub fn all(&mut self) -> impl Iterator<Item = (&String, &mut Live)> {
        self.live.iter_mut()
    }

    /// The room is another one now. It is opened again with the next thing that is said there.
    pub fn forget(&mut self, room: &str) {
        self.live.remove(room);
        self.look = true;
    }

    /// A room that this keeper runs.
    pub fn runs(&self, room: &str) -> Result<&Live> {
        self.live.get(room).ok_or_else(|| wrong("The room is gone"))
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
            ToKeeper::RoomAnswer { room, agent, again } => {
                let done = self.room_answer(&room, &agent, again);
                (Some(room), done)
            }
            ToKeeper::RoomNewTalk { room } => {
                let done = self.room_begins_anew(&room);
                (Some(room), done)
            }
            ToKeeper::RoomCompact { room, rights } => {
                let done = self.room_shortens(&room, rights);
                (Some(room), done)
            }
            ToKeeper::RoomClear { room } => {
                let done = self.room_forgets(&room);
                (Some(room), done)
            }
            ToKeeper::RoomThread(thread) => return self.thread_order(thread),
            ToKeeper::RoomStop { room } => return self.stop_room(&room),
            ToKeeper::RoomClose { room } => return self.close_room(room),
            ToKeeper::RoomsChanged {} => return self.rooms_changed(),
            _ => return,
        };
        if let Err(error) = done {
            self.refuse(room, error.to_string());
        }
    }

    pub(super) fn refuse(&self, room: Option<String>, text: String) {
        self.say(&FromKeeper::RoomRefused { room, text });
    }

    /// Whether this keeper runs the room, as it is saved by now. It does from here on.
    pub(super) fn runs_room(&mut self, id: &str) -> Result<()> {
        self.rooms.closed.remove(id);
        if self.ends {
            return Err(wrong("The keeper is about to end"));
        }
        if self.rooms.closes.contains(id) {
            return Err(wrong("The room is about to close"));
        }
        if self.rooms.clears.contains(id) {
            return Err(wrong("What was said in the room is being deleted"));
        }
        if let Some(live) = self.rooms.live.get_mut(id) {
            live.broken = false; // what is lost of this order is news
            return self.read_room(id);
        }
        files::load(&self.app, id)?; // without a room there is no place for the lock
        self.lock_rooms()?;
        // opening a board may write to it
        let live = Live::open(&self.app, id)?;
        self.rooms.live.insert(id.into(), live);
        Ok(())
    }

    fn room_say(&mut self, room: &str, text: String, to: Vec<String>, rights: &Rights) -> Result<()> {
        written(&text)?;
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
            return Err(wrong(NOBODY));
        }
        self.kept.uses(&routines::key(room), rights.every, &rights.permissions);
        self.says(room, &called, text, rights, false);
        Ok(())
    }

    /// Puts a message of the user on the board, which calls these. `false` when that could not be written.
    pub(super) fn says(&mut self, room: &str, called: &[String], text: String, rights: &Rights, routine: bool) -> bool {
        let line = BoardLine {
            routine,
            ..line(None, called.to_vec(), LineKind::Message, text)
        };
        let seq = self.put(room, line);
        if let Some(seq) = seq
            && let Some(live) = self.rooms.live.get_mut(room)
        {
            live.allows(seq, rights);
            live.talk.user(seq, called);
        }
        seq.is_some()
    }

    /// Those who still owe the user an answer begin again.
    fn room_goes_on(&mut self, room: &str, rights: &Rights) -> Result<()> {
        self.runs_room(room)?;
        let app = self.app.clone();
        let live = self.rooms.live.get_mut(room).expect("it runs");
        if live.talk.goes_on() {
            return Err(wrong("Somebody works in the room already"));
        }
        let owes = files::sum(&app, &live.room)?.unanswered;
        let (seq, mut left) = owes.ok_or_else(|| wrong("Nobody in the room owes an answer"))?;
        left.retain(|agent| live.room.agents.contains(agent));
        if left.is_empty() {
            return Err(wrong("Who owes the answer is not in the room any more"));
        }
        live.allows(seq, rights);
        live.talk.user(seq, &left);
        self.kept.uses(&routines::key(room), rights.every, &rights.permissions);
        self.rooms.look = true;
        Ok(())
    }

    /// The user says what comes of an agent that has not answered another one.
    fn room_answer(&mut self, room: &str, agent: &str, again: bool) -> Result<()> {
        self.runs_room(room)?;
        let live = self.rooms.live.get_mut(room).expect("it runs");
        let silent = live.talk.silent().into_iter().filter(|(_, silent)| silent == agent);
        let silent: Vec<Task> = silent.map(|(task, _)| task).collect();
        if silent.is_empty() {
            return Err(wrong(NOT_AWAITED));
        }
        for task in silent {
            live.talk.answer(task, again);
        }
        self.rooms.look = true;
        Ok(())
    }

    /// Stops whoever works in a room, and wakes nobody any more.
    fn stop_room(&mut self, room: &str) {
        if let Some(live) = self.rooms.live.get_mut(room) {
            live.talk.stop();
            live.shortens = None;
        }
        let last = &mut self.last_command;
        for chat in self.chats.values_mut().filter(|chat| chat.is_of(room)) {
            if let Some(part) = &mut chat.part {
                part.halts = part.thread.is_some() && chat.log.goes_on();
            }
            stop(chat, last);
        }
        self.drop_threads(room, None);
        self.rooms.look = true;
    }

    /// The same, and ends the programs of its chats with their terminals.
    fn close_room(&mut self, room: String) {
        self.stop_room(&room);
        self.end_chats(&room);
        self.rooms.closes.insert(room);
    }

    /// Ends the programs of all chats of a room, with their terminals.
    pub(super) fn end_chats(&mut self, room: &str) {
        for chat in self.chats.values_mut().filter(|chat| chat.is_of(room)) {
            if chat.there() {
                chat.stops(Instant::now() + STOPS + KILLS);
            }
        }
    }

    pub(super) fn stop_rooms(&mut self) {
        for live in self.rooms.live.values_mut() {
            live.talk.stop();
            live.shortens = None;
        }
        let rooms: Vec<String> = self.rooms.live.keys().cloned().collect();
        for room in rooms {
            self.drop_threads(&room, None);
        }
    }

    fn rooms_changed(&mut self) {
        self.look = Instant::now(); // there may be another time for something
        self.rooms.closed.clear(); // what was to be deleted is, or stays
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
        live.talk.rules(room.rules.handoffs as usize, room.rules.no_reply);
        let before = std::mem::replace(&mut live.room, room);
        live.owes = None;
        let mut gone = Vec::new();
        let left = before.agents.into_iter();
        let left: Vec<String> = left.filter(|agent| !live.room.agents.contains(agent)).collect();
        for agent in &left {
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
                if own.is_some_and(|turn| turn.task == Some(task)) {
                    stop(chat, last);
                }
            }
        }
        if !left.is_empty() {
            let last = &mut self.last_command;
            for chat in self.chats.values_mut().filter(|chat| chat.is_of(id)) {
                let part = chat.part.as_ref();
                if part.is_some_and(|part| part.thread.is_some() && left.contains(&part.agent)) {
                    stop(chat, last);
                }
            }
            self.drop_threads(id, Some(&left));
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
            ToWaja::Message { .. } | ToWaja::Continue {} | ToWaja::Compact { .. } if part.thread.is_none() => {
                Some(IN_THE_ROOM)
            }
            ToWaja::Command { line, .. } if part.room.is_some() && !COMMANDS.contains(&name(line)) => {
                Some(part.thread.as_ref().map_or(IN_THE_ROOM, |_| IN_A_THREAD))
            }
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
        if part.shortens {
            return self.shortened(key, line);
        }
        let begins = part.turn.as_ref().is_some_and(|turn| !turn.begun);
        if let FromWaja::Turn { why, .. } = line
            && part.thread.is_some()
            && !begins
        {
            // the user wrote it there. A summary for the model alone comes to nothing
            part.turn = (*why != Why::Compact && !part.halts).then(|| Turn {
                begun: true,
                ..Turn::default()
            });
            if part.halts {
                Self::command(chat, &mut self.last_command, "stop");
            }
            return;
        }
        let Some(turn) = &mut part.turn else { return };
        let (end, text) = match line {
            FromWaja::Bad { id: Some(id), text } if Some(*id) == turn.id => (End::Failed, Some(text.clone())),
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
        let Some(turn) = part.turn.take() else { return };
        self.look = Instant::now(); // a round may have waited for the place
        let (room, agent) = (part.room.clone(), part.agent.clone());
        if let Some(thread) = part.thread.clone() {
            // it keeps the files: what waits in it begins before anybody else
            if end != End::Said || text.is_some() || turn.id.is_some() {
                self.thread_over(&thread, end, text);
            }
        } else if let (Some(room), Some(task)) = (&room, turn.task) {
            part.writes = false;
            self.task_over(room, task, &agent, end, text);
        }
        let live = room.and_then(|room| self.rooms.live.get(&room));
        let quiet = live.is_none_or(|live| live.talk.rests());
        if quiet && self.link.is_none() && !self.ends {
            self.notes.done.insert(key);
        }
    }

    /// A program is gone. What it was to do has failed, unless it was to end.
    pub(super) fn room_ended(&mut self, chat: &mut Chat, said: Option<&str>) {
        self.rooms.look = true;
        let Some(part) = &mut chat.part else { return };
        if std::mem::take(&mut part.shortens) {
            let why = said.unwrap_or("Its program has ended").to_string();
            if let (Some(room), Some(id)) = (part.room.clone(), &chat.open.chat) {
                self.shorter(&room, id, Some(why));
            }
            return;
        }
        let Some(turn) = part.turn.take() else { return };
        let said = said.filter(|said| !said.trim().is_empty());
        let (end, text) = match self.ends || turn.stopped {
            true => (End::Stopped, None),
            false => (End::Failed, Some(said.unwrap_or("Its program has ended").to_string())),
        };
        if let Some(thread) = &part.thread {
            self.thread_lost(thread, end, text.unwrap_or_else(|| STOPPED.into()));
        } else if let (Some(room), Some(task)) = (&part.room, turn.task) {
            self.task_over(room, task, &part.agent, end, text);
        }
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
    pub(super) fn put(&mut self, room: &str, line: BoardLine) -> Option<u64> {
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
        let of = part.and_then(|part| {
            let turn = part.turn.as_ref()?;
            Some((part.room.clone()?, part.agent.clone(), turn, turn.task?))
        });
        let (room, agent, turn, task) = of.ok_or_else(|| wrong("This chat has no turn in a room"))?;
        if turn.stopped {
            return Err(wrong("The room was stopped"));
        }
        let request = turn.request;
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
            RoomOrder::Thread { to, title, text, about } => {
                written(&text)?;
                if let Err(why) = live.talk.may_thread(task) {
                    if let Some(live) = self.rooms.live.get_mut(&room) {
                        live.talk.cut(why);
                    }
                    return Err(wrong(tool::unbegun(why)));
                }
                let app = self.app.clone();
                let rights = live.rights.get(&request).cloned();
                let quote = about.map(|seq| live.begin_from(&app, seq)).transpose()?;
                let new = New {
                    from: Some(agent),
                    agent: to,
                    title,
                    text,
                    about,
                    quote: quote.map(|line| line.text),
                    request: live.line(&app, request)?.text,
                    rights: rights.ok_or_else(|| wrong(UNKNOWN))?,
                };
                self.begins_in(&room, new)?.ok_or_else(unwritten)?;
                if let Some(live) = self.rooms.live.get_mut(&room) {
                    live.talk.threaded(task);
                }
                Ok(tool::STARTED.into())
            }
        }
    }

    // ---- who comes next ----

    /// The turns that go on in the rooms.
    pub(super) fn seats(&self) -> Vec<Seat> {
        let seat = |chat: &Chat| {
            let part = chat.part.as_ref()?;
            let changes = !part.commands.is_empty();
            // nobody knows what a turn does that did not come from here
            let odd = part.thread.is_none() && part.turn.is_none() && !part.shortens;
            (chat.log.goes_on() || changes).then_some(Seat {
                room: part.room.clone()?,
                agent: part.agent.clone(),
                chat: chat.open.chat.clone()?,
                writes: part.writes || changes || odd,
                waits: chat.log.waiting() > 0,
                by_user: part.by_user || part.turn.is_none() && !part.shortens,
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
        self.clear_rooms(); // the user has said so, also when the keeper ends
        if !self.ends {
            self.shorten_next();
            self.begin_turns();
            while std::mem::take(&mut self.rooms.look) {
                self.shorten_next(); // one could not begin, which leaves its place to another one
                self.begin_turns(); // or has woken one
            }
        }
        for room in std::mem::take(&mut self.rooms.closes) {
            if self.chats.values().any(|chat| chat.is_of(&room)) {
                self.rooms.closes.insert(room);
                continue;
            }
            self.rooms.live.remove(&room);
            self.rooms.closed.insert(room.clone());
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

    /// Who could begin, and what cannot, with why.
    fn wishes(&mut self) -> (Found, Failed) {
        let app = self.app.clone();
        let mut wishes: Vec<(Next, Result<Wish>)> = Vec::new();
        for (room, live) in &mut self.rooms.live {
            for go in live.talk.ready() {
                wishes.push((Next::Task(room.clone(), go.task), live.wish(&app, &go)));
            }
        }
        for begin in &self.rooms.begins {
            let wish = self.thread_wish(&begin.thread, begin.by_user());
            wishes.push((Next::Thread(begin.thread.chat.clone()), wish));
        }
        for (key, chat) in self.chats.iter().filter(|(_, chat)| chat.there()) {
            let Some(part) = &chat.part else { continue };
            // its task comes first
            let begins = |thread: &Thread| self.rooms.begins.iter().any(|begin| begin.thread.chat == thread.chat);
            if let Some(thread) = part
                .thread
                .as_ref()
                .filter(|thread| !part.said.is_empty() && !begins(thread))
            {
                wishes.push((Next::Said(*key), self.thread_wish(thread, true)));
            }
        }
        let (mut found, mut failed) = (Vec::new(), Vec::new());
        for (next, wish) in wishes {
            match wish {
                Ok(wish) => found.push((wish, next)),
                Err(error) => failed.push((next, error.to_string())),
            }
        }
        (found, failed)
    }

    /// An agent that cannot be used says so in the place of its turn.
    fn fails(&mut self, next: Next, why: String) {
        match next {
            Next::Task(room, task) => {
                let go = self.rooms.live.get(&room).and_then(|live| live.ready(task));
                if let Some(go) = go {
                    self.task_over(&room, task, &go.agent, End::Failed, Some(why));
                }
            }
            Next::Thread(chat) => self.thread_ends(&chat, End::Failed, &why),
            Next::Said(key) => self.drop_said(key, &why),
        }
    }

    fn begin_turns(&mut self) {
        let (mut found, failed) = self.wishes();
        if !failed.is_empty() {
            for (next, why) in failed {
                self.fails(next, why);
            }
            self.rooms.look = true;
            return;
        }
        let queue = &mut self.rooms.queue;
        queue.retain(|one| found.iter().any(|(_, new)| new == one));
        for (_, new) in &found {
            if !queue.contains(new) {
                queue.push(new.clone());
            }
        }
        found.sort_by_key(|(_, new)| queue.iter().position(|one| one == new));
        // what the user writes in a thread while a turn of it goes on is for that one
        let (own, found): (Vec<_>, Vec<_>) = found.into_iter().partition(|(_, next)| match next {
            Next::Said(key) => self.chats.get(key).is_some_and(|chat| chat.log.goes_on()),
            _ => false,
        });
        for (wish, next) in own {
            self.begin_next(&wish, &next);
        }
        let is_free = |wish: &Wish| self.is_free(&wish.chat) && !self.is_to_shorten(&wish.room, &wish.chat);
        let (free, blocked): (Vec<_>, Vec<_>) = found.into_iter().partition(|(wish, _)| is_free(wish));
        // a thread of a chat waits for nobody: there the user sees to who changes what
        let (alone, free): (Vec<_>, Vec<_>) = free.into_iter().partition(|(wish, _)| wish.room.is_empty());
        for (wish, next) in alone {
            self.begin_next(&wish, &next);
        }
        let wishes: Vec<Wish> = free.iter().map(|(wish, _)| wish.clone()).collect();
        let rounds = self.chats.values().filter(|chat| {
            let works = chat.round.is_some() && chat.log.busy() && chat.log.waiting() == 0;
            chat.awaits || works
        });
        let places = AT_ONCE.saturating_sub(rounds.count());
        let most = |room: &str| {
            let live = self.rooms.live.get(room);
            live.map_or(AT_ONCE, |live| live.room.rules.at_once as usize)
        };
        let begin = places::plan(&self.seats(), &wishes, places, most);
        self.rooms.waits = blocked.into_iter().map(|(wish, _)| wish).collect();
        for (at, (wish, next)) in free.into_iter().enumerate() {
            let begun = begin.contains(&at) && self.begin_next(&wish, &next);
            if !begun {
                self.rooms.waits.push(wish);
            }
        }
    }

    /// Whether it has begun, or has failed. One whose program has other rights waits until that is gone.
    fn begin_next(&mut self, wish: &Wish, next: &Next) -> bool {
        match next {
            Next::Task(room, task) => {
                // one that began a moment ago may have been the last that may, or have stopped the room
                let go = self.rooms.live.get(room).and_then(|live| live.ready(*task));
                go.is_some_and(|go| self.begin_turn(wish, &go))
            }
            Next::Thread(chat) => self.begin_thread(chat, wish.writes),
            Next::Said(key) => self.pass_on(*key, wish.writes),
        }
    }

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
        let live = self.rooms.runs(&wish.room)?;
        let rights = live.rights.get(&go.request);
        let begun = self.send(Send {
            chat: wish.chat.clone(),
            cwd: live.room.folder.display().to_string(),
            rights: rights.cloned().ok_or_else(|| wrong(UNKNOWN))?,
            task: Some((go.task, go.request)),
            writes: wish.writes,
            by_user: false,
            turn: live.turn(&self.app, go)?,
        })?;
        if let Some(live) = self.rooms.live.get_mut(&wish.room).filter(|_| begun) {
            live.talk.began(go.task);
        }
        Ok(begun)
    }

    /// Has a chat begin a turn, and opens it before that. `false` while a program with other rights has it.
    pub(super) fn send(&mut self, what: Send) -> Result<bool> {
        let id = self.last_command + 1;
        let Some(chat) = self.opened(&what.chat, what.cwd, &what.rights)? else {
            return Ok(false);
        };
        let part = chat.part.as_mut();
        let part = part.ok_or_else(|| wrong("The chat of the agent is in no room"))?;
        part.turn = Some(Turn {
            task: what.task.map(|(task, _)| task),
            request: what.task.map_or(0, |(_, request)| request),
            id: Some(id),
            ..Turn::default()
        });
        (part.writes, part.by_user) = (what.writes, what.by_user);
        let line = ToWaja::Room(RoomTurn { id, ..what.turn });
        chat.log.sent(&line);
        chat.program.send(encode_to(&line));
        self.last_command = id;
        Ok(true)
    }

    /// A chat with these rights and no others, as far as the user still allows them. It is opened when it is
    /// not there. A program of it with other rights is closed, and there is none until one that ends is gone.
    pub(super) fn opened(&mut self, id: &str, cwd: String, rights: &Rights) -> Result<Option<&mut Chat>> {
        let rights = self.kept.narrowed(rights);
        let own = |chat: &&mut Chat| chat.open.chat.as_deref() == Some(id);
        match self.chats.values_mut().find(own) {
            Some(chat) if chat.open.every != rights.every || chat.open.permissions != rights.permissions => {
                chat.close();
                return Ok(None);
            }
            Some(chat) if !chat.there() => return Ok(None),
            Some(_) => {}
            None => {
                let open = OpenChat {
                    number: 0, // no app has one for it
                    chat: Some(id.into()),
                    agent: None,
                    cwd,
                    every: rights.every,
                    permissions: rights.permissions,
                };
                self.start(open, false)?;
            }
        }
        let own = |chat: &&mut Chat| chat.open.chat.as_deref() == Some(id);
        let chat = self.chats.values_mut().find(own).expect("it is open");
        chat.awaits = false;
        Ok(Some(chat))
    }

    fn rooms_now(&mut self) -> Vec<RoomNow> {
        let (seats, app) = (self.seats(), self.app.clone());
        let threads: BTreeSet<&String> = self
            .chats
            .values()
            .filter(|chat| chat.part.as_ref().is_some_and(|part| part.thread.is_some()))
            .filter_map(|chat| chat.open.chat.as_ref())
            .chain(self.rooms.begins.iter().map(|begin| &begin.thread.chat))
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
            let shortens = live.shortens.as_ref().map(Shortens::told);
            let quiet = agents.is_empty() && !live.talk.goes_on() && shortens.is_none();
            let rests = quiet && live.owes(&app);
            if !quiet || rests {
                let mut silent: Vec<String> = Vec::new();
                for (_, agent) in live.talk.silent() {
                    if !silent.contains(&agent) {
                        silent.push(agent);
                    }
                }
                now.push(RoomNow {
                    room: room.clone(),
                    turns: live.talk.turns() as u64,
                    rests,
                    agents,
                    silent,
                    compacts: shortens,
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

    /// A turn came to a ceiling: nobody else in its room goes on without the user. What they have set a time for
    /// still comes, with a ceiling of its own.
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

pub(super) fn name(line: &str) -> &str {
    let name = line.split_whitespace().next().unwrap_or_default();
    name.trim_start_matches(['/', '-'])
}

pub(super) fn line(from: Option<&str>, to: Vec<String>, kind: LineKind, text: String) -> BoardLine {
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
        routine: false,
        on: None,
    }
}
