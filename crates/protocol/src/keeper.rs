//! The messages between the app and the keeper, which owns the chats and goes on when the app is
//! gone. They have the shape of the messages of waja: one JSON object a line with one key, the kind.
//! The lines of a chat go inside, with the number that the app gave the chat.
//!
//! What says what a chat may do is read whole or not at all. Everywhere else a reader skips the
//! fields and kinds it does not know.

use serde_json::Value;

use crate::query::flag;
use crate::room::{some_flag, texts};
use crate::{
    BoardLine, FromWaja, Object, PermissionMode, Permissions, RoomNow, ToWaja, field, from_object, from_value, kind_of,
    number, parse, put, put_some, some_number, some_text, text, to_object, to_value, wrap,
};

/// What the keeper does while no app is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeeperSettings {
    /// The longest a turn may work, without the time it waits for an answer. `None` is no ceiling.
    pub minutes: Option<u64>,
    /// The most it may use, with its helpers. `None` is no ceiling.
    pub tokens: Option<u64>,
    /// Whether a computer on mains power stays awake while there is work.
    pub awake: bool,
}

impl Default for KeeperSettings {
    fn default() -> Self {
        Self {
            minutes: Some(60),
            tokens: Some(1_000_000),
            awake: true,
        }
    }
}

/// What a chat may do without asking.
#[derive(Clone, Debug, PartialEq)]
pub struct Rights {
    /// Whether it asks before every call.
    pub every: bool,
    pub permissions: Permissions,
}

impl Rights {
    /// The least of these and those of `now`. The rules of the user hold for all chats, so they are the ones
    /// of now.
    pub fn narrowed(&self, now: &Rights) -> Rights {
        let (had, now, every) = (&self.permissions, &now.permissions, self.every || now.every);
        let mut permissions = Permissions {
            mode: had.mode.stricter(now.mode),
            always_ask: had.always_ask || now.always_ask,
            deny_prompts: had.deny_prompts || now.deny_prompts,
            allow_all_commands: had.allow_all_commands && now.allow_all_commands,
            ..now.clone()
        };
        if !permissions.enabled(permissions.mode) {
            permissions.mode = PermissionMode::Manual;
        }
        permissions.allow_all_commands &= permissions.can_allow_all_commands();
        Rights { every, permissions }
    }

    /// Whether they let more happen unasked than the user allows by now, or do not know of something that is
    /// denied or asked for by now.
    pub fn exceeds(&self, now: &Rights) -> bool {
        let (had, wanted) = (&self.permissions, &now.permissions);
        let more = |some: &[String], than: &[String]| some.iter().any(|one| !than.contains(one));
        if more(&wanted.deny, &had.deny)
            || more(&wanted.ask, &had.ask)
            || more(&had.allow, &wanted.allow)
            || more(&had.directories, &wanted.directories)
            || had.rules != wanted.rules
        {
            return true;
        }
        let of = |rights: &Rights| {
            let p = &rights.permissions;
            (
                rights.every || p.always_ask,
                p.mode,
                p.deny_prompts,
                p.unrestricted() && !rights.every,
            )
        };
        of(&self.narrowed(now)) != of(self)
    }
}

/// What stopped a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ceiling {
    Time,
    Tokens,
}

/// A chat that the keeper holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// The keeper's own number of the chat, good for as long as it is held.
    pub key: u64,
    /// The one that the app has given it. `None` when the app has not opened it nor attached to it.
    pub number: Option<u64>,
    pub chat: Option<String>,
    pub agent: Option<String>,
    pub cwd: String,
    pub every: bool,
    pub permissions: Permissions,
    pub working: bool,
    /// How many questions wait for the user.
    pub waiting: u64,
    /// The place of the last turn, `None` before the first one.
    pub at: Option<u64>,
    /// The highest number an app gave to a line of this chat.
    pub last_id: u64,
    /// How many `turn` and `read` came before what an attach gives; `turn_access` counts on from it.
    pub generation: u64,
    pub limit: Option<Ceiling>,
    /// The room that it belongs to, also as a thread.
    pub room: Option<String>,
    pub thread: bool,
    /// The chat that a thread began from, when it did not begin in a room.
    pub parent: Option<String>,
}

