//! Language models: providers from the config, reached over chat completions or an API an
//! extension adds, tried again while they are unavailable.
//!
//! Messages are chat-completions messages, such as `{"role": "user", "content": "hi"}`. An
//! extension adds another API with [`add_api`] and turns these messages into its own.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::LocalBoxFuture;
use serde_json::{Map, Value};
use tokio::time::Instant;
use waja_ai::decode::{Protocol, Request, StreamEvent, decode, http_error};
use waja_ai::{Body, Chat, HttpRequest, HttpResponse, LlmError, Message, ReqwestTransport, Transport};
use waja_core::config::{self, Settings};
use waja_core::hooks::{AsyncPoint, Extras, Plugin, Point, Setup};
use waja_core::{App, kernel, ui};
use waja_util::id::random_fraction;
use waja_util::{Error, Result};

pub use crate::secrets::Secrets;
pub(crate) mod discovery;
use crate::tooltext::{self, Visible};

/// Seconds since the first failure, and seconds between tries from then on.
pub const WAITS: [(u64, u64); 3] = [(0, 60), (900, 300), (7200, 900)];

/// How long a request may wait to connect, for its headers, and for each piece of its body.
const TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone, Default)]
pub struct Provider {
    pub name: String,
    /// The base address, such as `https://openrouter.ai/api/v1`.
    pub url: String,
    /// The API key, or `$NAME` for an environment variable; empty when none is needed.
    pub key: String,
    /// The entry of the APIs that talks to it.
    pub api: String,
    /// Extra fields for every request.
    pub body: Settings,
    /// Extra headers for every request.
    pub headers: BTreeMap<String, String>,
    /// The name shown to the user.
    pub title: String,
    /// What tells it apart from the others, in a few words.
    pub description: String,
    /// Fields the user is asked for when choosing it, such as `url`.
    pub ask: Vec<String>,
    /// Whether the user signs in, in place of giving a key. Whoever brings the provider hooks [`AUTH`].
    pub sign_in: bool,
    /// `first` or `last`: listed before or after the other providers.
    pub placement: Option<String>,
    /// Fields of a reply that go back to the provider with the conversation.
    pub keep: Vec<String>,
    /// How the provider is told what to cache; empty for not at all.
    pub cache: String,
    /// Free space for extensions.
    pub extras: Extras,
}

/// What a provider prints as: the key, the values of headers and the user and password of the
/// address are not shown.
impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let headers: BTreeMap<&String, &str> = self.headers.keys().map(|name| (name, "REDACTED")).collect();
        f.debug_struct("Provider")
            .field("name", &self.name)
            .field("url", &shown_url(&self.url))
            .field("api", &self.api)
            .field("key", &"REDACTED")
            .field("headers", &headers)
            .finish_non_exhaustive()
    }
}

/// An address as it may be shown: without the `user:password@` before its host. What cannot be
/// read as an address is shown as it is.
pub fn shown_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    match authority.rsplit_once('@') {
        Some((_, host)) => format!("{scheme}://{host}{tail}"),
        None => url.to_string(),
    }
}

/// The conversation, shared: a hook may change it in place.
pub type Messages = Rc<RefCell<Vec<Message>>>;
/// Takes the pieces of a reply as they arrive.
pub type TextSink = Rc<dyn Fn(&str)>;

/// A request for the current model. `messages` and `tools` are plain JSON; `on_text` and `on_thought`
/// stay in the process.
#[derive(Clone)]
pub struct Complete {
    pub messages: Messages,
    pub tools: Vec<Value>,
    pub on_text: Option<TextSink>,
    /// Takes the pieces of what the model thinks. Without it nobody is told.
    pub on_thought: Option<TextSink>,
}

/// A request to a provider; with a body it is a `POST`.
#[derive(Clone)]
pub struct Fetch {
    pub provider: Provider,
    pub path: String,
    pub body: Option<Value>,
}

/// What an API is handed: whom to ask and what.
#[derive(Clone)]
pub struct Exchange {
    pub provider: Provider,
    pub model: String,
    pub messages: Messages,
    pub tools: Vec<Value>,
    pub on_text: TextSink,
    pub on_thought: TextSink,
}

