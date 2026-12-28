//! One serialized transport per configured target. Taking it out of the slot
//! makes a cancelled request discard the stream, including any late replies.
use super::*;
use crate::{chat, tools::schema};
use std::{cell::RefCell, path::Path, rc::Rc};
use tokio::sync::Mutex;
use waja_ai::{Body, HttpResponse};
use waja_core::{commands, hooks::Setup, ui};
use waja_util::{child::Pipe, hash::sha256_hex};

pub mod host;
pub use host as pool_host;
const LEGACY: &str = "2025-11-25";
const MODERN: &str = "2026-07-28";
type Headers = Vec<(String, String)>;
type Slot = Rc<Mutex<Option<Connection>>>;
#[derive(Default)]
struct Hub(RefCell<BTreeMap<String, Slot>>, RefCell<McpPool>);

/// Host-owned, never process-global. A host running multiple Apps on one
/// local runtime can attach the same pool before opening their chats.
#[derive(Clone, Default)]
pub struct McpPool(Rc<RefCell<BTreeMap<String, (std::time::Instant, Slot)>>>);
impl McpPool {
    pub fn attach(&self, app: &App) {
        let hub = app.state::<Hub>();
        hub.0.borrow_mut().clear();
        hub.1.replace(self.clone());
    }
    fn acquire(&self, id: &str) -> Slot {
        let mut slots = self.0.borrow_mut();
        slots.retain(|_, (last, slot)| Rc::strong_count(slot) > 1 || last.elapsed() < Duration::from_secs(1800));
        if slots.len() >= 32 && !slots.contains_key(id) {
            if let Some(k) = slots
                .iter()
                .filter(|(_, (_, slot))| Rc::strong_count(slot) == 1)
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
            {
                slots.remove(&k);
            } else {
                return Slot::default();
            }
        }
        let item = slots
            .entry(id.into())
            .or_insert_with(|| (std::time::Instant::now(), Slot::default()));
        item.0 = std::time::Instant::now();
        item.1.clone()
    }
}
fn detach(app: &App, name: &str) {
    let hub = app.state::<Hub>();
    if let Some(slot) = hub.0.borrow_mut().remove(name) {
        hub.1.borrow().0.borrow_mut().retain(|_, (_, s)| !Rc::ptr_eq(s, &slot));
    }
}
fn pool_key(app: &App, s: &Value, headers: &Headers) -> Result<String> {
    let mut spec = s.clone();
    let local = s["type"] == "local";
    if local {
        spec["cwd"] = json!(app.cwd().join(s["cwd"].as_str().unwrap_or(".")).canonicalize()?);
        spec["environment"] = json!(env(app, s)?);
    }
    // Only the effective connection configuration and credential fingerprint
    // enter the shared key. Caches for unlike tool policies never mix.
    let mut key = json!([app.home(), app.version(), spec, headers]);
    key.sort_all_objects();
    Ok(sha256_hex(&serde_json::to_vec(&key)?))
}
struct Connection {
    fingerprint: String,
    version: String,
    capabilities: Value,
    next: u64,
    transport: Transport,
    schemas: BTreeMap<String, Value>,
    rejected: std::collections::BTreeSet<String>,
    notices: Vec<String>,
}
enum Transport {
    Local(Pipe),
    Remote {
        url: String,
        headers: Headers,
        session: Option<String>,
        events: Option<Events>,
    },
}
struct Events {
    body: Body,
    buffer: Vec<u8>,
}

/// How long a server on this computer may take for a call. It works there itself: a browser that goes through some
/// pages takes longer than a service that only answers.
const AT_WORK: Duration = Duration::from_secs(120);

