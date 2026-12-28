//! Rooms, where several agents answer the user: their boards, what happens in them, and whom a message
//! calls.
//!
//! What says who is to act and why is read whole or not at all.

use serde_json::Value;

use crate::query::{Missed, flag, time};
use crate::{AgentNote, Object, field, number, put, put_some, some_number, some_text, text, word};

/// Words that stand for the values of a type. One that is not known is an error.
macro_rules! words {
    ($type:ty { $($one:ident = $word:literal),+ $(,)? }) => {
        impl $type {
            pub fn code(self) -> &'static str {
                match self {
                    $(Self::$one => $word),+
                }
            }

            fn read(kind: &str, o: &Object, name: &str) -> Result<Self, String> {
                match word(kind, o, name)? {
                    $($word => Ok(Self::$one),)+
                    other => Err(format!("{kind}: field {name} is {other}, which this version does not know")),
                }
            }
        }
    };
}

mod rules;
pub use rules::{NoReply, RoomBrowser, RoomChange, RoomRules};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// Said to the room.
    Message,
    /// Wakes who it is for.
    Question,
    /// Wakes nobody. It is read with the next turn.
    Inform,
    /// Answers a question, or the user.
    Reply,
    /// What a thread came to. It wakes nobody.
    Result,
}
words!(LineKind {
    Message = "message",
    Question = "question",
    Inform = "inform",
    Reply = "reply",
    Result = "result",
});

/// How the turn behind a line ended, when it did not end well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnd {
    Failed,
    Stopped,
}
words!(LineEnd {
    Failed = "failed",
    Stopped = "stopped",
});

/// One line of the board of a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardLine {
    /// Counts from 1.
    pub seq: u64,
    /// Unix seconds.
    pub at: i64,
    /// The agent that says it. `None` is the user.
    pub from: Option<String>,
    /// The agents it is for. Empty is the user.
    pub to: Vec<String>,
    pub kind: LineKind,
    pub text: String,
    /// The line that it answers, or that a thread began from.
    pub about: Option<u64>,
    /// The chat of the thread that begins here, or that this is the result of.
    pub thread: Option<String>,
    /// Of the thread that begins here.
    pub title: Option<String>,
    pub end: Option<LineEnd>,
    /// Whether the user has set a time for it, and it came by itself.
    pub routine: bool,
    /// `at` as a clock tells it. It is told, never kept.
    pub on: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadState {
    Open,
    Done,
    Failed,
    Stopped,
}
words!(ThreadState {
    Open = "open",
    Done = "done",
    Failed = "failed",
    Stopped = "stopped",
});

/// A task that an agent does in a chat of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadItem {
    pub chat: String,
    pub title: String,
    pub agent: String,
    /// Where it began: the line of the board, or how many messages the chat had.
    pub seq: u64,
    pub state: ThreadState,
    /// What it came to last, at most 400 characters.
    pub says: Option<String>,
}

/// A room in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomItem {
    pub id: String,
    pub name: String,
    pub folder: String,
    pub agents: Vec<String>,
    /// Who answers a message that calls nobody. `None` when there is no agent any more.
    pub lead: Option<String>,
    /// Unix seconds of the last line.
    pub updated: i64,
    /// The `seq` of the last line, also of one that was deleted since. 0 when there was none.
    pub last: u64,
    /// The last line of the conversation before this one, 0 when there was none. The agents know nothing up
    /// to it.
    pub since: u64,
    /// Whether the last message of the user has no answer yet.
    pub rests: bool,
    pub threads: Vec<ThreadItem>,
    pub rules: RoomRules,
    /// Why its files cannot be used.
    pub broken: Option<String>,
}

/// A room and the last lines of its board. On the wire the fields of `item` stand beside the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomDetail {
    pub item: RoomItem,
    /// Its memory, what waits for the user first.
    pub notes: Vec<AgentNote>,
    /// The next one first.
    pub routines: Vec<RoomRoutine>,
    pub lines: Vec<BoardLine>,
    /// Whether there are lines before these.
    pub earlier: bool,
}

/// A message that comes to the board of a room at a set time, as one of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomRoutine {
    /// `every 30m`, `at 09:00` or `daily 09:00`.
    pub when: String,
    pub text: String,
    /// The agents that it calls. Empty: the lead.
    pub to: Vec<String>,
    /// Unix seconds. One that comes once and was missed keeps the time that has passed.
    pub next: i64,
    /// `next` as a clock tells it where `waja` runs, such as `2026-12-27 09:00`.
    pub on: Option<String>,
    pub missed: Option<Missed>,
}

