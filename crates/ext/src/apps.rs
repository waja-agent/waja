//! The apps of the user: MCP servers of the personal config, and what the user has set for each of
//! their tools. `<home>/apps.json` keeps that per server and per address, so that a server which now leads
//! somewhere else starts anew.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde_json::{Map, Value, json};
use waja_core::assets::LIBRARY;
use waja_core::{App, paths};
use waja_protocol::{Level, SignIn};
use waja_util::fs::{read_optional, set_private, write_atomic};
use waja_util::hash::sha256_hex;
use waja_util::{Error, Result};

mod connect;
mod list;

pub use connect::{Connect, connect, disconnect, refresh};
pub use list::{all, detail, set};

const FILE: &str = "apps.json";

/// An app of the list that comes with Waja.
#[derive(Clone, Debug)]
pub struct Shipped {
    pub id: String,
    pub title: String,
    /// What it is for, in Thai and in English.
    pub says: [String; 2],
    pub group: String,
    pub url: String,
    pub sign_in: SignIn,
    /// The page of its maker that tells how to get in.
    pub docs: String,
    /// The tools that only read, as the documents of its maker tell. What the server says itself is not
    /// taken for that.
    pub reads: Vec<String>,
}

impl Default for Shipped {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            says: Default::default(),
            group: String::new(),
            url: String::new(),
            sign_in: SignIn::Browser,
            docs: String::new(),
            reads: Vec::new(),
        }
    }
}

/// The apps that come with Waja. The list is part of the program.
pub fn shipped() -> &'static [Shipped] {
    static ALL: LazyLock<Vec<Shipped>> = LazyLock::new(|| {
        let (_, text) = LIBRARY
            .iter()
            .find(|(name, _)| *name == "index.json")
            .unwrap_or(&("", ""));
        let index: Value = serde_json::from_str(text).unwrap_or_default();
        let apps = index["apps"].as_array().into_iter().flatten();
        apps.map(Shipped::read).collect()
    });
    &ALL
}

impl Shipped {
    fn read(app: &Value) -> Self {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        Self {
            id: text(&app["id"]),
            title: text(&app["title"]),
            says: [text(&app["says"]["th"]), text(&app["says"]["en"])],
            group: text(&app["group"]),
            url: text(&app["url"]),
            sign_in: app["sign_in"].as_str().and_then(SignIn::of).unwrap_or(SignIn::Browser),
            docs: text(&app["docs"]),
            reads: app["reads"].as_array().into_iter().flatten().map(text).collect(),
        }
    }
}

/// What is kept of one server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The [`address`] that all of this is for.
    at: String,
    pub levels: BTreeMap<String, Level>,
    /// For a tool that is not known yet.
    pub other: Option<Level>,
    /// What the server offered when it was asked last.
    pub seen: Option<Seen>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    /// Unix seconds.
    pub at: i64,
    pub tools: Vec<SeenTool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenTool {
    pub name: String,
    pub title: String,
    pub says: String,
}

/// What is set for every app.
pub struct Apps {
    entries: BTreeMap<String, Entry>,
    known: Cow<'static, [Shipped]>,
}

