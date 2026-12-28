//! What the user has set for a room beside who is in it. What is missing is as it is by itself, and what
//! cannot be read is never guessed.

use serde_json::Value;

use super::texts;
use crate::agents::Look;
use crate::{Object, put, word};

/// What the room does when an agent that another one has asked ends without an answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoReply {
    /// Who has asked goes on with what there is.
    #[default]
    GoOn,
    /// It is tried once more, and then the user is asked.
    Retry,
    /// The user is asked.
    Wait,
}
words!(NoReply {
    GoOn = "go_on",
    Retry = "retry",
    Wait = "wait",
});

/// Which agents of a room may use the browser of the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoomBrowser {
    #[default]
    Every,
    /// Only who answers when nobody is called.
    Lead,
    None,
}
words!(RoomBrowser {
    Every = "every",
    Lead = "lead",
    None = "none",
});

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomRules {
    /// What the room is for, in one line.
    pub title: String,
    /// What the user tells every agent of the room.
    pub instructions: String,
    /// `None`: the faces of the agents.
    pub look: Option<Look>,
    pub no_reply: NoReply,
    /// How many turns go on at the same time.
    pub at_once: u64,
    /// How many turns a message of the user may have.
    pub handoffs: u64,
    pub browser: RoomBrowser,
    /// Whether the agents keep notes of the room.
    pub memory: bool,
    /// Those beside its own.
    pub folders: Vec<String>,
}

impl Default for RoomRules {
    fn default() -> Self {
        Self {
            title: String::new(),
            instructions: String::new(),
            look: None,
            no_reply: NoReply::GoOn,
            at_once: Self::AT_ONCE,
            handoffs: 12,
            browser: RoomBrowser::Every,
            memory: false,
            folders: Vec::new(),
        }
    }
}

/// Another value for some of the rules. `None` leaves a rule as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomChange {
    pub title: Option<String>,
    pub instructions: Option<String>,
    pub look: Option<Option<Look>>,
    pub no_reply: Option<NoReply>,
    pub at_once: Option<u64>,
    pub handoffs: Option<u64>,
    pub browser: Option<RoomBrowser>,
    pub memory: Option<bool>,
    pub folders: Option<Vec<String>>,
}

impl RoomRules {
    /// The most characters of the title.
    pub const TITLE: usize = 80;
    /// The most bytes of the instructions.
    pub const INSTRUCTIONS: usize = 8 * 1024;
    /// The most folders beside its own.
    pub const FOLDERS: usize = 8;
    /// The most turns at the same time.
    pub const AT_ONCE: u64 = 4;
    /// What `handoffs` can be.
    pub const HANDOFFS: [u64; 5] = [4, 8, 12, 16, 24];

    /// Reads the rules that stand among other fields.
    pub fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let mut rules = Self::default();
        RoomChange::read(kind, o)?.makes(&mut rules);
        rules.check().map_err(|why| format!("{kind}: {why}"))?;
        Ok(rules)
    }

    /// Whether they can be kept, and why not.
    pub fn check(&self) -> Result<(), String> {
        let breaks = |text: &str| text.contains(char::is_control);
        let title = self.title.chars().count() <= Self::TITLE && !breaks(&self.title);
        let folder = |folder: &String| folder.starts_with('/') && !breaks(folder);
        let odd = |c: char| c.is_control() && !['\n', '\t'].contains(&c);
        let checks = [
            (
                title,
                format!("title is one line of at most {} characters", Self::TITLE),
            ),
            (
                self.instructions.len() <= Self::INSTRUCTIONS && !self.instructions.contains(odd),
                format!(
                    "instructions are plain text of at most {} KB",
                    Self::INSTRUCTIONS / 1024
                ),
            ),
            (
                (1..=Self::AT_ONCE).contains(&self.at_once),
                format!("at_once is 1 to {}", Self::AT_ONCE),
            ),
            (
                Self::HANDOFFS.contains(&self.handoffs),
                format!("handoffs is one of {:?}", Self::HANDOFFS),
            ),
            (
                self.folders.len() <= Self::FOLDERS && self.folders.iter().all(folder),
                format!("folders are at most {}, each a whole path", Self::FOLDERS),
            ),
        ];
        let wrong = checks.into_iter().find(|(is, _)| !is);
        wrong.map_or(Ok(()), |(_, why)| Err(why))
    }

    /// What has to change for these to become `other`.
    pub fn change_to(&self, other: &Self) -> RoomChange {
        fn differs<T: PartialEq + Clone>(own: &T, other: &T) -> Option<T> {
            (own != other).then(|| other.clone())
        }
        RoomChange {
            title: differs(&self.title, &other.title),
            instructions: differs(&self.instructions, &other.instructions),
            look: differs(&self.look, &other.look),
            no_reply: differs(&self.no_reply, &other.no_reply),
            at_once: differs(&self.at_once, &other.at_once),
            handoffs: differs(&self.handoffs, &other.handoffs),
            browser: differs(&self.browser, &other.browser),
            memory: differs(&self.memory, &other.memory),
            folders: differs(&self.folders, &other.folders),
        }
    }

    /// Puts those that are not as they are by themselves among other fields.
    pub fn write(&self, o: &mut Object) {
        Self::default().change_to(self).write(o);
    }
}