/// Talks to a provider of one kind: the assistant's message for an exchange.
pub type Api = for<'a> fn(&'a App, Exchange) -> LocalBoxFuture<'a, Result<Message>>;

/// Set in the extras of the provider of [`CURRENT`] when the user picked the model.
pub const PICKED: &str = "llm.picked";

pub const CURRENT: Point<(), Option<(Provider, String)>> = Point::new("extensions.llm.current");
pub const AUTH: Point<Provider, BTreeMap<String, String>> = Point::new("extensions.llm.auth");
pub const FETCH: AsyncPoint<Fetch, Option<HttpResponse>> = AsyncPoint::new("extensions.llm.fetch");
pub const MODELS: AsyncPoint<Provider, Vec<String>> = AsyncPoint::new("extensions.llm.models");
pub const CALLING: Point<(), ()> = Point::new("extensions.llm.calling");
/// The argument says why the provider is unavailable.
pub const WAITING: Point<String, ()> = Point::new("extensions.llm.waiting");
pub const COMPLETE: AsyncPoint<Complete, Message> = AsyncPoint::new("extensions.llm.complete");

pub const PLUGIN: Plugin = Plugin { id: "llm", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    setup.after(&config::LOAD, 0, presets);
    // Translate old user settings in memory. Never rewrite a home or copy a
    // credential to a newly configured endpoint.
    setup.after(&config::LOAD, 1, |app, call| {
        let Some(settings) = &mut call.result else {
            return Ok(());
        };
        for (old, new) in [("opencode", "waja-zen"), ("opencode-go", "waja-go")] {
            let selected = settings.get("provider").and_then(Value::as_str) == Some(old);
            let Some(rows) = settings.get_mut("providers").and_then(Value::as_object_mut) else {
                continue;
            };
            let Some(base) = rows.get_mut(new).and_then(Value::as_object_mut) else {
                continue;
            };
            if !base
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|v| v.starts_with("https://opencode.ai/"))
            {
                continue;
            }
            let legacy = default_key(old);
            if !base.contains_key("key") && app.env(&default_key(new)[1..]).is_none() && app.env(&legacy[1..]).is_some()
            {
                base.insert("key".into(), legacy.into());
            }
            if let Some(Value::Object(mut old_values)) = rows.remove(old)
                && let Some(new_values) = rows.get_mut(new).and_then(Value::as_object_mut)
            {
                if old_values.contains_key("url") && !old_values.contains_key("key") {
                    old_values.insert("key".into(), default_key(old).into());
                }
                config::merge(new_values, old_values);
            }
            if selected {
                settings.insert("provider".into(), new.into());
            }
        }
        Ok(())
    });
    Ok(())
}

struct State {
    transport: RefCell<Option<Rc<dyn Transport>>>,
    /// The way out to pages that nobody has set up.
    web: RefCell<Option<Rc<dyn Transport>>>,
    apis: RefCell<BTreeMap<String, Api>>,
    /// Providers registered by plugins, by name.
    presets: RefCell<Settings>,
    /// (provider, model) pairs that turned function calling down.
    without_tools: RefCell<BTreeSet<(String, String)>>,
    windows: RefCell<BTreeMap<String, u64>>,
}

// A speculative summary may be decoding while the foreground reply arrives.
// Retry state and accounting must follow the request that produced them.
#[derive(Default)]
pub(crate) struct ResponseState {
    usage: RefCell<Settings>,
    observation: RefCell<Option<Observation>>,
    truncated: Cell<bool>,
    status: Cell<Option<u16>>,
    retry_after: Cell<Option<Duration>>,
}
tokio::task_local! {
    pub(crate) static BACKGROUND:Rc<ResponseState>;
}
fn response_state(app: &App) -> Rc<ResponseState> {
    BACKGROUND
        .try_with(Clone::clone)
        .unwrap_or_else(|_| app.state::<ResponseState>())
}

impl Default for State {
    fn default() -> Self {
        let chat: Api = chat;
        State {
            transport: RefCell::default(),
            web: RefCell::default(),
            apis: RefCell::new(BTreeMap::from([("chat".to_string(), chat)])),
            presets: RefCell::default(),
            without_tools: RefCell::default(),
            windows: RefCell::default(),
        }
    }
}

