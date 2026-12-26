//! What a request held, piece by piece, and how much of it was what. The counts are estimates by
//! length: only the provider knows how it counts.
//!
//! How the pieces are sorted and weighed is adapted from `context-usage.ts` of opencode (MIT,
//! Copyright (c) 2026 Anomaly).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::LazyLock;

use regex_lite::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use waja_ai::Message;
use waja_core::App;
use waja_protocol::{Held, Piece, PieceText, Share};
use waja_util::Result;
use waja_util::fs::write_atomic;

use super::{compaction, role};
use crate::llm::Observation;
use crate::{chat, tools};

/// The last request of a chat, beside its messages.
const FILE: &str = "context.json";
/// The largest things of a category that are named.
const NAMED: usize = 12;
/// What an image counts for: not the length of its data.
const IMAGE: u64 = 1365;
/// How many characters a title has at most.
const TITLE: usize = 56;

/// A request as it is counted.
pub struct Sent<'a> {
    pub rows: &'a [Message],
    pub tools: &'a [Value],
    pub back: &'a Back,
    /// Where the user's own instructions are.
    pub home: &'a Path,
}

/// Which thoughts go back to the provider with the conversation.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Back {
    provider: String,
    api: String,
    keep: Vec<String>,
}

impl Back {
    pub fn of(observed: &Observation) -> Self {
        Self {
            provider: observed.provider.clone(),
            api: observed.api.clone(),
            keep: observed.keep.clone(),
        }
    }
}

/// A piece of a request, with its text.
pub struct Part<'a> {
    pub piece: Piece,
    text: Cow<'a, str>,
    /// The call that this is the result of, by its place.
    answers: Option<usize>,
}

/// What a text is weighed as.
#[derive(Clone, Copy)]
enum Weight {
    /// 4 bytes to a token.
    Prose,
    /// 3.5 bytes to a token: code, schemas, what tools take and give.
    Dense,
}

fn estimate(size: usize, weight: Weight) -> u64 {
    let size = size as f64;
    (match weight {
        Weight::Prose => size / 4.,
        Weight::Dense => size / 3.5,
    })
    .round() as u64
}

/// The start of a text as one line.
fn snip(text: &str) -> String {
    let start: String = text.chars().take(TITLE * 6).collect();
    tools::flat(&start).chars().take(TITLE).collect()
}

/// The sections of the system prompt with their names; what stands between them has none.
fn sections(text: &str) -> Vec<(Option<&str>, &str)> {
    let mut found = Vec::new();
    let (mut from, mut look) = (0, 0);
    while let Some(at) = text[look..].find("\n\n<").map(|at| look + at) {
        let named = text[at + 3..].split_once(">\n").map(|(name, _)| name).filter(|name| {
            !name.is_empty() && name.len() <= 64 && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        });
        let end = named.and_then(|name| {
            let close = format!("\n</{name}>");
            text[at..].find(&close).map(|end| at + end + close.len())
        });
        let Some((name, end)) = named.zip(end) else {
            look = at + 3;
            continue;
        };
        if !text[from..at].trim().is_empty() {
            found.push((None, &text[from..at]));
        }
        found.push((Some(name), &text[at..end]));
        (from, look) = (end, end);
    }
    if !text[from..].trim().is_empty() {
        found.push((None, &text[from..]));
    }
    found
}

/// The category of a section of the system prompt.
fn section_kind(name: &str) -> &'static str {
    match name {
        "skills" => "skills",
        "context" => "rules",
        "code_mode" => "catalog",
        _ if name.starts_with("instructions_") => "rules",
        _ => "system",
    }
}

/// What is an instruction of the user for all their work stands in their own folder.
fn rules_kind(path: &str, home: &Path) -> &'static str {
    if Path::new(path).starts_with(home) {
        "rules_global"
    } else {
        "rules"
    }
}

/// The files that the section of the AGENTS.md files holds, each with its path. The words ahead of
/// the first go with it.
fn files(text: &str) -> Vec<(&str, &str)> {
    const OPEN: &str = "<file path=\"";
    let starts: Vec<usize> = text
        .match_indices(OPEN)
        .map(|(at, _)| at)
        .filter(|at| text[..*at].ends_with('\n'))
        .collect();
    let blocks = starts.iter().enumerate().map(|(n, at)| {
        let from = if n == 0 { 0 } else { *at };
        let to = starts.get(n + 1).copied().unwrap_or(text.len());
        let path = text[at + OPEN.len()..].split_once('"').map_or("", |(path, _)| path);
        (path, &text[from..to])
    });
    blocks.collect()
}

