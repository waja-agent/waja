//! The Messages API of Anthropic: `POST /messages`, streamed.
//!
//! Messages are chat-completions messages; they are turned into the user and assistant turns of
//! the API. The thinking of a reply stays in `_extras` under [`KEPT`], as the blocks came, and
//! goes back with the conversation.

use serde_json::{Map, Value, json};

use crate::decode::{Decoder, Finished, Protocol, Request, StreamEvent};
use crate::error::{LlmError, LlmErrorKind, Message};

pub struct Anthropic;

/// The `_extras` key that holds the content blocks of a reply the model thought for.
pub const KEPT: &str = "anthropic.content";

/// Errors inside a stream that another try can get past.
const PASSING: [&str; 4] = ["overloaded_error", "api_error", "rate_limit_error", "timeout_error"];

/// A count of tokens: a positive whole number.
pub fn whole(value: &Value) -> Option<u64> {
    let number = value.as_u64().or_else(|| {
        let float = value.as_f64()?;
        (float.fract() == 0.0 && (0.0..1e15).contains(&float)).then_some(float as u64)
    });
    number.filter(|number| *number > 0)
}

/// The arguments of a tool call as the object the API wants; empty when the model wrote none
/// that can be read.
fn given(arguments: &Value) -> Value {
    let found = match arguments {
        Value::String(text) if text.trim().is_empty() => None,
        Value::String(text) => serde_json::from_str::<Value>(text).ok(),
        other => Some(other.clone()),
    };
    found.filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// A content part of a message the way the Messages API names it.
fn block(part: &Value) -> Value {
    if part.get("type").and_then(Value::as_str) != Some("image_url") {
        return part.clone();
    }
    let url = part["image_url"]["url"].as_str().unwrap_or_default();
    match url.strip_prefix("data:") {
        Some(rest) => {
            let (media, data) = rest.split_once(";base64,").unwrap_or((rest, ""));
            json!({"type": "image", "source": {"type": "base64", "media_type": media, "data": data}})
        }
        None => json!({"type": "image", "source": {"type": "url", "url": url}}),
    }
}

/// The blocks of the content of a message; an empty text has none.
fn blocks(content: Option<&Value>) -> Vec<Value> {
    match content {
        Some(Value::String(text)) if !text.is_empty() => vec![json!({"type": "text", "text": text})],
        Some(Value::Array(parts)) => parts.iter().map(block).collect(),
        _ => Vec::new(),
    }
}

fn is_result(block: &Value) -> bool {
    block.get("type").and_then(Value::as_str) == Some("tool_result")
}

/// The conversation behind its system prompt as turns of the API: user and assistant by turns,
/// results with the user, results before any other block of a turn.
fn turns(messages: &[Message]) -> Vec<Value> {
    let mut found: Vec<(String, Vec<Value>)> = Vec::new();
    for message in messages {
        let role = message.get("role").and_then(Value::as_str).unwrap_or_default();
        let mut parts = blocks(message.get("content"));
        let mut role = role.to_string();
        if role == "tool" {
            role = "user".to_string();
            let mut result = json!({"type": "tool_result", "tool_use_id": message.get("tool_call_id").cloned().unwrap_or(Value::Null)});
            if !parts.is_empty() {
                result["content"] = Value::Array(parts);
            }
            parts = vec![result];
        }
        for call in message
            .get("tool_calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let function = &call["function"];
            parts.push(json!({
                "type": "tool_use",
                "id": call["id"],
                "name": function["name"],
                "input": given(&function["arguments"]),
            }));
        }
        let kept = message
            .get("_extras")
            .and_then(|extras| extras.get(KEPT))
            .and_then(Value::as_array)
            .filter(|kept| !kept.is_empty());
        if let Some(kept) = kept {
            parts = kept.clone();
        }
        if role == "system" || parts.is_empty() {
            continue;
        }
        match found.last_mut() {
            Some((last, have)) if *last == role => have.extend(parts),
            _ => found.push((role, parts)),
        }
    }
    found
        .into_iter()
        .map(|(role, mut parts)| {
            if role == "user" {
                parts.sort_by_key(|part| !is_result(part)); // stable: the order is kept otherwise
            }
            json!({"role": role, "content": parts})
        })
        .collect()
}

/// The text of the system messages, joined by a blank line.
fn system(messages: &[Message]) -> String {
    let texts: Vec<String> = messages
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
        .map(|message| match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n\n"),
            _ => String::new(),
        })
        .collect();
    texts.join("\n\n")
}

impl Protocol for Anthropic {
    fn path(&self, _request: &Request) -> String {
        "/messages".to_string()
    }