/// A field that may be missing. `null` is what the rule is by itself.
fn given<T: Default>(
    o: &Object,
    name: &str,
    by_itself: T,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<Option<T>, String> {
    match o.get(name) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(by_itself)),
        Some(_) => read().map(Some),
    }
}

impl RoomChange {
    pub fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let rules = RoomRules::default();
        let words = |name: &'static str| given(o, name, String::new(), || crate::text(kind, o, name));
        let count = |name: &'static str, by_itself| given(o, name, by_itself, || crate::number(kind, o, name));
        let look = || {
            let bad = || format!("{kind}: field look must have a face and a color");
            let look = o["look"].as_object().ok_or_else(bad)?;
            let part = |name| look.get(name).and_then(Value::as_str).map(str::to_string);
            let look = Look {
                face: part("face").ok_or_else(bad)?,
                color: part("color").ok_or_else(bad)?,
            };
            Ok(Some(look))
        };
        Ok(Self {
            title: words("title")?.map(|title| title.trim().to_string()),
            instructions: words("instructions")?.map(|text| text.replace("\r\n", "\n").trim().to_string()),
            look: given(o, "look", None, look)?,
            no_reply: given(o, "no_reply", rules.no_reply, || NoReply::read(kind, o, "no_reply"))?,
            at_once: count("at_once", rules.at_once)?,
            handoffs: count("handoffs", rules.handoffs)?,
            browser: given(o, "browser", rules.browser, || RoomBrowser::read(kind, o, "browser"))?,
            memory: given(o, "memory", rules.memory, || crate::query::flag(kind, o, "memory"))?,
            folders: given(o, "folders", Vec::new(), || texts(kind, o, "folders"))?,
        })
    }

    pub fn write(&self, o: &mut Object) {
        fn some<T, V: Into<Value>>(o: &mut Object, name: &str, value: &Option<T>, of: impl FnOnce(&T) -> V) {
            if let Some(value) = value {
                put(o, name, of(value));
            }
        }
        some(o, "title", &self.title, |text| text.as_str().to_string());
        some(o, "instructions", &self.instructions, |text| text.as_str().to_string());
        some(o, "look", &self.look, |look| match look {
            None => Value::Null,
            Some(look) => serde_json::json!({"face": look.face, "color": look.color}),
        });
        some(o, "no_reply", &self.no_reply, |rule| rule.code());
        some(o, "at_once", &self.at_once, |many| *many);
        some(o, "handoffs", &self.handoffs, |many| *many);
        some(o, "browser", &self.browser, |rule| rule.code());
        some(o, "memory", &self.memory, |is| *is);
        some(o, "folders", &self.folders, Clone::clone);
    }

    pub fn makes(self, rules: &mut RoomRules) {
        fn set<T>(rule: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *rule = value;
            }
        }
        set(&mut rules.title, self.title);
        set(&mut rules.instructions, self.instructions);
        set(&mut rules.look, self.look);
        set(&mut rules.no_reply, self.no_reply);
        set(&mut rules.at_once, self.at_once);
        set(&mut rules.handoffs, self.handoffs);
        set(&mut rules.browser, self.browser);
        set(&mut rules.memory, self.memory);
        set(&mut rules.folders, self.folders);
    }
}
