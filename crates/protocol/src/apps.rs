//! The apps of the user, which are MCP servers, and what is set for each of their tools.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::query::flag;
use crate::{Object, field, some_text, text};

/// An enum of words. What is not one of them is refused and never guessed: most of them say what is allowed.
macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$note:meta])* $variant:ident = $word:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum $name { $($(#[$note])* $variant),+ }

        impl $name {
            pub fn code(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }

            pub fn of(word: &str) -> Option<Self> {
                match word { $($word => Some(Self::$variant),)+ _ => None }
            }

            pub(crate) fn read(kind: &str, o: &Object, name: &str) -> Result<Self, String> {
                let word = text(kind, o, name)?;
                Self::of(&word).ok_or_else(|| format!("{kind}: field {name} holds the unknown word {word:?}"))
            }
        }
    };
}
pub(crate) use words;

words! {
    /// What the user has set for a tool of an app. The stricter one is the greater one.
    Level {
        Allow = "allow",
        Ask = "ask",
        Off = "off",
    }
}

words! {
    /// How an app lets Waja in.
    SignIn {
        Browser = "browser",
        /// With a key that the user makes there.
        Key = "key",
        None = "none",
    }
}

words! {
    AppState {
        /// It is not connected.
        Off = "off",
        Ready = "ready",
        /// It is connected, and the sign-in has run out.
        SignIn = "sign_in",
        Broken = "broken",
    }
}

words! {
    /// What is asked for before an app is used, all in one word.
    Asks {
        All = "all",
        /// All but those that Waja knows to only read.
        Writes = "writes",
        /// Some, though not every one that may change something.
        Part = "some",
        /// Nothing, as only those that read can be used.
        Reads = "reads",
        /// Nothing, and they may change something.
        Nothing = "none",
        /// No tool can be used.
        Off = "off",
    }
}

/// The same in English, for what comes with Waja.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Words {
    pub title: String,
    pub says: String,
}

/// An app in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppItem {
    /// The name of the server in the config.
    pub id: String,
    pub title: String,
    /// What it is for.
    pub says: String,
    pub english: Option<Words>,
    pub host: String,
    pub group: String,
    /// Whether it is in the list that comes with Waja, at the address that the list has.
    pub builtin: bool,
    pub sign_in: SignIn,
    pub state: AppState,
    /// What is wrong with one that is broken.
    pub why: Option<String>,
    /// `None` for one that is not connected, or whose rules cannot be read.
    pub asks: Option<Asks>,
    /// The ids of the agents that have it.
    pub agents: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppTool {
    pub name: String,
    pub title: String,
    /// In the words of the server.
    pub says: String,
    /// Whether Waja knows that it only reads. What the server says of that is not taken.
    pub reads: bool,
    pub level: Level,
}

/// Everything about one app. On the wire the fields of `item` stand beside the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppDetail {
    pub item: AppItem,
    pub tools: Vec<AppTool>,
    /// For a tool that comes later.
    pub other: Level,
    /// Unix seconds of when the tools were read from the server.
    pub seen: Option<i64>,
    /// The page of its maker that tells how to get in.
    pub help: Option<String>,
}

/// What `app set` reads. What is not in it stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppSet {
    pub tools: BTreeMap<String, Level>,
    pub other: Option<Level>,
    /// The agents that get it, and those that lose it.
    pub agents: BTreeMap<String, bool>,
}

/// The objects of the list `name`, each read by `read`.
pub(crate) fn each<T>(
    kind: &str,
    o: &Object,
    name: &str,
    read: impl Fn(&Object) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let wrong = || format!("{kind}: field {name} must be a list of objects");
    let list = field(kind, o, name)?.as_array().ok_or_else(wrong)?;
    list.iter()
        .map(|one| read(one.as_object().ok_or_else(wrong)?))
        .collect()
}

pub(crate) fn texts(kind: &str, o: &Object, name: &str) -> Result<Vec<String>, String> {
    let wrong = || format!("{kind}: field {name} must be a list of strings");
    let list = field(kind, o, name)?.as_array().ok_or_else(wrong)?;
    list.iter()
        .map(|one| one.as_str().map(str::to_string).ok_or_else(wrong))
        .collect()
}