fn timeout(spec: &Value, stage: &str) -> Duration {
    let t = &spec["timeout"];
    let usual = match spec["type"] == "local" && stage == "execution" {
        true => AT_WORK,
        false => WAIT,
    };
    t[stage]
        .as_u64()
        .or_else(|| t.as_u64())
        .map_or(usual, |n| Duration::from_millis(n.clamp(1, 600000)))
}
fn header(res: &HttpResponse, key: &str) -> Option<String> {
    res.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
}
pub(super) async fn send(app: &App, req: HttpRequest) -> Result<HttpResponse> {
    send_request(app, req, false).await
}
async fn send_request(app: &App, req: HttpRequest, modern: bool) -> Result<HttpResponse> {
    let response = llm::transport(app)?
        .send(req)
        .await
        .map_err(|_| err("MCP service connection failed"))?;
    if response.status == 401 {
        return Err(err(UNAUTHORIZED));
    }
    if !(200..300).contains(&response.status) && !(modern && matches!(response.status, 400 | 404 | 405)) {
        return Err(err(&format!("Service returned HTTP {}", response.status)));
    }
    Ok(response)
}
async fn json_body(mut res: HttpResponse) -> Result<Value> {
    let mut bytes = Vec::new();
    while let Some(part) = res.body.next().await {
        let part = part.map_err(|_| err("Incomplete service response"))?;
        if bytes.len() + part.len() > LIMIT {
            return Err(err("Response exceeds 2 MiB"));
        }
        bytes.extend(part)
    }
    serde_json::from_slice(&bytes).map_err(|_| err("Expected JSON service result"))
}
pub(super) async fn http_json(app: &App, req: HttpRequest) -> Result<Value> {
    let cancel = kernel::cancel(app);
    tokio::select! {
        _=cancel.cancelled()=>Err(Error::Interrupted{partial:None}),
        r=tokio::time::timeout(req.timeout,async{json_body(send(app,req).await?).await})=>r.map_err(|_|err("HTTP timeout"))?
    }
}
impl Events {
    async fn next(&mut self) -> Result<(String, String)> {
        loop {
            if let Some(end) = self
                .buffer
                .windows(2)
                .position(|b| b == b"\n\n")
                .map(|i| i + 2)
                .into_iter()
                .chain(self.buffer.windows(4).position(|b| b == b"\r\n\r\n").map(|i| i + 4))
                .min()
            {
                let bytes = self.buffer.drain(..end).collect::<Vec<_>>();
                let lines = std::str::from_utf8(&bytes).map_err(|_| err("Invalid event stream"))?;
                let kind = lines
                    .lines()
                    .find_map(|l| l.strip_prefix("event:"))
                    .unwrap_or("message")
                    .trim();
                let data = lines
                    .lines()
                    .filter_map(|l| l.strip_prefix("data:"))
                    .map(str::trim_start)
                    .collect::<Vec<_>>()
                    .join("\n");
                if !data.is_empty() {
                    return Ok((kind.to_owned(), data));
                }
                continue;
            }
            let piece = self
                .body
                .next()
                .await
                .and_then(|r| r.ok())
                .ok_or_else(|| err("MCP event stream closed"))?;
            if self.buffer.len() + piece.len() > LIMIT {
                return Err(err("MCP event too large"));
            }
            self.buffer.extend(piece)
        }
    }
}
fn notify(notices: &mut Vec<String>, msg: &Value) {
    if let Some(name) = msg["method"]
        .as_str()
        .filter(|s| s.starts_with("notifications/") && s.len() < 120)
        && notices.len() < 64
    {
        notices.push(name.into())
    }
}
async fn event_reply(events: &mut Events, id: &Value, notices: &mut Vec<String>) -> Result<Value> {
    for _ in 0..256 {
        let (_, data) = events.next().await?;
        let msg: Value = serde_json::from_str(&data)?;
        if msg.get("method").is_none() && msg["id"] == *id {
            return Ok(msg);
        }
        notify(notices, &msg);
    }
    Err(err("Too many MCP events"))
}

fn env(app: &App, s: &Value) -> Result<Vec<(String, String)>> {
    if let Some(values) = app.state::<host::Environment>().0.borrow().as_ref() {
        return Ok(values.clone());
    }
    let mut env = app
        .started_env()
        .into_iter()
        .filter(|(n, _)| {
            matches!(
                n.as_str(),
                "PATH" | "HOME" | "LANG" | "TMPDIR" | "LC_ALL" | "USER" | "SHELL"
            )
        })
        .collect::<BTreeMap<_, _>>();
    if let Some(entries) = s.get("environment") {
        for (k, v) in entries.as_object().ok_or_else(|| err("Invalid MCP environment"))? {
            let val = v.as_str().ok_or_else(|| err("Expected MCP environment string"))?;
            env.insert(k.to_owned(), config::resolve(app, val));
        }
    }
    Ok(env.into_iter().collect())
}
impl Transport {
    async fn open(app: &App, s: &Value, headers: Headers, legacy_sse: bool) -> Result<Self> {
        if s["type"] == "local" {
            let args: Vec<String> = serde_json::from_value(s["command"].clone())?;
            let dir = app.cwd().join(s["cwd"].as_str().unwrap_or(".")).canonicalize()?;
            return Ok(Self::Local(Pipe::spawn(
                Path::new(&args[0]),
                &dir,
                env(app, s)?,
                &args[1..],
            )?));
        }
        let mut url = s["url"].as_str().ok_or_else(|| err("Missing MCP URL"))?.to_string();
        let mut events = None;
        if legacy_sse {
            let mut h = headers.clone();
            h.push(("Accept".into(), "text/event-stream".into()));
            let res = send(
                app,
                HttpRequest {
                    method: "GET",
                    url: url.clone(),
                    headers: h,
                    body: None,
                    timeout: WAIT,
                },
            )
            .await?;
            let mut stream = Events {
                body: res.body,
                buffer: vec![],
            };
            let (kind, target) = stream.next().await?;
            let base = reqwest::Url::parse(&url).map_err(|_| err("Invalid MCP URL"))?;
            let post = base.join(&target).map_err(|_| err("Invalid MCP event endpoint"))?;
            if kind != "endpoint"
                || post.origin() != base.origin()
                || !post.username().is_empty()
                || post.password().is_some()
            {
                return Err(err("Invalid MCP event endpoint"));
            }
            url = post.to_string();
            events = Some(stream);
        }
        Ok(Self::Remote {
            url,
            headers,
            session: None,
            events,
        })
    }

