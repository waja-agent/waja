//! The Gemini API of Google: `POST /models/{model}:streamGenerateContent?alt=sse`.
//!
//! Messages are chat-completions messages; they are turned into the `contents` of the API. The
//! parts of a reply the model signed stay in `_extras` under [`KEPT`], as they came, and go back
//! with the conversation.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::chat::truthy;
use crate::decode::{Decoder, Finished, Protocol, Request, StreamEvent, passing};
use crate::error::{LlmError, LlmErrorKind, Message};

pub struct Gemini;

/// The `_extras` key that holds the parts of a reply the model signed.
pub const KEPT: &str = "gemini.parts";

fn rejected(provider: &str, text: &str) -> LlmError {
    LlmError::new(LlmErrorKind::Rejected, format!("{provider}: {text}"))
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

/// A content part of a message the way the API names it; `None` for a text that is empty or a
/// piece that holds none.
fn part(provider: &str, piece: &Value) -> Result<Option<Value>, LlmError> {
    if piece.get("type").and_then(Value::as_str) != Some("image_url") {
        let text = piece
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty());
        return Ok(text.map(|text| json!({"text": text})));
    }
    let url = piece["image_url"]["url"].as_str().unwrap_or_default();
    let Some(rest) = url.strip_prefix("data:") else {
        return Err(rejected(provider, "an image has to be a data: URL"));
    };
    let (media, data) = rest.split_once(";base64,").unwrap_or((rest, ""));
    Ok(Some(json!({"inlineData": {"mimeType": media, "data": data}})))
}

/// The parts of the content of a message.
fn parts(provider: &str, content: Option<&Value>) -> Result<Vec<Value>, LlmError> {
    match content {
        Some(Value::String(text)) if !text.is_empty() => Ok(vec![json!({"text": text})]),
        Some(Value::Array(pieces)) => {
            let mut found = Vec::new();
            for piece in pieces {
                found.extend(part(provider, piece)?);
            }
            Ok(found)
        }
        _ => Ok(Vec::new()),
    }
}

/// The function call a tool call stands for.
fn function_call(provider: &str, call: &Value) -> Result<Value, LlmError> {
    let function = call.get("function");
    let Some(name) = function.and_then(|f| f.get("name")).and_then(Value::as_str) else {
        return Err(rejected(provider, "a tool call has no function"));
    };
    let arguments = function.and_then(|f| f.get("arguments")).unwrap_or(&Value::Null);
    Ok(json!({"functionCall": {"name": name, "args": given(arguments)}}))
}

/// The conversation behind its system prompt as the contents of the API: user and model by
/// turns, results with the user.
fn contents(provider: &str, messages: &[Message]) -> Result<Vec<Value>, LlmError> {
    let mut found: Vec<(&str, Vec<Value>)> = Vec::new();
    // the id of a tool call -> the function call it is at the API
    let mut asked: BTreeMap<String, Value> = BTreeMap::new();
    for message in messages {
        let role = message.get("role").and_then(Value::as_str).unwrap_or_default();
        let (role, parts) = match role {
            "system" => continue,
            "assistant" => {
                let mut parts = parts(provider, message.get("content"))?;
                let calls = message
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .map_or(&[][..], Vec::as_slice);
                for call in calls {
                    parts.push(function_call(provider, call)?);
                }
                let kept = message
                    .get("_extras")
                    .and_then(|extras| extras.get(KEPT))
                    .and_then(Value::as_array)
                    .filter(|kept| !kept.is_empty());
                if let Some(kept) = kept {
                    parts = kept.clone();
                }
                // the calls of the message against the function calls of its turn, in order
                let ids: Vec<Option<&str>> = calls
                    .iter()
                    .map(|call| call.get("id").and_then(Value::as_str))
                    .collect();
                // ids of an earlier turn are forgotten: a call this turn does not hold has no call before it
                for id in ids.iter().flatten() {
                    asked.remove(*id);
                }
                let made = parts.iter().filter_map(|piece| piece.get("functionCall"));
                for (id, made) in ids.into_iter().zip(made) {
                    if let Some(id) = id {
                        asked.insert(id.to_string(), made.clone());
                    }
                }
                ("model", parts)
            }
            "tool" => {
                let id = message.get("tool_call_id").and_then(Value::as_str);
                let Some(call) = id.and_then(|id| asked.get(id)) else {
                    return Err(rejected(provider, "a tool result has no call before it"));
                };
                // its name, and its id if it has one
                let mut answer: Map<String, Value> = call
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| key.as_str() != "args")
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                let output = match message.get("content") {
                    Some(content) if truthy(content) => content.clone(),
                    _ => json!(""),
                };
                answer.insert("response".into(), json!({"output": output}));
                ("user", vec![json!({"functionResponse": answer})])
            }
            _ => ("user", parts(provider, message.get("content"))?),
        };
        if parts.is_empty() {
            continue;
        }
        match found.last_mut() {
            Some((last, have)) if *last == role => have.extend(parts),
            _ => found.push((role, parts)),
        }
    }
    Ok(found
        .into_iter()
        .map(|(role, parts)| json!({"role": role, "parts": parts}))
        .collect())
}

