//! The chat-completions protocol: `POST /chat/completions`, streamed.

use serde_json::{Map, Value, json};

use crate::decode::{Decoder, Finished, Protocol, Request, StreamEvent, passing};
use crate::error::{LlmError, LlmErrorKind, Message};

pub struct Chat;

/// The messages without their `_extras`, which belong to the extensions and to no provider.
pub fn plain(messages: &[Message]) -> Vec<Message> {
    messages
        .iter()
        .map(|message| {
            message
                .iter()
                .filter(|(key, _)| key.as_str() != "_extras")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect()
        })
        .collect()
}

/// What a provider that keeps fields said, per message: `{"provider": .., "fields": {..}}`.
const KEEP: &str = "llm.keep";

/// The messages as the provider gets them: without `_extras`, with the kept fields of its own
/// earlier replies, and with the cache marker when the provider takes one.
fn wire_messages(request: &Request) -> Vec<Message> {
    let mut messages = plain(request.messages);
    for (wire, original) in messages.iter_mut().zip(request.messages) {
        let kept = original.get("_extras").and_then(|extras| extras.get(KEEP));
        let Some(kept) = kept.filter(|kept| kept["provider"] == request.provider) else {
            continue;
        };
        for (name, value) in kept["fields"].as_object().into_iter().flatten() {
            if request.keep.contains(name) {
                wire.insert(name.clone(), value.clone());
            }
        }
    }
    if request.cache == "cache_control" {
        let first = messages
            .iter()
            .position(|m| m.get("role").and_then(Value::as_str) == Some("system"));
        let last = messages.len().checked_sub(1);
        let mut marked: Vec<usize> = first.into_iter().chain(last).collect();
        marked.dedup();
        for at in marked {
            mark_cache(&mut messages[at]);
        }
    }
    messages
}

/// Puts `cache_control` on the last block of a message; a text becomes one block. A message
/// without content is left alone. The text of a tool result stays a text, with the marker beside it:
/// the next request sends it without the marker, and a gateway that caches what it has read finds it
/// again only in the same form.
fn mark_cache(message: &mut Message) {
    let mark = json!({"type": "ephemeral"});
    let tool = message.get("role").and_then(Value::as_str) == Some("tool");
    match message.get_mut("content") {
        Some(Value::String(text)) if tool && !text.is_empty() => {
            message.insert("cache_control".into(), mark);
        }
        Some(Value::String(text)) if !text.is_empty() => {
            let block = json!({"type": "text", "text": text.as_str(), "cache_control": mark});
            message.insert("content".into(), Value::Array(vec![block]));
        }
        Some(Value::Array(blocks)) => {
            if let Some(Value::Object(block)) = blocks.last_mut() {
                block.insert("cache_control".into(), mark);
            }
        }
        _ => {}
    }
}

impl Protocol for Chat {
    fn path(&self, _request: &Request) -> String {
        "/chat/completions".to_string()
    }

    fn encode(&self, request: &Request) -> Result<Value, LlmError> {
        let mut wire = Map::new();
        wire.insert("model".into(), json!(request.model));
        wire.insert(
            "messages".into(),
            Value::Array(wire_messages(request).into_iter().map(Value::Object).collect()),
        );
        wire.insert("stream".into(), json!(true));
        wire.insert("stream_options".into(), json!({"include_usage": true}));
        if !request.tools.is_empty() {
            wire.insert("tools".into(), Value::Array(request.tools.to_vec()));
        }
        for (key, value) in request.body {
            wire.insert(key.clone(), value.clone());
        }
        Ok(Value::Object(wire))
    }

    fn decoder(&self, request: &Request) -> Box<dyn Decoder> {
        Box::new(ChatDecoder::new(request.provider, request.keep))
    }
}

struct ChatDecoder {
    provider: String,
    content: String,
    reasoning: String,
    calls: Vec<Value>,
    usage: Map<String, Value>,
    /// The fields to keep, and what has come of them so far.
    keep: Vec<String>,
    kept: Map<String, Value>,
    truncated: bool,
}

/// Adds a piece of a kept field: lists join, strings join, any other value replaces.
fn join_piece(have: &mut Value, piece: &Value) {
    match (have, piece) {
        (Value::Array(have), Value::Array(piece)) => have.extend(piece.iter().cloned()),
        (Value::String(have), Value::String(piece)) => have.push_str(piece),
        (have, piece) => *have = piece.clone(),
    }
}

/// Neighbouring `thinking` blocks as one: their text joined, the last signature that is not
/// empty. Blocks of another kind stay whole.
fn merge_thinking(blocks: &[Value]) -> Vec<Value> {
    let is_thinking = |block: &Value| block.get("type").and_then(Value::as_str) == Some("thinking");
    let mut merged: Vec<Value> = Vec::new();
    for block in blocks {
        if let (true, Some(last)) = (is_thinking(block), merged.last_mut().filter(|last| is_thinking(last))) {
            let more = block.get("thinking").and_then(Value::as_str).unwrap_or("");
            let text = format!("{}{more}", last.get("thinking").and_then(Value::as_str).unwrap_or(""));
            last["thinking"] = Value::String(text);
            if let Some(signature) = block
                .get("signature")
                .filter(|s| s.as_str().is_some_and(|s| !s.is_empty()))
            {
                last["signature"] = signature.clone();
            }
        } else {
            merged.push(block.clone());
        }
    }
    merged
}