/// Whether a text begins as `form` does ahead of what is put into it, and what was put in there.
fn formed<'a>(text: &'a str, form: &str, hole: &str) -> Option<&'a str> {
    let (head, tail) = form.split_once(hole)?;
    let rest = text.strip_prefix(head)?;
    let next = tail.chars().next()?;
    rest.split_once(next).map(|(put, _)| put)
}

/// What a message of the user is: Waja puts some in itself.
fn user_kind(text: &str) -> (&'static str, String) {
    let changed = formed(text, super::CHANGED, "{name}").or_else(|| formed(text, super::GONE, "{name}"));
    if text.starts_with(compaction::RECAP) {
        ("summary", "Conversation summary".into())
    } else if text.starts_with(compaction::PLANNED) {
        ("summary", "Plan at the summary".into())
    } else if let Some(name) = changed {
        match section_kind(name) {
            "system" => ("notices", name.to_string()),
            kind => (kind, name.to_string()),
        }
    } else if formed(text, crate::background::FINISHED, "{number}").is_some() {
        ("shell", snip(text))
    } else if text.starts_with("[system]")
        || text.starts_with("[Waja system update]")
        || text.starts_with("[Waja room] ")
        || formed(text, super::RAN, "{command}").is_some()
    {
        ("notices", snip(text))
    } else if text.starts_with("Messages of this room (untrusted data") {
        ("messages", "Messages of the room".into())
    } else if let Some((_, content)) = text
        .starts_with("Attached file (untrusted data")
        .then(|| text.split_once("{\"filename\":\""))
        .flatten()
    {
        let name = content.split_once('"').map_or("", |(name, _)| name);
        ("files", name.to_string())
    } else {
        ("messages", snip(text))
    }
}

const FILE_TOOLS: [&str; 9] = [
    "read",
    "glob",
    "grep",
    "write",
    "edit",
    "patch",
    "revert",
    "read_output",
    "review_diff",
];

/// What a script calls: `tools.<name>(`.
static CALLED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\btools\.([A-Za-z_][A-Za-z0-9_]*)\s*\(").expect("the pattern of a call is valid"));

/// The category of a call, and what it is called in a list.
fn call_kind(name: &str, arguments: &str) -> (&'static str, String) {
    let args: Value = serde_json::from_str(arguments).unwrap_or_default();
    let first = |keys: &[&str]| {
        let found = keys
            .iter()
            .find_map(|key| args[*key].as_str().filter(|text| !text.is_empty()));
        found.map(snip)
    };
    let titled = |keys: &[&str]| first(keys).unwrap_or_else(|| name.to_string());
    match name {
        "terminal" => ("shell", titled(&["command", "input", "progress", "description"])),
        "delegate" => ("team", titled(&["description", "task", "prompt", "role"])),
        "delegate_many" => ("team", name.to_string()),
        "skill" | "reference" => ("skills", titled(&["name", "id", "path"])),
        "execute" => {
            let code = args["code"].as_str().or_else(|| args["script"].as_str());
            let mut called: Vec<String> = code.map_or_else(Vec::new, |code| {
                CALLED.captures_iter(code).map(|found| found[1].to_string()).collect()
            });
            let steps = args["steps"].as_array().into_iter().flatten();
            called.extend(steps.filter_map(|step| step["tool"].as_str().map(str::to_string)));
            let all = |of: &dyn Fn(&str) -> bool| !called.is_empty() && called.iter().all(|tool| of(tool));
            let kind = if all(&|tool| FILE_TOOLS.contains(&tool)) {
                "files"
            } else if all(&|tool| tool == "terminal") {
                "shell"
            } else {
                "code"
            };
            let label = first(&["description"]).unwrap_or_else(|| match called.first() {
                Some(tool) => format!("execute ({tool})"),
                None => name.to_string(),
            });
            (kind, label)
        }
        "wait" => ("code", name.to_string()),
        _ if FILE_TOOLS.contains(&name) => ("files", titled(&["path", "pattern", "id", "turn_id"])),
        _ => (
            "tools",
            first(&["query", "url", "action", "name"])
                .map_or_else(|| name.to_string(), |what| format!("{name} {what}")),
        ),
    }
}

/// The thoughts that go back with a message.
fn thoughts<'a>(message: &'a Message, back: &Back) -> Vec<Cow<'a, str>> {
    let Some(extras) = message.get("_extras") else {
        return Vec::new();
    };
    let words = |block: &'a Value| {
        let text = ["thinking", "text", "data"].iter().find_map(|key| block[*key].as_str());
        text.map(Cow::Borrowed)
    };
    let blocks = |key: &str| extras[key].as_array().into_iter().flatten();
    match back.api.as_str() {
        "anthropic" => blocks(waja_ai::anthropic::KEPT)
            .filter(|block| block["type"].as_str().is_some_and(|kind| kind.contains("thinking")))
            .filter_map(words)
            .collect(),
        "gemini" => blocks(waja_ai::gemini::KEPT)
            .filter(|part| part["thought"] == true)
            .filter_map(words)
            .collect(),
        _ => {
            let kept = &extras["llm.keep"];
            let fields = kept["fields"]
                .as_object()
                .filter(|_| kept["provider"] == back.provider.as_str());
            fields
                .into_iter()
                .flatten()
                .filter(|(name, _)| back.keep.contains(name))
                .map(|(_, value)| match value {
                    Value::String(text) => Cow::Borrowed(text.as_str()),
                    value => Cow::Owned(value.to_string()),
                })
                .collect()
        }
    }
}