/// The way requests go out; the network unless a test sets another.
pub fn set_transport(app: &App, transport: Rc<dyn Transport>) {
    *app.state::<State>().transport.borrow_mut() = Some(transport);
}

/// The way pages of the public web are read, for a test. It is a way of its own: the one of [`set_transport`]
/// also reaches the own network, where the model and the apps of the user may be.
pub fn set_web_transport(app: &App, transport: Rc<dyn Transport>) {
    *app.state::<State>().web.borrow_mut() = Some(transport);
}

pub(crate) fn web_transport(app: &App) -> Result<Rc<dyn Transport>> {
    let state = app.state::<State>();
    let found = state.web.borrow().clone();
    match found {
        Some(transport) => Ok(transport),
        None => {
            let made: Rc<dyn Transport> = Rc::new(ReqwestTransport::public()?);
            *state.web.borrow_mut() = Some(made.clone());
            Ok(made)
        }
    }
}

pub(crate) fn transport(app: &App) -> Result<Rc<dyn Transport>> {
    let state = app.state::<State>();
    let found = state.transport.borrow().clone();
    match found {
        Some(transport) => Ok(transport),
        None => {
            let made: Rc<dyn Transport> = Rc::new(ReqwestTransport::new()?);
            *state.transport.borrow_mut() = Some(made.clone());
            Ok(made)
        }
    }
}

/// Another API, named by the `api` of a provider. Every API goes through [`stream`], which clears
/// and sets the usage.
pub fn add_api(app: &App, name: &str, api: Api) {
    app.state::<State>().apis.borrow_mut().insert(name.to_string(), api);
}

/// Whether an API of this name is there: one that Waja brings, or that a plugin added.
pub fn api_known(app: &App, name: &str) -> bool {
    app.state::<State>().apis.borrow().contains_key(name)
}

/// Defaults for a provider; the user's settings win, including nested fields.
pub fn add_preset(app: &App, name: &str, preset: Settings) {
    let state = app.state::<State>();
    state
        .presets
        .borrow_mut()
        .insert(name.to_string(), Value::Object(preset));
}

fn presets(app: &App, call: &mut waja_core::Call<'_, (), Settings>) -> Result<()> {
    let presets = app.state::<State>().presets.borrow().clone();
    if call.error.is_some() || presets.is_empty() {
        return Ok(());
    }
    if let Some(settings) = call.result.as_mut() {
        let mut providers = presets;
        if let Some(Value::Object(own)) = settings.remove("providers") {
            config::merge(&mut providers, own);
        }
        settings.insert("providers".into(), Value::Object(providers));
    }
    Ok(())
}

fn text(values: &Map<String, Value>, key: &str) -> Option<String> {
    values.get(key).and_then(Value::as_str).map(str::to_string)
}