impl ChatDecoder {
    fn new(provider: &str, keep: &[String]) -> Self {
        ChatDecoder {
            provider: provider.to_string(),
            content: String::new(),
            reasoning: String::new(),
            calls: Vec::new(),
            usage: Map::new(),
            keep: keep.to_vec(),
            kept: Map::new(),
            truncated: false,
        }
    }

    fn failure(&self, error: &Value) -> LlmError {
        let code = error.get("code").and_then(Value::as_i64).filter(|_| error.is_object());
        let kind = match code {
            Some(code) if u16::try_from(code).is_ok_and(passing) => LlmErrorKind::Unavailable,
            _ => LlmErrorKind::Rejected,
        };
        let text = match error {
            Value::String(text) => text.clone(),
            _ => match error.get("message").and_then(Value::as_str) {
                Some(message) => message.to_string(),
                None => error.to_string(),
            },
        };
        let mut failure = LlmError::new(kind, format!("{}: {text}", self.provider));
        failure.status = code.and_then(|code| u16::try_from(code).ok());
        failure
    }

    /// Applies one piece of a tool call; a call arrives whole or in pieces that name its index.
    fn call_piece(&mut self, piece: &Value) {
        let len = self.calls.len();
        let index = piece.get("index").and_then(Value::as_u64);
        let at = match index {
            Some(index) if (index as usize) < len => index as usize,
            _ => {
                self.calls.push(json!({
                    "id": "",
                    "type": "function",
                    "function": {"name": "", "arguments": ""},
                }));
                len
            }
        };
        let call = &mut self.calls[at];
        let function = piece.get("function");
        let text = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or("").to_string();
        let given = text(piece.get("id"));
        let id = if !given.is_empty() {
            given
        } else if !call["id"].as_str().unwrap_or("").is_empty() {
            call["id"].as_str().unwrap_or("").to_string()
        } else {
            format!("call_{}", self.calls.len())
        };
        let call = &mut self.calls[at];
        call["id"] = Value::String(id);
        for (key, piece_text) in [
            ("name", text(function.and_then(|f| f.get("name")))),
            ("arguments", text(function.and_then(|f| f.get("arguments")))),
        ] {
            if let Some(Value::String(have)) = call["function"].get_mut(key) {
                have.push_str(&piece_text);
            }
        }
    }
}

pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::Bool(true) => true,
    }
}

impl Decoder for ChatDecoder {
    fn push(&mut self, data: &str) -> Result<Vec<StreamEvent>, LlmError> {
        let event: Value = serde_json::from_str(data).map_err(|_| {
            let shown: String = data.chars().take(120).collect();
            LlmError::new(
                LlmErrorKind::Rejected,
                format!("{} sent what is not JSON: {shown}", self.provider),
            )
        })?;
        let Some(event) = event.as_object() else {
            return Ok(Vec::new());
        };
        if let Some(error) = event.get("error").filter(|e| truthy(e)) {
            return Err(self.failure(error));
        }
        if let Some(usage) = event.get("usage").and_then(Value::as_object) {
            for (key, value) in usage {
                self.usage.insert(key.clone(), value.clone());
            }
        }
        let mut events = Vec::new();
        let choices = event.get("choices").and_then(Value::as_array);
        for choice in choices.into_iter().flatten() {
            self.truncated |= choice.get("finish_reason").and_then(Value::as_str) == Some("length");
            let Some(delta) = choice.get("delta").and_then(Value::as_object) else {
                continue;
            };
            let piece = ["reasoning_content", "reasoning"]
                .iter()
                .find_map(|key| delta.get(*key).and_then(Value::as_str))
                .unwrap_or("");
            if !piece.is_empty() {
                self.reasoning.push_str(piece);
                events.push(StreamEvent::ReasoningDelta(piece.to_string()));
            }
            let text = delta.get("content").and_then(Value::as_str).unwrap_or("");
            // A reply does not start with white space.
            let text = if self.content.is_empty() {
                text.trim_start()
            } else {
                text
            };
            if !text.is_empty() {
                self.content.push_str(text);
                events.push(StreamEvent::TextDelta(text.to_string()));
            }
            for name in &self.keep {
                if let Some(piece) = delta.get(name).filter(|piece| !piece.is_null()) {
                    match self.kept.get_mut(name) {
                        Some(have) => join_piece(have, piece),
                        None => {
                            self.kept.insert(name.clone(), piece.clone());
                        }
                    }
                }
            }
            for piece in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
                events.push(StreamEvent::ToolCallDelta);
                self.call_piece(piece);
            }
        }
        Ok(events)
    }

    fn finish(&mut self) -> Result<Finished, LlmError> {
        let mut message = Message::new();
        message.insert("role".into(), json!("assistant"));
        message.insert("content".into(), json!(self.content));
        if !self.calls.is_empty() {
            message.insert("tool_calls".into(), Value::Array(self.calls.clone()));
        }
        let mut extras = Map::new();
        if !self.reasoning.trim().is_empty() {
            extras.insert("llm.reasoning".into(), json!(self.reasoning.trim()));
        }
        if !self.kept.is_empty() {
            let fields: Map<String, Value> = self
                .kept
                .iter()
                .map(|(name, value)| match value {
                    Value::Array(blocks) => (name.clone(), Value::Array(merge_thinking(blocks))),
                    other => (name.clone(), other.clone()),
                })
                .collect();
            extras.insert(KEEP.into(), json!({"provider": self.provider, "fields": fields}));
        }
        if !extras.is_empty() {
            message.insert("_extras".into(), Value::Object(extras));
        }
        Ok(Finished {
            message,
            usage: self.usage.clone(),
            truncated: self.truncated,
        })
    }
}
