//! Cassette replay and recording for tests that talk to a model offline.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use futures_util::future::LocalBoxFuture;
use futures_util::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use waja_ai::error::{LlmError, LlmErrorKind};
use waja_ai::transport::{HttpRequest, HttpResponse, Transport};

const CASSETTE_VERSION: u32 = 1;
const SECRET_HEADERS: [&str; 3] = ["authorization", "x-api-key", "x-goog-api-key"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cassette {
    pub version: u32,
    pub interactions: Vec<Interaction>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Interaction {
    pub request: Recorded,
    pub response: Reply,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recorded {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// `None` in a cassette means the body is not compared.
    #[serde(default)]
    pub body: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reply {
    pub status: u16,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: String,
    /// Deliver only this many body bytes, then fail with `connection lost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<usize>,
}

impl Cassette {
    pub fn load(path: &Path) -> waja_util::Result<Self> {
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    }

    pub fn save(&self, path: &Path) -> waja_util::Result<()> {
        let mut bytes = serde_json::to_vec_pretty(self)?;
        bytes.push(b'\n');
        waja_util::fs::write_atomic(path, &bytes)
    }
}

/// Replace the value of every secret header. Names must be lower-case.
pub fn scrub(headers: &mut BTreeMap<String, String>) {
    for name in SECRET_HEADERS {
        if let Some(value) = headers.get_mut(name) {
            *value = "REDACTED".to_string();
        }
    }
}

fn lowercase_headers(headers: &[(String, String)]) -> BTreeMap<String, String> {
    headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.clone()))
        .collect()
}

fn record(request: &HttpRequest) -> Recorded {
    Recorded {
        method: request.method.to_string(),
        url: request.url.clone(),
        headers: lowercase_headers(&request.headers),
        body: request.body.as_deref().and_then(|b| serde_json::from_slice(b).ok()),
    }
}

fn pointer_escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// The JSON pointer of the first place where `expected` and `actual` differ.
fn first_difference(expected: &Value, actual: &Value, pointer: &str) -> Option<String> {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            for (key, ev) in e {
                let at = format!("{pointer}/{}", pointer_escape(key));
                match a.get(key) {
                    Some(av) => {
                        if let Some(found) = first_difference(ev, av, &at) {
                            return Some(found);
                        }
                    }
                    None => return Some(at),
                }
            }
            a.keys()
                .find(|key| !e.contains_key(*key))
                .map(|key| format!("{pointer}/{}", pointer_escape(key)))
        }
        (Value::Array(e), Value::Array(a)) => {
            for index in 0..e.len().max(a.len()) {
                let at = format!("{pointer}/{index}");
                match (e.get(index), a.get(index)) {
                    (Some(ev), Some(av)) => {
                        if let Some(found) = first_difference(ev, av, &at) {
                            return Some(found);
                        }
                    }
                    _ => return Some(at),
                }
            }
            None
        }
        _ => (expected != actual).then(|| pointer.to_string()),
    }
}

fn rejected(message: String) -> LlmError {
    LlmError::new(LlmErrorKind::Rejected, message)
}

fn connection_lost() -> LlmError {
    LlmError::new(LlmErrorKind::Unavailable, "connection lost")
}

struct State {
    interactions: Vec<Interaction>,
    next: usize,
    requests: Vec<Recorded>,
    chunk: Option<usize>,
}

/// Replays a cassette: interactions are consumed in order.
pub struct CassetteTransport {
    state: Rc<RefCell<State>>,
}

impl CassetteTransport {
    pub fn new(cassette: Cassette) -> Self {
        CassetteTransport {
            state: Rc::new(RefCell::new(State {
                interactions: cassette.interactions,
                next: 0,
                requests: Vec::new(),
                chunk: None,
            })),
        }
    }

    /// Deliver reply bodies in chunks of `bytes` bytes.
    pub fn chunked(self, bytes: usize) -> Self {
        self.state.borrow_mut().chunk = Some(bytes.max(1));
        self
    }

    /// The requests actually received, in order.
    pub fn requests(&self) -> Vec<Recorded> {
        self.state.borrow().requests.clone()
    }

    pub fn assert_exhausted(&self) {
        let state = self.state.borrow();
        let unused = state.interactions.len() - state.next;
        assert!(unused == 0, "{unused} unused interaction(s) left in the cassette");
    }

    fn reply_for(&self, request: &HttpRequest) -> Result<(Reply, Option<usize>), LlmError> {
        let recorded = record(request);
        let mut state = self.state.borrow_mut();
        state.requests.push(recorded.clone());
        let index = state.next;
        let Some(expected) = state.interactions.get(index) else {
            return Err(rejected(format!(
                "cassette has no interaction left for {} {}",
                recorded.method, recorded.url
            )));
        };
        let want = &expected.request;
        if want.method != recorded.method || want.url != recorded.url {
            return Err(rejected(format!(
                "request {} {} does not match cassette interaction {index}: expected {} {}",
                recorded.method, recorded.url, want.method, want.url
            )));
        }
        if let Some(want_body) = &want.body {
            let got = recorded.body.clone().unwrap_or(Value::Null);
            if let Some(pointer) = first_difference(want_body, &got, "") {
                let shown = if pointer.is_empty() { "(root)" } else { pointer.as_str() };
                return Err(rejected(format!(
                    "request body differs from cassette interaction {index} at {shown}"
                )));
            }
        }
        let reply = expected.response.clone();
        state.next += 1;
        Ok((reply, state.chunk))
    }
}