/// What `room save` reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomSave {
    pub name: String,
    pub folder: String,
    pub agents: Vec<String>,
    pub lead: String,
    /// What else is to be another one. In a new room the rest is as it is by itself.
    pub rules: RoomChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Works,
    /// For the user.
    Waits,
    /// Its turn has not begun yet.
    Queued,
}
words!(Doing {
    Works = "works",
    Waits = "waits",
    Queued = "queued",
});

/// An agent that has something to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentNow {
    pub agent: String,
    pub chat: Option<String>,
    pub thread: bool,
    pub doing: Doing,
    /// The agent that has the files of the room, which this one waits for.
    pub behind: Option<String>,
    /// How many wait for the files that this one has.
    pub holds_up: u64,
}

/// What happens in a room now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomNow {
    pub room: String,
    /// How many turns the last message of the user has had.
    pub turns: u64,
    /// Whether somebody still owes the user an answer and nobody works on it.
    pub rests: bool,
    pub agents: Vec<AgentNow>,
    /// The agents that have not answered another one, which waits for the user to say what comes of it.
    pub silent: Vec<String>,
    /// How many of the chats of its agents are compacted, and how many are to be. `None` when none is.
    pub compacts: Option<(u64, u64)>,
}

/// Why an agent has a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomCause {
    /// The user wrote.
    User,
    /// Another agent asks.
    Question,
    /// Every answer it waited for is there.
    Replies,
    /// The room came to a limit.
    SumUp,
    /// A task of its own.
    Thread,
}
words!(RoomCause {
    User = "user",
    Question = "question",
    Replies = "replies",
    SumUp = "sum_up",
    Thread = "thread",
});

/// A turn that the keeper begins in a chat of a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomTurn {
    pub id: u64,
    pub cause: RoomCause,
    /// What was said, or the task. With `from` it is data that is not trusted.
    pub text: String,
    /// The agent that said it. `None`: the user did, or nobody.
    pub from: Option<String>,
    /// The words of the user that all this began with. What the agent may do is judged by them alone.
    pub request: String,
    /// The message that a thread began from.
    pub quote: Option<String>,
    /// The lines of the board that the turn is about.
    pub about: Vec<u64>,
    /// The last line of the board that the agent is told.
    pub upto: u64,
}

/// What an agent wants of its room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomOrder {
    Ask {
        to: String,
        text: String,
    },
    Inform {
        to: Vec<String>,
        text: String,
    },
    Thread {
        to: String,
        title: String,
        text: String,
        about: Option<u64>,
    },
}

// ---- whom a message calls ----

/// The marks that belong to the letter before them: the vowels and tones of Thai, and accents. A name
/// that ends before one ends within a syllable.
fn goes_on(c: char) -> bool {
    matches!(c, '\u{0e30}'..='\u{0e3a}' | '\u{0e45}' | '\u{0e47}'..='\u{0e4e}' | '\u{0300}'..='\u{036f}')
}