    fn encode(&self, request: &Request) -> Result<Value, LlmError> {
        let own = request.body.get("max_tokens");
        if own.is_some_and(|own| whole(own).is_none()) || (own.is_none() && request.max_tokens.is_none()) {
            return Err(LlmError::new(
                LlmErrorKind::Rejected,
                format!("{}: the request has no max_tokens", request.provider),
            ));
        }
        let mut wire = Map::new();
        wire.insert("model".into(), json!(request.model));
        if let Some(max_tokens) = request.max_tokens {
            wire.insert("max_tokens".into(), json!(max_tokens));
        }
        wire.insert("messages".into(), Value::Array(turns(request.messages)));
        wire.insert("stream".into(), json!(true));
        let system = system(request.messages);
        if !system.is_empty() {
            wire.insert("system".into(), json!(system));
        }
        if !request.tools.is_empty() {
            let tools = request.tools.iter().map(|tool| {
                let function = &tool["function"];
                json!({
                    "name": function["name"],
                    "description": function.get("description").cloned().unwrap_or_else(|| json!("")),
                    "input_schema": function.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object"})),
                })
            });
            wire.insert("tools".into(), Value::Array(tools.collect()));
        }
        // what was sent before is read from the cache
        wire.insert("cache_control".into(), json!({"type": "ephemeral"}));
        for (key, value) in request.body {
            wire.insert(key.clone(), value.clone());
        }
        Ok(Value::Object(wire))
    }

    fn decoder(&self, request: &Request) -> Box<dyn Decoder> {
        Box::new(AnthropicDecoder::new(request.provider))
    }
}

/// A content block as it came, with the arguments of a tool call as the text that came.
struct Collected {
    block: Value,
    input: String,
}

struct AnthropicDecoder {
    provider: String,
    content: String,
    blocks: Vec<Collected>,
    /// The counts the API gave: `input_tokens`, `output_tokens` and the two of the cache.
    counted: Map<String, Value>,
    truncated: bool,
}

impl AnthropicDecoder {
    fn new(provider: &str) -> Self {
        AnthropicDecoder {
            provider: provider.to_string(),
            content: String::new(),
            blocks: Vec::new(),
            counted: Map::new(),
            truncated: false,
        }
    }

    fn rejected(&self, text: &str) -> LlmError {
        LlmError::new(LlmErrorKind::Rejected, format!("{}: {text}", self.provider))
    }

    fn failure(&self, error: &Value) -> LlmError {
        let kind = match error.get("type").and_then(Value::as_str) {
            Some(kind) if PASSING.contains(&kind) => LlmErrorKind::Unavailable,
            _ => LlmErrorKind::Rejected,
        };
        let text = match error.get("message").and_then(Value::as_str) {
            Some(message) => message.to_string(),
            None => error.to_string(),
        };
        LlmError::new(kind, format!("{}: {text}", self.provider))
    }

