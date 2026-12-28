//! Messages between waja and a front end, one JSON object per line.
//!
//! `protocol/waja.schema.json` is the source of truth for every language.
//! On the wire a message is an object with one key, the kind in snake_case,
//! whose value is an object. A reader skips fields and kinds it does not know.

use serde_json::{Map, Value};

mod agents;
mod apps;
mod permissions;
pub use permissions::{ActionRule, Effect as PermissionEffect, PermissionMode, Permissions};
mod choice;
mod context;
pub mod keeper;
mod library;
mod query;
mod quota;
mod room;
mod rule_file;
mod sample;
mod team;
pub use agents::{
    AgentDetail, AgentItem, AgentNote, AgentSave, AgentSettings, Files, Look, ModelChoice, Runs, SkillItem, Wrong,
    unseen,
};
pub use apps::{AppDetail, AppItem, AppSet, AppState, AppTool, Asks, Level, SignIn, Words};
pub use choice::{Answer, Choice, OptionItem, Reply, Selection};
pub use context::{Held, Piece, PieceText, Share};
pub use library::{Add, Change, Checked, FoundFile, How, Kind, LibraryItem, Sketch, SkillDetail, SkillSave, Source};
pub use quota::{Quota, QuotaState, QuotaWindow};
pub use room::{
    AgentNow, BoardLine, Doing, LineEnd, LineKind, NoReply, RoomBrowser, RoomCause, RoomChange, RoomDetail, RoomItem,
    RoomNow, RoomOrder, RoomRoutine, RoomRules, RoomSave, RoomTurn, ThreadItem, ThreadState, addressed, mention,
};
pub use rule_file::{RuleFile, RuleKind, SkippedRule};
pub use sample::Sample;
pub use team::{Did, Member};

pub use query::*;

pub const VERSION: u32 = 2;

type Object = Map<String, Value>;