/// A chat that the app wants to be started.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenChat {
    /// Chosen by the app; it has a meaning in one connection only.
    pub number: u64,
    pub chat: Option<String>,
    pub agent: Option<String>,
    pub cwd: String,
    pub every: bool,
    pub permissions: Permissions,
}

/// A thread that the user begins, from a line of a room or from a message of a chat of an agent.
#[derive(Clone, Debug, PartialEq)]
pub struct NewThread {
    /// One of `room` and `chat`.
    pub room: Option<String>,
    pub chat: Option<String>,
    /// The line, or how many messages the chat had. 0 for a chat: up to where the quote stands last, or all of
    /// it when it stands nowhere.
    pub seq: u64,
    /// The message of the chat. A line of a room is read from its board.
    pub quote: Option<String>,
    pub agent: String,
    pub title: String,
    /// The task.
    pub text: String,
    pub rights: Rights,
}

/// From the app. Before the proof only `status`, `stop_all`, `hello` and `proof` are taken.
#[derive(Clone, Debug, PartialEq)]
pub enum ToKeeper {
    Status {},
    StopAll {},
    Hello {
        version: String,
        nonce: String,
    },
    Proof {
        mac: String,
    },
    List {},
    Open(OpenChat),
    /// Takes over a chat that is held, when `at` is still the place of its last turn.
    Attach {
        number: u64,
        key: u64,
        at: Option<u64>,
    },
    Chat {
        number: u64,
        line: ToWaja,
    },
    Close {
        number: u64,
    },
    /// Hangs up. The work goes on.
    Detach {},
    /// Closes every chat as when an app quits.
    End {},
    Settings(KeeperSettings),
    /// What a chat may do that the app would open now. No round gets more than that.
    Rights(Rights),
    /// Something about a schedule has changed.
    Schedules {},
    /// The user writes in a room. Of what is said about rooms a keeper whose `welcome` has no `rooms` knows
    /// nothing.
    RoomSay {
        room: String,
        text: String,
        /// Who answers, as the app has shown it.
        to: Vec<String>,
        rights: Rights,
    },
    /// The user begins a thread.
    RoomThread(NewThread),
    /// Those who still owe the user an answer begin again.
    RoomGoOn {
        room: String,
        rights: Rights,
    },
    /// What comes of an agent that has not answered another one, in a room that waits for the user then.
    RoomAnswer {
        room: String,
        agent: String,
        /// Whether it is asked once more. Else who has asked goes on without it.
        again: bool,
    },
    /// Begins a new conversation. The agents know nothing of what was said before, and the board stays. It is
    /// refused while something goes on in the room or its threads, as are the next two.
    RoomNewTalk {
        room: String,
    },
    /// Has each agent keep a summary in the place of its conversation.
    RoomCompact {
        room: String,
        rights: Rights,
    },
    /// Deletes for good what was said, with the chats of the agents and the threads.
    RoomClear {
        room: String,
    },
    /// Stops every turn of a room and of its threads, and forgets who was to be next.
    RoomStop {
        room: String,
    },
    /// The same, and ends the waja of each of its chats.
    RoomClose {
        room: String,
    },
    /// A room was saved or deleted, or an agent is gone.
    RoomsChanged {},
    /// A kind this version does not know; its name.
    Unknown(String),
}

