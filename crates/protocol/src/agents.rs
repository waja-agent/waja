//! The lasting agents of the user: what is set for each, and what waja tells of them.

use std::fmt;

use serde_json::{Value, json};

use crate::query::flag;
use crate::room::texts;
use crate::{Object, PermissionMode, field, number, some_number, some_text, text};

/// Whether an agent may change files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Files {
    #[default]
    Edit,
    Read,
}

impl Files {
    pub fn code(self) -> &'static str {
        match self {
            Self::Edit => "edit",
            Self::Read => "read",
        }
    }
}

/// Whose program does the work when a team gives it to an agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Runs {
    #[default]
    Waja,
    /// The Claude Code of the user, with their own plan.
    Claude,
}

/// How an agent is drawn. Waja keeps both words and does not interpret them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub face: String,
    pub color: String,
}

/// An empty word leaves the choice to the config.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelChoice {
    pub id: String,
    pub effort: String,
}

/// What `agent.json` holds.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentSettings {
    pub name: String,
    pub job: String,
    pub look: Look,
    pub model: ModelChoice,
    /// It can only make the mode of a chat stricter; `None` follows the chat.
    pub approve: Option<PermissionMode>,
    pub files: Files,
    /// `None` is every skill that is on.
    pub skills: Option<Vec<String>>,
    pub apps: Object,
    pub memory: bool,
    /// `None` is what the config says.
    pub steps: Option<u64>,
    pub runs: Runs,
}

/// The field of the settings that cannot be used, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrong {
    pub field: String,
    pub why: String,
}

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.why)
    }
}

fn wrong(field: &str, why: impl Into<String>) -> Wrong {
    Wrong {
        field: field.into(),
        why: why.into(),
    }
}

const FIELDS: [&str; 12] = [
    "v", "name", "job", "look", "model", "approve", "files", "skills", "apps", "memory", "steps", "runs",
];

/// A character that breaks a line or cannot be seen.
pub fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}')
}

fn string<'a>(name: &str, value: Option<&'a Value>, limit: usize) -> Result<&'a str, Wrong> {
    let Some(value) = value else { return Ok("") };
    let text = value.as_str().ok_or_else(|| wrong(name, "must be a string"))?;
    if text.chars().count() > limit {
        return Err(wrong(name, format!("is longer than {limit} characters")));
    }
    Ok(text)
}

/// The two words of `look` or of `model`.
fn pair(name: &str, o: &Object, parts: [(&str, usize); 2], strict: bool) -> Result<[String; 2], Wrong> {
    let empty = Object::new();
    let inner = match o.get(name) {
        None => &empty,
        Some(value) => value.as_object().ok_or_else(|| wrong(name, "must be an object"))?,
    };
    if strict && let Some(key) = inner.keys().find(|key| parts.iter().all(|(part, _)| part != key)) {
        return Err(wrong(name, format!("has the unknown field {key}")));
    }
    let [first, second] = parts.map(|(part, limit)| string(name, inner.get(part), limit).map(str::to_string));
    Ok([first?, second?])
}

impl AgentSettings {
    /// For the answers of a waja that may be newer: fields this version does not know are skipped.
    /// What it cannot hold is refused.
    pub fn read(value: &Value) -> Result<Self, String> {
        Self::parse(value, false).map_err(|wrong| wrong.to_string())
    }

    /// For a file and a form: a field that is not known is refused too.
    pub fn checked(value: &Value) -> Result<Self, Wrong> {
        Self::parse(value, true)
    }

    fn parse(value: &Value, strict: bool) -> Result<Self, Wrong> {
        let o = value
            .as_object()
            .ok_or_else(|| wrong("v", "the settings must be an object"))?;
        // First, so that a later version is told as that and not by one of its new fields.
        if o.get("v").and_then(Value::as_u64) != Some(1) {
            return Err(wrong("v", "must be 1"));
        }
        if strict && let Some(key) = o.keys().find(|key| !FIELDS.contains(&key.as_str())) {
            return Err(wrong(key, "is not a known field"));
        }

        let name = string("name", o.get("name"), usize::MAX)?.trim();
        if !(1..=40).contains(&name.chars().count()) {
            return Err(wrong("name", "must have 1 to 40 characters"));
        }
        if name.chars().any(|c| c == '@' || unseen(c)) {
            return Err(wrong("name", "must not hold @, a line break or an invisible character"));
        }
        let job = string("job", o.get("job"), 200)?;
        if job
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(wrong("job", "must be one line"));
        }