/// One message from waja; on the wire an object with one key, the kind in snake_case.
#[derive(Clone, Debug, PartialEq)]
pub enum FromWaja {
    Session {
        id: String,
        protocol: u32,
        features: Vec<String>,
        /// The agent whose chat this is.
        agent: Option<String>,
    },
    Turn {
        why: Why,
        /// How many messages the chat had before it: `query chat <id> until=<at>` gives that past.
        at: Option<u64>,
        /// With [`Why::Schedule`]: the message that was sent. With [`Why::Room`]: what was said to the agent.
        text: Option<String>,
        /// With [`Why::Room`]: the agent that said it. `None`: the user did, or waja.
        from: Option<String>,
    },
    /// A piece of what the model thinks before it answers or calls a tool. It is never part of an
    /// answer. The thought is over when anything else of the turn comes.
    Thinking {
        text: String,
    },
    Delta {
        text: String,
    },
    Assistant {
        text: String,
    },
    Compaction(Compaction),
    Step(Step),
    Agent(Agent),
    Browser {
        id: u64,
        action: String,
        target: u64,
        text: String,
        /// The words of the user that the turn began with, from an agent in a room. What it may open is judged
        /// by them alone.
        request: Option<String>,
    },
    Choice {
        id: u64,
        prompt: Choice,
        /// What is asked with it, in this order.
        more: Vec<Choice>,
    },
    Chosen {
        id: u64,
    },
    Ask(Ask),
    Asked {
        id: u64,
        allow: Allow,
    },
    /// A message sent during a turn was taken in. One that was `queued` before a `turn` with
    /// `why: queue` and was not `read` by the end of that turn was dropped and has to be sent again.
    /// After any other turn, unread messages still wait.
    Queued {
        id: u64,
    },
    /// The model got the message that was queued with this `id`.
    Read {
        id: u64,
    },
    Usage(Map<String, Value>),
    Done {},
    Error {
        text: String,
    },
    /// The provider cannot be reached or is overloaded, and why. Waja goes on trying until it answers
    /// or the turn is stopped; what comes next of the turn means that the waiting is over. Every
    /// `thinking` and `delta` that came before it with no `usage` behind it belongs to a reply that
    /// broke off: it is void, with the `assistant` that repeats it, and the reply comes again from its
    /// start.
    Waiting {
        text: String,
    },
    Reply {
        id: u64,
        output: String,
        code: i32,
    },
    /// Something about the chat that the user should know.
    Note {
        text: String,
    },
    /// The answer to [`ToWaja::Due`]: whether the message of a schedule is sent now.
    Due {
        sent: bool,
    },
    /// The agent wants something of its room. The turn waits for [`ToWaja::RoomResult`].
    Room {
        id: u64,
        order: RoomOrder,
    },
    /// A line that cannot be used, and why.
    Bad {
        /// The number of the `message`, `answer` or `command` that was refused, when it had one that
        /// could be read, see [`number_of`].
        id: Option<u64>,
        text: String,
    },
    /// A kind this version does not know; its name.
    Unknown(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compaction {
    Running,
    Completed,
    Unchanged,
    Failed,
    #[default]
    Unknown,
}

impl Compaction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Unchanged => "unchanged",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Build,
    Plan,
    Goal,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inference {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub fast: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compose {
    pub questions: bool,
    pub context_window: Option<u64>,
    pub compact_at: Option<u8>,
    pub inference: Inference,
    pub mode: Mode,
    pub files: Vec<String>,
    /// For a worker: what the user asked for, when its task may be in the words of another agent. What it may
    /// do is judged by it.
    pub request: Option<String>,
}

impl Compose {
    pub const DEFAULT_COMPACT_AT: u8 = 85;

    /// Whether a message with this text is a goal, or goes on with one.
    pub fn is_goal(&self, text: &str) -> bool {
        self.mode == Mode::Goal || (self.mode == Mode::Build && text == "/goal resume")
    }

    /// Whether two messages ask for the same. Each brings files of its own.
    pub fn same(&self, other: &Self) -> bool {
        let bare = |one: &Self| Self {
            files: Vec::new(),
            ..one.clone()
        };
        bare(self) == bare(other)
    }

    /// How many of the messages that wait in a chat the next turn takes: the first, and those right behind
    /// it that ask for the same. A goal has a turn of its own. Of each comes what it asks for, and whether
    /// it is a goal.
    pub fn joined<'a>(mut waiting: impl Iterator<Item = (&'a Self, bool)>) -> usize {
        match waiting.next() {
            None => 0,
            Some((_, true)) => 1,
            Some((first, false)) => 1 + waiting.take_while(|(one, goal)| !goal && one.same(first)).count(),
        }
    }

    pub fn percent(value: &Value) -> Option<u8> {
        value.as_u64().filter(|n| (1..=100).contains(n)).map(|n| n as u8)
    }

    pub const MAX_FILES: usize = 8;

    fn decode(o: &Object) -> Result<Self, String> {
        let mode = match o.get("mode") {
            None => Mode::Build,
            Some(v) if v == "build" => Mode::Build,
            Some(v) if v == "plan" => Mode::Plan,
            Some(v) if v == "goal" => Mode::Goal,
            _ => return Err("message: invalid mode".into()),
        };
        let mut files = Vec::new();
        if let Some(value) = o.get("files") {
            let paths = value.as_array().ok_or("message: expected a file list")?;
            if paths.len() > Self::MAX_FILES {
                return Err("message: too many files".into());
            }
            for path in paths {
                let path = path
                    .as_str()
                    .filter(|p| p.starts_with('/') && !p.contains(char::is_control))
                    .ok_or("message: invalid file path")?;
                files.push(path.to_string());
            }
        }
        let model = o
            .get("model")
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 512 && s.trim() == *s && !s.contains(char::is_control))
                    .map(String::from)
                    .ok_or("message: invalid model")
            })
            .transpose()?;
        let effort = o
            .get("effort")
            .map(|v| {
                v.as_str()
                    .filter(|s| matches!(*s, "low" | "medium" | "high" | "xhigh"))
                    .map(String::from)
                    .ok_or("message: invalid effort")
            })
            .transpose()?;
        let fast = o
            .get("fast")
            .map(|v| v.as_bool().ok_or("message: invalid fast flag"))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            mode,
            files,
            inference: Inference { model, effort, fast },
            compact_at: o
                .get("compact_at")
                .map(|v| Self::percent(v).ok_or("message: invalid compaction percentage"))
                .transpose()?,
            context_window: o
                .get("context_window")
                .map(|v| v.as_u64().filter(|n| *n > 0).ok_or("message: invalid context window"))
                .transpose()?,
            questions: o
                .get("questions")
                .map(|value| value.as_bool().ok_or("message: expected a questions flag"))
                .transpose()?
                .unwrap_or(false),
            request: o
                .get("request")
                .map(|value| value.as_str().map(String::from).ok_or("message: expected a request"))
                .transpose()?,
        })
    }
}