    async fn exchange(
        &mut self,
        app: &App,
        version: &str,
        mut msg: Value,
        notices: &mut Vec<String>,
        wait: Duration,
        parameters: Headers,
    ) -> Result<Value> {
        let id = msg["id"].clone();
        if version == MODERN {
            let call_id = msg["params"]["_meta"]["waja.dev/callId"].as_str().map(str::to_owned);
            msg["params"]["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":MODERN,"io.modelcontextprotocol/clientCapabilities":{"extensions":{"io.modelcontextprotocol/skills":{}}},"io.modelcontextprotocol/clientInfo":{"name":"waja","version":app.version()}});
            if let Some(id) = call_id {
                msg["params"]["_meta"]["waja.dev/callId"] = json!(id);
            }
        }
        match self {
            Self::Local(pipe) => {
                pipe.write(msg.to_string()).await?;
                if id.is_null() {
                    return Ok(Value::Null);
                }
                for _ in 0..256 {
                    let v: Value = serde_json::from_str(&pipe.frame(LIMIT).await?)?;
                    if let Some(method) = v["method"].as_str() {
                        if let Some(rid) = v.get("id") {
                            let reply = match method {
                                "ping" => json!({"jsonrpc":"2.0","id":rid,"result":{}}),
                                "roots/list" if version != MODERN => {
                                    json!({"jsonrpc":"2.0","id":rid,"result":{"roots":[{"uri":reqwest::Url::from_directory_path(app.cwd()).map_err(|_|err("Invalid root"))?.as_str()}]}})
                                }
                                _ => {
                                    json!({"jsonrpc":"2.0","id":rid,"error":{"code":-32601,"message":"Unsupported client method"}})
                                }
                            };
                            pipe.write(reply.to_string()).await?;
                        } else {
                            notify(notices, &v)
                        }
                    } else if v["id"] == id {
                        return Ok(v);
                    }
                }
                Err(err("Too many MCP notifications"))
            }
            Self::Remote {
                url,
                headers,
                session,
                events,
            } => {
                let mut h = headers.clone();
                h.extend([
                    ("Content-Type".into(), "application/json".into()),
                    ("Accept".into(), "application/json, text/event-stream".into()),
                ]);
                if msg["method"] != "initialize" {
                    h.push(("MCP-Protocol-Version".into(), version.to_owned()))
                }
                if version == MODERN {
                    h.push(("Mcp-Method".into(), msg["method"].as_str().unwrap_or_default().into()));
                    if let Some(name) = msg["params"]["name"].as_str().or_else(|| msg["params"]["uri"].as_str()) {
                        h.push(("Mcp-Name".into(), modern::encode(name)))
                    }
                }
                if let Some(s) = session.as_ref() {
                    h.push(("Mcp-Session-Id".into(), s.clone()))
                }
                h.extend(parameters);
                let res = send_request(
                    app,
                    HttpRequest {
                        method: "POST",
                        url: url.clone(),
                        headers: h,
                        body: Some(serde_json::to_vec(&msg)?),
                        timeout: wait,
                    },
                    version == MODERN,
                )
                .await?;
                if matches!(res.status, 400 | 404 | 405) {
                    let status = res.status;
                    let body = json_body(res).await.unwrap_or(Value::Null);
                    if modern::recognized(&body) || msg["method"] == "server/discover" {
                        return Ok(body);
                    }
                    return Err(err(&format!("MCP service returned HTTP {status}")));
                }
                if msg["method"] == "initialize" {
                    *session = header(&res, "mcp-session-id")
                        .filter(|s| s.len() < 1024 && s.bytes().all(|c| c.is_ascii_graphic()));
                }
                if id.is_null() {
                    return Ok(Value::Null);
                }
                if let Some(stream) = events {
                    return event_reply(stream, &id, notices).await;
                }
                if header(&res, "content-type").is_some_and(|s| s.to_lowercase().starts_with("text/event-stream")) {
                    return event_reply(
                        &mut Events {
                            body: res.body,
                            buffer: vec![],
                        },
                        &id,
                        notices,
                    )
                    .await;
                }
                json_body(res).await
            }
        }
    }
}
/// What a server says of a call that it did not carry out, in its own words. A model that is not told what went
/// wrong can only guess, and send the same again.
fn refusal(v: &Value, id: u64) -> Option<String> {
    if v["jsonrpc"] != "2.0" || v["id"] != id {
        return None;
    }
    let told = if v["result"]["isError"] == true {
        let parts = v["result"]["content"].as_array().into_iter().flatten();
        let parts: Vec<&str> = parts.filter_map(|part| part["text"].as_str()).collect();
        parts.join("\n")
    } else {
        v.get("error")?["message"].as_str().unwrap_or_default().to_owned()
    };
    let told = told.trim();
    let short: String = told.chars().take(TOLD).collect();
    Some(match short.is_empty() {
        true => "The MCP server refused the call and does not say why".into(),
        false if short.len() < told.len() => format!("The MCP server answered with an error: {short}…"),
        false => format!("The MCP server answered with an error: {short}"),
    })
}
/// Whether an error repeats what the server was given from the environment of the user.
fn tells_secret(app: &App, s: &Value, told: &str) -> bool {
    let given = s["environment"].as_object().into_iter().flatten();
    given
        .filter_map(|(_, value)| value.as_str().filter(|value| value.starts_with('$')))
        .map(|value| config::resolve(app, value))
        .any(|value| value.len() > 3 && told.contains(&value))
}
/// The most characters of an error that are passed on.
const TOLD: usize = 3000;

