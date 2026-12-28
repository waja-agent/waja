//! What `waja query ...` prints, and the short commands that change something: one JSON object
//! with one key, the kind of the answer in snake_case. The value is an object, or a list for the
//! answers that are lists.
//!
//! A reader skips fields and kinds it does not know, as for the messages of the protocol.

use crate::keeper::Ceiling;
use serde_json::{Map, Value};

use crate::{
    AgentDetail, AgentItem, AppDetail, AppItem, Checked, LibraryItem, Member, Object, Piece, PieceText, Plan, Quota,
    RoomDetail, RoomItem, RuleFile, Sample, Share, SkillDetail, SkillItem, StepState, ThreadItem, field, number, parse,
    put, put_some, some_text, text,
};

/// One answer of `waja query` or of a command that changes something.
#[derive(Clone, Debug, PartialEq)]
pub enum Query {
    Chats(Vec<ChatItem>),
    Chat(Transcript),
    Models(Vec<String>, std::collections::BTreeMap<String, u64>),
    Providers(Vec<ProviderItem>),
    Setup(Setup),
    Folder(Vec<FolderItem>),
    /// The pieces of the last request of the chat with this id, in the order in which they were sent.
    Context(String, Vec<Piece>),
    /// The text of one of them.
    Piece(PieceText),
    Agents(Vec<AgentItem>),
    Agent(Box<AgentDetail>),
    /// The skills that an agent can be given.
    Skills(Vec<SkillItem>),
    Skill(Box<SkillDetail>),
    /// The apps that are connected, and those that come with Waja.
    Apps(Vec<AppItem>),
    App(Box<AppDetail>),
    /// The page to open so that the user signs in to an app. The answer comes behind it.
    Visit {
        url: String,
    },
    /// The packages that come with Waja and those that are installed.
    Library(Vec<LibraryItem>),
    /// A package that is held for an hour and not installed.
    Checked(Box<Checked>),
    /// What the chats send by themselves, the next one first.
    Schedules(Vec<ScheduleItem>),
    /// The one with the newest line first.
    Rooms(Vec<RoomItem>),
    Room(Box<RoomDetail>),
    /// What is left of the plans of the user.
    Quota(Vec<Quota>),
    /// The permission rules that hold in the folder, those that count most first.
    Permissions(Vec<RuleFile>),
    /// What was asked for is done, and kept.
    Ok {},
    /// A kind this version does not know; its name.
    Unknown(String),
}

/// A saved chat in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatItem {
    pub id: String,
    pub title: String,
    pub cwd: String,
    /// Unix seconds of the last change.
    pub updated: i64,
    /// Whether a running session holds the chat.
    pub open: bool,
    /// The agent whose chat it is.
    pub agent: Option<String>,
    /// Who holds it when it is open: `terminal` or `keeper`.
    pub holder: Option<String>,
    /// The mode that a scheduled round of it has, by its code: the one that an app had it with last. `None`
    /// when no app had it, and it asks before it changes anything.
    pub mode: Option<String>,
    /// The threads that began from it.
    pub threads: Vec<ThreadItem>,
}

/// A message that a chat sends by itself.
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduleItem {
    pub chat: String,
    pub title: String,
    pub agent: Option<String>,
    pub cwd: String,
    /// `every 30m`, `at 09:00` or `daily 09:00`.
    pub when: String,
    pub text: String,
    /// Unix seconds.
    pub next: i64,
    /// The same as a clock tells it where `waja` runs, such as `2026-12-27 09:00`.
    pub on: Option<String>,
    pub missed: Option<Missed>,
    pub last: Option<LastRound>,
}

/// The last time that was passed over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missed {
    pub at: i64,
    /// `terminal`, `late`, or what waja said.
    pub why: String,
    /// `at` as a clock tells it.
    pub on: Option<String>,
}

/// The last round that was sent.
#[derive(Clone, Debug, PartialEq)]
pub struct LastRound {
    pub at: i64,
    pub tokens: u64,
}