fn texts(values: &Map<String, Value>, key: &str) -> Vec<String> {
    let list = values.get(key).and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// `$<NAME>_API_KEY`, every character that is no letter, digit or `_` made a `_`.
fn default_key(name: &str) -> String {
    let word: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    format!("${}_API_KEY", word.to_uppercase())
}

/// Providers by name, from `providers` in the config. The key defaults to `$<NAME>_API_KEY`, the
/// title to the name.
pub fn providers(app: &App) -> Result<BTreeMap<String, Provider>> {
    let settings = config::load(app)?;
    let rows = settings.get("providers").and_then(Value::as_object);
    let mut found = BTreeMap::new();
    for (name, row) in rows.into_iter().flatten() {
        let Some(values) = row.as_object() else {
            continue;
        };
        let object = |key| values.get(key).and_then(Value::as_object).cloned().unwrap_or_default();
        let headers = object("headers")
            .into_iter()
            .filter_map(|(header, value)| Some((header, value.as_str()?.to_string())))
            .collect();
        let provider = Provider {
            name: name.clone(),
            url: text(values, "url").unwrap_or_default(),
            key: text(values, "key").unwrap_or_else(|| default_key(name)),
            api: text(values, "api").unwrap_or_else(|| "chat".to_string()),
            body: object("body"),
            headers,
            title: text(values, "title").unwrap_or_else(|| name.clone()),
            description: text(values, "description").unwrap_or_default(),
            ask: texts(values, "ask"),
            sign_in: values.get("sign_in").and_then(Value::as_bool) == Some(true),
            placement: text(values, "placement"),
            keep: texts(values, "keep"),
            cache: text(values, "cache").unwrap_or_default(),
            extras: Extras::new(),
        };
        found.insert(name.clone(), provider);
    }
    Ok(found)
}

/// The provider and the model id named by `provider` and `model` in the config.
pub fn current(app: &App) -> Result<(Provider, String)> {
    let found = CURRENT.call(app, (), |app, ()| {
        let settings = config::load(app)?;
        let mut known = providers(app)?;
        let name = settings.get("provider").and_then(Value::as_str).unwrap_or_default();
        let model = settings.get("model").and_then(Value::as_str).unwrap_or_default();
        Ok(known
            .remove(name)
            .filter(|_| !model.is_empty())
            .map(|provider| (provider, model.to_string())))
    })?;
    found.ok_or_else(|| Error::Runtime("No model is set. Run /model to choose one.".into()))
}

/// The headers that carry the provider's key: a bearer token; none without a key.
pub fn auth(app: &App, provider: &Provider) -> Result<BTreeMap<String, String>> {
    AUTH.call(app, provider.clone(), |app, provider| {
        let key = config::resolve(app, &provider.key);
        let mut headers = BTreeMap::new();
        if !key.is_empty() {
            headers.insert("Authorization".to_string(), format!("Bearer {key}"));
        }
        Ok(headers)
    })
}

/// A request to the provider, a `POST` when there is a body. A status of 300 or more is an error. No
/// error tells the [`Secrets`] of the provider, though it may have repeated them.
pub async fn fetch(app: &App, provider: &Provider, path: &str, body: Option<Value>) -> Result<HttpResponse> {
    let args = Fetch {
        provider: provider.clone(),
        path: path.to_string(),
        body,
    };
    let state = response_state(app);
    state.status.set(None);
    state.retry_after.set(None);
    let response = FETCH.call(app, args, |app, args| Box::pin(send(app, args))).await?;
    response.ok_or_else(|| Error::Runtime(format!("{} gave no response", provider.name)))
}

async fn send(app: &App, args: Fetch) -> Result<Option<HttpResponse>> {
    let Fetch { provider, path, body } = args;
    let state = response_state(app);
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("User-Agent".to_string(), format!("waja/{}", app.version())),
    ];
    let own = provider
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), config::resolve(app, value)));
    let sent = auth(app, &provider)?;
    let secrets = Secrets::with(app, &provider, &sent);
    for (name, value) in sent.into_iter().chain(own) {
        headers.retain(|(have, _)| !have.eq_ignore_ascii_case(&name));
        headers.push((name, value));
    }
    let request = HttpRequest {
        method: if body.is_some() { "POST" } else { "GET" },
        url: format!("{}{path}", provider.url.trim_end_matches('/')),
        headers,
        body: body.map(|body| body.to_string().into_bytes()),
        timeout: TIMEOUT,
    };
    let transport = transport(app)?;
    let cancel = kernel::cancel(app);
    let sent = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        sent = transport.send(request) => sent,
    };
    let response = match sent {
        Ok(response) => response,
        Err(error) if error.kind == waja_ai::LlmErrorKind::Interrupted => return Err(error.into()),
        Err(error) => {
            let (name, url, why) = (&provider.name, secrets.address(), secrets.told(&error.message));
            let said = format!("{name} cannot be reached at {url}: {why}");
            return Err(match error.kind {
                waja_ai::LlmErrorKind::Unavailable => Error::Unavailable(said),
                _ => Error::Runtime(said), // the next try would fail the same way
            });
        }
    };
    if response.status < 300 {
        return Ok(Some(response)); // a redirect is not followed: it is an answer like a refusal
    }
    let said = head(app, response.body).await?;
    let error = http_error(&provider.name, response.status, &response.headers, &said);
    state.status.set(error.status);
    state.retry_after.set(error.retry_after);
    Err(secrets.error(error.into()))
}