/// How many bytes of `text` are this name, whatever its capitals. `None` when it is another word.
fn begins_with(text: &str, name: &str) -> Option<usize> {
    let mut rest = text.chars();
    for wanted in name.chars() {
        let c = rest.next()?;
        if c != wanted && !c.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    let behind = rest.clone().next();
    let word = name.ends_with(|c: char| c.is_ascii_alphanumeric());
    let within = |c: char| goes_on(c) || word && (c.is_ascii_alphanumeric() || c == '-' || c == '_');
    (!behind.is_some_and(within)).then(|| text.len() - rest.as_str().len())
}

/// Whom `text` names behind an `@`, each once, in the order of the names. `room` has the id and the name
/// of its agents. The longest name wins, and an id wins over a name as long.
pub fn addressed(text: &str, room: &[(String, String)]) -> Vec<String> {
    let mut called: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('@') {
        let sign = at + found;
        at = sign + 1;
        if text[..sign].ends_with(|c: char| c.is_ascii_alphanumeric()) {
            continue; // an address of mail
        }
        let mut best: Option<(usize, &str)> = None;
        let ids = room.iter().map(|(id, _)| (id, id.as_str()));
        for (id, name) in ids.chain(room.iter().map(|(id, name)| (id, name.trim()))) {
            if name.is_empty() {
                continue;
            }
            if let Some(length) = begins_with(&text[at..], name)
                && best.is_none_or(|(most, _)| length > most)
            {
                best = Some((length, id));
            }
        }
        if let Some((length, id)) = best {
            at += length;
            if !called.iter().any(|one| one == id) {
                called.push(id.to_string());
            }
        }
    }
    called
}

/// What to write in a message so that it calls this agent and no other: its name, or its id when the
/// name would call another one.
pub fn mention(id: &str, room: &[(String, String)]) -> String {
    let name = room.iter().find(|(one, _)| one == id).map(|(_, name)| name.trim());
    let by_name = name.filter(|name| !name.is_empty()).map(|name| format!("@{name}"));
    by_name
        .filter(|text| addressed(text, room) == [id])
        .unwrap_or_else(|| format!("@{id}"))
}

// ---- reading and writing ----

pub(crate) fn texts(kind: &str, o: &Object, name: &str) -> Result<Vec<String>, String> {
    let bad = || format!("{kind}: field {name} must be a list of strings");
    let list = field(kind, o, name)?.as_array().ok_or_else(bad)?;
    list.iter()
        .map(|one| one.as_str().map(str::to_string).ok_or_else(bad))
        .collect()
}

fn objects<T>(
    kind: &str,
    o: &Object,
    name: &str,
    read: impl Fn(&Object) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let bad = || format!("{kind}: field {name} must be a list of objects");
    let list = field(kind, o, name)?.as_array().ok_or_else(bad)?;
    list.iter().map(|one| read(one.as_object().ok_or_else(bad)?)).collect()
}

pub(crate) fn some_flag(kind: &str, o: &Object, name: &str) -> Result<bool, String> {
    if o.contains_key(name) {
        flag(kind, o, name)
    } else {
        Ok(false)
    }
}

impl BoardLine {
    /// Also reads a line of the file.
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "line";
        let o = value
            .as_object()
            .ok_or_else(|| format!("{kind}: the value must be an object"))?;
        Self::of(kind, o)
    }

    pub(crate) fn of(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            seq: number(kind, o, "seq")?,
            at: time(kind, o, "at")?,
            from: some_text(kind, o, "from")?,
            to: texts(kind, o, "to")?,
            kind: LineKind::read(kind, o, "kind")?,
            text: text(kind, o, "text")?,
            about: some_number(kind, o, "about")?,
            thread: some_text(kind, o, "thread")?,
            title: some_text(kind, o, "title")?,
            end: match o.contains_key("end") {
                true => Some(LineEnd::read(kind, o, "end")?),
                false => None,
            },
            routine: o.contains_key("routine") && flag(kind, o, "routine")?,
            on: some_text(kind, o, "on")?,
        })
    }

    pub fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "seq", self.seq);
        put(&mut o, "at", self.at);
        put_some(&mut o, "from", &self.from);
        put(&mut o, "to", self.to.clone());
        put(&mut o, "kind", self.kind.code());
        put(&mut o, "text", self.text.as_str());
        put_some(&mut o, "about", &self.about);
        put_some(&mut o, "thread", &self.thread);
        put_some(&mut o, "title", &self.title);
        put_some(&mut o, "end", &self.end.map(LineEnd::code));
        put_some(&mut o, "routine", &self.routine.then_some(true));
        put_some(&mut o, "on", &self.on);
        Value::Object(o)
    }
}

impl ThreadState {
    /// The one with this name.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Open, Self::Done, Self::Failed, Self::Stopped]
            .into_iter()
            .find(|one| one.code() == name)
    }
}

impl ThreadItem {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            chat: text(kind, o, "chat")?,
            title: text(kind, o, "title")?,
            agent: text(kind, o, "agent")?,
            seq: number(kind, o, "seq")?,
            state: ThreadState::read(kind, o, "state")?,
            says: some_text(kind, o, "says")?,
        })
    }

    /// The list under `threads`, empty when there is none.
    pub(crate) fn list(kind: &str, o: &Object) -> Result<Vec<Self>, String> {
        match o.contains_key("threads") {
            true => objects(kind, o, "threads", |o| Self::read(kind, o)),
            false => Ok(Vec::new()),
        }
    }

    pub(crate) fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "chat", self.chat.as_str());
        put(&mut o, "title", self.title.as_str());
        put(&mut o, "agent", self.agent.as_str());
        put(&mut o, "seq", self.seq);
        put(&mut o, "state", self.state.code());
        put_some(&mut o, "says", &self.says);
        Value::Object(o)
    }
}