/// What a chat said, from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct Transcript {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub items: Vec<Item>,
    /// The turns whose changes of files were taken back, each with what `revert <id>` needs to do them
    /// again.
    pub undone: std::collections::BTreeMap<String, String>,
    /// What the last request held, the largest first. It is empty when there was none.
    pub context: Vec<Share>,
    /// What stopped its last turn, when it came to a ceiling while no app was there.
    pub limit: Option<Ceiling>,
}

/// One piece of a transcript; on the wire an object with one key.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Compacted,
    ManualCompacted {
        samples: Vec<Sample>,
    },
    User {
        text: String,
    },
    /// What began a turn in a room and was not said by the user.
    Heard {
        /// The agent that said it. `None`: waja did.
        from: Option<String>,
        text: String,
    },
    /// A thread that began from the message before it.
    Thread(ThreadItem),
    /// What the model thought before what follows, where the provider tells it.
    Thought {
        text: String,
        /// How many seconds it took, if that was kept.
        took: Option<f64>,
    },
    Assistant {
        text: String,
        worked_ms: Option<u64>,
        samples: Vec<Sample>,
    },
    Step {
        tool: String,
        text: String,
        output: String,
        /// Older transcripts omit the outcome.
        state: StepState,
        /// What it called, if it is a script.
        calls: Vec<Call>,
        /// What it did to files, as a patch. It is empty when nothing is known of that.
        diff: String,
        /// Which turn changed files with it. It is empty when none is known.
        turn: String,
        /// What the call was for, in the words of the model.
        about: Option<String>,
        /// The plan that a call of `todo` gave.
        plan: Option<Plan>,
    },
    /// The workers that were sent out in one turn, behind what sent out the first of them. Their steps
    /// are told here only.
    Team {
        /// How many of them could work at the same time, if that was kept.
        limit: Option<u64>,
        members: Vec<Member>,
    },
}

/// A call that a script made, once it has ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub tool: String,
    pub text: String,
    pub output: String,
    pub state: StepState,
    /// It calls the same tool in the same way as the call before it.
    pub again: bool,
    /// What it did to files, as a patch. It is empty when nothing is known of that.
    pub diff: String,
    /// Which turn changed files with it. It is empty when none is known.
    pub turn: String,
}

impl Call {
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "calls";
        let o = object(kind, value)?;
        Ok(Self {
            tool: text(kind, o, "tool")?,
            text: text(kind, o, "text")?,
            output: text(kind, o, "output")?,
            state: kept_state(o),
            again: o.get("again").and_then(Value::as_bool) == Some(true),
            diff: some_text(kind, o, "diff")?.unwrap_or_default(),
            turn: some_text(kind, o, "turn")?.unwrap_or_default(),
        })
    }

    pub fn value(&self) -> Value {
        let mut body = kept_step(&self.tool, &self.text, &self.output, self.state);
        if self.again {
            body["again"] = true.into();
        }
        if !self.diff.is_empty() {
            body["diff"] = self.diff.as_str().into();
        }
        if !self.turn.is_empty() {
            body["turn"] = self.turn.as_str().into();
        }
        body
    }
}

fn kept_state(o: &Object) -> StepState {
    o.get("state")
        .and_then(Value::as_str)
        .map_or(StepState::Unknown, StepState::parse)
}

fn kept_step(tool: &str, text: &str, output: &str, state: StepState) -> Value {
    let mut body = row(&[("tool", tool.into()), ("text", text.into()), ("output", output.into())]);
    if state != StepState::Unknown {
        body["state"] = state.code().into();
    }
    body
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderItem {
    pub name: String,
    pub title: String,
    pub description: String,
    pub url: String,
    pub key: KeyState,
    /// Whether the user gives the address when choosing it.
    pub ask_url: bool,
    /// Whether the user signs in, in place of giving a key: then `key` says whether they are signed in.
    pub sign_in: bool,
}

/// Whether a provider has its key. Never the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyState {
    Set,
    Missing,
    NotNeeded,
    /// A value this version does not know.
    Unknown,
}