/// From the keeper.
#[derive(Clone, Debug, PartialEq)]
pub enum FromKeeper {
    /// How much there is to do, never what.
    Status {
        version: String,
        working: u64,
        waiting: u64,
    },
    Hello {
        version: String,
        nonce: String,
        mac: String,
    },
    /// The proof does not fit the key.
    Refused {
        version: String,
        working: u64,
        waiting: u64,
    },
    Welcome {
        version: String,
        chats: Vec<Held>,
        /// Whether it runs rooms.
        rooms: bool,
        /// Whether it follows what is set for a room, and knows `room_answer` and the
        /// orders behind it.
        room_settings: bool,
    },
    Chats(Vec<Held>),
    Chat {
        number: u64,
        line: FromWaja,
    },
    /// In what an attach gives: a line that an app sent before.
    Sent {
        number: u64,
        line: ToWaja,
    },
    /// What an attach gives is over.
    Caught {
        number: u64,
        /// How long the last turn has worked by now, or took, in milliseconds.
        worked: Option<u64>,
    },
    /// Nothing was taken over: the last turn begins at `at` now.
    Moved {
        number: u64,
        at: Option<u64>,
    },
    Limit {
        number: u64,
        why: Ceiling,
    },
    Gone {
        number: u64,
        said: Option<String>,
    },
    Stopped {},
    Replaced {},
    Retired {},
    Failed {
        text: String,
    },
    /// What happens in the rooms, all of those in which something does or somebody still owes an answer.
    Rooms(Vec<RoomNow>),
    /// A line that was put on the board of a room. It is on the disk by now.
    RoomLine {
        room: String,
        line: BoardLine,
    },
    /// No chat of the room is open.
    RoomClosed {
        room: String,
    },
    /// What was said in a room is over or deleted, or could not be. The room has to be read again: no line
    /// that was told before counts any more.
    RoomChanged {
        room: String,
    },
    /// What was asked of a room is not done, or a room was stopped, and why.
    RoomRefused {
        room: Option<String>,
        text: String,
    },
    /// The chat of a thread that the user began.
    ThreadBegan {
        room: Option<String>,
        chat: Option<String>,
        thread: String,
    },
    /// A kind this version does not know; its name.
    Unknown(String),
}

const TO_KINDS: &[&str] = &[
    "status",
    "stop_all",
    "hello",
    "proof",
    "list",
    "open",
    "attach",
    "chat",
    "close",
    "detach",
    "end",
    "settings",
    "rights",
    "schedules",
    "room_say",
    "room_thread",
    "room_go_on",
    "room_answer",
    "room_new_talk",
    "room_compact",
    "room_clear",
    "room_stop",
    "room_close",
    "rooms_changed",
];
const FROM_KINDS: &[&str] = &[
    "status",
    "hello",
    "refused",
    "welcome",
    "chats",
    "chat",
    "sent",
    "caught",
    "moved",
    "limit",
    "gone",
    "stopped",
    "replaced",
    "retired",
    "failed",
    "rooms",
    "room_line",
    "room_closed",
    "room_changed",
    "room_refused",
    "thread_began",
];

// ---- reading ----

impl Ceiling {
    pub fn name(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Tokens => "tokens",
        }
    }

    /// The one with this name.
    pub fn of(name: &str) -> Option<Self> {
        [Self::Time, Self::Tokens].into_iter().find(|one| one.name() == name)
    }

    fn read(kind: &str, o: &Object, name: &str) -> Result<Option<Self>, String> {
        let Some(name_of_it) = some_text(kind, o, name)? else {
            return Ok(None);
        };
        let one = Self::of(&name_of_it).ok_or_else(|| format!("{kind}: field {name} must be time or tokens"))?;
        Ok(Some(one))
    }
}

/// [`Permissions::read`] takes the freest mode for what is missing and passes over what it does not
/// know. Between the app and the keeper that would be a chat that may do more than the user chose, so
/// here what was read has to say all that was written.
fn permissions(kind: &str, o: &Object) -> Result<Permissions, String> {
    let written = field(kind, o, "permissions")?;
    let read = Permissions::read(written);
    if read.json() != *written {
        return Err(format!("{kind}: field permissions cannot be read"));
    }
    Ok(read)
}

fn permissions_value(permissions: &Permissions) -> Value {
    // as waja would read them, so that what contradicts itself is written in one way
    Permissions::read(&permissions.json()).json()
}

fn held(kind: &str, value: &Value) -> Result<Held, String> {
    let o = value
        .as_object()
        .ok_or_else(|| format!("{kind}: a chat must be an object"))?;
    Ok(Held {
        key: number(kind, o, "key")?,
        number: some_number(kind, o, "number")?,
        chat: some_text(kind, o, "chat")?,
        agent: some_text(kind, o, "agent")?,
        cwd: text(kind, o, "cwd")?,
        every: flag(kind, o, "every")?,
        permissions: permissions(kind, o)?,
        working: flag(kind, o, "working")?,
        waiting: number(kind, o, "waiting")?,
        at: some_number(kind, o, "at")?,
        last_id: number(kind, o, "last_id")?,
        generation: number(kind, o, "generation")?,
        limit: Ceiling::read(kind, o, "limit")?,
        room: some_text(kind, o, "room")?,
        thread: some_flag(kind, o, "thread")?,
        parent: some_text(kind, o, "parent")?,
    })
}

