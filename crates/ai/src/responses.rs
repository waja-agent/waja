//! The Responses API of OpenAI, as a ChatGPT plan is used with it: `POST /responses`, streamed and
//! kept by nobody.
//!
//! Messages are chat-completions messages; they are turned into the items of the API. What the model
//! put out while it reasoned stays in `_extras` under [`KEPT`], as the items came, and goes back with
//! the conversation to the same model of the same provider.

use serde_json::{Map, Value, json};

use crate::decode::{Decoder, Finished, Protocol, Request, StreamEvent};
use crate::error::{LlmError, LlmErrorKind, Message};

pub struct Responses;

/// The `_extras` key that holds the items of a reply the model reasoned for, with its provider and model.
pub const KEPT: &str = "responses.items";

/// What a request on a plan may not have.
const REFUSED: [&str; 18] = [
    "background",
    "conversation",
    "max_output_tokens",
    "max_tokens",
    "max_completion_tokens",
    "max_tool_calls",
    "metadata",
    "moderation",
    "multi_agent",
    "previous_response_id",
    "prompt",
    "prompt_cache_retention",
    "safety_identifier",
    "temperature",
    "top_logprobs",
    "top_p",
    "truncation",
    "user",
];

/// Errors inside a stream that another try can get past, beside those that end in `_unavailable`.
const PASSING: [&str; 5] = [
    "server_error",
    "rate_limit_exceeded",
    "server_is_overloaded",
    "slow_down",
    "timeout",
];

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The parts of a content, its texts named `kind`.
fn parts(content: Option<&Value>, kind: &str) -> Vec<Value> {
    match content {
        Some(Value::String(said)) if !said.is_empty() => vec![json!({"type": kind, "text": said})],
        Some(Value::Array(parts)) => parts
            .iter()
            .map(|part| match text(part, "type") {
                "text" => json!({"type": kind, "text": text(part, "text")}),
                "image_url" => json!({"type": "input_image", "image_url": text(&part["image_url"], "url")}),
                _ => part.clone(),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The result of a tool: its text, or its parts when there is more than text.
fn output(content: Option<&Value>) -> Value {
    let parts = parts(content, "input_text");
    if parts.iter().all(|part| text(part, "type") == "input_text") {
        let said: Vec<&str> = parts.iter().map(|part| text(part, "text")).collect();
        return said.join("\n").into();
    }
    parts.into()
}

/// The arguments of a call as the text the API wants.
fn arguments(given: &Value) -> String {
    match given {
        Value::String(text) if text.trim().is_empty() => "{}".into(),
        Value::String(text) => text.clone(),
        Value::Null => "{}".into(),
        other => other.to_string(),
    }
}

/// The items that were kept of a message, when they are of this provider and model.
fn kept<'a>(message: &'a Message, request: &Request) -> Option<&'a Vec<Value>> {
    let kept = message.get("_extras")?.get(KEPT)?;
    let own = text(kept, "provider") == request.provider && text(kept, "model") == request.model;
    kept["items"].as_array().filter(|items| own && !items.is_empty())
}

fn items(request: &Request) -> Vec<Value> {
    let mut items = Vec::new();
    for message in request.messages {
        let content = message.get("content");
        match message.get("role").and_then(Value::as_str).unwrap_or_default() {
            "system" => {} // it goes in `instructions`
            "tool" => items.push(json!({
                "type": "function_call_output",
                "call_id": message.get("tool_call_id").cloned().unwrap_or(Value::Null),
                "output": output(content),
            })),
            "assistant" => {
                if let Some(kept) = kept(message, request) {
                    items.extend(kept.iter().cloned());
                    continue;
                }
                let said = parts(content, "output_text");
                if !said.is_empty() {
                    items.push(json!({"role": "assistant", "content": said}));
                }
                let calls = message.get("tool_calls").and_then(Value::as_array);
                items.extend(calls.into_iter().flatten().map(|call| {
                    json!({
                        "type": "function_call",
                        "call_id": call["id"],
                        "name": call["function"]["name"],
                        "arguments": arguments(&call["function"]["arguments"]),
                    })
                }));
            }
            role => {
                let said = parts(content, "input_text");
                if !said.is_empty() {
                    items.push(json!({"role": role, "content": said}));
                }
            }
        }
    }
    items
}

/// The text of the system messages, joined by a blank line.
fn instructions(messages: &[Message]) -> String {
    let texts: Vec<String> = messages
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
        .flat_map(|message| parts(message.get("content"), "input_text"))
        .map(|part| text(&part, "text").to_string())
        .collect();
    texts.join("\n\n")
}

impl Protocol for Responses {
    fn path(&self, _request: &Request) -> String {
        "/responses".to_string()
    }

    fn encode(&self, request: &Request) -> Result<Value, LlmError> {
        let mut wire = Map::new();
        wire.insert("model".into(), json!(request.model));
        let instructions = instructions(request.messages);
        if !instructions.is_empty() {
            wire.insert("instructions".into(), json!(instructions));
        }
        wire.insert("input".into(), Value::Array(items(request)));
        if !request.tools.is_empty() {
            let tools = request.tools.iter().map(|tool| {
                let function = &tool["function"];
                json!({
                    "type": "function",
                    "name": function["name"],
                    "description": text(function, "description"),
                    "parameters": function.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                    // the tools have fields that may be left out, which a strict one has not
                    "strict": false,
                })
            });
            wire.insert("tools".into(), Value::Array(tools.collect()));
        }
        let mut reasoning = json!({"summary": "auto"});
        for (key, value) in request.body {
            match key.as_str() {
                "reasoning_effort" => reasoning["effort"] = value.clone(),
                "verbosity" => {
                    wire.insert("text".into(), json!({"verbosity": value}));
                }
                key if REFUSED.contains(&key) => {}
                _ => {
                    wire.insert(key.clone(), value.clone());
                }
            }
        }
        wire.entry("reasoning").or_insert(reasoning);
        // nobody keeps the conversation but waja, whatever the config says
        wire.insert("store".into(), json!(false));
        wire.insert("stream".into(), json!(true));
        Ok(Value::Object(wire))
    }

    fn decoder(&self, request: &Request) -> Box<dyn Decoder> {
        Box::new(ResponsesDecoder {
            provider: request.provider.to_string(),
            model: request.model.to_string(),
            content: String::new(),
            reasoning: String::new(),
            items: Vec::new(),
            usage: Map::new(),
            truncated: false,
            ended: false,
        })
    }
}

struct ResponsesDecoder {
    provider: String,
    model: String,
    content: String,
    reasoning: String,
    /// The items that are whole.
    items: Vec<Value>,
    usage: Map<String, Value>,
    truncated: bool,
    /// Whether the API has said that this is all. A reply without that is a part of one.
    ended: bool,
}

/// The text of a message item.
fn said(item: &Value) -> String {
    let parts = item["content"].as_array().into_iter().flatten();
    parts
        .map(|part| match text(part, "type") {
            "refusal" => text(part, "refusal"),
            _ => text(part, "text"),
        })
        .collect()
}

impl ResponsesDecoder {
    /// An error with its code, by which whoever knows the provider tells what it means.
    fn failure(&self, error: &Value) -> LlmError {
        let code = text(error, "code");
        let kind = if PASSING.contains(&code) || code.ends_with("_unavailable") {
            LlmErrorKind::Unavailable
        } else {
            LlmErrorKind::Rejected
        };
        let message = match text(error, "message") {
            "" => error.to_string(),
            message if code.is_empty() => message.to_string(),
            message => format!("{message} ({code})"),
        };
        LlmError::new(kind, format!("{}: {message}", self.provider))
    }

    fn says(&mut self, piece: &str) -> Vec<StreamEvent> {
        // a reply does not start with white space
        let piece = if self.content.is_empty() {
            piece.trim_start()
        } else {
            piece
        };
        if piece.is_empty() {
            return Vec::new();
        }
        self.content.push_str(piece);
        vec![StreamEvent::TextDelta(piece.to_string())]
    }

    fn thinks(&mut self, piece: &str) -> Vec<StreamEvent> {
        if piece.is_empty() {
            return Vec::new();
        }
        self.reasoning.push_str(piece);
        vec![StreamEvent::ReasoningDelta(piece.to_string())]
    }

    fn whole(&mut self, item: &Value) -> Vec<StreamEvent> {
        self.items.push(item.clone());
        match text(item, "type") {
            // it may come at once, without its pieces
            "message" if self.content.is_empty() => self.says(&said(item)),
            "function_call" => vec![StreamEvent::ToolCallDelta],
            _ => Vec::new(),
        }
    }

    fn count(&mut self, usage: &Value) {
        let of = |value: &Value, key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
        if !usage.is_object() {
            return;
        }
        let (sent, out) = (of(usage, "input_tokens"), of(usage, "output_tokens"));
        let cached = of(&usage["input_tokens_details"], "cached_tokens");
        let reasoned = of(&usage["output_tokens_details"], "reasoning_tokens");
        self.usage = Map::from_iter([
            ("prompt_tokens".to_string(), json!(sent)),
            ("completion_tokens".to_string(), json!(out)),
            ("total_tokens".to_string(), json!(sent + out)),
            ("prompt_tokens_details".to_string(), json!({"cached_tokens": cached})),
            (
                "completion_tokens_details".to_string(),
                json!({"reasoning_tokens": reasoned}),
            ),
        ]);
    }
}

impl Decoder for ResponsesDecoder {
    fn push(&mut self, data: &str) -> Result<Vec<StreamEvent>, LlmError> {
        let event: Value = serde_json::from_str(data).map_err(|_| {
            let shown: String = data.chars().take(120).collect();
            LlmError::new(
                LlmErrorKind::Rejected,
                format!("{} sent what is not JSON: {shown}", self.provider),
            )
        })?;
        let response = &event["response"];
        Ok(match text(&event, "type") {
            "response.output_text.delta" | "response.refusal.delta" => self.says(text(&event, "delta")),
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                self.thinks(text(&event, "delta"))
            }
            // the parts of a summary, and the messages of a reply, are paragraphs
            "response.reasoning_summary_part.added" if !self.reasoning.is_empty() => self.thinks("\n\n"),
            "response.output_item.added" if text(&event["item"], "type") == "message" && !self.content.is_empty() => {
                self.says("\n\n")
            }
            "response.function_call_arguments.delta" => vec![StreamEvent::ToolCallDelta],
            "response.output_item.done" => self.whole(&event["item"]),
            "response.completed" => {
                self.ended = true;
                self.count(&response["usage"]);
                Vec::new()
            }
            "response.incomplete" => {
                self.ended = true;
                self.count(&response["usage"]);
                match text(&response["incomplete_details"], "reason") {
                    "content_filter" => {
                        let why = format!("{}: the model declined to answer", self.provider);
                        return Err(LlmError::new(LlmErrorKind::Rejected, why));
                    }
                    _ => self.truncated = true,
                }
                Vec::new()
            }
            "response.failed" => return Err(self.failure(&response["error"])),
            "error" => return Err(self.failure(event.get("error").filter(|e| e.is_object()).unwrap_or(&event))),
            _ => Vec::new(),
        })
    }

    fn has_ended(&self) -> bool {
        self.ended
    }

    /// The reply as far as it came. A call that was cut is none.
    fn finish(&mut self) -> Result<Finished, LlmError> {
        let mut message = Message::new();
        message.insert("role".into(), json!("assistant"));
        message.insert("content".into(), json!(self.content));
        let is = |item: &&Value, kind: &str| text(item, "type") == kind;
        let calls: Vec<Value> = self
            .items
            .iter()
            .filter(|item| is(item, "function_call"))
            .map(|item| {
                json!({
                    "id": item["call_id"],
                    "type": "function",
                    "function": {"name": item["name"], "arguments": arguments(&item["arguments"])},
                })
            })
            .collect();
        if !calls.is_empty() {
            message.insert("tool_calls".into(), Value::Array(calls));
        }
        let mut extras = Map::new();
        if !self.reasoning.trim().is_empty() {
            extras.insert("llm.reasoning".into(), json!(self.reasoning.trim()));
        }
        // nobody but the model can read what it reasoned, and without that the API does not know the item
        let mut reasoned = self.items.iter().filter(|item| is(item, "reasoning")).peekable();
        if reasoned.peek().is_some() && reasoned.all(|item| !text(item, "encrypted_content").is_empty()) {
            let kept = json!({"provider": self.provider, "model": self.model, "items": self.items});
            extras.insert(KEPT.into(), kept);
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