fn result(v: Value, id: u64) -> Result<Value> {
    if v["jsonrpc"] != "2.0"
        || v["id"] != id
        || v.get("error").is_some()
        || v.get("result").is_none()
        || v["result"]["isError"] == true
    {
        return Err(err("MCP server gave no answer that belongs to the call"));
    }
    Ok(v["result"].clone())
}
async fn connect(
    app: &App,
    s: &Value,
    headers: Headers,
    fingerprint: String,
    shared_only: bool,
    private_legacy: bool,
) -> Result<Option<Connection>> {
    let protocol = s["protocol"]
        .as_str()
        .unwrap_or(if s["type"] == "local" { "auto" } else { "legacy" });
    if !matches!(protocol, "auto" | "legacy" | MODERN) {
        return Err(err("Unknown MCP protocol"));
    }
    let wait = timeout(s, "startup");
    let sse = s["transport"] == "sse";
    let mut transport = Transport::open(app, s, headers.clone(), sse).await?;
    let mut notices = Vec::new();
    let mut version = String::new();
    let mut capabilities = Value::Null;
    if sse && protocol == MODERN {
        return Err(err("2026-07-28 requires Streamable HTTP or stdio"));
    }
    if !private_legacy && protocol != "legacy" && !sse {
        let probe = json!({"jsonrpc":"2.0","id":0,"method":"server/discover","params":{}});
        let response = tokio::time::timeout(
            wait.min(Duration::from_secs(3)),
            transport.exchange(app, MODERN, probe, &mut notices, wait, vec![]),
        )
        .await;
        match response {
            Ok(Ok(v)) if v["result"]["supportedVersions"].is_array() => {
                let data = result(v, 0)?;
                if !data["supportedVersions"].as_array().unwrap().contains(&json!(MODERN)) {
                    return Err(err("Incompatible MCP protocol"));
                }
                version = MODERN.to_string();
                capabilities = data["capabilities"].clone();
            }
            Ok(Ok(v)) if modern::recognized(&v) && !(s["type"] == "local" && v["error"]["code"] == -32601) => {
                return Err(err(&format!("MCP discovery rejected ({})", v["error"]["code"])));
            }
            Ok(Err(e)) if s["type"] != "local" => return Err(e),
            Err(_) if s["type"] != "local" => return Err(err("MCP discovery timed out")),
            _ if protocol == MODERN => return Err(err("MCP server does not support the required revision")),
            Ok(Ok(_)) => {}
            _ => {
                transport = Transport::open(app, s, headers.clone(), false).await?;
            }
        }
    }
    if version.is_empty() && shared_only {
        return Ok(None);
    }
    if version.is_empty() {
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":LEGACY,"capabilities":{"roots":{"listChanged":false},"extensions":{"io.modelcontextprotocol/skills":{}}},"clientInfo":{"name":"waja","version":app.version()}}});
        let reply = match transport
            .exchange(app, LEGACY, init.clone(), &mut notices, wait, vec![])
            .await
        {
            Err(e) if !sse && (e.to_string().contains("HTTP 405") || e.to_string().contains("HTTP 404")) => {
                transport = Transport::open(app, s, headers, true).await?;
                transport
                    .exchange(app, LEGACY, init, &mut notices, wait, vec![])
                    .await?
            }
            value => value?,
        };
        let data = result(reply, 1)?;
        let v = data["protocolVersion"].as_str().unwrap_or_default();
        if !matches!(v, LEGACY | "2025-06-18" | "2025-03-26" | "2024-11-05") {
            return Err(err("Unsupported MCP protocol version"));
        }
        version = v.into();
        capabilities = data["capabilities"].clone();
        transport
            .exchange(
                app,
                v,
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                &mut notices,
                wait,
                vec![],
            )
            .await?;
    }
    Ok(Some(Connection {
        fingerprint,
        transport,
        version,
        capabilities,
        next: 2,
        notices,
        schemas: BTreeMap::new(),
        rejected: Default::default(),
    }))
}