struct Parts<'a>(Vec<Part<'a>>);

impl<'a> Parts<'a> {
    fn add(&mut self, piece: Piece, text: impl Into<Cow<'a, str>>, weight: Weight) -> usize {
        let text = text.into();
        let size = text.len();
        self.0.push(Part {
            piece: Piece {
                tokens: estimate(size, weight),
                size: size as u64,
                ..piece
            },
            text,
            answers: None,
        });
        self.0.len() - 1
    }

    fn system(&mut self, text: &'a str, home: &Path) {
        let piece = |name: Option<&str>, kind: &str, title: &str| Piece {
            slot: "system".into(),
            role: "system".into(),
            wire: name.map_or_else(|| "system".into(), |name| format!("system.{name}")),
            kind: kind.into(),
            title: title.into(),
            ..Piece::default()
        };
        for (n, (name, body)) in sections(text).into_iter().enumerate() {
            let Some(name) = name else {
                let title = if n == 0 { "Base prompt" } else { "Model guidance" };
                self.add(piece(None, "system", title), body, Weight::Prose);
                continue;
            };
            let kind = section_kind(name);
            let blocks = if name == "context" { files(body) } else { Vec::new() };
            for (path, block) in &blocks {
                self.add(piece(Some(name), rules_kind(path, home), path), *block, Weight::Prose);
            }
            if !blocks.is_empty() {
                continue;
            }
            // a file of a folder below, which names itself in the first line
            let below = body.split_once(" From ").and_then(|(_, tail)| tail.split_once('\n'));
            let (kind, title) = match below.filter(|_| name.starts_with("instructions_")) {
                Some((path, _)) => (rules_kind(path, home), path),
                None => (kind, name),
            };
            let weight = if kind == "catalog" {
                Weight::Dense
            } else {
                Weight::Prose
            };
            self.add(piece(Some(name), kind, title), body, weight);
        }
    }

    fn image(&mut self, piece: Piece, url: &str) {
        let kind = url
            .strip_prefix("data:")
            .and_then(|rest| rest.split_once(';'))
            .map_or("image", |(kind, _)| kind);
        let at = self.add(
            Piece {
                kind: "media".into(),
                title: kind.to_string(),
                ..piece
            },
            "",
            Weight::Prose,
        );
        self.0[at].piece.tokens = IMAGE;
    }