/// One message to waja.
#[derive(Clone, Debug, PartialEq)]
pub enum ToWaja {
    Message {
        id: u64,
        text: String,
        hints: Vec<Hint>,
        compose: Compose,
    },
    BrowserResult {
        id: u64,
        ok: bool,
        text: String,
    },
    Choose {
        id: u64,
        reply: Selection,
        /// The answers to what was asked with it, in the same order.
        more: Vec<Selection>,
    },
    Answer {
        id: u64,
        allow: Allow,
    },
    /// Changes access for one running Auto request. Requires the turn_access feature.
    TurnAccess {
        id: u64,
        generation: u64,
        enabled: bool,
    },
    Continue {},
    Compact {
        inference: Inference,
        context_window: Option<u64>,
    },
    Command {
        id: u64,
        line: String,
    },
    /// The time of the chat's schedule has come and there is room for it.
    Due {},
    /// A turn of an agent in a room, or in a thread. Only the keeper sends it.
    Room(RoomTurn),
    /// The answer to [`FromWaja::Room`].
    RoomResult {
        id: u64,
        ok: bool,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: u64,
    /// Nothing follows a step that is [`StepState::Open`].
    pub state: StepState,
    pub tool: Option<String>,
    pub text: Option<String>,
    pub took: Option<f64>,
    pub output: Option<String>,
    /// When it begins: the step of the script that called this tool.
    pub parent: Option<u64>,
    /// When it begins: it calls the same tool in the same way as the call of the script before it.
    pub again: bool,
    /// When it has ended: what it did to files, as a patch.
    pub diff: Option<String>,
    /// When it has ended and changed files, also where the patch is not told: which turn changed them, for
    /// the command `revert turn <turn>`.
    pub turn: Option<String>,
    /// When it begins: what the call is for, in the words of the model. The command itself is the text.
    pub about: Option<String>,
    /// When a call of `todo` begins: the plan as it is from then on.
    pub plan: Option<Box<Plan>>,
}

/// What the model means to do, step by step. Without items there is no plan any more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The whole task in a sentence. When it is missing, the one of the plan before it stays.
    pub title: Option<String>,
    pub items: Vec<PlanItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanItem {
    pub text: String,
    pub status: PlanStatus,
}

/// How far a step of a plan is. A word this version does not know is `Pending`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanStatus {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

impl PlanStatus {
    pub fn parse(word: &str) -> Self {
        match word {
            "in_progress" => Self::InProgress,
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            _ => Self::Pending,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }
}

impl Plan {
    fn read(kind: &str, value: &Value) -> Result<Self, String> {
        let bad = || format!("{kind}: field plan must be an object with items");
        let plan = value.as_object().ok_or_else(bad)?;
        let items = plan.get("items").and_then(Value::as_array).ok_or_else(bad)?;
        let item = |item: &Value| {
            let item = item.as_object().ok_or_else(bad)?;
            Ok(PlanItem {
                text: text(kind, item, "text")?,
                status: PlanStatus::parse(word(kind, item, "status")?),
            })
        };
        Ok(Self {
            title: some_text(kind, plan, "title")?,
            items: items.iter().map(item).collect::<Result<_, String>>()?,
        })
    }