fn rights(kind: &str, o: &Object) -> Result<Rights, String> {
    Ok(Rights {
        every: flag(kind, o, "every")?,
        permissions: permissions(kind, o)?,
    })
}

fn chats(kind: &str, o: &Object) -> Result<Vec<Held>, String> {
    let list = field(kind, o, "chats")?
        .as_array()
        .ok_or_else(|| format!("{kind}: field chats must be an array"))?;
    list.iter().map(|chat| held(kind, chat)).collect()
}

/// The kind of a message and its value, or the name of a kind that is not known.
enum Said<'a> {
    Known(&'a str, &'a Object),
    Unknown(String),
}

fn said<'a>(message: &'a Object, known: &[&str]) -> Result<Said<'a>, String> {
    match kind_of(message, known) {
        Some((kind, body)) => Ok(Said::Known(kind, body?)),
        None => match message.keys().next() {
            Some(name) => Ok(Said::Unknown(name.clone())),
            None => Err("a message needs a kind".into()),
        },
    }
}

/// The line of a chat inside a message.
fn inside<'a>(kind: &str, o: &'a Object) -> Result<&'a Object, String> {
    field(kind, o, "line")?
        .as_object()
        .ok_or_else(|| format!("{kind}: field line must be an object"))
}

pub fn decode_to_keeper(line: &str) -> Result<ToKeeper, String> {
    let message = parse(line)?;
    let (kind, o) = match said(&message, TO_KINDS)? {
        Said::Known(kind, o) => (kind, o),
        Said::Unknown(name) => return Ok(ToKeeper::Unknown(name)),
    };
    Ok(match kind {
        "status" => ToKeeper::Status {},
        "stop_all" => ToKeeper::StopAll {},
        "hello" => ToKeeper::Hello {
            version: text(kind, o, "version")?,
            nonce: text(kind, o, "nonce")?,
        },
        "proof" => ToKeeper::Proof {
            mac: text(kind, o, "mac")?,
        },
        "list" => ToKeeper::List {},
        "open" => ToKeeper::Open(OpenChat {
            number: number(kind, o, "number")?,
            chat: some_text(kind, o, "chat")?,
            agent: some_text(kind, o, "agent")?,
            cwd: text(kind, o, "cwd")?,
            every: flag(kind, o, "every")?,
            permissions: permissions(kind, o)?,
        }),
        "attach" => ToKeeper::Attach {
            number: number(kind, o, "number")?,
            key: number(kind, o, "key")?,
            at: some_number(kind, o, "at")?,
        },
        "chat" => ToKeeper::Chat {
            number: number(kind, o, "number")?,
            line: to_object(inside(kind, o)?)?,
        },
        "close" => ToKeeper::Close {
            number: number(kind, o, "number")?,
        },
        "detach" => ToKeeper::Detach {},
        "end" => ToKeeper::End {},
        "settings" => ToKeeper::Settings(KeeperSettings {
            minutes: some_number(kind, o, "minutes")?,
            tokens: some_number(kind, o, "tokens")?,
            awake: flag(kind, o, "awake")?,
        }),
        "rights" => ToKeeper::Rights(rights(kind, o)?),
        "schedules" => ToKeeper::Schedules {},
        "room_say" => ToKeeper::RoomSay {
            room: text(kind, o, "room")?,
            text: text(kind, o, "text")?,
            to: texts(kind, o, "to")?,
            rights: rights(kind, o)?,
        },
        "room_thread" => ToKeeper::RoomThread(NewThread {
            room: some_text(kind, o, "room")?,
            chat: some_text(kind, o, "chat")?,
            seq: number(kind, o, "seq")?,
            quote: some_text(kind, o, "quote")?,
            agent: text(kind, o, "agent")?,
            title: text(kind, o, "title")?,
            text: text(kind, o, "text")?,
            rights: rights(kind, o)?,
        }),
        "room_go_on" => ToKeeper::RoomGoOn {
            room: text(kind, o, "room")?,
            rights: rights(kind, o)?,
        },
        "room_answer" => ToKeeper::RoomAnswer {
            room: text(kind, o, "room")?,
            agent: text(kind, o, "agent")?,
            again: flag(kind, o, "again")?,
        },
        "room_new_talk" => ToKeeper::RoomNewTalk {
            room: text(kind, o, "room")?,
        },
        "room_compact" => ToKeeper::RoomCompact {
            room: text(kind, o, "room")?,
            rights: rights(kind, o)?,
        },
        "room_clear" => ToKeeper::RoomClear {
            room: text(kind, o, "room")?,
        },
        "room_stop" => ToKeeper::RoomStop {
            room: text(kind, o, "room")?,
        },
        "room_close" => ToKeeper::RoomClose {
            room: text(kind, o, "room")?,
        },
        "rooms_changed" => ToKeeper::RoomsChanged {},
        _ => unreachable!("kind is one of TO_KINDS"),
    })
}