/// What a message needs to be sent, as far as the config says.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub provider: String,
    pub model: String,
    pub url: String,
    pub key: KeyState,
    pub ready: bool,
}

/// A project folder, and whether the user trusts it; `None` when not decided.
#[derive(Clone, Debug, PartialEq)]
pub struct FolderItem {
    pub path: String,
    pub trust: Option<bool>,
}

const KINDS: &[&str] = &[
    "chats",
    "chat",
    "models",
    "providers",
    "setup",
    "folder",
    "context",
    "piece",
    "agents",
    "agent",
    "skills",
    "skill",
    "apps",
    "app",
    "visit",
    "library",
    "checked",
    "schedules",
    "rooms",
    "room",
    "quota",
    "permissions",
    "ok",
];
const ITEM_KINDS: &[&str] = &[
    "user",
    "heard",
    "thread",
    "thought",
    "assistant",
    "step",
    "compacted",
    "team",
];

// ---- reading ----

fn array<'a>(kind: &str, value: &'a Value) -> Result<&'a Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("{kind}: the value must be an array"))
}

fn object<'a>(kind: &str, value: &'a Value) -> Result<&'a Object, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{kind}: the value must be an object"))
}

fn list<T>(kind: &str, value: &Value, read: impl Fn(&Object) -> Result<T, String>) -> Result<Vec<T>, String> {
    array(kind, value)?.iter().map(|row| read(object(kind, row)?)).collect()
}

pub(crate) fn flag(kind: &str, o: &Object, name: &str) -> Result<bool, String> {
    field(kind, o, name)?
        .as_bool()
        .ok_or_else(|| format!("{kind}: field {name} must be true or false"))
}

fn key_state(kind: &str, o: &Object, name: &str) -> Result<KeyState, String> {
    Ok(match field(kind, o, name)?.as_str() {
        Some("set") => KeyState::Set,
        Some("missing") => KeyState::Missing,
        Some("not_needed") => KeyState::NotNeeded,
        Some(_) => KeyState::Unknown,
        None => return Err(format!("{kind}: field {name} must be a string")),
    })
}

pub(crate) fn time(kind: &str, o: &Object, name: &str) -> Result<i64, String> {
    field(kind, o, name)?
        .as_i64()
        .ok_or_else(|| format!("{kind}: field {name} must be an integer"))
}

fn chat_item(o: &Object) -> Result<ChatItem, String> {
    let kind = "chats";
    Ok(ChatItem {
        id: text(kind, o, "id")?,
        title: text(kind, o, "title")?,
        cwd: text(kind, o, "cwd")?,
        updated: time(kind, o, "updated")?,
        open: flag(kind, o, "open")?,
        agent: some_text(kind, o, "agent")?,
        holder: some_text(kind, o, "holder")?,
        mode: some_text(kind, o, "mode")?,
        threads: ThreadItem::list(kind, o)?,
    })
}

impl Missed {
    /// The one in the field `missed`.
    pub(crate) fn some(kind: &str, o: &Object) -> Result<Option<Self>, String> {
        let Some(missed) = o.get("missed") else {
            return Ok(None);
        };
        let o = object(kind, missed)?;
        Ok(Some(Self {
            at: time(kind, o, "at")?,
            why: text(kind, o, "why")?,
            on: some_text(kind, o, "on")?,
        }))
    }

    pub(crate) fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "at", self.at);
        put(&mut o, "why", self.why.as_str());
        put_some(&mut o, "on", &self.on);
        Value::Object(o)
    }
}