    fn value(&self) -> Value {
        let mut plan = Object::new();
        put_some(&mut plan, "title", &self.title);
        let item = |item: &PlanItem| {
            let mut told = Object::new();
            put(&mut told, "text", item.text.as_str());
            put(&mut told, "status", item.status.code());
            Value::Object(told)
        };
        put(&mut plan, "items", self.items.iter().map(item).collect::<Vec<_>>());
        Value::Object(plan)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub id: u64,
    pub parent: Option<u64>,
    pub depth: u64,
    pub limit: u64,
    pub phase: String,
    pub role: Option<String>,
    /// The lasting agent that the worker is.
    pub agent: Option<String>,
    pub task: Option<String>,
    pub tool: Option<String>,
    pub worktree: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: u64,
    pub step: Option<u64>,
    pub tool: String,
    pub args: Map<String, Value>,
    /// The folder in which the call would run now: for the terminal the one that what is in front in
    /// its session is in, the shell or a program, or that a new session starts in. Empty when it is
    /// not known.
    pub cwd: String,
    pub reason: Reason,
    pub member: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub said: String,
    pub means: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Message,
    Queue,
    Background,
    Continue,
    Compact,
    /// A message that the chat sends by itself.
    Schedule,
    /// The keeper gives it, see [`ToWaja::Room`].
    Room,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Running,
    Ok,
    Failed,
    Stopped,
    Partial,
    Skipped,
    Blocked,
    Open,
    Unknown,
}

impl StepState {
    pub fn parse(word: &str) -> Self {
        match word {
            "running" => Self::Running,
            "ok" => Self::Ok,
            "failed" => Self::Failed,
            "stopped" => Self::Stopped,
            "partial" => Self::Partial,
            "skipped" => Self::Skipped,
            "blocked" => Self::Blocked,
            "open" => Self::Open,
            _ => Self::Unknown,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Partial => "partial",
            Self::Skipped => "skipped",
            Self::Blocked => "blocked",
            Self::Open => "open",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Change,
    Secret,
    Critical,
    External,
    Review,
    ProjectScript,
    Input,
    Every,
    /// The user has set that this tool of an app is asked for each time.
    App,
    Unknown,
}

/// The answer to an `ask`. A value this version does not know is `No`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allow {
    Once,
    Turn,
    No,
}

const FROM_KINDS: &[&str] = &[
    "session",
    "turn",
    "thinking",
    "delta",
    "assistant",
    "step",
    "agent",
    "browser",
    "choice",
    "chosen",
    "ask",
    "asked",
    "queued",
    "read",
    "usage",
    "done",
    "error",
    "compaction",
    "waiting",
    "reply",
    "bad",
    "note",
    "due",
    "room",
];
const TO_KINDS: &[&str] = &[
    "message",
    "browser_result",
    "choose",
    "answer",
    "turn_access",
    "continue",
    "compact",
    "command",
    "due",
    "room",
    "room_result",
];

// ---- reading ----

fn parse(line: &str) -> Result<Object, String> {
    match serde_json::from_str::<Value>(line) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err("a message must be a JSON object".into()),
        Err(e) => Err(format!("not JSON: {e}")),
    }
}

/// The first key that is a known kind, and its value as an object.
fn kind_of<'a>(message: &'a Object, known: &[&str]) -> Option<(&'a str, Result<&'a Object, String>)> {
    let (kind, value) = message.iter().find(|(k, _)| known.contains(&k.as_str()))?;
    let body = value
        .as_object()
        .ok_or_else(|| format!("{kind}: the value must be an object"));
    Some((kind, body))
}

fn field<'a>(kind: &str, o: &'a Object, name: &str) -> Result<&'a Value, String> {
    o.get(name).ok_or_else(|| format!("{kind}: missing field {name}"))
}

fn text(kind: &str, o: &Object, name: &str) -> Result<String, String> {
    match field(kind, o, name)? {
        Value::String(s) => Ok(s.clone()),
        _ => Err(format!("{kind}: field {name} must be a string")),
    }
}

fn number(kind: &str, o: &Object, name: &str) -> Result<u64, String> {
    field(kind, o, name)?
        .as_u64()
        .ok_or_else(|| format!("{kind}: field {name} must be a non-negative integer"))
}

fn object(kind: &str, o: &Object, name: &str) -> Result<Object, String> {
    match field(kind, o, name)? {
        Value::Object(m) => Ok(m.clone()),
        _ => Err(format!("{kind}: field {name} must be an object")),
    }
}

fn some<T>(
    o: &Object,
    name: &str,
    read: impl Fn(&Value) -> Option<T>,
    want: &str,
    kind: &str,
) -> Result<Option<T>, String> {
    match o.get(name) {
        None => Ok(None),
        Some(v) => read(v)
            .map(Some)
            .ok_or_else(|| format!("{kind}: field {name} must be {want}")),
    }
}

fn some_text(kind: &str, o: &Object, name: &str) -> Result<Option<String>, String> {
    some(o, name, |v| v.as_str().map(str::to_string), "a string", kind)
}

fn some_number(kind: &str, o: &Object, name: &str) -> Result<Option<u64>, String> {
    some(o, name, Value::as_u64, "a non-negative integer", kind)
}

/// The string of an enum field; `None` when it is a string this version does not know.
fn word<'a>(kind: &str, o: &'a Object, name: &str) -> Result<&'a str, String> {
    match field(kind, o, name)? {
        Value::String(s) => Ok(s),
        _ => Err(format!("{kind}: field {name} must be a string")),
    }
}

fn why(s: &str) -> Why {
    match s {
        "message" => Why::Message,
        "queue" => Why::Queue,
        "background" => Why::Background,
        "continue" => Why::Continue,
        "compact" => Why::Compact,
        "schedule" => Why::Schedule,
        "room" => Why::Room,
        _ => Why::Unknown,
    }
}

fn reason(s: &str) -> Reason {
    match s {
        "change" => Reason::Change,
        "secret" => Reason::Secret,
        "critical" => Reason::Critical,
        "external" => Reason::External,
        "review" => Reason::Review,
        "project_script" => Reason::ProjectScript,
        "input" => Reason::Input,
        "every" => Reason::Every,
        "app" => Reason::App,
        _ => Reason::Unknown,
    }
}

fn allow(s: &str) -> Allow {
    match s {
        "once" => Allow::Once,
        "turn" => Allow::Turn,
        _ => Allow::No,
    }
}

