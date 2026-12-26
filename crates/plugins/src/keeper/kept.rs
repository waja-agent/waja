//! `keeper.json` in the home: how the app had each chat last, so that a scheduled round has the same
//! rights, and what became of the rounds. Only the keeper writes it. A file of a later version, or one
//! that cannot be read, is left as it is, and every chat then asks before it changes anything.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use waja_protocol::keeper::Ceiling;
use waja_protocol::{LastRound, Missed, PermissionMode, Permissions};
use waja_util::fs::write_atomic;

const VERSION: u64 = 1;

pub struct Kept {
    path: PathBuf,
    file: Map<String, Value>,
    /// Whether the file may be written.
    ours: bool,
}

impl Kept {
    pub fn read(home: &Path) -> Self {
        let path = home.join("keeper.json");
        let text = std::fs::read_to_string(&path);
        let missing = matches!(&text, Err(error) if error.kind() == std::io::ErrorKind::NotFound);
        let file = text.ok().and_then(|text| match serde_json::from_str(&text) {
            Ok(Value::Object(file)) if file.get("v") == Some(&VERSION.into()) => Some(file),
            _ => None,
        });
        Self {
            path,
            ours: missing || file.is_some(),
            file: file.unwrap_or_default(),
        }
    }

    fn chat(&self, chat: &str) -> &Value {
        self.file.get("chats").map_or(&Value::Null, |chats| &chats[chat])
    }

    /// Whether it asks before every call, and what else it may do.
    pub fn used(&self, chat: &str) -> (bool, Permissions) {
        self.known(chat).unwrap_or_else(|| {
            let careful = Permissions {
                mode: PermissionMode::Manual,
                ..Permissions::default()
            };
            (false, careful)
        })
    }

    /// The mode of that, when an app had the chat. One that asks before every call is told as the one that
    /// asks before every change, which lets no more happen.
    pub fn mode(&self, chat: &str) -> Option<PermissionMode> {
        let (every, permissions) = self.known(chat)?;
        let asks = every || permissions.always_ask;
        Some(if asks { PermissionMode::Manual } else { permissions.mode })
    }

    fn known(&self, chat: &str) -> Option<(bool, Permissions)> {
        let chat = self.chat(chat);
        let (every, written) = (chat["every"].as_bool()?, &chat["permissions"]);
        let read = Permissions::read(written);
        (normal(&read) == *written).then_some((every, read))
    }

    pub fn missed(&self, chat: &str) -> Option<Missed> {
        let missed = &self.chat(chat)["missed"];
        Some(Missed {
            at: missed["at"].as_i64()?,
            why: missed["why"].as_str()?.into(),
            on: None,
        })
    }

    pub fn last(&self, chat: &str) -> Option<LastRound> {
        let last = &self.chat(chat)["last"];
        Some(LastRound {
            at: last["at"].as_i64()?,
            tokens: last["tokens"].as_u64()?,
        })
    }

    pub fn limit(&self, chat: &str) -> Option<Ceiling> {
        Ceiling::of(self.chat(chat)["limit"]["why"].as_str()?)
    }

    /// The app has opened a chat with these rights.
    pub fn uses(&mut self, chat: &str, every: bool, permissions: &Permissions) {
        self.change(chat, |chat| {
            chat.insert("every".into(), every.into());
            chat.insert("permissions".into(), normal(permissions));
        });
    }

    /// A round did not go out.
    pub fn misses(&mut self, chat: &str, missed: &Missed) {
        self.change(chat, |chat| {
            chat.insert("missed".into(), json!({"at": missed.at, "why": missed.why}));
        });
    }

    /// A round went out.
    pub fn sends(&mut self, chat: &str, last: &LastRound) {
        self.change(chat, |chat| {
            chat.shift_remove("missed");
            chat.insert("last".into(), json!({"at": last.at, "tokens": last.tokens}));
        });
    }

    /// What stopped the last turn of a chat, and when; `None` once another one begins.
    pub fn limits(&mut self, chat: &str, limit: Option<(i64, Ceiling)>) {
        if limit.is_none() && self.limit(chat).is_none() {
            return;
        }
        self.change(chat, |chat| match limit {
            Some((at, why)) => _ = chat.insert("limit".into(), json!({"at": at, "why": why.name()})),
            None => _ = chat.shift_remove("limit"),
        });
    }

    /// Leaves out the chats that are not there any more.
    pub fn forget(&mut self, there: impl Fn(&str) -> bool) {
        let Some(Value::Object(chats)) = self.file.get_mut("chats") else {
            return;
        };
        let before = chats.len();
        chats.retain(|chat, _| there(chat));
        if chats.len() != before {
            self.write();
        }
    }

    fn change(&mut self, chat: &str, change: impl FnOnce(&mut Map<String, Value>)) {
        if !self.ours {
            return;
        }
        self.file.insert("v".into(), VERSION.into());
        let chats = object(self.file.entry("chats").or_insert(Value::Null));
        let chat = object(chats.entry(chat).or_insert(Value::Null));
        let before = chat.clone();
        change(chat);
        if *chat != before {
            self.write();
        }
    }

    /// What cannot be written now is with the next change; until then it holds for this keeper alone.
    fn write(&self) {
        if self.ours {
            let _ = write_atomic(
                &self.path,
                (Value::from(self.file.clone()).to_string() + "\n").as_bytes(),
            );
        }
    }
}

/// How rights are written: as they would be read again, which has to say the same. Reading takes the freest
/// mode for what is missing and passes over what it does not know, so whatever reads otherwise is not taken.
fn normal(permissions: &Permissions) -> Value {
    Permissions::read(&permissions.json()).json()
}

/// The object in a value, which becomes one when it is something else.
fn object(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    value.as_object_mut().expect("an object")
}