fn schedule_item(o: &Object) -> Result<ScheduleItem, String> {
    let kind = "schedules";
    let part = |name: &str| o.get(name).map(|part| object(kind, part)).transpose();
    Ok(ScheduleItem {
        chat: text(kind, o, "chat")?,
        title: text(kind, o, "title")?,
        agent: some_text(kind, o, "agent")?,
        cwd: text(kind, o, "cwd")?,
        when: text(kind, o, "when")?,
        text: text(kind, o, "text")?,
        next: time(kind, o, "next")?,
        on: some_text(kind, o, "on")?,
        missed: Missed::some(kind, o)?,
        last: match part("last")? {
            Some(o) => Some(LastRound {
                at: time(kind, o, "at")?,
                tokens: number(kind, o, "tokens")?,
            }),
            None => None,
        },
    })
}

fn schedule_value(item: &ScheduleItem) -> Value {
    let mut o = Object::new();
    put(&mut o, "chat", item.chat.as_str());
    put(&mut o, "title", item.title.as_str());
    put_some(&mut o, "agent", &item.agent);
    put(&mut o, "cwd", item.cwd.as_str());
    put(&mut o, "when", item.when.as_str());
    put(&mut o, "text", item.text.as_str());
    put(&mut o, "next", item.next);
    put_some(&mut o, "on", &item.on);
    put_some(&mut o, "missed", &item.missed.as_ref().map(Missed::value));
    if let Some(last) = &item.last {
        put(
            &mut o,
            "last",
            row(&[("at", last.at.into()), ("tokens", last.tokens.into())]),
        );
    }
    Value::Object(o)
}

/// The item of a transcript; `None` for a kind this version does not know.
fn item(value: &Value) -> Result<Option<Item>, String> {
    let row = object("chat", value)?;
    let Some((kind, body)) = row.iter().find(|(k, _)| ITEM_KINDS.contains(&k.as_str())) else {
        return Ok(None);
    };
    let o = object(kind, body)?;
    Ok(Some(match kind.as_str() {
        "compacted" if o.get("manual").and_then(Value::as_bool) == Some(true) => Item::ManualCompacted {
            samples: o.get("samples").map(Sample::history).unwrap_or_default(),
        },
        "compacted" => Item::Compacted,
        "user" => Item::User {
            text: text(kind, o, "text")?,
        },
        "heard" => Item::Heard {
            from: some_text(kind, o, "from")?,
            text: text(kind, o, "text")?,
        },
        "thread" => Item::Thread(ThreadItem::read(kind, o)?),
        "thought" => Item::Thought {
            text: text(kind, o, "text")?,
            took: o.get("took").and_then(Value::as_f64),
        },
        "assistant" => Item::Assistant {
            text: text(kind, o, "text")?,
            samples: o.get("samples").map(Sample::history).unwrap_or_default(),
            worked_ms: o.get("worked_ms").and_then(Value::as_u64),
        },
        "team" => Item::Team {
            limit: o.get("limit").and_then(Value::as_u64),
            members: array(kind, field(kind, o, "members")?)?
                .iter()
                .map(Member::read)
                .collect::<Result<_, _>>()?,
        },
        _ => Item::Step {
            tool: text(kind, o, "tool")?,
            text: text(kind, o, "text")?,
            output: text(kind, o, "output")?,
            state: kept_state(o),
            calls: match o.get("calls") {
                Some(calls) => array(kind, calls)?.iter().map(Call::read).collect::<Result<_, _>>()?,
                None => vec![],
            },
            diff: some_text(kind, o, "diff")?.unwrap_or_default(),
            turn: some_text(kind, o, "turn")?.unwrap_or_default(),
            about: some_text(kind, o, "about")?,
            plan: o.get("plan").map(|plan| Plan::read(kind, plan)).transpose()?,
        },
    }))
}

fn transcript(o: &Object) -> Result<Transcript, String> {
    let kind = "chat";
    let mut items = Vec::new();
    for row in array(kind, field(kind, o, "items")?)? {
        items.extend(item(row)?);
    }
    Ok(Transcript {
        id: text(kind, o, "id")?,
        title: text(kind, o, "title")?,
        cwd: text(kind, o, "cwd")?,
        items,
        undone: match o.get("undone") {
            Some(undone) => object(kind, undone)?
                .iter()
                .filter_map(|(turn, id)| Some((turn.clone(), id.as_str()?.to_string())))
                .collect(),
            None => Default::default(),
        },
        context: o.get("context").map(Share::list).unwrap_or_default(),
        limit: o.get("limit").and_then(Value::as_str).and_then(Ceiling::of),
    })
}