pub fn decode_from(line: &str) -> Result<FromWaja, String> {
    from_object(&parse(line)?)
}

fn from_object(message: &Object) -> Result<FromWaja, String> {
    let Some((kind, body)) = kind_of(message, FROM_KINDS) else {
        return match message.keys().next() {
            Some(name) => Ok(FromWaja::Unknown(name.clone())),
            None => Err("a message needs a kind".into()),
        };
    };
    let o = body?;
    Ok(match kind {
        "session" => {
            let features = match field(kind, o, "features")? {
                Value::Array(list) => list
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| "session: features must hold strings".to_string())
                    })
                    .collect::<Result<_, _>>()?,
                _ => return Err("session: field features must be an array".into()),
            };
            let protocol = u32::try_from(number(kind, o, "protocol")?)
                .map_err(|_| "session: field protocol is too large".to_string())?;
            FromWaja::Session {
                id: text(kind, o, "id")?,
                protocol,
                features,
                agent: some_text(kind, o, "agent")?,
            }
        }
        "turn" => FromWaja::Turn {
            why: why(word(kind, o, "why")?),
            at: some_number(kind, o, "at")?,
            text: some_text(kind, o, "text")?,
            from: some_text(kind, o, "from")?,
        },
        "thinking" => FromWaja::Thinking {
            text: text(kind, o, "text")?,
        },
        "delta" => FromWaja::Delta {
            text: text(kind, o, "text")?,
        },
        "assistant" => FromWaja::Assistant {
            text: text(kind, o, "text")?,
        },
        "step" => FromWaja::Step(Step {
            id: number(kind, o, "id")?,
            state: StepState::parse(word(kind, o, "state")?),
            tool: some_text(kind, o, "tool")?,
            text: some_text(kind, o, "text")?,
            took: some(o, "took", Value::as_f64, "a number", kind)?,
            output: some_text(kind, o, "output")?,
            parent: some_number(kind, o, "parent")?,
            again: some(o, "again", Value::as_bool, "a boolean", kind)?.unwrap_or(false),
            diff: some_text(kind, o, "diff")?,
            turn: some_text(kind, o, "turn")?,
            about: some_text(kind, o, "about")?,
            plan: o
                .get("plan")
                .map(|plan| Plan::read(kind, plan).map(Box::new))
                .transpose()?,
        }),
        "agent" => FromWaja::Agent(Agent {
            id: number(kind, o, "id")?,
            parent: some_number(kind, o, "parent")?,
            depth: number(kind, o, "depth")?,
            limit: number(kind, o, "limit")?,
            phase: text(kind, o, "phase")?,
            role: some_text(kind, o, "role")?,
            agent: some_text(kind, o, "agent")?,
            task: some_text(kind, o, "task")?,
            tool: some_text(kind, o, "tool")?,
            worktree: some_text(kind, o, "worktree")?,
        }),
        "browser" => FromWaja::Browser {
            id: number(kind, o, "id")?,
            action: text(kind, o, "action")?,
            target: number(kind, o, "target")?,
            text: text(kind, o, "text")?,
            request: some_text(kind, o, "request")?,
        },
        "choice" => FromWaja::Choice {
            id: number(kind, o, "id")?,
            prompt: Choice::read(o)?,
            more: choice::more(kind, o, Choice::read)?,
        },
        "chosen" => FromWaja::Chosen {
            id: number(kind, o, "id")?,
        },
        "ask" => FromWaja::Ask(Ask {
            id: number(kind, o, "id")?,
            step: some_number(kind, o, "step")?,
            tool: text(kind, o, "tool")?,
            args: object(kind, o, "args")?,
            cwd: text(kind, o, "cwd")?,
            reason: reason(word(kind, o, "reason")?),
            member: some_number(kind, o, "member")?,
        }),
        "asked" => FromWaja::Asked {
            id: number(kind, o, "id")?,
            allow: allow(word(kind, o, "allow")?),
        },
        "queued" => FromWaja::Queued {
            id: number(kind, o, "id")?,
        },
        "read" => FromWaja::Read {
            id: number(kind, o, "id")?,
        },
        "usage" => FromWaja::Usage(o.clone()),
        "done" => FromWaja::Done {},
        "error" => FromWaja::Error {
            text: text(kind, o, "text")?,
        },
        "compaction" => FromWaja::Compaction(match word(kind, o, "state")? {
            "running" => Compaction::Running,
            "completed" => Compaction::Completed,
            "unchanged" => Compaction::Unchanged,
            "failed" => Compaction::Failed,
            _ => Compaction::Unknown,
        }),
        "waiting" => FromWaja::Waiting {
            text: text(kind, o, "text")?,
        },
        "reply" => FromWaja::Reply {
            id: number(kind, o, "id")?,
            output: text(kind, o, "output")?,
            code: field(kind, o, "code")?
                .as_i64()
                .and_then(|c| i32::try_from(c).ok())
                .ok_or_else(|| "reply: field code must be an integer".to_string())?,
        },
        "note" => FromWaja::Note {
            text: text(kind, o, "text")?,
        },
        "due" => FromWaja::Due {
            sent: query::flag(kind, o, "sent")?,
        },
        "room" => FromWaja::Room {
            id: number(kind, o, "id")?,
            order: RoomOrder::read(kind, o)?,
        },
        "bad" => FromWaja::Bad {
            id: some_number(kind, o, "id")?,
            text: text(kind, o, "text")?,
        },
        _ => unreachable!("kind is one of FROM_KINDS"),
    })
}