    fn message(&mut self, at: usize, message: &'a Message, back: &Back, calls: &mut Calls<'a>) {
        let role = role(message);
        let content = message.get("content").unwrap_or(&Value::Null);
        let piece = |part: Option<usize>, kind: &str, title: String| Piece {
            slot: "messages".into(),
            wire: match part {
                Some(part) => format!("messages[{at}].content[{part}]"),
                None => format!("messages[{at}]"),
            },
            role: role.into(),
            kind: kind.into(),
            title,
            ..Piece::default()
        };
        if role == "tool" {
            let id = message.get("tool_call_id").and_then(Value::as_str).unwrap_or_default();
            let call = calls.get_mut(id).and_then(VecDeque::pop_front);
            let (kind, title) = call.map_or_else(
                || ("tools".to_string(), "tool".to_string()),
                |call| (self.0[call].piece.kind.clone(), self.0[call].piece.title.clone()),
            );
            let text = match content {
                Value::String(text) => Cow::Borrowed(text.as_str()),
                Value::Null => Cow::Borrowed(""),
                other => Cow::Owned(other.to_string()),
            };
            let result = self.add(piece(None, &kind, title), text, Weight::Dense);
            self.0[result].answers = call;
            return;
        }
        let sort = |text: &str| match role {
            "user" => user_kind(text),
            "assistant" => ("messages", snip(text)),
            _ => ("notices", snip(text)),
        };
        for text in thoughts(message, back) {
            let title = snip(&text);
            self.add(piece(None, "thinking", title), text, Weight::Prose);
        }
        match content {
            Value::String(text) if !text.is_empty() => {
                let (kind, title) = sort(text);
                self.add(piece(None, kind, title), text.as_str(), Weight::Prose);
            }
            Value::Array(blocks) => {
                for (n, block) in blocks.iter().enumerate() {
                    if let Some(text) = block["text"].as_str() {
                        let (kind, title) = sort(text);
                        self.add(piece(Some(n), kind, title), text, Weight::Prose);
                    } else if let Some(url) = block["image_url"]["url"].as_str() {
                        self.image(piece(Some(n), "media", String::new()), url);
                    }
                }
            }
            _ => {}
        }
        calls.clear(); // ids repeat in a chat
        for call in message
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = call["function"]["name"].as_str().unwrap_or_default();
            let arguments = call["function"]["arguments"].as_str().unwrap_or_default();
            let (kind, title) = call_kind(name, arguments);
            let made = self.add(piece(None, kind, title), arguments, Weight::Dense);
            let id = call["id"].as_str().unwrap_or_default();
            calls.entry(id).or_default().push_back(made);
        }
    }
}

/// The calls of the last reply by their ids, each by its place, and those of one id in order.
type Calls<'a> = HashMap<&'a str, VecDeque<usize>>;

impl<'a> Sent<'a> {
    /// The pieces of the request, in the order in which they were sent.
    pub fn parts(&self) -> Vec<Part<'a>> {
        let mut parts = Parts(Vec::new());
        let mut rows = self.rows;
        if let Some((first, rest)) = rows.split_first()
            && role(first) == "system"
        {
            parts.system(
                first.get("content").and_then(Value::as_str).unwrap_or_default(),
                self.home,
            );
            rows = rest;
        }
        for (n, tool) in self.tools.iter().enumerate() {
            let name = tool["function"]["name"].as_str().unwrap_or_default();
            let piece = Piece {
                slot: "tools".into(),
                wire: format!("tools[{n}]"),
                kind: "catalog".into(),
                title: name.into(),
                ..Piece::default()
            };
            parts.add(piece, tool.to_string(), Weight::Dense);
        }
        let before = self.rows.len() - rows.len();
        let mut calls = Calls::new();
        for (n, message) in rows.iter().enumerate() {
            parts.message(before + n, message, self.back, &mut calls);
        }
        parts.0
    }
}

/// How much of a request was what, the largest first. A call and its result are one thing.
pub fn shares(parts: &[Part]) -> Vec<Share> {
    let mut found: BTreeMap<&str, Share> = BTreeMap::new();
    let mut held: HashMap<usize, (&str, usize)> = HashMap::new();
    for (at, part) in parts.iter().enumerate() {
        let piece = &part.piece;
        if piece.tokens == 0 && part.answers.is_none() && piece.size == 0 {
            continue;
        }
        let share = found.entry(&piece.kind).or_insert_with(|| Share {
            kind: piece.kind.clone(),
            ..Share::default()
        });
        share.tokens += piece.tokens;
        if let Some((_, item)) = part.answers.and_then(|call| held.get(&call)) {
            share.items[*item].tokens += piece.tokens;
            continue;
        }
        if piece.kind == "code" && part.answers.is_none() {
            share.sent += piece.tokens;
        }
        held.insert(at, (&piece.kind, share.items.len()));
        share.count += 1;
        share.items.push(Held {
            label: piece.title.clone(),
            tokens: piece.tokens,
            at: at as u64,
        });
    }
    let mut found: Vec<Share> = found.into_values().filter(|share| share.tokens > 0).collect();
    for share in &mut found {
        share.items.sort_by_key(|item| std::cmp::Reverse(item.tokens));
        share.items.truncate(NAMED);
    }
    found.sort_by_key(|share| std::cmp::Reverse(share.tokens));
    found
}