fn provider_item(o: &Object) -> Result<ProviderItem, String> {
    let kind = "providers";
    Ok(ProviderItem {
        name: text(kind, o, "name")?,
        title: text(kind, o, "title")?,
        description: text(kind, o, "description")?,
        url: text(kind, o, "url")?,
        key: key_state(kind, o, "key")?,
        ask_url: flag(kind, o, "ask_url")?,
        sign_in: o.get("sign_in").and_then(Value::as_bool) == Some(true),
    })
}

fn setup(o: &Object) -> Result<Setup, String> {
    let kind = "setup";
    Ok(Setup {
        provider: text(kind, o, "provider")?,
        model: text(kind, o, "model")?,
        url: text(kind, o, "url")?,
        key: key_state(kind, o, "key")?,
        ready: flag(kind, o, "ready")?,
    })
}

fn folder_item(o: &Object) -> Result<FolderItem, String> {
    let kind = "folder";
    let trust = match o.get("trust") {
        None => None,
        Some(Value::Bool(trust)) => Some(*trust),
        Some(_) => return Err("folder: field trust must be true or false".into()),
    };
    Ok(FolderItem {
        path: text(kind, o, "path")?,
        trust,
    })
}

pub fn decode_query(line: &str) -> Result<Query, String> {
    let message = parse(line)?;
    let Some((kind, value)) = message.iter().find(|(k, _)| KINDS.contains(&k.as_str())) else {
        return match message.keys().next() {
            Some(name) => Ok(Query::Unknown(name.clone())),
            None => Err("an answer needs a kind".into()),
        };
    };
    Ok(match kind.as_str() {
        "chats" => Query::Chats(list(kind, value, chat_item)?),
        "chat" => Query::Chat(transcript(object(kind, value)?)?),
        "models" => Query::Models(
            array(kind, value)?
                .iter()
                .map(|id| {
                    id.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| "models: a model must be a string".to_string())
                })
                .collect::<Result<_, _>>()?,
            message.get("windows").map(crate::sample::counts).unwrap_or_default(),
        ),
        "providers" => Query::Providers(list(kind, value, provider_item)?),
        "setup" => Query::Setup(setup(object(kind, value)?)?),
        "folder" => Query::Folder(list(kind, value, folder_item)?),
        "context" => {
            let o = object(kind, value)?;
            let pieces = array(kind, field(kind, o, "pieces")?)?;
            let pieces = pieces.iter().map(|piece| Piece::read(object(kind, piece)?));
            Query::Context(text(kind, o, "id")?, pieces.collect::<Result<_, _>>()?)
        }
        "piece" => Query::Piece(PieceText::read(object(kind, value)?)?),
        "agents" => Query::Agents(list(kind, value, |o| AgentItem::read(kind, o))?),
        "agent" => Query::Agent(Box::new(AgentDetail::read(kind, object(kind, value)?)?)),
        "skills" => Query::Skills(list(kind, value, |o| SkillItem::read(kind, o))?),
        "skill" => Query::Skill(Box::new(SkillDetail::read(kind, object(kind, value)?)?)),
        "apps" => Query::Apps(list(kind, value, |o| AppItem::read(kind, o))?),
        "app" => Query::App(Box::new(AppDetail::read(kind, object(kind, value)?)?)),
        "visit" => Query::Visit {
            url: text(kind, object(kind, value)?, "url")?,
        },
        "library" => Query::Library(list(kind, value, |o| LibraryItem::read(kind, o))?),
        "checked" => Query::Checked(Box::new(Checked::read(kind, object(kind, value)?)?)),
        "schedules" => Query::Schedules(list(kind, value, schedule_item)?),
        "rooms" => Query::Rooms(list(kind, value, |o| RoomItem::read(kind, o))?),
        "room" => Query::Room(Box::new(RoomDetail::read(kind, object(kind, value)?)?)),
        "quota" => Query::Quota(list(kind, value, |o| Quota::read(kind, o))?),
        "permissions" => Query::Permissions(list(kind, value, |o| RuleFile::read(kind, o))?),
        "ok" => object(kind, value).map(|_| Query::Ok {})?,
        _ => unreachable!("kind is one of KINDS"),
    })
}

