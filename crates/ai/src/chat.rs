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

impl Protocol for Chat {
    fn path(&self, _request: &Request) -> String {
        "/chat/completions".to_string()
    }

    fn encode(&self, request: &Request) -> Result<Value, LlmError> {
        let mut wire = Map::new();
        wire.insert("model".into(), json!(request.model));
        wire.insert(
            "messages".into(),
            Value::Array(plain(request.messages).into_iter().map(Value::Object).collect()),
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
        Box::new(ChatDecoder::new(request.provider))
    }
}

struct ChatDecoder {
    provider: String,
    content: String,
    reasoning: String,
    calls: Vec<Value>,
    usage: Map<String, Value>,
}

impl ChatDecoder {
    fn new(provider: &str) -> Self {
        ChatDecoder {
            provider: provider.to_string(),
            content: String::new(),
            reasoning: String::new(),
            calls: Vec::new(),
            usage: Map::new(),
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

fn truthy(value: &Value) -> bool {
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
        if !self.reasoning.trim().is_empty() {
            message.insert("_extras".into(), json!({"llm.reasoning": self.reasoning.trim()}));
        }
        Ok(Finished {
            message,
            usage: self.usage.clone(),
        })
    }
}