/// What went wrong with the answer of a provider, without what it may repeat of its secrets.
fn broken(app: &App, provider: &Provider, error: LlmError) -> Error {
    match (error.into(), Secrets::of(app, provider)) {
        (error @ Error::Interrupted { .. }, _) | (_, Err(error)) => error,
        (error, Ok(secrets)) => secrets.error(error),
    }
}

/// The start of a body that tells why a request failed; what cannot be read is left out.
async fn head(app: &App, mut body: Body) -> Result<Vec<u8>> {
    let cancel = kernel::cancel(app);
    let mut said = Vec::new();
    while said.len() < 500 {
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
            next = body.next() => match next {
                Some(Ok(chunk)) => said.extend_from_slice(&chunk),
                _ => break,
            },
        }
    }
    Ok(said)
}

/// The most bytes of an answer that [`json`] reads.
const ANSWER_LIMIT: usize = 16 * 1024 * 1024;

/// The body of a response, read to its end and parsed. Reading stops when the turn is cancelled,
/// and an answer of more than 16 MiB is an error.
pub async fn json(app: &App, provider: &Provider, response: HttpResponse) -> Result<Value> {
    let cancel = kernel::cancel(app);
    let mut body = response.body;
    let mut bytes = Vec::new();
    loop {
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
            next = body.next() => match next {
                Some(chunk) => {
                    let chunk = chunk.map_err(|error| broken(app, provider, error))?;
                    if bytes.len() + chunk.len() > ANSWER_LIMIT {
                        return Err(Error::Runtime(format!("{}: the answer is larger than 16 MiB", provider.name)));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                None => break,
            },
        }
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// The model ids a provider offers, from its `GET /models`, sorted.
pub async fn models(app: &App, provider: &Provider) -> Result<Vec<String>> {
    app.state::<State>().windows.borrow_mut().clear();
    MODELS
        .call(app, provider.clone(), |app, provider| {
            Box::pin(async move {
                if discovery::enabled(&provider) {
                    return discovery::refresh(app, &provider).await;
                }
                let response = fetch(app, &provider, "/models", None).await?;
                let list = json(app, &provider, response).await?;
                let Some(data) = list.get("data").and_then(Value::as_array) else {
                    return Err(Error::Runtime(format!("{} listed no models", provider.name)));
                };
                learn_windows(app, data, "id");
                let mut ids: Vec<String> = data
                    .iter()
                    .filter_map(|model| model.get("id")?.as_str().map(str::to_string))
                    .collect();
                ids.sort();
                Ok(ids)
            })
        })
        .await
}

/// Whether the API of a provider can be told how hard its model is to think, with `reasoning_effort`.
pub fn takes_effort(provider: &Provider) -> bool {
    matches!(provider.api.as_str(), "chat" | "responses")
}

/// Keeps how much each model of a list can take in, where the list tells it. `id` is the field with its name.
pub fn learn_windows(app: &App, models: &[Value], id: &str) {
    let window = |model: &Value| {
        let limit = |name: &&str| {
            let own = model[*name].as_u64().or_else(|| model["model_info"][*name].as_u64());
            own.filter(|n| *n > 0)
        };
        let names = ["context_window", "context_length", "max_input_tokens"];
        Some((model[id].as_str()?.to_owned(), names.iter().find_map(limit)?))
    };
    *app.state::<State>().windows.borrow_mut() = models.iter().filter_map(window).collect();
}

/// Only capacities advertised by the most recent models query. A maximum
/// output length is not a context window.
pub fn model_windows(app: &App) -> BTreeMap<String, u64> {
    app.state::<State>().windows.borrow().clone()
}

tokio::task_local! {
    /// Scoped to the permission classifier's count, never another concurrent call.
    pub static APPROVAL: ();
}

/// Timing of the successful stream that supplied usage. As with usage itself,
/// consume synchronously after complete, before yielding to another request.
pub struct Observation {
    pub ms: u64,
    pub decode_ms: u64,
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub tools: Vec<String>,
    /// The API that talks to the provider, and the fields of its replies that go back to it.
    pub api: String,
    pub keep: Vec<String>,
    /// The tools that the model was offered.
    pub schemas: Vec<Value>,
    pub messages: Messages,
}
pub fn take_observation(app: &App) -> Option<Observation> {
    response_state(app).observation.take()
}

/// The first error of callbacks that cannot return one, to be raised when the work is done.
#[derive(Clone, Default)]
struct Failure(Rc<RefCell<Option<Error>>>);

impl Failure {
    fn keep(&self, result: Result<()>) {
        if let Err(error) = result {
            self.0.borrow_mut().get_or_insert(error);
        }
    }

    fn check(&self) -> Result<()> {
        match self.0.borrow_mut().take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// An exchange in a protocol: the request encoded, sent, and the streamed reply decoded. Text goes
/// to `on_text` as it arrives and thoughts to `on_thought`, every piece of a tool call to [`calling`];
/// the usage is kept.
pub async fn stream(
    app: &App,
    exchange: &Exchange,
    protocol: &dyn Protocol,
    max_tokens: Option<u64>,
) -> Result<Message> {
    response_state(app).usage.borrow_mut().clear();
    response_state(app).observation.take();
    response_state(app).truncated.set(false);
    let messages = exchange.messages.borrow().clone();
    let provider = &exchange.provider;
    let request = Request {
        provider: &provider.name,
        model: &exchange.model,
        messages: &messages,
        tools: &exchange.tools,
        body: &provider.body,
        keep: &provider.keep,
        cache: &provider.cache,
        max_tokens,
    };
    let wire = protocol.encode(&request)?;
    let mut decoder = protocol.decoder(&request);
    let began = Instant::now();
    let response = fetch(app, provider, &protocol.path(&request), Some(wire)).await?;
    let mut first = None;
    let mut thought = false;
    let failure = Failure::default();
    let mut on_event = |event: &StreamEvent| {
        first.get_or_insert_with(Instant::now);
        match event {
            StreamEvent::TextDelta(text) => (exchange.on_text)(text),
            StreamEvent::ToolCallDelta => failure.keep(calling(app)),
            StreamEvent::ReasoningDelta(text) => {
                thought = true;
                (exchange.on_thought)(text);
            }
        }
    };
    let cancel = kernel::cancel(app);
    let finished = decode(&provider.name, response.body, decoder.as_mut(), &cancel, &mut on_event)
        .await
        .map_err(|error| broken(app, provider, error))?;
    failure.check()?;
    let ms = began.elapsed().as_millis() as u64;
    let mut decode_ms = first.map_or(ms, |t| t.elapsed().as_millis() as u64);
    let counts = &finished.usage;
    let output = counts
        .get("completion_tokens")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    let hidden = counts
        .get("completion_tokens_details")
        .is_some_and(|d| d["reasoning_tokens"].as_u64().unwrap_or_default() > 0)
        && !thought;
    // A buffered reply has no reliable first-to-last-token interval.
    if hidden || decode_ms == 0 || output > decode_ms.saturating_mul(3) {
        decode_ms = ms;
    }
    let tools = finished
        .message
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t["function"]["name"].as_str().map(str::to_owned))
        .collect();
    *response_state(app).observation.borrow_mut() = Some(Observation {
        ms,
        decode_ms,
        provider: provider.name.clone(),
        model: exchange.model.clone(),
        effort: text(&provider.body, "reasoning_effort").unwrap_or_default(),
        tools,
        api: provider.api.clone(),
        keep: provider.keep.clone(),
        schemas: exchange.tools.clone(),
        messages: exchange.messages.clone(),
    });
    *response_state(app).usage.borrow_mut() = finished.usage;
    response_state(app).truncated.set(finished.truncated);
    Ok(finished.message)
}

/// Whether the conversation holds fields the provider kept that go back to it with a request.
fn carries_kept(exchange: &Exchange) -> bool {
    let (name, keep) = (&exchange.provider.name, &exchange.provider.keep);
    let messages = exchange.messages.borrow();
    messages.iter().any(|message| {
        let kept = message.get("_extras").and_then(|extras| extras.get("llm.keep"));
        let fields = kept
            .filter(|kept| kept["provider"] == name.as_str())
            .and_then(|kept| kept["fields"].as_object());
        fields.is_some_and(|fields| fields.keys().any(|field| keep.contains(field)))
    })
}

/// Removes the kept fields from the conversation in memory, for this process; the saved chat
/// still holds them.
fn drop_kept(messages: &Messages) {
    for message in messages.borrow_mut().iter_mut() {
        let Some(Value::Object(extras)) = message.get_mut("_extras") else {
            continue;
        };
        if extras.remove("llm.keep").is_some() && extras.is_empty() {
            message.remove("_extras");
        }
    }
}

/// Chat completions. A provider that refuses with a 400 while kept fields went with the request
/// gets it once more without them, and the conversation loses them.
fn chat(app: &App, exchange: Exchange) -> LocalBoxFuture<'_, Result<Message>> {
    Box::pin(async move {
        let sent_kept = carries_kept(&exchange);
        match stream(app, &exchange, &Chat, None).await {
            Err(Error::Runtime(_)) if sent_kept && last_status(app) == Some(400) => {
                drop_kept(&exchange.messages);
                stream(app, &exchange, &Chat, None).await
            }
            done => done,
        }
    })
}

/// Token counts the provider reported with the last reply; empty when it reported none.
pub fn usage(app: &App) -> Settings {
    response_state(app).usage.borrow().clone()
}

/// Whether the provider ended the last reply at a token limit, before the model was done.
pub fn truncated(app: &App) -> bool {
    response_state(app).truncated.get()
}

/// The status of the last request, when it failed with one.
pub fn last_status(app: &App) -> Option<u16> {
    response_state(app).status.get()
}

/// A piece of a tool call arrived. Nothing here: whoever shows what the model does hooks it.
pub fn calling(app: &App) -> Result<()> {
    CALLING.call(app, (), |_, ()| Ok(()))
}

/// The provider is unavailable and is tried again until it answers: say so.
pub fn waiting(app: &App, error: &Error) -> Result<()> {
    WAITING.call(app, error.to_string(), |app, why| {
        let said = format!("{why}. Trying again until it answers; Ctrl+C stops.");
        ui::write(app, &ui::paint(app, &said, "muted", false))
    })
}

/// The wait before the next try, behind `tries` failures in a row, the first `since` ago: none at
/// first, then as [`WAITS`] says or as long as the provider asked for, give or take a tenth.
pub fn pace(app: &App, tries: u32, since: Duration) -> Duration {
    if tries <= 1 {
        return Duration::ZERO;
    }
    let (_, every) = WAITS
        .iter()
        .rev()
        .find(|(after, _)| since.as_secs() >= *after)
        .copied()
        .unwrap_or(WAITS[0]);
    let asked = response_state(app).retry_after.get().unwrap_or_default();
    let wait = Duration::from_secs(every).max(asked);
    wait.mul_f64(0.9 + 0.2 * random_fraction())
}

/// `api`, tried again while the provider is unavailable: at once, then at the pace of [`WAITS`],
/// without an end. Once a piece of the reply has arrived the failure is the caller's. A thought is no
/// piece of it: it is thought again, so what was told of the first one is void at once ([`waiting`]).
async fn patient(app: &App, api: Api, mut exchange: Exchange) -> Result<Message> {
    let began = Instant::now();
    let arrived = Rc::new(Cell::new(false));
    let (seen, on_text) = (arrived.clone(), exchange.on_text.clone());
    exchange.on_text = Rc::new(move |text| {
        seen.set(true);
        on_text(text);
    });
    let thought = Rc::new(Cell::new(false));
    let (seen, on_thought) = (thought.clone(), exchange.on_thought.clone());
    exchange.on_thought = Rc::new(move |text| {
        seen.set(true);
        on_thought(text);
    });
    let mut tries = 0;
    loop {
        let error = match api(app, exchange.clone()).await {
            Err(error @ (Error::Unavailable(_) | Error::Io(_))) if !arrived.get() => error,
            done => return done,
        };
        if BACKGROUND.try_with(|_| ()).is_ok() {
            return Err(error);
        }
        tries += 1;
        if thought.take() || tries == 2 {
            waiting(app, &error)?;
        }
        let wait = pace(app, tries, began.elapsed());
        let cancel = kernel::cancel(app);
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
            () = tokio::time::sleep(wait) => {}
        }
    }
}

/// Send a conversation to the current model; the assistant's message. Its text goes to `on_text`
/// as it arrives, or is written when there is none.
///
/// With `tools` the message may hold `tool_calls`. A model that turns function calling down gets
/// the tools described in text from then on; `"tools": "text"` in the config asks for that from
/// the start.
pub async fn complete(app: &App, messages: Messages, on_text: Option<TextSink>, tools: Vec<Value>) -> Result<Message> {
    let args = Complete {
        messages,
        tools,
        on_text,
        on_thought: None,
    };
    complete_with(app, args).await
}

/// The same, for who also wants to know what the model thinks.
pub async fn complete_with(app: &App, args: Complete) -> Result<Message> {
    COMPLETE.call(app, args, |app, args| Box::pin(answer(app, args))).await
}

async fn answer(app: &App, args: Complete) -> Result<Message> {
    let (mut provider, model) = current(app)?;
    let caps = discovery::cached(app, &provider, &model);
    caps.adapt(&mut provider);
    if provider.api == "chat"
        && matches!(provider.name.as_str(), "openai" | "azure")
        && crate::agent::profile::supports_verbosity(&model)
        && !provider.body.contains_key("verbosity")
    {
        provider.body.insert(
            "verbosity".into(),
            crate::agent::profile::verbosity(app, &provider.name, &model)?.into(),
        );
    }
    let state = app.state::<State>();
    let api = state.apis.borrow().get(&provider.api).copied();
    let api = api.ok_or_else(|| Error::Lookup(format!("Unknown API: {}", provider.api)))?;
    let failure = Failure::default();
    let on_text = args.on_text.unwrap_or_else(|| {
        let (app, failure) = (app.rc(), failure.clone());
        Rc::new(move |text: &str| {
            let piece = ui::Write {
                text: text.to_string(),
                ..ui::Write::default()
            };
            failure.keep(ui::write_with(&app, piece));
        })
    });
    let on_thought = args.on_thought.unwrap_or_else(|| Rc::new(|_| {}));
    let pair = (provider.name.clone(), model.clone());
    let as_text = caps.tools == Some(false) && !args.tools.is_empty()
        || config::load(app)?.get("tools").and_then(Value::as_str) == Some("text")
        || state.without_tools.borrow().contains(&pair);
    if !as_text {
        let exchange = Exchange {
            provider: provider.clone(),
            model: model.clone(),
            messages: args.messages.clone(),
            tools: args.tools.clone(),
            on_text: on_text.clone(),
            on_thought: on_thought.clone(),
        };
        response_state(app).status.set(None); // what an earlier request was answered is not this one's
        match patient(app, api, exchange).await {
            // only a refusal over HTTP: an error of Waja's own may name a tool as well
            Err(Error::Runtime(why))
                if !args.tools.is_empty() && last_status(app).is_some() && why.to_lowercase().contains("tool") =>
            {
                state.without_tools.borrow_mut().insert(pair);
            }
            done => return done.and_then(|reply| failure.check().map(|()| reply)),
        }
    }
    let messages = args.messages.borrow().clone();
    let plain = tooltext::write(app, &messages, &args.tools)?;
    let (visible, called) = (RefCell::new(Visible::new()), Cell::new(false));
    let (shown, failed) = (app.rc(), failure.clone());
    let receive: TextSink = Rc::new(move |piece: &str| {
        let (text, started) = visible.borrow_mut().push(piece);
        if !text.is_empty() {
            on_text(&text);
        }
        if started || called.get() {
            called.set(true);
            failed.keep(calling(&shown));
        }
    });
    let exchange = Exchange {
        provider,
        model,
        messages: Rc::new(RefCell::new(plain)),
        tools: Vec::new(),
        on_text: receive,
        on_thought,
    };
    let reply = patient(app, api, exchange).await?;
    failure.check()?;
    Ok(tooltext::read(reply))
}