        let look = pair("look", o, [("face", 32), ("color", 32)], strict)?;
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if !look.iter().all(|word| word.chars().all(plain)) {
            return Err(wrong("look", "may hold only a-z, 0-9 and -"));
        }
        let [face, color] = look;
        let [id, effort] = pair("model", o, [("id", 200), ("effort", 32)], strict)?;

        let approve = match o.get("approve") {
            None => None,
            Some(value) => match value.as_str() {
                Some("") => None,
                Some("acceptEdits") => Some(PermissionMode::AcceptEdits),
                Some("default") => Some(PermissionMode::Manual),
                Some("plan") => Some(PermissionMode::Plan),
                _ => return Err(wrong("approve", r#"must be "", acceptEdits, default or plan"#)),
            },
        };
        let files = match o.get("files").map(Value::as_str) {
            None | Some(Some("edit")) => Files::Edit,
            Some(Some("read")) => Files::Read,
            Some(_) => return Err(wrong("files", "must be edit or read")),
        };
        let skills = match o.get("skills") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let bad = || wrong("skills", "must be a list of up to 100 names without /");
                let list = value.as_array().filter(|list| list.len() <= 100).ok_or_else(bad)?;
                let name = |value: &Value| value.as_str().filter(|name| !name.contains('/')).map(str::to_string);
                Some(list.iter().map(name).collect::<Option<_>>().ok_or_else(bad)?)
            }
        };
        let apps = match o.get("apps") {
            None => Object::new(),
            Some(value) => {
                let rule = |rule: &Value| matches!(rule.as_str(), Some("ask" | "off"));
                let app = |app: &Value| app.as_object().is_some_and(|tools| tools.values().all(rule));
                value
                    .as_object()
                    .filter(|apps| apps.values().all(app))
                    .ok_or_else(|| wrong("apps", "must hold for each app its tools as ask or off"))?
                    .clone()
            }
        };
        let memory = match o.get("memory") {
            None => true,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| wrong("memory", "must be true or false"))?,
        };
        let steps = match o.get("steps") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|steps| *steps > 0)
                    .ok_or_else(|| wrong("steps", "must be a number from 1"))?,
            ),
        };
        let runs = match o.get("runs").map(Value::as_str) {
            None => Runs::Waja,
            Some(Some("claude")) => Runs::Claude,
            Some(_) => return Err(wrong("runs", "must be claude, or left out")),
        };

        Ok(Self {
            name: name.into(),
            job: job.into(),
            look: Look { face, color },
            model: ModelChoice { id, effort },
            approve,
            files,
            skills,
            apps,
            memory,
            steps,
            runs,
        })
    }

    /// Every field, as the file and the form have them. `runs` is there only when it is not Waja, so that
    /// a version that does not know it still reads all other agents.
    pub fn value(&self) -> Value {
        let mut value = json!({
            "v": 1,
            "name": self.name,
            "job": self.job,
            "look": {"face": self.look.face, "color": self.look.color},
            "model": {"id": self.model.id, "effort": self.model.effort},
            "approve": self.approve.map_or("", PermissionMode::code),
            "files": self.files.code(),
            "skills": self.skills,
            "apps": self.apps,
            "memory": self.memory,
            "steps": self.steps,
        });
        if self.runs == Runs::Claude {
            value["runs"] = json!("claude");
        }
        value
    }
}

/// An agent in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentItem {
    pub id: String,
    pub settings: AgentSettings,
    /// Whether it comes with waja.
    pub builtin: bool,
    /// Whether one that comes with waja was changed.
    pub edited: bool,
    pub hidden: bool,
    /// How many notes of its memory wait for the user.
    pub waiting: u64,
    /// Why its files cannot be used.
    pub broken: Option<String>,
}

/// One note of the memory of an agent or of a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentNote {
    pub key: String,
    pub value: String,
    /// Whether the user still has to keep it.
    pub waiting: bool,
}

/// Everything about one agent. On the wire the fields of `item` stand beside the others.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentDetail {
    pub item: AgentItem,
    pub instructions: String,
    /// Of what was read; a change sends it back, so that it does not undo another one.
    pub hash: String,
    pub notes: Vec<AgentNote>,
    pub chats: u64,
    pub schedules: u64,
    /// How many rooms it is in.
    pub rooms: u64,
    /// The names of the rooms with others in them in which it answers what calls nobody.
    pub leads: Vec<String>,
    pub folder: String,
}