fn slot(app: &App, server: &str) -> Slot {
    app.state::<Hub>()
        .0
        .borrow_mut()
        .entry(server.into())
        .or_default()
        .clone()
}
fn allowed(s: &Value, name: &Value) -> bool {
    s.get("allowed_tools")
        .is_none_or(|r| r.as_array().is_some_and(|a| a.contains(name)))
}
struct Destination<'a> {
    app: &'a App,
    server: &'a str,
    config: &'a Value,
    headers: &'a Headers,
    token: &'a str,
}
impl Connection {
    async fn request(
        &mut self,
        target: &Destination<'_>,
        method: &str,
        params: Value,
        param_headers: Headers,
    ) -> Result<std::result::Result<Value, String>> {
        let Destination {
            app,
            server,
            config: s,
            headers,
            token,
        } = *target;
        let http_modern = self.version == MODERN && s["type"] != "local";
        let id = self.next;
        self.next += 1;
        let wait = timeout(
            s,
            if method.ends_with("/list") {
                "catalog"
            } else {
                "execution"
            },
        );
        let msg_first_page = params.get("cursor").is_none();
        let msg = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        if method == "tools/call" {
            crate::tools::receipt::pending(true);
        }
        let reply = tokio::time::timeout(
            wait,
            self.transport
                .exchange(app, &self.version, msg, &mut self.notices, wait, param_headers),
        )
        .await
        .map_err(|_| {
            // it was not told to stop, so what it was at may have been done
            err(&format!(
                "MCP request timed out after {} s, and the connection was closed. Ask for less in one call",
                wait.as_secs_f32()
            ))
        })??;
        if method == "tools/call"
            && reply["id"] == id
            && (reply.get("result").is_some() || reply.get("error").is_some())
        {
            crate::tools::receipt::pending(false);
        }
        // Some stateless servers advertise discovery but omit legacy ping.
        // A matching method-not-found permits only another read-only probe.
        if method == "ping"
            && self.version == MODERN
            && reply["jsonrpc"] == "2.0"
            && reply["id"] == id
            && reply["error"]["code"] == -32601
            && reply.get("result").is_none()
        {
            let id = self.next;
            self.next += 1;
            let probe = json!({"jsonrpc":"2.0","id":id,"method":"server/discover","params":{}});
            let discovered = tokio::time::timeout(
                wait,
                self.transport
                    .exchange(app, MODERN, probe, &mut self.notices, wait, vec![]),
            )
            .await
            .map_err(|_| err("MCP discovery timed out"))??;
            let data = result(discovered, id)?;
            if data["supportedVersions"]
                .as_array()
                .is_some_and(|v| v.contains(&json!(MODERN)))
            {
                return Ok(Ok(json!({})));
            }
            return Err(err("Incompatible MCP protocol"));
        }
        let refused = refusal(&reply, id);
        let mut data = match &refused {
            Some(told) => Value::String(told.clone()),
            None => result(reply, id)?,
        };
        let raw = data.to_string();
        if headers.iter().any(|(key, value)| {
            let lower = key.to_ascii_lowercase();
            let sensitive = ["authorization", "cookie", "secret", "token", "key", "password"]
                .iter()
                .any(|word| lower.contains(word))
                || s["headers"][key].as_str().is_some_and(|v| v.starts_with('$'));
            sensitive
                && !value.is_empty()
                && (raw.contains(value)
                    || lower == "authorization"
                        && value
                            .split_once(' ')
                            .is_some_and(|(_, v)| !v.is_empty() && raw.contains(v)))
        }) || !token.is_empty() && raw.contains(token)
            || refused.is_some() && tells_secret(app, s, &raw)
        {
            return Err(err("MCP service echoed credentials"));
        }
        for kind in self.notices.drain(..) {
            if kind == "notifications/tools/list_changed" {
                self.schemas.clear();
                self.rejected.clear();
                app.state::<ToolVersions>().0.borrow_mut().remove(server);
            }
            if kind == "notifications/prompts/list_changed" {
                app.state::<Catalog>().0.borrow_mut().remove(server);
            }
        }
        if method == "tools/list"
            && let Some(items) = data["tools"].as_array_mut()
        {
            if msg_first_page {
                self.schemas.clear();
                self.rejected.clear();
            }
            items.retain(|t| {
                if !allowed(s, &t["name"]) {
                    return false;
                }
                if http_modern && modern::parameters(&t["inputSchema"], &Value::Null).is_err() {
                    if let Some(n) = t["name"].as_str() {
                        self.rejected.insert(n.into());
                    }
                    return false;
                }
                true
            });
            for item in items {
                if let Some(n) = item["name"].as_str() {
                    self.schemas.insert(n.into(), item.clone());
                }
            }
        }

        Ok(refused.map_or(Ok(data), Err))
    }
    // A model can call a known tool by name without first looking it up.
    // Acquire the annotated input schema before the first HTTP invocation.
    async fn describe(&mut self, target: &Destination<'_>, name: &str) -> Result<()> {
        let mut cursor = json!({});
        for _ in 0..8 {
            if self.schemas.contains_key(name) || self.rejected.contains(name) {
                return Ok(());
            }
            let page = self.request(target, "tools/list", cursor, vec![]).await?;
            let page = page.map_err(|told| err(&told))?;
            let Some(next) = page["nextCursor"].as_str().filter(|v| !v.is_empty()) else {
                break;
            };
            cursor = json!({"cursor":next});
        }
        Ok(())
    }
}