/// The text of the system messages, joined by a blank line.
fn system(messages: &[Message]) -> String {
    let texts: Vec<String> = messages
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
        .map(|message| match message.get("content") {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Array(pieces)) => pieces
                .iter()
                .filter_map(|piece| piece.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n\n"),
            _ => String::new(),
        })
        .collect();
    texts.join("\n\n")
}

impl Protocol for Gemini {
    fn path(&self, request: &Request) -> String {
        format!("/models/{}:streamGenerateContent?alt=sse", request.model)
    }

    fn encode(&self, request: &Request) -> Result<Value, LlmError> {
        let mut wire = Map::new();
        wire.insert(
            "contents".into(),
            Value::Array(contents(request.provider, request.messages)?),
        );
        let system = system(request.messages);
        if !system.is_empty() {
            wire.insert("systemInstruction".into(), json!({"parts": [{"text": system}]}));
        }
        if !request.tools.is_empty() {
            let declared = request.tools.iter().map(|tool| {
                let function = &tool["function"];
                json!({
                    "name": function["name"],
                    "description": function.get("description").cloned().unwrap_or_else(|| json!("")),
                    "parametersJsonSchema": function.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object"})),
                })
            });
            wire.insert(
                "tools".into(),
                json!([{"functionDeclarations": declared.collect::<Vec<_>>()}]),
            );
        }
        for (key, value) in request.body {
            wire.insert(key.clone(), value.clone());
        }
        Ok(Value::Object(wire))
    }

    fn decoder(&self, request: &Request) -> Box<dyn Decoder> {
        Box::new(GeminiDecoder::new(request.provider))
    }
}

/// JSON text with a space after every `:` and `,`, the way the original wrote the arguments of a
/// call.
fn spaced(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("[{}]", items.iter().map(spaced).collect::<Vec<_>>().join(", ")),
        Value::Object(fields) => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(key, value)| format!("{}: {}", Value::String(key.clone()), spaced(value)))
                .collect();
            format!("{{{}}}", fields.join(", "))
        }
        other => other.to_string(),
    }
}

/// The counts as a whole number; a missing or odd one is 0.
fn count(counted: &Value, name: &str) -> u64 {
    counted.get(name).and_then(Value::as_u64).unwrap_or(0)
}

struct GeminiDecoder {
    provider: String,
    content: String,
    reasoning: String,
    calls: Vec<Value>,
    /// The parts to send back: as they came, thoughts left out, text that goes on joined.
    parts: Vec<Value>,
    /// The last `usageMetadata`.
    counted: Option<Value>,
    /// The last reason a candidate stopped for that is no normal end.
    stopped: Option<String>,
    truncated: bool,
}

impl GeminiDecoder {
    fn new(provider: &str) -> Self {
        GeminiDecoder {
            provider: provider.to_string(),
            content: String::new(),
            reasoning: String::new(),
            calls: Vec::new(),
            parts: Vec::new(),
            counted: None,
            stopped: None,
            truncated: false,
        }
    }

