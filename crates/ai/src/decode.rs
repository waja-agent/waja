//! The protocol-neutral part of a streamed reply: the traits an adapter implements,
//! errors for HTTP statuses, and the loop that feeds a body to a decoder.

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::{Either, select};
use serde_json::{Map, Value};
use waja_util::Cancel;

use crate::error::{LlmError, LlmErrorKind, Message};
use crate::sse::SseLines;
use crate::transport::Body;

/// Something the reader may want to show while the reply is still coming.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCallDelta,
}

/// The finished reply.
#[derive(Debug, Clone)]
pub struct Finished {
    pub message: Message,
    /// Chat-completions style token counts; empty when the provider reports none.
    pub usage: Map<String, Value>,
    /// Whether the provider ended the reply at a token limit, before the model was done.
    pub truncated: bool,
}

pub struct Request<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [Value],
    pub body: &'a Map<String, Value>,
    pub keep: &'a [String],
    pub cache: &'a str,
    pub max_tokens: Option<u64>,
}

pub trait Protocol {
    fn path(&self, request: &Request) -> String;
    fn encode(&self, request: &Request) -> Result<Value, LlmError>;
    fn decoder(&self, request: &Request) -> Box<dyn Decoder>;
}

pub trait Decoder {
    /// Takes the payload of one `data:` line.
    fn push(&mut self, data: &str) -> Result<Vec<StreamEvent>, LlmError>;
    /// The reply as far as it came; may be called at any point.
    fn finish(&mut self) -> Result<Finished, LlmError>;
    /// Whether the reply has come to its end, for an API that says so. Without that the end of the body is one.
    fn has_ended(&self) -> bool {
        true
    }
}

/// Whether an HTTP status is one that another try can get past.
pub fn passing(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
}

fn excerpt(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(500)];
    String::from_utf8_lossy(head).trim().to_string()
}

pub fn http_error(provider: &str, status: u16, headers: &[(String, String)], body: &[u8]) -> LlmError {
    let kind = if passing(status) {
        LlmErrorKind::Unavailable
    } else {
        LlmErrorKind::Rejected
    };
    let mut said = excerpt(body);
    // the code of an error tells what it means, wherever it stands
    let whole: Value = serde_json::from_slice(body).unwrap_or_default();
    if let Some(code) = whole["error"]["code"].as_str().filter(|code| !said.contains(code)) {
        said.push_str(&format!(" ({code})"));
    }
    let mut error = LlmError::new(kind, format!("{provider} answered {status}: {said}"));
    error.status = Some(status);
    error.retry_after = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|value| value.parse().ok())
        .map(Duration::from_secs);
    error
}

/// Reads a body to its end, handing every `data:` payload to `decoder` and every event to `on_event`.
pub async fn decode(
    provider: &str,
    mut body: Body,
    decoder: &mut dyn Decoder,
    cancel: &Cancel,
    on_event: &mut dyn FnMut(&StreamEvent),
) -> Result<Finished, LlmError> {
    let mut lines = SseLines::new();
    let mut head: Vec<u8> = Vec::new();
    let mut feed = |decoder: &mut dyn Decoder, payloads: Vec<String>| -> Result<(), LlmError> {
        for payload in payloads {
            for event in decoder.push(&payload)? {
                on_event(&event);
            }
        }
        Ok(())
    };
    loop {
        let next = select(Box::pin(cancel.cancelled()), body.next()).await;
        match next {
            Either::Left(_) => {
                let mut error = LlmError::new(LlmErrorKind::Interrupted, "Interrupted");
                error.partial = decoder.finish().ok().map(|f| f.message);
                return Err(error);
            }
            Either::Right((None, _)) => break,
            Either::Right((Some(Err(mut error)), _)) => {
                error.partial = decoder.finish().ok().map(|f| f.message);
                return Err(error);
            }
            Either::Right((Some(Ok(chunk)), _)) => {
                if head.len() < 500 {
                    head.extend_from_slice(&chunk[..chunk.len().min(500 - head.len())]);
                }
                feed(decoder, lines.push(&chunk))?;
            }
        }
    }
    feed(decoder, lines.finish())?;
    if !lines.seen_data() && !head.is_empty() {
        return Err(LlmError::new(
            LlmErrorKind::Rejected,
            format!("{provider} answered without a stream: {}", excerpt(&head)),
        ));
    }
    if !decoder.has_ended() {
        let mut error = LlmError::new(
            LlmErrorKind::Unavailable,
            format!("{provider} ended its answer in the middle"),
        );
        error.partial = decoder.finish().ok().map(|f| f.message);
        return Err(error);
    }
    decoder.finish()
}