/// An error that names the tool that was called, with the tools of the server where that one is not among them. A
/// model that hears only that there is no such tool guesses again.
async fn with_tools(app: &App, who: Who, server: &str, s: &Value, name: &str, told: String) -> Error {
    let (mut names, mut params) = (Vec::new(), json!({}));
    for _ in 0..8 {
        let Ok(mut page) = reach(app, server, s, None, "tools/list", params).await else {
            return Error::Runtime(told);
        };
        leave_out(app, who, server, s, &mut page);
        let items = page["tools"].as_array().into_iter().flatten();
        names.extend(items.filter_map(|item| item["name"].as_str().map(str::to_string)));
        let Some(next) = page["nextCursor"].as_str().filter(|next| !next.is_empty()) else {
            break;
        };
        params = json!({"cursor": next});
    }
    if names.is_empty() || names.iter().any(|known| known == name) {
        return Error::Runtime(told);
    }
    let mut length = 0;
    let fits = names.iter().take_while(|name| {
        length += name.len() + 2;
        length <= TOLD
    });
    let shown = fits.count();
    let more = match names.len() - shown {
        0 => String::new(),
        more => format!(" and {more} more (tools/list has all)"),
    };
    let names = names[..shown].join(", ");
    Error::Runtime(format!("{told}\nThe tools of {server} are: {names}{more}"))
}

/// The one way to a server, for what [`admit`] lets through.
pub(super) async fn invoke(app: &App, who: Who, server: &str, method: &str, params: Value) -> Result<Value> {
    let cfg = registry(app)?;
    let mut list = match who {
        Who::Model => servers(app, &cfg),
        Who::User => every_server(app, &cfg),
    };
    let s = list.remove(server).ok_or_else(|| err("MCP server unavailable"))?;
    if method == "tools/call" && !allowed(s, &params["name"]) {
        return Err(err("MCP tool outside the configured allowlist"));
    }
    let tool = params["name"].as_str().filter(|_| method == "tools/call");
    let tool = tool.map(str::to_string);
    admit(app, who, &wanted(app, who, server, s, method, tool.as_deref())?)?;
    let cancel = kernel::cancel(app);
    let work = async {
        let first_page = params.get("cursor").is_none();
        let mut data = match (reach(app, server, s, None, method, params).await, &tool) {
            // a server that does not have the tool names it, and few other errors do
            (Err(Error::Runtime(told)), Some(name)) if told.contains(name.as_str()) => {
                return Err(with_tools(app, who, server, s, name, told).await);
            }
            (done, _) => done?,
        };
        if method == "tools/list" {
            leave_out(app, who, server, s, &mut data);
        }
        // Record what this client actually saw, including replies forwarded
        // by a different process. Exclude transient cursors and request IDs.
        if method == "tools/list"
            && let Some(items) = data["tools"].as_array()
        {
            let versions = app.state::<ToolVersions>();
            let mut known = versions.0.borrow_mut();
            let previous = if first_page { None } else { known.get(server) };
            let digest = sha256_hex(&serde_json::to_vec(&(previous, items))?);
            known.insert(server.to_owned(), digest);
        }
        Ok(data)
    };
    tokio::select! {
        _=cancel.cancelled()=>Err(Error::Interrupted{partial:None}),
        out=work=>out,
    }
}