impl Transport for CassetteTransport {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        let outcome = self.reply_for(&request).map(|(reply, chunk)| {
            let bytes = reply.body.as_bytes();
            let shown = reply.cut.map_or(bytes, |cut| &bytes[..cut.min(bytes.len())]);
            let mut items: Vec<Result<Vec<u8>, LlmError>> = match chunk {
                Some(n) => shown.chunks(n).map(|c| Ok(c.to_vec())).collect(),
                None if shown.is_empty() => Vec::new(),
                None => vec![Ok(shown.to_vec())],
            };
            if reply.cut.is_some() {
                items.push(Err(connection_lost()));
            }
            HttpResponse {
                status: reply.status,
                headers: reply.headers.into_iter().collect(),
                body: futures_util::stream::iter(items).boxed_local(),
            }
        });
        async move { outcome }.boxed_local()
    }
}

/// Wraps a transport and records every exchange into a cassette.
pub struct RecordingTransport<T> {
    inner: T,
    recorded: Rc<RefCell<Vec<Interaction>>>,
}

impl<T: Transport> RecordingTransport<T> {
    pub fn new(inner: T) -> Self {
        RecordingTransport {
            inner,
            recorded: Rc::new(RefCell::new(Vec::new())),
        }
    }

    /// The cassette recorded so far, with secret headers scrubbed.
    pub fn take(&self) -> Cassette {
        Cassette {
            version: CASSETTE_VERSION,
            interactions: self.recorded.borrow().clone(),
        }
    }
}

impl<T: Transport> Transport for RecordingTransport<T> {
    fn send(&self, request: HttpRequest) -> LocalBoxFuture<'_, Result<HttpResponse, LlmError>> {
        async move {
            let mut recorded = record(&request);
            scrub(&mut recorded.headers);
            let response = self.inner.send(request).await?;
            let (status, headers) = (response.status, response.headers);
            let mut items = Vec::new();
            let mut stream = response.body;
            while let Some(item) = stream.next().await {
                let failed = item.is_err();
                items.push(item);
                if failed {
                    break;
                }
            }
            let mut bytes: Vec<u8> = items.iter().flatten().flatten().copied().collect();
            let cut = items.iter().any(Result::is_err).then_some(bytes.len());
            if cut.is_some()
                && let Err(e) = std::str::from_utf8(&bytes)
            {
                bytes.truncate(e.valid_up_to());
            }
            let mut reply_headers = lowercase_headers(&headers);
            scrub(&mut reply_headers);
            self.recorded.borrow_mut().push(Interaction {
                request: recorded,
                response: Reply {
                    status,
                    headers: reply_headers,
                    body: String::from_utf8_lossy(&bytes).into_owned(),
                    cut: cut.map(|_| bytes.len()),
                },
            });
            Ok(HttpResponse {
                status,
                headers,
                body: futures_util::stream::iter(items).boxed_local(),
            })
        }
        .boxed_local()
    }
}

/// A 200 `text/event-stream` reply: one `data:` line per event, then `[DONE]`.
pub fn sse(events: &[Value]) -> Reply {
    let mut body = String::new();
    for event in events {
        body.push_str(&format!("data: {event}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    Reply {
        status: 200,
        headers: [("content-type".to_string(), "text/event-stream".to_string())].into(),
        body,
        cut: None,
    }
}

fn chunk(delta: Value, finish_reason: Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta, "finish_reason": finish_reason}]})
}

/// One chat-completions delta carrying `text`, then `finish_reason: "stop"`.
pub fn chat_text(text: &str) -> Reply {
    sse(&[
        chunk(json!({"role": "assistant", "content": text}), Value::Null),
        chunk(json!({}), json!("stop")),
    ])
}

/// One delta per `(id, name, arguments)` call, then `finish_reason: "tool_calls"`.
pub fn chat_tool_calls(calls: &[(&str, &str, &str)]) -> Reply {
    let mut events: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(index, (id, name, arguments))| {
            chunk(
                json!({"tool_calls": [{
                    "index": index,
                    "id": id,
                    "type": "function",
                    "function": {"name": name, "arguments": arguments},
                }]}),
                Value::Null,
            )
        })
        .collect();
    events.push(chunk(json!({}), json!("tool_calls")));
    sse(&events)
}

pub fn status(code: u16, body: &str) -> Reply {
    Reply {
        status: code,
        headers: BTreeMap::new(),
        body: body.to_string(),
        cut: None,
    }
}

/// A cassette with one interaction per reply; request bodies are not compared.
pub fn script(method: &str, url: &str, replies: Vec<Reply>) -> Cassette {
    Cassette {
        version: CASSETTE_VERSION,
        interactions: replies
            .into_iter()
            .map(|response| Interaction {
                request: Recorded {
                    method: method.to_string(),
                    url: url.to_string(),
                    headers: BTreeMap::new(),
                    body: None,
                },
                response,
            })
            .collect(),
    }
}