    /// Takes the counts of a `usage`: a later number replaces an earlier one, `null` never does.
    fn count(&mut self, usage: Option<&Value>) {
        const NAMES: [&str; 4] = [
            "input_tokens",
            "output_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ];
        for name in NAMES {
            if let Some(number) = usage.and_then(|usage| usage.get(name)).filter(|n| n.is_u64()) {
                self.counted.insert(name.to_string(), number.clone());
            }
        }
    }

    fn start_block(&mut self, block: &Value) {
        if !block.is_object() {
            return;
        }
        let tool = block.get("type").and_then(Value::as_str) == Some("tool_use");
        let input = match block.get("input") {
            Some(input) if tool && input.as_object().is_some_and(|o| !o.is_empty()) => input.to_string(),
            _ => String::new(),
        };
        self.blocks.push(Collected {
            block: block.clone(),
            input,
        });
    }

    fn piece(&mut self, delta: &Value) -> Result<Vec<StreamEvent>, LlmError> {
        let text = |key: &str| delta.get(key).and_then(Value::as_str);
        let pieces = ["text", "thinking", "signature", "partial_json"];
        if pieces.iter().all(|key| text(key).is_none()) {
            return Ok(Vec::new());
        }
        let Some(last) = self.blocks.last_mut() else {
            return Err(self.rejected("a piece of the reply came before its block"));
        };
        let mut events = Vec::new();
        let mut add = |field: &str, piece: &str| {
            let have = last.block.get(field).and_then(Value::as_str).unwrap_or_default();
            last.block[field] = Value::String(format!("{have}{piece}"));
        };
        if let Some(piece) = text("text") {
            add("text", piece);
            // a reply does not start with white space
            let shown = if self.content.is_empty() {
                piece.trim_start()
            } else {
                piece
            };
            if !shown.is_empty() {
                self.content.push_str(shown);
                events.push(StreamEvent::TextDelta(shown.to_string()));
            }
        }
        if let Some(piece) = text("thinking") {
            add("thinking", piece);
            if !piece.is_empty() {
                events.push(StreamEvent::ReasoningDelta(piece.to_string()));
            }
        }
        if let Some(piece) = text("signature") {
            add("signature", piece);
        }
        if let Some(piece) = text("partial_json") {
            last.input.push_str(piece);
            events.push(StreamEvent::ToolCallDelta);
        }
        Ok(events)
    }

    fn usage(&self) -> Map<String, Value> {
        if self.counted.is_empty() {
            return Map::new();
        }
        let count = |name: &str| self.counted.get(name).and_then(Value::as_u64).unwrap_or(0);
        let read = count("cache_read_input_tokens");
        let sent = count("input_tokens") + read + count("cache_creation_input_tokens");
        let out = count("output_tokens");
        let mut usage = Map::new();
        usage.insert("prompt_tokens".into(), json!(sent));
        usage.insert("completion_tokens".into(), json!(out));
        usage.insert("total_tokens".into(), json!(sent + out));
        usage.insert("prompt_tokens_details".into(), json!({"cached_tokens": read}));
        usage
    }
}

fn kind_of(block: &Value) -> &str {
    block.get("type").and_then(Value::as_str).unwrap_or_default()
}

impl Decoder for AnthropicDecoder {
    fn push(&mut self, data: &str) -> Result<Vec<StreamEvent>, LlmError> {
        let event: Value = serde_json::from_str(data).map_err(|_| {
            let shown: String = data.chars().take(120).collect();
            LlmError::new(
                LlmErrorKind::Rejected,
                format!("{} sent what is not JSON: {shown}", self.provider),
            )
        })?;
        let Some(object) = event.as_object() else {
            return Ok(Vec::new());
        };
        let delta = object.get("delta").filter(|d| d.is_object());
        if object.get("type").and_then(Value::as_str) == Some("error") {
            return Err(self.failure(object.get("error").unwrap_or(&Value::Null)));
        }
        match delta.and_then(|d| d.get("stop_reason")).and_then(Value::as_str) {
            Some("refusal") => return Err(self.rejected("the model declined to answer")),
            Some("max_tokens" | "model_context_window_exceeded") => self.truncated = true,
            _ => {}
        }
        self.count(object.get("message").and_then(|message| message.get("usage")));
        self.count(object.get("usage"));
        match object.get("type").and_then(Value::as_str).unwrap_or_default() {
            "content_block_start" => {
                if let Some(block) = object.get("content_block") {
                    self.start_block(block);
                }
                Ok(Vec::new())
            }
            "content_block_delta" => match delta {
                Some(delta) => self.piece(delta),
                None => Ok(Vec::new()),
            },
            _ => Ok(Vec::new()),
        }
    }

    /// The reply as far as it came: a stream that ends before `message_stop` is not an error.
    fn finish(&mut self) -> Result<Finished, LlmError> {
        let mut message = Message::new();
        message.insert("role".into(), json!("assistant"));
        message.insert("content".into(), json!(self.content));
        let mut calls = Vec::new();
        let mut came = Vec::new();
        for (index, found) in self.blocks.iter().enumerate() {
            let mut block = found.block.clone();
            if kind_of(&block) == "tool_use" {
                // the last call of a reply that was cut may have lost its input: that stays visible
                let lost = self.truncated && index + 1 == self.blocks.len();
                let arguments = if found.input.is_empty() && !lost {
                    "{}"
                } else {
                    &found.input
                };
                calls.push(json!({
                    "id": block.get("id").cloned().unwrap_or_else(|| json!("")),
                    "type": "function",
                    "function": {"name": block.get("name").cloned().unwrap_or_else(|| json!("")), "arguments": arguments},
                }));
                block["input"] = given(&json!(arguments));
            }
            came.push(block);
        }
        if !calls.is_empty() {
            message.insert("tool_calls".into(), Value::Array(calls));
        }
        let mut extras = Map::new();
        let thought: Vec<&str> = came
            .iter()
            .filter_map(|block| block.get("thinking").and_then(Value::as_str))
            .filter(|thinking| !thinking.is_empty())
            .collect();
        let thought = thought.join("\n\n");
        if !thought.trim().is_empty() {
            extras.insert("llm.reasoning".into(), json!(thought.trim()));
        }
        if came.iter().any(|block| kind_of(block).contains("thinking")) {
            extras.insert(KEPT.into(), Value::Array(came));
        }
        if !extras.is_empty() {
            message.insert("_extras".into(), Value::Object(extras));
        }
        Ok(Finished {
            message,
            usage: self.usage(),
            truncated: self.truncated,
        })
    }
}