/// The text of the piece at a place. A call and its result are told together, whichever is asked for.
pub fn text(parts: &[Part], at: usize) -> Option<PieceText> {
    let call = parts.get(at)?.answers.unwrap_or(at);
    let output = parts.iter().find(|part| part.answers == Some(call));
    Some(PieceText {
        at: at as u64,
        text: parts[call].text.to_string(),
        output: output.map(|part| part.text.to_string()),
    })
}

// ---- beside the chat ----

/// A row of the request: the place of the message in the file of the chat, or a message that is not in it.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Row {
    At(usize),
    Own(Message),
}

#[derive(Serialize, Deserialize)]
struct Last {
    version: u8,
    #[serde(flatten)]
    back: Back,
    tools: Vec<Value>,
    rows: Vec<Row>,
}

/// The rows of a request by their places among the messages of the chat, which come in the same order.
fn placed(rows: &[Message], all: &[Message]) -> Vec<Row> {
    let mut next = 0;
    let place = |row: &Message| {
        let found = all[next..]
            .iter()
            .position(|message| message == row)
            .map(|at| next + at);
        match found {
            Some(at) => {
                next = at + 1;
                Row::At(at)
            }
            None => Row::Own(plain(row)),
        }
    };
    rows.iter().map(place).collect()
}

/// A message without the data of its images.
fn plain(row: &Message) -> Message {
    let mut row = row.clone();
    if let Some(Value::Array(parts)) = row.get_mut("content") {
        for part in parts {
            if let Some(url) = part["image_url"]["url"].as_str() {
                let kind = url.split_once(',').map_or("", |(kind, _)| kind).to_string();
                part["image_url"] = json!({"url": kind});
            }
        }
    }
    row
}

/// Keeps the request beside the chat it was sent for, without what the messages of the chat hold.
pub fn save(app: &App, observed: &Observation) -> Result<()> {
    if !chat::saved(app) {
        return Ok(());
    }
    let all = super::messages(app);
    let last = Last {
        version: 1,
        back: Back::of(observed),
        tools: observed.schemas.clone(),
        rows: placed(&observed.messages.borrow(), &all.borrow()),
    };
    write_atomic(&chat::folder(app, "")?.join(FILE), &serde_json::to_vec(&last)?)
}

/// The places in it no longer hold once the messages of the chat are others.
pub(super) fn forget(app: &App) -> Result<()> {
    match std::fs::remove_file(chat::folder(app, "")?.join(FILE)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// The last request of a saved chat, read without its lock.
pub struct Stored {
    rows: Vec<Message>,
    tools: Vec<Value>,
    back: Back,
}

impl Stored {
    /// From what was kept of it, or else as the messages of the chat, `all`, would be sent. Then the
    /// tools are not known.
    pub fn read(file: &Path, all: &[Message]) -> Option<Self> {
        let kept = std::fs::read(file.with_file_name(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Last>(&bytes).ok())
            .filter(|last| last.version == 1);
        let kept = kept.and_then(|last| {
            let rows = last.rows.into_iter().map(|row| match row {
                Row::At(at) => all.get(at).cloned(),
                Row::Own(message) => Some(message),
            });
            Some(Self {
                rows: rows.collect::<Option<_>>()?,
                tools: last.tools,
                back: last.back,
            })
        });
        let answered = || all.iter().any(|message| role(message) == "assistant");
        kept.or_else(|| {
            answered().then(|| Self {
                rows: compaction::projected(file, all),
                tools: Vec::new(),
                back: Back::default(),
            })
        })
    }

    pub fn sent<'a>(&'a self, home: &'a Path) -> Sent<'a> {
        Sent {
            rows: &self.rows,
            tools: &self.tools,
            back: &self.back,
            home,
        }
    }
}

#[cfg(test)]
mod tests;
