//! Tool calls written as text, for models and providers without function calling.
//!
//! The conversation is kept in the chat-completions tool format either way; this turns it into
//! plain messages on the way out and reads the calls out of the reply on the way back.

use std::io;
use std::sync::LazyLock;

use regex_lite::Regex;
use serde::Serialize;
use serde_json::ser::{Formatter, Serializer};
use serde_json::{Map, Value, json};
use waja_ai::Message;
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, config};
use waja_util::Result;
use waja_util::id::random_hex;

pub const TAG: &str = "<tool_call>";

static CALL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<tool_call>\s*(.*?)\s*(?:</tool_call>|$)").expect("the call pattern is valid"));

pub const PLUGIN: Plugin = Plugin { id: "tooltext", setup };

fn setup(_: &mut Setup) -> Result<()> {
    Ok(())
}

/// Python's `json.dumps` with `ensure_ascii=False`: `", "` between items, `": "` after a key.
struct Spaced;

impl Formatter for Spaced {
    fn begin_array_value<W: ?Sized + io::Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        if first { Ok(()) } else { w.write_all(b", ") }
    }

    fn begin_object_key<W: ?Sized + io::Write>(&mut self, w: &mut W, first: bool) -> io::Result<()> {
        if first { Ok(()) } else { w.write_all(b", ") }
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        w.write_all(b": ")
    }
}

fn json_text(value: &Value) -> String {
    let mut out = Vec::new();
    // A `Value` always serializes, and into memory.
    value
        .serialize(&mut Serializer::with_formatter(&mut out, Spaced))
        .expect("a JSON value serializes");
    String::from_utf8(out).expect("JSON text is UTF-8")
}

/// How the model is told to call tools: `prompts/tools.md` with the tools filled in.
pub fn prompt(app: &App, tools: &[Value]) -> Result<String> {
    let listed: Vec<String> = tools.iter().map(|tool| json_text(&tool["function"])).collect();
    Ok(config::prompt(app, "tools")?.replace("{tools}", &listed.join("\n")))
}

fn call_text(call: &Value) -> String {
    let function = &call["function"];
    let arguments = match &function["arguments"] {
        Value::Null => json!({}),
        Value::String(text) if text.is_empty() => json!({}),
        Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone())),
        other => other.clone(),
    };
    let name = function["name"].as_str().unwrap_or_default();
    let block = json!({"name": name, "arguments": arguments});
    format!("\n{TAG}\n{}\n</tool_call>", json_text(&block))
}

fn plain_message(role: &str, content: &str) -> Message {
    let mut message = Map::new();
    message.insert("role".into(), role.into());
    message.insert("content".into(), content.into());
    message
}

/// The conversation as plain messages: calls and results inside the text, the tools at the end of
/// the system prompt.
pub fn write(app: &App, messages: &[Message], tools: &[Value]) -> Result<Vec<Message>> {
    let mut plain = vec![plain_message("system", "")];
    for message in messages {
        let mut role = message.get("role").and_then(Value::as_str).unwrap_or_default();
        // User instructions, mode changes and attachments can arrive as text
        // parts. Keep them in text mode without serializing binary data.
        let mut content = match message.get("content") {
            Some(Value::Array(parts)) => parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        let calls = message.get("tool_calls").and_then(Value::as_array);
        content.extend(calls.into_iter().flatten().map(call_text));
        let response;
        if role == "tool" {
            response = format!("<tool_response>\n{content}\n</tool_response>");
            (role, content) = ("user", response);
        }
        let last = plain.last_mut().expect("plain starts with a system message");
        if last["role"] == role && role != "assistant" {
            // one system prompt, and results in one message
            let joined = format!("{}\n\n{content}", last["content"].as_str().unwrap_or_default());
            last.insert("content".into(), joined.trim().into());
        } else {
            plain.push(plain_message(role, &content));
        }
    }
    if !tools.is_empty() {
        let section = format!("\n\n<tools>\n{}\n</tools>", prompt(app, tools)?);
        let system = plain[0]["content"].as_str().unwrap_or_default().to_string();
        plain[0].insert("content".into(), (system + &section).into());
    }
    if plain[0]["content"] == "" {
        plain.remove(0);
    }
    Ok(plain)
}

fn parse(found: &str) -> (String, String) {
    let unknown = || (String::new(), "{}".to_string()); // answered as an unknown tool, which names the real ones
    let Ok(Value::Object(data)) = serde_json::from_str::<Value>(found) else {
        return unknown();
    };
    let Some(name) = data.get("name").and_then(Value::as_str) else {
        return unknown();
    };
    let arguments = match data.get("arguments").or_else(|| data.get("parameters")) {
        Some(Value::String(text)) => text.clone(),
        Some(value) => json_text(value),
        None => {
            // arguments beside the name
            let loose = data.iter().filter(|(key, _)| *key != "name");
            json_text(&Value::Object(loose.map(|(k, v)| (k.clone(), v.clone())).collect()))
        }
    };
    (name.to_string(), arguments)
}

/// The reply with the calls written in its text taken out into `tool_calls`.
pub fn read(mut reply: Message) -> Message {
    let content = reply
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let calls: Vec<Value> = CALL
        .captures_iter(&content)
        .map(|found| {
            let (name, arguments) = parse(&found[1]);
            let id = format!("call_{}", random_hex(4));
            json!({"id": id, "type": "function", "function": {"name": name, "arguments": arguments}})
        })
        .collect();
    reply.insert("content".into(), CALL.replace_all(&content, "").trim().into());
    if !calls.is_empty() {
        reply.insert("tool_calls".into(), Value::Array(calls));
    }
    reply
}

/// Passes a reply on as it arrives, up to where a tool call starts.
#[derive(Default)]
pub struct Visible {
    seen: String,
    shown: usize,
    called: bool,
}

impl Visible {
    pub fn new() -> Self {
        Self::default()
    }

    /// What may be shown now, and whether the call started with this piece.
    pub fn push(&mut self, piece: &str) -> (String, bool) {
        if self.called {
            return (String::new(), false);
        }
        self.seen.push_str(piece);
        let end = self.seen.find(TAG).unwrap_or_else(|| {
            // hold back an end that may become the tag
            let held = (1..TAG.len()).rev().find(|&n| self.seen.ends_with(&TAG[..n]));
            self.seen.len() - held.unwrap_or(0)
        });
        let text = self.seen.get(self.shown..end).unwrap_or_default().to_string();
        self.shown = self.shown.max(end);
        self.called = self.seen.contains(TAG);
        (text, self.called)
    }
}