pub(crate) fn body<'a>(kind: &str, value: &'a Value) -> Result<&'a Object, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{kind}: the value must be an object"))
}

impl Words {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Option<Self>, String> {
        let Some(words) = o.get("english") else { return Ok(None) };
        let words = body(kind, words)?;
        Ok(Some(Self {
            title: text(kind, words, "title")?,
            says: text(kind, words, "says")?,
        }))
    }

    pub(crate) fn value(&self) -> Value {
        json!({"title": self.title, "says": self.says})
    }
}

impl AppItem {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        Ok(Self {
            id: text(kind, o, "id")?,
            title: text(kind, o, "title")?,
            says: text(kind, o, "says")?,
            english: Words::read(kind, o)?,
            host: text(kind, o, "host")?,
            group: text(kind, o, "group")?,
            builtin: flag(kind, o, "builtin")?,
            sign_in: SignIn::read(kind, o, "sign_in")?,
            state: AppState::read(kind, o, "state")?,
            why: some_text(kind, o, "why")?,
            asks: o.get("asks").map(|_| Asks::read(kind, o, "asks")).transpose()?,
            agents: texts(kind, o, "agents")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = json!({
            "id": self.id,
            "title": self.title,
            "says": self.says,
            "host": self.host,
            "group": self.group,
            "builtin": self.builtin,
            "sign_in": self.sign_in.code(),
            "state": self.state.code(),
            "agents": self.agents,
        });
        if let Some(english) = &self.english {
            body["english"] = english.value();
        }
        if let Some(why) = &self.why {
            body["why"] = why.as_str().into();
        }
        if let Some(asks) = self.asks {
            body["asks"] = asks.code().into();
        }
        body
    }
}

impl AppDetail {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let tool = |o: &Object| {
            Ok(AppTool {
                name: text(kind, o, "name")?,
                title: text(kind, o, "title")?,
                says: text(kind, o, "says")?,
                reads: flag(kind, o, "reads")?,
                level: Level::read(kind, o, "level")?,
            })
        };
        let seen = o.get("seen").map(|seen| {
            seen.as_i64()
                .ok_or_else(|| format!("{kind}: field seen must be an integer"))
        });
        Ok(Self {
            item: AppItem::read(kind, o)?,
            tools: each(kind, o, "tools", tool)?,
            other: Level::read(kind, o, "other")?,
            seen: seen.transpose()?,
            help: some_text(kind, o, "help")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut body = self.item.value();
        body["tools"] = self
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "title": tool.title,
                    "says": tool.says,
                    "reads": tool.reads,
                    "level": tool.level.code(),
                })
            })
            .collect();
        body["other"] = self.other.code().into();
        if let Some(seen) = self.seen {
            body["seen"] = seen.into();
        }
        if let Some(help) = &self.help {
            body["help"] = help.as_str().into();
        }
        body
    }
}

impl AppSet {
    pub fn read(value: &Value) -> Result<Self, String> {
        let kind = "app set";
        let o = body(kind, value)?;
        let part = |name: &str| match o.get(name) {
            None => Ok(Object::new()),
            Some(part) => part
                .as_object()
                .cloned()
                .ok_or_else(|| format!("{kind}: field {name} must be an object")),
        };
        let level = |name: &str, value: &Value| {
            value
                .as_str()
                .and_then(Level::of)
                .ok_or_else(|| format!("{kind}: field {name} must hold allow, ask or off"))
        };
        Ok(Self {
            tools: part("tools")?
                .iter()
                .map(|(tool, value)| Ok((tool.clone(), level("tools", value)?)))
                .collect::<Result<_, String>>()?,
            other: o.get("other").map(|value| level("other", value)).transpose()?,
            agents: part("agents")?
                .iter()
                .map(|(id, has)| {
                    let has = has
                        .as_bool()
                        .ok_or_else(|| format!("{kind}: field agents must hold true or false"))?;
                    Ok((id.clone(), has))
                })
                .collect::<Result<_, String>>()?,
        })
    }

    pub fn value(&self) -> Value {
        let tools: Object = self
            .tools
            .iter()
            .map(|(tool, level)| (tool.clone(), level.code().into()))
            .collect();
        let mut body = json!({"tools": tools, "agents": self.agents});
        if let Some(other) = self.other {
            body["other"] = other.code().into();
        }
        body
    }
}