    fn failure(&self, error: &Value) -> LlmError {
        let code = error.get("code").filter(|_| error.is_object()).and_then(|code| {
            code.as_i64().or_else(|| {
                code.as_f64()
                    .filter(|float| float.fract() == 0.0)
                    .map(|float| float as i64)
            })
        });
        let kind = match code {
            Some(code) if u16::try_from(code).is_ok_and(passing) => LlmErrorKind::Unavailable,
            _ => LlmErrorKind::Rejected,
        };
        let text = match error {
            Value::String(text) => text.clone(),
            _ => match error
                .get("message")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                Some(message) => message.to_string(),
                None => error.to_string(),
            },
        };
        LlmError::new(kind, format!("{}: {text}", self.provider))
    }

    fn call(&mut self, call: &Value) -> StreamEvent {
        let id = match call.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            Some(id) => id.to_string(),
            None => format!("call_{}", self.calls.len() + 1),
        };
        let name = call.get("name").and_then(Value::as_str).unwrap_or_default();
        let arguments = match call.get("args").filter(|args| truthy(args)) {
            Some(args) => spaced(args),
            None => "{}".to_string(),
        };
        self.calls.push(json!({
            "id": id,
            "type": "function",
            "function": {"name": name, "arguments": arguments},
        }));
        StreamEvent::ToolCallDelta
    }

    /// Keeps a part for the way back: text that goes on joins the part before it.
    fn keep(&mut self, piece: &Value, thought: bool) {
        let only_text = |piece: &Value| {
            piece
                .as_object()
                .is_some_and(|o| o.len() == 1 && o.get("text").is_some_and(Value::is_string))
        };
        if let Some(last) = self.parts.last_mut().filter(|last| only_text(last) && only_text(piece)) {
            let joined = format!(
                "{}{}",
                last["text"].as_str().unwrap_or_default(),
                piece["text"].as_str().unwrap_or_default()
            );
            last["text"] = Value::String(joined);
        } else if !thought {
            self.parts.push(piece.clone());
        }
    }

    fn piece(&mut self, piece: &Value, events: &mut Vec<StreamEvent>) {
        let thought = piece.get("thought") == Some(&Value::Bool(true));
        if let Some(text) = piece.get("text").and_then(Value::as_str) {
            if thought {
                self.reasoning.push_str(text);
                if !text.is_empty() {
                    events.push(StreamEvent::ReasoningDelta(text.to_string()));
                }
            } else {
                // a reply does not start with white space
                let shown = if self.content.is_empty() {
                    text.trim_start()
                } else {
                    text
                };
                if !shown.is_empty() {
                    self.content.push_str(shown);
                    events.push(StreamEvent::TextDelta(shown.to_string()));
                }
            }
        }
        if let Some(call) = piece.get("functionCall").filter(|call| call.is_object()) {
            events.push(self.call(call));
        }
        self.keep(piece, thought);
    }

    fn usage(&self) -> Map<String, Value> {
        let Some(counted) = &self.counted else {
            return Map::new();
        };
        let (sent, total) = (count(counted, "promptTokenCount"), count(counted, "totalTokenCount"));
        let mut usage = Map::new();
        usage.insert("prompt_tokens".into(), json!(sent));
        usage.insert("completion_tokens".into(), json!(total.saturating_sub(sent)));
        usage.insert("total_tokens".into(), json!(total));
        usage.insert(
            "prompt_tokens_details".into(),
            json!({"cached_tokens": count(counted, "cachedContentTokenCount")}),
        );
        usage
    }
}

impl Decoder for GeminiDecoder {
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
        if let Some(error) = event.get("error").filter(|error| truthy(error)) {
            return Err(self.failure(error));
        }
        let blocked = event
            .get("promptFeedback")
            .and_then(|feedback| feedback.get("blockReason"));
        if let Some(reason) = blocked.and_then(Value::as_str).filter(|reason| !reason.is_empty()) {
            return Err(LlmError::new(
                LlmErrorKind::Rejected,
                format!("{} turned the request down: {reason}", self.provider),
            ));
        }
        if let Some(counted) = event
            .get("usageMetadata")
            .filter(|counted| counted.is_object() && truthy(counted))
        {
            self.counted = Some(counted.clone());
        }
        let mut events = Vec::new();
        for candidate in event.get("candidates").and_then(Value::as_array).into_iter().flatten() {
            let pieces = candidate.get("content").and_then(|content| content.get("parts"));
            for piece in pieces.and_then(Value::as_array).into_iter().flatten() {
                if piece.is_object() {
                    self.piece(piece, &mut events);
                }
            }
            match candidate.get("finishReason").and_then(Value::as_str) {
                None | Some("STOP" | "") => {}
                Some("MAX_TOKENS") => self.truncated = true,
                Some(reason) => self.stopped = Some(reason.to_string()),
            }
        }
        Ok(events)
    }

    /// The reply as far as it came: a stream that ends early is not an error. A stop for another
    /// reason than the normal ones, before any text or call, is.
    fn finish(&mut self) -> Result<Finished, LlmError> {
        if let (Some(reason), true, true) = (&self.stopped, self.content.is_empty(), self.calls.is_empty()) {
            return Err(LlmError::new(
                LlmErrorKind::Rejected,
                format!("{} stopped without a reply: {reason}", self.provider),
            ));
        }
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
        // signed parts go back as they came, and so do calls with an id of their own
        let own_id = |piece: &Value| {
            let id = piece.get("functionCall").and_then(|call| call.get("id"));
            id.and_then(Value::as_str).is_some_and(|id| !id.is_empty())
        };
        if self
            .parts
            .iter()
            .any(|piece| piece.get("thoughtSignature").is_some() || own_id(piece))
        {
            extras.insert(KEPT.into(), Value::Array(self.parts.clone()));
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