pub fn decode_from_keeper(line: &str) -> Result<FromKeeper, String> {
    let message = parse(line)?;
    let (kind, o) = match said(&message, FROM_KINDS)? {
        Said::Known(kind, o) => (kind, o),
        Said::Unknown(name) => return Ok(FromKeeper::Unknown(name)),
    };
    Ok(match kind {
        "status" => FromKeeper::Status {
            version: text(kind, o, "version")?,
            working: number(kind, o, "working")?,
            waiting: number(kind, o, "waiting")?,
        },
        "hello" => FromKeeper::Hello {
            version: text(kind, o, "version")?,
            nonce: text(kind, o, "nonce")?,
            mac: text(kind, o, "mac")?,
        },
        "refused" => FromKeeper::Refused {
            version: text(kind, o, "version")?,
            working: number(kind, o, "working")?,
            waiting: number(kind, o, "waiting")?,
        },
        "welcome" => FromKeeper::Welcome {
            version: text(kind, o, "version")?,
            chats: chats(kind, o)?,
            rooms: some_flag(kind, o, "rooms")?,
            room_settings: some_flag(kind, o, "room_settings")?,
        },
        "chats" => FromKeeper::Chats(chats(kind, o)?),
        "chat" => FromKeeper::Chat {
            number: number(kind, o, "number")?,
            line: from_object(inside(kind, o)?)?,
        },
        "sent" => FromKeeper::Sent {
            number: number(kind, o, "number")?,
            line: to_object(inside(kind, o)?)?,
        },
        "caught" => FromKeeper::Caught {
            number: number(kind, o, "number")?,
            worked: some_number(kind, o, "worked")?,
        },
        "moved" => FromKeeper::Moved {
            number: number(kind, o, "number")?,
            at: some_number(kind, o, "at")?,
        },
        "limit" => FromKeeper::Limit {
            number: number(kind, o, "number")?,
            why: Ceiling::read(kind, o, "why")?.ok_or("limit: missing field why")?,
        },
        "gone" => FromKeeper::Gone {
            number: number(kind, o, "number")?,
            said: some_text(kind, o, "said")?,
        },
        "stopped" => FromKeeper::Stopped {},
        "replaced" => FromKeeper::Replaced {},
        "retired" => FromKeeper::Retired {},
        "failed" => FromKeeper::Failed {
            text: text(kind, o, "text")?,
        },
        "rooms" => FromKeeper::Rooms(RoomNow::list(kind, o)?),
        "room_line" => FromKeeper::RoomLine {
            room: text(kind, o, "room")?,
            line: BoardLine::of(kind, inside(kind, o)?)?,
        },
        "room_closed" => FromKeeper::RoomClosed {
            room: text(kind, o, "room")?,
        },
        "room_changed" => FromKeeper::RoomChanged {
            room: text(kind, o, "room")?,
        },
        "room_refused" => FromKeeper::RoomRefused {
            room: some_text(kind, o, "room")?,
            text: text(kind, o, "text")?,
        },
        "thread_began" => FromKeeper::ThreadBegan {
            room: some_text(kind, o, "room")?,
            chat: some_text(kind, o, "chat")?,
            thread: text(kind, o, "thread")?,
        },
        _ => unreachable!("kind is one of FROM_KINDS"),
    })
}

// ---- writing ----