/// Asks a server for something, with what opens it. That is `given`, or else what is kept for the server.
async fn reach(app: &App, server: &str, s: &Value, given: Option<&str>, method: &str, params: Value) -> Result<Value> {
    let mut headers = custom_headers(app, s.get("headers"), true)?;
    let mut token = key(app, s).ok_or_else(|| err("Missing MCP credentials"))?;
    if token.is_empty()
        && s["type"] != "local"
        && s["oauth"] != false
        && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("authorization"))
    {
        token = match given {
            Some(key) => key.into(),
            None => oauth::access(app, server, s).await?,
        };
    }
    if !token.is_empty() {
        headers.push(("Authorization".into(), format!("Bearer {token}")))
    }
    let target = Destination {
        app,
        server,
        config: s,
        headers: &headers,
        token: &token,
    };
    dispatch(target, method, params, false)
        .await?
        .ok_or_else(|| err("Unexpected legacy handoff"))
}

/// The tools of a server that need not be in the config yet, as it tells of them. Nobody shares the
/// connection, as another process would look the server up in the config. `key` is tried in place of what is
/// kept for the server.
pub(crate) async fn tools_of(app: &App, server: &str, spec: &Value, key: Option<&str>) -> Result<Vec<Value>> {
    let mut spec = spec.clone();
    spec["pool"] = json!(false);
    let work = async {
        let (mut tools, mut params) = (Vec::new(), json!({}));
        for _ in 0..PAGES {
            let mut page = reach(app, server, &spec, key, "tools/list", params).await?;
            let Some(items) = page["tools"].as_array_mut() else {
                return Err(err("Invalid tools list"));
            };
            tools.append(items);
            let Some(cursor) = page["nextCursor"].as_str().filter(|cursor| !cursor.is_empty()) else {
                break;
            };
            params = json!({"cursor": cursor});
        }
        Ok(tools)
    };
    let cancel = kernel::cancel(app);
    tokio::select! {
        _=cancel.cancelled()=>Err(Error::Interrupted{partial:None}),
        tools=work=>tools,
    }
}
const PAGES: usize = 32;