fn hints(o: &Object) -> Result<Vec<Hint>, String> {
    let kind = "message";
    match o.get("hints") {
        None => Ok(vec![]),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| {
                let h = v
                    .as_object()
                    .ok_or_else(|| "message: a hint must be an object".to_string())?;
                Ok(Hint {
                    said: text(kind, h, "said")?,
                    means: text(kind, h, "means")?,
                })
            })
            .collect(),
        Some(_) => Err("message: field hints must be an array".into()),
    }
}

pub fn decode_to(line: &str) -> Result<ToWaja, String> {
    to_object(&parse(line)?)
}

fn to_object(message: &Object) -> Result<ToWaja, String> {
    let Some((kind, body)) = kind_of(message, TO_KINDS) else {
        return Err(match message.keys().next() {
            Some(name) => format!("unknown kind {name}"),
            None => "a message needs a kind".into(),
        });
    };
    let o = body?;
    Ok(match kind {
        "message" => ToWaja::Message {
            id: number(kind, o, "id")?,
            text: text(kind, o, "text")?,
            hints: hints(o)?,
            compose: Compose::decode(o)?,
        },
        "browser_result" => ToWaja::BrowserResult {
            id: number(kind, o, "id")?,
            ok: o
                .get("ok")
                .and_then(Value::as_bool)
                .ok_or("browser_result: expected ok flag")?,
            text: text(kind, o, "text")?,
        },
        "room" => ToWaja::Room(RoomTurn::read(kind, o)?),
        "room_result" => ToWaja::RoomResult {
            id: number(kind, o, "id")?,
            ok: query::flag(kind, o, "ok")?,
            text: text(kind, o, "text")?,
        },
        "choose" => ToWaja::Choose {
            id: number(kind, o, "id")?,
            reply: Selection::read(o)?,
            more: choice::more(kind, o, Selection::read)?,
        },
        "answer" => ToWaja::Answer {
            id: number(kind, o, "id")?,
            allow: allow(word(kind, o, "allow")?),
        },
        "turn_access" => {
            let generation = number(kind, o, "generation")?;
            if generation == 0 {
                return Err("turn_access: expected a positive generation".into());
            }
            ToWaja::TurnAccess {
                id: number(kind, o, "id")?,
                generation,
                enabled: field(kind, o, "enabled")?
                    .as_bool()
                    .ok_or("turn_access: expected a boolean")?,
            }
        }
        "continue" => ToWaja::Continue {},
        "due" => ToWaja::Due {},
        "compact" => {
            let compose = Compose::decode(o)?;
            ToWaja::Compact {
                inference: compose.inference,
                context_window: compose.context_window,
            }
        }
        "command" => ToWaja::Command {
            id: number(kind, o, "id")?,
            line: text(kind, o, "line")?,
        },
        _ => unreachable!("kind is one of TO_KINDS"),
    })
}

/// The number of a line to waja, also of one that [`decode_to`] refuses: the `id` of a `message`, an
/// `answer`, a `choose`, a `turn_access` or a `command`.
pub fn number_of(line: &str) -> Option<u64> {
    let message = parse(line).ok()?;
    let (kind, body) = kind_of(&message, TO_KINDS)?;
    number(kind, body.ok()?, "id")
        .ok()
        .filter(|_| !matches!(kind, "continue" | "due"))
}

// ---- writing ----

fn wrap(kind: &str, body: Object) -> Value {
    let mut message = Object::new();
    message.insert(kind.to_string(), Value::Object(body));
    Value::Object(message)
}

fn put(o: &mut Object, name: &str, value: impl Into<Value>) {
    o.insert(name.to_string(), value.into());
}

fn put_some<T: Into<Value> + Clone>(o: &mut Object, name: &str, value: &Option<T>) {
    if let Some(v) = value {
        put(o, name, v.clone());
    }
}