/// Whether a server that is not strict about names could take one for the other.
pub(crate) fn alike(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Where a server is. One on this computer is known by its command.
pub fn address(spec: &Value) -> String {
    if spec["type"] == "local" {
        return format!("local:{}", sha256_hex(spec["command"].to_string().as_bytes()));
    }
    spec["url"]
        .as_str()
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_string()
}

fn unreadable(why: impl std::fmt::Display) -> Error {
    Error::Runtime(format!(
        "The rules for apps in {FILE} cannot be read, so no app is used: {why}"
    ))
}

impl Apps {
    /// Without the file nothing is set. One that cannot be read is an error: what the user has switched off
    /// must not come back.
    pub fn read(app: &App) -> Result<Apps> {
        match read_optional(&app.home().join(FILE)).map_err(unreadable)? {
            Some(text) => Self::parse(&text, shipped()),
            None => Ok(Apps {
                entries: BTreeMap::new(),
                known: shipped().into(),
            }),
        }
    }

    pub fn parse(text: &str, known: impl Into<Cow<'static, [Shipped]>>) -> Result<Apps> {
        let value: Value = serde_json::from_str(text).map_err(unreadable)?;
        if value["v"] != 1 {
            return Err(unreadable("it is of another version"));
        }
        let entries = value["apps"]
            .as_object()
            .ok_or_else(|| unreadable("it holds no apps"))?;
        let entries = entries.iter().map(|(name, entry)| {
            Ok((
                name.clone(),
                Entry::read(entry).map_err(|why| unreadable(format!("{name}: {why}")))?,
            ))
        });
        Ok(Apps {
            entries: entries.collect::<Result<_>>()?,
            known: known.into(),
        })
    }

    /// What is kept for this server at this address.
    pub fn entry(&self, server: &str, address: &str) -> Option<&Entry> {
        self.entries.get(server).filter(|entry| entry.at == address)
    }

    /// Whether a server of this name was at another address when it was there last.
    fn was_elsewhere(&self, server: &str, address: &str) -> bool {
        self.entries.get(server).is_some_and(|entry| entry.at != address)
    }

    /// What the user has set, then what Waja knows to read, then what is set for all others, then to ask.
    pub fn level(&self, server: &str, address: &str, tool: &str) -> Level {
        let set = self.entry(server, address).map(|entry| &entry.levels);
        if let Some(level) = set.and_then(|set| set.get(tool)) {
            return *level;
        }
        let level = match self.reads(server, address, tool) {
            true => Level::Allow,
            false => self.other(server, address),
        };
        let alike = set.into_iter().flatten().filter(|(name, _)| alike(name, tool));
        alike.map(|(_, set)| *set).fold(level, Level::max)
    }

    /// For a tool that is not known yet.
    pub fn other(&self, server: &str, address: &str) -> Level {
        self.entry(server, address)
            .and_then(|entry| entry.other)
            .unwrap_or(Level::Ask)
    }

    /// Whether Waja knows that a tool only reads.
    pub fn reads(&self, server: &str, address: &str, tool: &str) -> bool {
        self.known(server, address)
            .is_some_and(|app| app.reads.iter().any(|name| name == tool))
    }

    /// The app of the list that this server is.
    pub fn known(&self, server: &str, address: &str) -> Option<&Shipped> {
        self.known
            .iter()
            .find(|app| app.id == server && app.url.trim_end_matches('/') == address)
    }
}

/// Changes what is kept for a server at this address. What was kept for another address is dropped.
pub fn change(app: &App, server: &str, address: &str, edit: impl FnOnce(&mut Entry) -> Result<()>) -> Result<()> {
    let _lock = paths::locked(app)?;
    let mut apps = Apps::read(app)?;
    let mut entry = apps.entry(server, address).cloned().unwrap_or_else(|| Entry {
        at: address.into(),
        ..Default::default()
    });
    edit(&mut entry)?;
    apps.entries.insert(server.into(), entry);
    let entries: Map<String, Value> = apps
        .entries
        .iter()
        .map(|(name, entry)| (name.clone(), entry.value()))
        .collect();
    let file = app.home().join(FILE);
    write_atomic(
        &file,
        serde_json::to_string_pretty(&json!({"v": 1, "apps": entries}))?.as_bytes(),
    )?;
    set_private(&file)
}

impl Entry {
    fn read(value: &Value) -> std::result::Result<Self, String> {
        let o = value.as_object().ok_or("it is no object")?;
        if let Some(name) = o
            .keys()
            .find(|name| !["at", "levels", "other", "seen"].contains(&name.as_str()))
        {
            return Err(format!("it holds the unknown field {name}"));
        }
        let level = |value: &Value| {
            value
                .as_str()
                .and_then(Level::of)
                .ok_or("a level is not allow, ask or off")
        };
        let levels = match o.get("levels") {
            None => BTreeMap::new(),
            Some(levels) => levels
                .as_object()
                .ok_or("levels is no object")?
                .iter()
                .map(|(tool, value)| Ok((tool.clone(), level(value)?)))
                .collect::<std::result::Result<_, &str>>()?,
        };
        Ok(Self {
            at: o.get("at").and_then(Value::as_str).ok_or("it has no address")?.into(),
            levels,
            other: o.get("other").map(level).transpose()?,
            seen: o.get("seen").and_then(Seen::read),
        })
    }

    fn value(&self) -> Value {
        let mut body = json!({"at": self.at});
        if !self.levels.is_empty() {
            body["levels"] = self
                .levels
                .iter()
                .map(|(tool, level)| (tool.clone(), Value::from(level.code())))
                .collect::<Map<_, _>>()
                .into();
        }
        if let Some(other) = self.other {
            body["other"] = other.code().into();
        }
        if let Some(seen) = &self.seen {
            let tools = seen.tools.iter();
            let tools = tools.map(|tool| json!({"name": tool.name, "title": tool.title, "says": tool.says}));
            body["seen"] = json!({"at": seen.at, "tools": tools.collect::<Vec<_>>()});
        }
        body
    }
}

impl Seen {
    /// It is only shown, so one that is not whole counts as none.
    fn read(value: &Value) -> Option<Self> {
        let tools = value["tools"].as_array()?.iter().map(|tool| {
            Some(SeenTool {
                name: tool["name"].as_str()?.into(),
                title: tool["title"].as_str()?.into(),
                says: tool["says"].as_str()?.into(),
            })
        });
        Some(Self {
            at: value["at"].as_i64()?,
            tools: tools.collect::<Option<_>>()?,
        })
    }
}