// ---- writing ----

fn row(fields: &[(&str, Value)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect(),
    )
}

fn key_word(key: KeyState) -> &'static str {
    match key {
        KeyState::Set => "set",
        KeyState::Missing => "missing",
        KeyState::NotNeeded => "not_needed",
        KeyState::Unknown => "unknown",
    }
}

fn item_value(item: &Item) -> Value {
    let (kind, body) = match item {
        Item::Compacted => ("compacted", row(&[])),
        Item::ManualCompacted { samples } => {
            let mut body = row(&[("manual", true.into())]);
            if !samples.is_empty() {
                body["samples"] = samples.iter().map(Sample::value).collect::<Vec<_>>().into();
            }
            ("compacted", body)
        }
        Item::User { text } => ("user", row(&[("text", text.as_str().into())])),
        Item::Heard { from, text } => {
            let mut body = row(&[("text", text.as_str().into())]);
            if let Some(from) = from {
                body["from"] = from.as_str().into();
            }
            ("heard", body)
        }
        Item::Thread(thread) => ("thread", thread.value()),
        Item::Thought { text, took } => {
            let mut fields = vec![("text", text.as_str().into())];
            fields.extend(took.map(|took| ("took", took.into())));
            ("thought", row(&fields))
        }
        Item::Assistant {
            text,
            worked_ms,
            samples,
        } => {
            let mut body = row(&[("text", text.as_str().into())]);
            if !samples.is_empty() {
                body["samples"] = samples.iter().map(Sample::value).collect::<Vec<_>>().into();
            }
            if let Some(ms) = worked_ms {
                body["worked_ms"] = (*ms).into();
            }
            ("assistant", body)
        }
        Item::Step {
            tool,
            text,
            output,
            state,
            calls,
            diff,
            turn,
            about,
            plan,
        } => {
            let mut body = kept_step(tool, text, output, *state);
            if !diff.is_empty() {
                body["diff"] = diff.as_str().into();
            }
            if !turn.is_empty() {
                body["turn"] = turn.as_str().into();
            }
            if let Some(about) = about {
                body["about"] = about.as_str().into();
            }
            if let Some(plan) = plan {
                body["plan"] = plan.value();
            }
            if !calls.is_empty() {
                body["calls"] = calls.iter().map(Call::value).collect::<Vec<_>>().into();
            }
            ("step", body)
        }
        Item::Team { limit, members } => {
            let mut fields: Vec<(&str, Value)> = limit.iter().map(|limit| ("limit", (*limit).into())).collect();
            fields.push(("members", members.iter().map(Member::value).collect()));
            ("team", row(&fields))
        }
    };
    row(&[(kind, body)])
}