fn why_word(w: Why) -> &'static str {
    match w {
        Why::Message => "message",
        Why::Queue => "queue",
        Why::Background => "background",
        Why::Continue => "continue",
        Why::Compact => "compact",
        Why::Schedule => "schedule",
        Why::Room => "room",
        Why::Unknown => "unknown",
    }
}

fn reason_word(r: Reason) -> &'static str {
    match r {
        Reason::Change => "change",
        Reason::Secret => "secret",
        Reason::Critical => "critical",
        Reason::External => "external",
        Reason::Review => "review",
        Reason::ProjectScript => "project_script",
        Reason::Input => "input",
        Reason::Every => "every",
        Reason::App => "app",
        Reason::Unknown => "unknown",
    }
}

fn allow_word(a: Allow) -> &'static str {
    match a {
        Allow::Once => "once",
        Allow::Turn => "turn",
        Allow::No => "no",
    }
}

/// One line, no line feed.
pub fn encode_from(message: &FromWaja) -> String {
    from_value(message).to_string()
}

fn from_value(message: &FromWaja) -> Value {
    let mut o = Object::new();
    let kind = match message {
        FromWaja::Session {
            id,
            protocol,
            features,
            agent,
        } => {
            put(&mut o, "id", id.as_str());
            put(&mut o, "protocol", *protocol);
            put(&mut o, "features", features.clone());
            put_some(&mut o, "agent", agent);
            "session"
        }
        FromWaja::Turn { why, at, text, from } => {
            put(&mut o, "why", why_word(*why));
            put_some(&mut o, "at", at);
            put_some(&mut o, "text", text);
            put_some(&mut o, "from", from);
            "turn"
        }
        FromWaja::Thinking { text } => {
            put(&mut o, "text", text.as_str());
            "thinking"
        }
        FromWaja::Delta { text } => {
            put(&mut o, "text", text.as_str());
            "delta"
        }
        FromWaja::Assistant { text } => {
            put(&mut o, "text", text.as_str());
            "assistant"
        }
        FromWaja::Step(s) => {
            put(&mut o, "id", s.id);
            put(&mut o, "state", s.state.code());
            put_some(&mut o, "tool", &s.tool);
            put_some(&mut o, "text", &s.text);
            put_some(&mut o, "took", &s.took);
            put_some(&mut o, "output", &s.output);
            put_some(&mut o, "parent", &s.parent);
            put_some(&mut o, "again", &s.again.then_some(true));
            put_some(&mut o, "diff", &s.diff);
            put_some(&mut o, "turn", &s.turn);
            put_some(&mut o, "about", &s.about);
            put_some(&mut o, "plan", &s.plan.as_deref().map(Plan::value));
            "step"
        }
        FromWaja::Agent(a) => {
            put(&mut o, "id", a.id);
            put_some(&mut o, "parent", &a.parent);
            put(&mut o, "depth", a.depth);
            put(&mut o, "limit", a.limit);
            put(&mut o, "phase", a.phase.as_str());
            put_some(&mut o, "role", &a.role);
            put_some(&mut o, "agent", &a.agent);
            put_some(&mut o, "task", &a.task);
            put_some(&mut o, "tool", &a.tool);
            put_some(&mut o, "worktree", &a.worktree);
            "agent"
        }
        FromWaja::Browser {
            id,
            action,
            target,
            text,
            request,
        } => {
            put(&mut o, "id", *id);
            put(&mut o, "action", action.as_str());
            put(&mut o, "target", *target);
            put(&mut o, "text", text.as_str());
            put_some(&mut o, "request", request);
            "browser"
        }
        FromWaja::Choice { id, prompt, more } => {
            put(&mut o, "id", *id);
            prompt.write(&mut o);
            choice::put_more(&mut o, more, Choice::write);
            "choice"
        }
        FromWaja::Chosen { id } => {
            put(&mut o, "id", *id);
            "chosen"
        }
        FromWaja::Ask(a) => {
            put(&mut o, "id", a.id);
            put_some(&mut o, "step", &a.step);
            put(&mut o, "tool", a.tool.as_str());
            put(&mut o, "args", a.args.clone());
            put(&mut o, "cwd", a.cwd.as_str());
            put(&mut o, "reason", reason_word(a.reason));
            put_some(&mut o, "member", &a.member);
            "ask"
        }
        FromWaja::Asked { id, allow } => {
            put(&mut o, "id", *id);
            put(&mut o, "allow", allow_word(*allow));
            "asked"
        }
        FromWaja::Queued { id } => {
            put(&mut o, "id", *id);
            "queued"
        }
        FromWaja::Read { id } => {
            put(&mut o, "id", *id);
            "read"
        }
        FromWaja::Usage(map) => {
            o = map.clone();
            "usage"
        }
        FromWaja::Done {} => "done",
        FromWaja::Error { text } => {
            put(&mut o, "text", text.as_str());
            "error"
        }
        FromWaja::Compaction(status) => {
            put(&mut o, "state", status.name());
            "compaction"
        }
        FromWaja::Waiting { text } => {
            put(&mut o, "text", text.as_str());
            "waiting"
        }
        FromWaja::Reply { id, output, code } => {
            put(&mut o, "id", *id);
            put(&mut o, "output", output.as_str());
            put(&mut o, "code", *code);
            "reply"
        }
        FromWaja::Note { text } => {
            put(&mut o, "text", text.as_str());
            "note"
        }
        FromWaja::Due { sent } => {
            put(&mut o, "sent", *sent);
            "due"
        }
        FromWaja::Room { id, order } => {
            put(&mut o, "id", *id);
            order.write(&mut o);
            "room"
        }
        FromWaja::Bad { id, text } => {
            put_some(&mut o, "id", id);
            put(&mut o, "text", text.as_str());
            "bad"
        }
        FromWaja::Unknown(name) => name.as_str(),
    };
    wrap(kind, o)
}