fn held_value(held: &Held) -> Value {
    let mut o = Object::new();
    put(&mut o, "key", held.key);
    put_some(&mut o, "number", &held.number);
    put_some(&mut o, "chat", &held.chat);
    put_some(&mut o, "agent", &held.agent);
    put(&mut o, "cwd", held.cwd.as_str());
    put(&mut o, "every", held.every);
    put(&mut o, "permissions", permissions_value(&held.permissions));
    put(&mut o, "working", held.working);
    put(&mut o, "waiting", held.waiting);
    put_some(&mut o, "at", &held.at);
    put(&mut o, "last_id", held.last_id);
    put(&mut o, "generation", held.generation);
    put_some(&mut o, "limit", &held.limit.map(Ceiling::name));
    put_some(&mut o, "room", &held.room);
    put_some(&mut o, "thread", &held.thread.then_some(true));
    put_some(&mut o, "parent", &held.parent);
    Value::Object(o)
}

fn put_rights(o: &mut Object, rights: &Rights) {
    put(o, "every", rights.every);
    put(o, "permissions", permissions_value(&rights.permissions));
}

fn put_status(o: &mut Object, version: &str, working: u64, waiting: u64) {
    put(o, "version", version);
    put(o, "working", working);
    put(o, "waiting", waiting);
}

/// One line, no line feed.
pub fn encode_to_keeper(message: &ToKeeper) -> String {
    let mut o = Object::new();
    let kind = match message {
        ToKeeper::Status {} => "status",
        ToKeeper::StopAll {} => "stop_all",
        ToKeeper::Hello { version, nonce } => {
            put(&mut o, "version", version.as_str());
            put(&mut o, "nonce", nonce.as_str());
            "hello"
        }
        ToKeeper::Proof { mac } => {
            put(&mut o, "mac", mac.as_str());
            "proof"
        }
        ToKeeper::List {} => "list",
        ToKeeper::Open(chat) => {
            put(&mut o, "number", chat.number);
            put_some(&mut o, "chat", &chat.chat);
            put_some(&mut o, "agent", &chat.agent);
            put(&mut o, "cwd", chat.cwd.as_str());
            put(&mut o, "every", chat.every);
            put(&mut o, "permissions", permissions_value(&chat.permissions));
            "open"
        }
        ToKeeper::Attach { number, key, at } => {
            put(&mut o, "number", *number);
            put(&mut o, "key", *key);
            put_some(&mut o, "at", at);
            "attach"
        }
        ToKeeper::Chat { number, line } => {
            put(&mut o, "number", *number);
            put(&mut o, "line", to_value(line));
            "chat"
        }
        ToKeeper::Close { number } => {
            put(&mut o, "number", *number);
            "close"
        }
        ToKeeper::Detach {} => "detach",
        ToKeeper::End {} => "end",
        ToKeeper::Settings(settings) => {
            put_some(&mut o, "minutes", &settings.minutes);
            put_some(&mut o, "tokens", &settings.tokens);
            put(&mut o, "awake", settings.awake);
            "settings"
        }
        ToKeeper::Rights(rights) => {
            put_rights(&mut o, rights);
            "rights"
        }
        ToKeeper::Schedules {} => "schedules",
        ToKeeper::RoomSay { room, text, to, rights } => {
            put(&mut o, "room", room.as_str());
            put(&mut o, "text", text.as_str());
            put(&mut o, "to", to.clone());
            put_rights(&mut o, rights);
            "room_say"
        }
        ToKeeper::RoomThread(thread) => {
            put_some(&mut o, "room", &thread.room);
            put_some(&mut o, "chat", &thread.chat);
            put(&mut o, "seq", thread.seq);
            put_some(&mut o, "quote", &thread.quote);
            put(&mut o, "agent", thread.agent.as_str());
            put(&mut o, "title", thread.title.as_str());
            put(&mut o, "text", thread.text.as_str());
            put_rights(&mut o, &thread.rights);
            "room_thread"
        }
        ToKeeper::RoomGoOn { room, rights } => {
            put(&mut o, "room", room.as_str());
            put_rights(&mut o, rights);
            "room_go_on"
        }
        ToKeeper::RoomAnswer { room, agent, again } => {
            put(&mut o, "room", room.as_str());
            put(&mut o, "agent", agent.as_str());
            put(&mut o, "again", *again);
            "room_answer"
        }
        ToKeeper::RoomNewTalk { room } => {
            put(&mut o, "room", room.as_str());
            "room_new_talk"
        }
        ToKeeper::RoomCompact { room, rights } => {
            put(&mut o, "room", room.as_str());
            put_rights(&mut o, rights);
            "room_compact"
        }
        ToKeeper::RoomClear { room } => {
            put(&mut o, "room", room.as_str());
            "room_clear"
        }
        ToKeeper::RoomStop { room } => {
            put(&mut o, "room", room.as_str());
            "room_stop"
        }
        ToKeeper::RoomClose { room } => {
            put(&mut o, "room", room.as_str());
            "room_close"
        }
        ToKeeper::RoomsChanged {} => "rooms_changed",
        ToKeeper::Unknown(name) => name.as_str(),
    };
    wrap(kind, o).to_string()
}