/// One line, no line feed.
pub fn encode_query(answer: &Query) -> String {
    let (kind, value): (&str, Value) = match answer {
        Query::Chats(chats) => (
            "chats",
            chats
                .iter()
                .map(|c| {
                    let mut chat = row(&[
                        ("id", c.id.as_str().into()),
                        ("title", c.title.as_str().into()),
                        ("cwd", c.cwd.as_str().into()),
                        ("updated", c.updated.into()),
                        ("open", c.open.into()),
                    ]);
                    if let Some(agent) = &c.agent {
                        chat["agent"] = agent.as_str().into();
                    }
                    if let Some(holder) = &c.holder {
                        chat["holder"] = holder.as_str().into();
                    }
                    if let Some(mode) = &c.mode {
                        chat["mode"] = mode.as_str().into();
                    }
                    if !c.threads.is_empty() {
                        chat["threads"] = c.threads.iter().map(ThreadItem::value).collect();
                    }
                    chat
                })
                .collect::<Vec<_>>()
                .into(),
        ),
        Query::Chat(t) => {
            let mut chat = row(&[
                ("id", t.id.as_str().into()),
                ("title", t.title.as_str().into()),
                ("cwd", t.cwd.as_str().into()),
                ("items", t.items.iter().map(item_value).collect::<Vec<_>>().into()),
            ]);
            if !t.undone.is_empty() {
                chat["undone"] = serde_json::json!(t.undone);
            }
            if !t.context.is_empty() {
                chat["context"] = t.context.iter().map(Share::value).collect();
            }
            if let Some(limit) = t.limit {
                chat["limit"] = limit.name().into();
            }
            ("chat", chat)
        }
        Query::Models(ids, windows) => {
            if !windows.is_empty() {
                return serde_json::json!({"models":ids,"windows":windows}).to_string();
            }
            ("models", ids.clone().into())
        }
        Query::Providers(providers) => (
            "providers",
            providers
                .iter()
                .map(|p| {
                    let mut provider = row(&[
                        ("name", p.name.as_str().into()),
                        ("title", p.title.as_str().into()),
                        ("description", p.description.as_str().into()),
                        ("url", p.url.as_str().into()),
                        ("key", key_word(p.key).into()),
                        ("ask_url", p.ask_url.into()),
                    ]);
                    if p.sign_in {
                        provider["sign_in"] = true.into();
                    }
                    provider
                })
                .collect::<Vec<_>>()
                .into(),
        ),
        Query::Setup(s) => (
            "setup",
            row(&[
                ("provider", s.provider.as_str().into()),
                ("model", s.model.as_str().into()),
                ("url", s.url.as_str().into()),
                ("key", key_word(s.key).into()),
                ("ready", s.ready.into()),
            ]),
        ),
        Query::Folder(folders) => (
            "folder",
            folders
                .iter()
                .map(|f| {
                    let mut o = Map::new();
                    o.insert("path".into(), f.path.as_str().into());
                    if let Some(trust) = f.trust {
                        o.insert("trust".into(), trust.into());
                    }
                    Value::Object(o)
                })
                .collect::<Vec<_>>()
                .into(),
        ),
        Query::Context(id, pieces) => (
            "context",
            row(&[
                ("id", id.as_str().into()),
                ("pieces", pieces.iter().map(Piece::value).collect()),
            ]),
        ),
        Query::Piece(piece) => ("piece", piece.value()),
        Query::Agents(agents) => ("agents", agents.iter().map(AgentItem::value).collect()),
        Query::Agent(detail) => ("agent", detail.value()),
        Query::Skills(skills) => ("skills", skills.iter().map(SkillItem::value).collect()),
        Query::Skill(detail) => ("skill", detail.value()),
        Query::Apps(apps) => ("apps", apps.iter().map(AppItem::value).collect()),
        Query::App(detail) => ("app", detail.value()),
        Query::Visit { url } => ("visit", row(&[("url", url.as_str().into())])),
        Query::Library(items) => ("library", items.iter().map(LibraryItem::value).collect()),
        Query::Checked(checked) => ("checked", checked.value()),
        Query::Schedules(items) => ("schedules", items.iter().map(schedule_value).collect()),
        Query::Rooms(rooms) => ("rooms", rooms.iter().map(RoomItem::value).collect()),
        Query::Room(detail) => ("room", detail.value()),
        Query::Quota(plans) => ("quota", plans.iter().map(Quota::value).collect()),
        Query::Permissions(files) => ("permissions", files.iter().map(RuleFile::value).collect()),
        Query::Ok {} => ("ok", Value::Object(Map::new())),
        Query::Unknown(name) => (name.as_str(), Value::Object(Map::new())),
    };
    row(&[(kind, value)]).to_string()
}