fn encode_model(o: &mut Object, inference: &Inference, context_window: Option<u64>) {
    if let Some(n) = context_window {
        put(o, "context_window", n);
    }
    if let Some(model) = &inference.model {
        put(o, "model", model.clone());
    }
    if let Some(effort) = &inference.effort {
        put(o, "effort", effort.clone());
    }
    if inference.fast {
        put(o, "fast", true);
    }
}

/// One line, no line feed. Empty `hints` are not written.
pub fn encode_to(message: &ToWaja) -> String {
    to_value(message).to_string()
}

fn to_value(message: &ToWaja) -> Value {
    let mut o = Object::new();
    let kind = match message {
        ToWaja::Message {
            id,
            text,
            hints,
            compose,
        } => {
            encode_model(&mut o, &compose.inference, compose.context_window);
            if let Some(n) = compose.compact_at {
                put(&mut o, "compact_at", u64::from(n));
            }
            if compose.questions {
                put(&mut o, "questions", true);
            }
            put_some(&mut o, "request", &compose.request);
            match compose.mode {
                Mode::Build => {}
                Mode::Plan => put(&mut o, "mode", "plan"),
                Mode::Goal => put(&mut o, "mode", "goal"),
            }
            if !compose.files.is_empty() {
                put(&mut o, "files", compose.files.clone());
            }
            put(&mut o, "id", *id);
            put(&mut o, "text", text.as_str());
            if !hints.is_empty() {
                let list: Vec<Value> = hints
                    .iter()
                    .map(|h| {
                        let mut m = Object::new();
                        put(&mut m, "said", h.said.as_str());
                        put(&mut m, "means", h.means.as_str());
                        Value::Object(m)
                    })
                    .collect();
                put(&mut o, "hints", list);
            }
            "message"
        }
        ToWaja::BrowserResult { id, ok, text } => {
            put(&mut o, "id", *id);
            put(&mut o, "ok", *ok);
            put(&mut o, "text", text.as_str());
            "browser_result"
        }
        ToWaja::Room(turn) => {
            turn.write(&mut o);
            "room"
        }
        ToWaja::RoomResult { id, ok, text } => {
            put(&mut o, "id", *id);
            put(&mut o, "ok", *ok);
            put(&mut o, "text", text.as_str());
            "room_result"
        }
        ToWaja::Choose { id, reply, more } => {
            put(&mut o, "id", *id);
            reply.write(&mut o);
            choice::put_more(&mut o, more, Selection::write);
            "choose"
        }
        ToWaja::Answer { id, allow } => {
            put(&mut o, "id", *id);
            put(&mut o, "allow", allow_word(*allow));
            "answer"
        }
        ToWaja::TurnAccess {
            id,
            generation,
            enabled,
        } => {
            put(&mut o, "id", *id);
            put(&mut o, "generation", *generation);
            put(&mut o, "enabled", *enabled);
            "turn_access"
        }
        ToWaja::Continue {} => "continue",
        ToWaja::Due {} => "due",
        ToWaja::Compact {
            inference,
            context_window,
        } => {
            encode_model(&mut o, inference, *context_window);
            "compact"
        }
        ToWaja::Command { id, line } => {
            put(&mut o, "id", *id);
            put(&mut o, "line", line.as_str());
            "command"
        }
    };
    wrap(kind, o)
}