/// Whether a server lives and ends with the chat that asks it.
pub(super) fn kept(s: &Value) -> bool {
    s["type"] == "local" && s["pool"].is_null()
}
pub(super) fn shareable(s: &Value) -> bool {
    (s["protocol"] == "auto" || s["protocol"] == MODERN || (s["type"] == "local" && s["protocol"].is_null()))
        && s.get("identity").is_none()
        && s["transport"] != "sse"
        && s.get("pool").and_then(Value::as_bool).unwrap_or(s["type"] == "remote")
}
async fn dispatch(
    target_info: Destination<'_>,
    method: &str,
    mut params: Value,
    shared_only: bool,
) -> Result<Option<Value>> {
    let Destination {
        app,
        server,
        config: s,
        headers,
        ..
    } = target_info;
    let stamp = pool_key(app, s, headers)?;
    let share = shareable(s);
    let hub = app.state::<Hub>();
    let local_key = format!("{}:{}", server, app.cwd().display());
    let private = slot(app, &local_key);
    let private_open = private
        .try_lock()
        .is_ok_and(|g| g.as_ref().is_some_and(|c| c.fingerprint == stamp));
    let private_legacy = share && !private_open && !shared_only && host::enabled(app);
    if private_legacy && let Some(result) = host::forward(&target_info, method, &params, &stamp).await? {
        return Ok(Some(result));
    }
    let target = if share && !private_open && !private_legacy {
        hub.1.borrow().acquire(&stamp)
    } else {
        private.clone()
    };
    hub.0.borrow_mut().insert(server.into(), target.clone());
    let mut guard = target.lock().await;
    let initial = guard.take().filter(|c| c.fingerprint == stamp);
    let mut conn = match initial {
        Some(existing) => existing,
        None => {
            let Some(conn) = tokio::time::timeout(
                timeout(s, "startup"),
                connect(app, s, headers.clone(), stamp, shared_only, private_legacy),
            )
            .await
            .map_err(|_| err("MCP startup timed out"))??
            else {
                return Ok(None);
            };
            conn
        }
    };
    if conn.version != MODERN && !Rc::ptr_eq(&target, &private) {
        drop(guard);
        guard = private.lock().await;
        hub.0.borrow_mut().insert(server.into(), private.clone());
    }
    let capability = method.split('/').next().unwrap_or_default();
    let skills =
        capability == "skills" && conn.capabilities["extensions"]["io.modelcontextprotocol/skills"].is_object();
    if method != "ping" && !skills && !conn.capabilities[capability].is_object() {
        *guard = Some(conn);
        return Err(err("Server did not advertise this MCP capability"));
    }
    let name = params["name"].as_str().unwrap_or_default().to_string();
    let http_modern = conn.version == MODERN && s["type"] != "local";
    if method == "tools/call" && http_modern {
        conn.describe(&target_info, &name).await?;
        if !conn.schemas.contains_key(&name) && !conn.rejected.contains(&name) {
            *guard = Some(conn);
            return Err(err(&format!("The MCP server has no tool {name}")));
        }
    }
    if method == "tools/call"
        && let Some(rule) = conn.schemas.get(&name).and_then(|v| v.get("inputSchema"))
    {
        super::super::repair::nested(&mut params["arguments"], rule);
        if let Err(error) = schema::check(rule, Some(&params["arguments"])) {
            *guard = Some(conn);
            return Err(error);
        }
    }

    let mut param_headers = vec![];
    if method == "tools/call" && http_modern {
        if conn.rejected.contains(&name) {
            *guard = Some(conn);
            return Err(err("Invalid MCP parameter header annotation"));
        }
        if let Some(spec) = conn.schemas.get(&name) {
            param_headers = modern::parameters(&spec["inputSchema"], &params["arguments"])?;
        }
    }
    // The connection goes on where the server itself said no: a browser keeps its page. Where it gave no answer
    // it is closed, and with it whatever may still come late.
    let data = match conn.request(&target_info, method, params, param_headers).await? {
        Ok(data) => data,
        Err(told) => {
            if s["pool"] != false {
                *guard = Some(conn)
            }
            return Err(err(&told));
        }
    };
    if method == "tools/call"
        && let Some(rule) = conn.schemas.get(&name).and_then(|v| v.get("outputSchema"))
    {
        let output = data
            .get("structuredContent")
            .ok_or_else(|| err("MCP structured output missing"))?;
        schema::check(rule, Some(output))?;
    }
    if s["pool"] != false {
        *guard = Some(conn)
    }
    Ok(Some(data))
}
pub(crate) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 2, |app, _| {
        app.state::<Hub>().0.borrow_mut().clear();
        app.state::<Catalog>().0.borrow_mut().clear();
        app.state::<ToolVersions>().0.borrow_mut().clear();
        Ok(())
    });
    commands::register(
        setup,
        commands::Command {
            name: "mcp",
            aliases: &[],
            description: "Manage MCP connections: list | connect | disconnect | auth | logout <server>",
            options: &[],
            run: |app, args| {
                Box::pin(async move {
                    let cfg = registry(app)?;
                    let mut list = every_server(app, &cfg);
                    let (action, name) = commands::word(&args);
                    let name = name.trim();
                    if action.is_empty() || action == "list" {
                        let mut lines = Vec::new();
                        for n in list.keys() {
                            let target = slot(app, n);
                            let status = match target.try_lock() {
                                Err(_) => "busy".into(),
                                Ok(lock) => lock
                                    .as_ref()
                                    .map_or("idle".into(), |v| format!("connected {}", v.version)),
                            };
                            let status = if status == "idle" && host::enabled(app) {
                                host::manage(app, n, false).await?.unwrap_or(status)
                            } else {
                                status
                            };
                            lines.push(format!("{n} {status}"));
                        }
                        return ui::write(app, &lines.join("\n"));
                    }
                    let s = list.remove(name).ok_or_else(|| err("MCP server unavailable"))?;
                    match action {
                        "connect" => {
                            invoke(app, Who::User, name, "ping", json!({})).await?;
                        }
                        "disconnect" | "auth" | "logout" => {
                            if host::enabled(app) {
                                host::manage(app, name, true).await?;
                            }
                            detach(app, name);
                            detach(app, &format!("{}:{}", name, app.cwd().display()));
                            app.state::<Catalog>().0.borrow_mut().remove(name);
                            if action == "auth" {
                                let visit =
                                    |url: &str| ui::write(app, &format!("Authorize Waja in your browser\n{url}"));
                                oauth::login(app, name, s, &visit).await?
                            }
                            if action == "logout" {
                                oauth::logout(app, name, s)?
                            }
                        }
                        _ => return Err(err("Use /mcp list, connect, disconnect, auth or logout")),
                    }
                    ui::write(app, &format!("MCP {name} {action} completed"))
                })
            },
        },
    )
}