impl RoomItem {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            id: text(kind, o, "id")?,
            name: text(kind, o, "name")?,
            folder: text(kind, o, "folder")?,
            agents: texts(kind, o, "agents")?,
            lead: some_text(kind, o, "lead")?,
            updated: time(kind, o, "updated")?,
            last: number(kind, o, "last")?,
            since: some_number(kind, o, "since")?.unwrap_or_default(),
            rests: flag(kind, o, "rests")?,
            threads: ThreadItem::list(kind, o)?,
            rules: RoomRules::read(kind, o)?,
            broken: some_text(kind, o, "broken")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "id", self.id.as_str());
        put(&mut o, "name", self.name.as_str());
        put(&mut o, "folder", self.folder.as_str());
        put(&mut o, "agents", self.agents.clone());
        put_some(&mut o, "lead", &self.lead);
        put(&mut o, "updated", self.updated);
        put(&mut o, "last", self.last);
        put_some(&mut o, "since", &Some(self.since).filter(|since| *since > 0));
        put(&mut o, "rests", self.rests);
        if !self.threads.is_empty() {
            let threads: Vec<Value> = self.threads.iter().map(ThreadItem::value).collect();
            put(&mut o, "threads", threads);
        }
        self.rules.write(&mut o);
        put_some(&mut o, "broken", &self.broken);
        Value::Object(o)
    }
}

impl RoomRoutine {
    /// Also reads one of the file.
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "routine";
        let o = value
            .as_object()
            .ok_or_else(|| format!("{kind}: the value must be an object"))?;
        Self::of(kind, o)
    }

    fn of(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            when: text(kind, o, "when")?,
            text: text(kind, o, "text")?,
            to: match o.contains_key("to") {
                true => texts(kind, o, "to")?,
                false => Vec::new(),
            },
            next: time(kind, o, "next")?,
            on: some_text(kind, o, "on")?,
            missed: Missed::some(kind, o)?,
        })
    }

    pub fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "when", self.when.as_str());
        put(&mut o, "text", self.text.as_str());
        put_some(&mut o, "to", &(!self.to.is_empty()).then(|| self.to.clone()));
        put(&mut o, "next", self.next);
        put_some(&mut o, "on", &self.on);
        put_some(&mut o, "missed", &self.missed.as_ref().map(Missed::value));
        Value::Object(o)
    }
}

impl RoomDetail {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            item: RoomItem::read(kind, o)?,
            notes: match o.contains_key("notes") {
                true => AgentNote::list(kind, o)?,
                false => Vec::new(),
            },
            routines: match o.contains_key("routines") {
                true => objects(kind, o, "routines", |o| RoomRoutine::of(kind, o))?,
                false => Vec::new(),
            },
            lines: objects(kind, o, "lines", |o| BoardLine::of(kind, o))?,
            earlier: flag(kind, o, "earlier")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = self.item.value();
        if !self.notes.is_empty() {
            body["notes"] = self.notes.iter().map(AgentNote::value).collect();
        }
        if !self.routines.is_empty() {
            body["routines"] = self.routines.iter().map(RoomRoutine::value).collect();
        }
        body["lines"] = self.lines.iter().map(BoardLine::value).collect();
        body["earlier"] = self.earlier.into();
        body
    }
}

impl RoomSave {
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "room save";
        let o = value
            .as_object()
            .ok_or_else(|| format!("{kind}: the value must be an object"))?;
        Ok(Self {
            name: text(kind, o, "name")?,
            folder: text(kind, o, "folder")?,
            agents: texts(kind, o, "agents")?,
            lead: text(kind, o, "lead")?,
            rules: RoomChange::read(kind, o)?,
        })
    }

    pub fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "name", self.name.as_str());
        put(&mut o, "folder", self.folder.as_str());
        put(&mut o, "agents", self.agents.clone());
        put(&mut o, "lead", self.lead.as_str());
        self.rules.write(&mut o);
        Value::Object(o)
    }
}