/// One line, no line feed.
pub fn encode_from_keeper(message: &FromKeeper) -> String {
    let mut o = Object::new();
    let kind = match message {
        FromKeeper::Status {
            version,
            working,
            waiting,
        } => {
            put_status(&mut o, version, *working, *waiting);
            "status"
        }
        FromKeeper::Hello { version, nonce, mac } => {
            put(&mut o, "version", version.as_str());
            put(&mut o, "nonce", nonce.as_str());
            put(&mut o, "mac", mac.as_str());
            "hello"
        }
        FromKeeper::Refused {
            version,
            working,
            waiting,
        } => {
            put_status(&mut o, version, *working, *waiting);
            "refused"
        }
        FromKeeper::Welcome {
            version,
            chats,
            rooms,
            room_settings,
        } => {
            put(&mut o, "version", version.as_str());
            put(&mut o, "chats", chats.iter().map(held_value).collect::<Vec<_>>());
            put_some(&mut o, "rooms", &rooms.then_some(true));
            put_some(&mut o, "room_settings", &room_settings.then_some(true));
            "welcome"
        }
        FromKeeper::Chats(chats) => {
            put(&mut o, "chats", chats.iter().map(held_value).collect::<Vec<_>>());
            "chats"
        }
        FromKeeper::Chat { number, line } => {
            put(&mut o, "number", *number);
            put(&mut o, "line", from_value(line));
            "chat"
        }
        FromKeeper::Sent { number, line } => {
            put(&mut o, "number", *number);
            put(&mut o, "line", to_value(line));
            "sent"
        }
        FromKeeper::Caught { number, worked } => {
            put(&mut o, "number", *number);
            put_some(&mut o, "worked", worked);
            "caught"
        }
        FromKeeper::Moved { number, at } => {
            put(&mut o, "number", *number);
            put_some(&mut o, "at", at);
            "moved"
        }
        FromKeeper::Limit { number, why } => {
            put(&mut o, "number", *number);
            put(&mut o, "why", why.name());
            "limit"
        }
        FromKeeper::Gone { number, said } => {
            put(&mut o, "number", *number);
            put_some(&mut o, "said", said);
            "gone"
        }
        FromKeeper::Stopped {} => "stopped",
        FromKeeper::Replaced {} => "replaced",
        FromKeeper::Retired {} => "retired",
        FromKeeper::Failed { text } => {
            put(&mut o, "text", text.as_str());
            "failed"
        }
        FromKeeper::Rooms(rooms) => {
            put(&mut o, "rooms", rooms.iter().map(RoomNow::value).collect::<Vec<_>>());
            "rooms"
        }
        FromKeeper::RoomLine { room, line } => {
            put(&mut o, "room", room.as_str());
            put(&mut o, "line", line.value());
            "room_line"
        }
        FromKeeper::RoomClosed { room } => {
            put(&mut o, "room", room.as_str());
            "room_closed"
        }
        FromKeeper::RoomChanged { room } => {
            put(&mut o, "room", room.as_str());
            "room_changed"
        }
        FromKeeper::RoomRefused { room, text } => {
            put_some(&mut o, "room", room);
            put(&mut o, "text", text.as_str());
            "room_refused"
        }
        FromKeeper::ThreadBegan { room, chat, thread } => {
            put_some(&mut o, "room", room);
            put_some(&mut o, "chat", chat);
            put(&mut o, "thread", thread.as_str());
            "thread_began"
        }
        FromKeeper::Unknown(name) => name.as_str(),
    };
    wrap(kind, o).to_string()
}