/// What `agent save` reads.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentSave {
    pub settings: AgentSettings,
    pub instructions: String,
    /// `None` for a new agent.
    pub hash: Option<String>,
}

/// A skill that an agent can be given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillItem {
    pub name: String,
    pub title: String,
    pub description: String,
    /// Whether it is in the folder of the user, who may change it.
    pub yours: bool,
}

impl AgentItem {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            id: text(kind, o, "id")?,
            settings: AgentSettings::read(field(kind, o, "settings")?).map_err(|e| format!("{kind}: {e}"))?,
            builtin: flag(kind, o, "builtin")?,
            edited: flag(kind, o, "edited")?,
            hidden: flag(kind, o, "hidden")?,
            waiting: number(kind, o, "waiting")?,
            broken: some_text(kind, o, "broken")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = json!({
            "id": self.id,
            "settings": self.settings.value(),
            "builtin": self.builtin,
            "edited": self.edited,
            "hidden": self.hidden,
            "waiting": self.waiting,
        });
        if let Some(broken) = &self.broken {
            body["broken"] = broken.as_str().into();
        }
        body
    }
}

impl AgentNote {
    /// Those in the field `notes`.
    pub(crate) fn list(kind: &str, o: &Object) -> Result<Vec<Self>, String> {
        let note = |value: &Value| {
            let o = value
                .as_object()
                .ok_or_else(|| format!("{kind}: notes must hold objects"))?;
            Ok::<_, String>(AgentNote {
                key: text(kind, o, "key")?,
                value: text(kind, o, "value")?,
                waiting: flag(kind, o, "waiting")?,
            })
        };
        let notes = field(kind, o, "notes")?
            .as_array()
            .ok_or_else(|| format!("{kind}: field notes must be an array"))?;
        notes.iter().map(note).collect()
    }

    pub(crate) fn value(&self) -> Value {
        json!({"key": self.key, "value": self.value, "waiting": self.waiting})
    }
}

impl AgentDetail {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            item: AgentItem::read(kind, o)?,
            instructions: text(kind, o, "instructions")?,
            hash: text(kind, o, "hash")?,
            notes: AgentNote::list(kind, o)?,
            chats: number(kind, o, "chats")?,
            schedules: number(kind, o, "schedules")?,
            rooms: some_number(kind, o, "rooms")?.unwrap_or(0),
            leads: match o.contains_key("leads") {
                true => texts(kind, o, "leads")?,
                false => Vec::new(),
            },
            folder: text(kind, o, "folder")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = self.item.value();
        body["instructions"] = self.instructions.as_str().into();
        body["hash"] = self.hash.as_str().into();
        body["notes"] = self.notes.iter().map(AgentNote::value).collect();
        body["chats"] = self.chats.into();
        body["schedules"] = self.schedules.into();
        if self.rooms > 0 {
            body["rooms"] = self.rooms.into();
        }
        if !self.leads.is_empty() {
            body["leads"] = self.leads.clone().into();
        }
        body["folder"] = self.folder.as_str().into();
        body
    }
}

impl AgentSave {
    /// The input of a form, so its settings are [`AgentSettings::checked`].
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "agent save";
        let o = value
            .as_object()
            .ok_or_else(|| format!("{kind}: the value must be an object"))?;
        Ok(Self {
            settings: AgentSettings::checked(field(kind, o, "settings")?).map_err(|wrong| wrong.to_string())?,
            instructions: text(kind, o, "instructions")?,
            hash: some_text(kind, o, "hash")?,
        })
    }

    pub fn value(&self) -> Value {
        let mut body = json!({"settings": self.settings.value(), "instructions": self.instructions});
        if let Some(hash) = &self.hash {
            body["hash"] = hash.as_str().into();
        }
        body
    }
}

impl SkillItem {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            name: text(kind, o, "name")?,
            title: text(kind, o, "title")?,
            description: text(kind, o, "description")?,
            yours: o.contains_key("yours") && flag(kind, o, "yours")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = json!({"name": self.name, "title": self.title, "description": self.description});
        if self.yours {
            body["yours"] = true.into();
        }
        body
    }
}