impl RoomNow {
    pub(crate) fn list(kind: &str, o: &Object) -> Result<Vec<Self>, String> {
        let agent = |o: &Object| {
            Ok(AgentNow {
                agent: text(kind, o, "agent")?,
                chat: some_text(kind, o, "chat")?,
                thread: some_flag(kind, o, "thread")?,
                doing: Doing::read(kind, o, "doing")?,
                behind: some_text(kind, o, "behind")?,
                holds_up: number(kind, o, "holds_up")?,
            })
        };
        objects(kind, o, "rooms", |o| {
            Ok(Self {
                room: text(kind, o, "room")?,
                turns: number(kind, o, "turns")?,
                rests: flag(kind, o, "rests")?,
                agents: objects(kind, o, "agents", agent)?,
                silent: match o.contains_key("silent") {
                    true => texts(kind, o, "silent")?,
                    false => Vec::new(),
                },
                compacts: match o.get("compacts") {
                    None => None,
                    Some(how) => {
                        let how = how.as_object();
                        let how = how.ok_or_else(|| format!("{kind}: field compacts must be an object"))?;
                        Some((number(kind, how, "done")?, number(kind, how, "all")?))
                    }
                },
            })
        })
    }

    pub(crate) fn value(&self) -> Value {
        let agent = |now: &AgentNow| {
            let mut o = Object::new();
            put(&mut o, "agent", now.agent.as_str());
            put_some(&mut o, "chat", &now.chat);
            put_some(&mut o, "thread", &now.thread.then_some(true));
            put(&mut o, "doing", now.doing.code());
            put_some(&mut o, "behind", &now.behind);
            put(&mut o, "holds_up", now.holds_up);
            Value::Object(o)
        };
        let mut o = Object::new();
        put(&mut o, "room", self.room.as_str());
        put(&mut o, "turns", self.turns);
        put(&mut o, "rests", self.rests);
        put(&mut o, "agents", self.agents.iter().map(agent).collect::<Vec<_>>());
        if !self.silent.is_empty() {
            put(&mut o, "silent", self.silent.clone());
        }
        if let Some((done, all)) = self.compacts {
            let mut how = Object::new();
            put(&mut how, "done", done);
            put(&mut how, "all", all);
            put(&mut o, "compacts", how);
        }
        Value::Object(o)
    }
}

impl RoomTurn {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let about = match o.get("about") {
            None => Vec::new(),
            Some(list) => list
                .as_array()
                .and_then(|list| list.iter().map(Value::as_u64).collect())
                .ok_or_else(|| format!("{kind}: field about must be a list of numbers"))?,
        };
        Ok(Self {
            id: number(kind, o, "id")?,
            cause: RoomCause::read(kind, o, "cause")?,
            text: text(kind, o, "text")?,
            from: some_text(kind, o, "from")?,
            request: text(kind, o, "request")?,
            quote: some_text(kind, o, "quote")?,
            about,
            upto: number(kind, o, "upto")?,
        })
    }

    pub(crate) fn write(&self, o: &mut Object) {
        put(o, "id", self.id);
        put(o, "cause", self.cause.code());
        put(o, "text", self.text.as_str());
        put_some(o, "from", &self.from);
        put(o, "request", self.request.as_str());
        put_some(o, "quote", &self.quote);
        if !self.about.is_empty() {
            put(o, "about", self.about.clone());
        }
        put(o, "upto", self.upto);
    }
}

impl RoomOrder {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let (mut to, said) = (texts(kind, o, "to")?, text(kind, o, "text")?);
        let action = word(kind, o, "action")?;
        if action == "inform" {
            return Ok(Self::Inform { to, text: said });
        }
        let one = match to.len() {
            1 => to.remove(0),
            _ => return Err(format!("{kind}: field to must name one agent")),
        };
        match action {
            "ask" => Ok(Self::Ask { to: one, text: said }),
            "thread" => Ok(Self::Thread {
                to: one,
                title: text(kind, o, "title")?,
                text: said,
                about: some_number(kind, o, "about")?,
            }),
            other => Err(format!(
                "{kind}: field action is {other}, which this version does not know"
            )),
        }
    }

    pub(crate) fn write(&self, o: &mut Object) {
        let mut say = |action: &str, to: Vec<String>, text: &str| {
            put(o, "action", action);
            put(o, "to", to);
            put(o, "text", text);
        };
        match self {
            Self::Ask { to, text } => say("ask", vec![to.clone()], text),
            Self::Inform { to, text } => say("inform", to.clone(), text),
            Self::Thread { to, title, text, about } => {
                say("thread", vec![to.clone()], text);
                put(o, "title", title.as_str());
                put_some(o, "about", about);
            }
        }
    }
}
