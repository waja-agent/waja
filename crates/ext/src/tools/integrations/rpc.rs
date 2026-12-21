//! One serialized transport per configured target. Taking it out of the slot
//! makes a cancelled request discard the stream, including any late replies.
use super::*;
use crate::{chat, tools::schema};
use std::{cell::RefCell, path::Path, rc::Rc};
use tokio::sync::Mutex;
use waja_ai::{Body, HttpResponse};
use waja_core::{commands, hooks::Setup, ui};
use waja_util::{child::Pipe, hash::sha256_hex};

const LEGACY: &str = "2025-11-25";
const MODERN: &str = "2026-07-28";
type Headers = Vec<(String, String)>;
type Slot = Rc<Mutex<Option<Connection>>>;
#[derive(Default)]
struct Hub(RefCell<BTreeMap<String, Slot>>);
struct Connection {
    fingerprint: String,
    version: String,
    capabilities: Value,
    next: u64,
    transport: Transport,
    schemas: BTreeMap<String, Value>,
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

fn timeout(spec: &Value, stage: &str) -> Duration {
    let t = &spec["timeout"];
    t[stage]
        .as_u64()
        .or_else(|| t.as_u64())
        .map_or(WAIT, |n| Duration::from_millis(n.clamp(1, 600000)))
}
fn header(res: &HttpResponse, key: &str) -> Option<String> {
    res.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
}
pub(super) async fn send(app: &App, req: HttpRequest) -> Result<HttpResponse> {
    let response = llm::transport(app)?
        .send(req)
        .await
        .map_err(|_| err("MCP service connection failed"))?;
    if response.status == 401 {
        return Err(err("MCP needs authorization. Use /mcp auth <server>"));
    }
    if !(200..300).contains(&response.status) {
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
    ) -> Result<Value> {
        let id = msg["id"].clone();
        if version == MODERN {
            msg["params"]["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":MODERN,"io.modelcontextprotocol/clientCapabilities":{"extensions":{"io.modelcontextprotocol/skills":{}}},"io.modelcontextprotocol/clientInfo":{"name":"waja","version":app.version()}});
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
                        let value = if name.bytes().all(|c| c.is_ascii_graphic()) && !name.starts_with("=?base64?") {
                            name.to_string()
                        } else {
                            format!("=?base64?{}?=", oauth::base64(name.as_bytes(), false))
                        };
                        h.push(("Mcp-Name".into(), value))
                    }
                }
                if let Some(s) = session.as_ref() {
                    h.push(("Mcp-Session-Id".into(), s.clone()))
                }
                let res = send(
                    app,
                    HttpRequest {
                        method: "POST",
                        url: url.clone(),
                        headers: h,
                        body: Some(serde_json::to_vec(&msg)?),
                        timeout: wait,
                    },
                )
                .await?;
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
fn result(v: Value, id: u64) -> Result<Value> {
    if v["jsonrpc"] != "2.0"
        || v["id"] != id
        || v.get("error").is_some()
        || v.get("result").is_none()
        || v["result"]["isError"] == true
    {
        return Err(err("MCP operation failed or returned a mismatched response"));
    }
    Ok(v["result"].clone())
}
async fn connect(app: &App, s: &Value, headers: Headers, fingerprint: String) -> Result<Connection> {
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
    if protocol != "legacy" && !sse {
        let probe = json!({"jsonrpc":"2.0","id":0,"method":"server/discover","params":{}});
        let response = tokio::time::timeout(
            wait.min(Duration::from_secs(3)),
            transport.exchange(app, MODERN, probe, &mut notices, wait),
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
            Ok(Ok(v)) if v["error"]["data"]["supported"].is_array() => return Err(err("Incompatible MCP revision")),
            _ if protocol == MODERN => return Err(err("MCP server does not support the required revision")),
            Ok(Ok(_)) => {}
            _ => {
                transport = Transport::open(app, s, headers.clone(), false).await?;
            }
        }
    }
    if version.is_empty() {
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":LEGACY,"capabilities":{"roots":{"listChanged":false},"extensions":{"io.modelcontextprotocol/skills":{}}},"clientInfo":{"name":"waja","version":app.version()}}});
        let reply = match transport.exchange(app, LEGACY, init.clone(), &mut notices, wait).await {
            Err(e) if !sse && (e.to_string().contains("HTTP 405") || e.to_string().contains("HTTP 404")) => {
                transport = Transport::open(app, s, headers, true).await?;
                transport.exchange(app, LEGACY, init, &mut notices, wait).await?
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
            )
            .await?;
    }
    Ok(Connection {
        fingerprint,
        transport,
        version,
        capabilities,
        next: 2,
        notices,
        schemas: BTreeMap::new(),
    })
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
pub(super) async fn invoke(app: &App, server: &str, method: &str, params: Value) -> Result<Value> {
    let cfg = registry(app)?;
    let s = servers(app, &cfg)
        .remove(server)
        .ok_or_else(|| err("MCP server unavailable"))?;
    if method == "tools/call" && !allowed(s, &params["name"]) {
        return Err(err("MCP tool outside the configured allowlist"));
    }
    let target = slot(app, server);
    let cancel = kernel::cancel(app);
    let work = async {
        let mut guard = target.lock().await;
        let mut headers = custom_headers(app, s.get("headers"), true)?;
        let mut token = key(app, s).ok_or_else(|| err("Missing MCP credentials"))?;
        if token.is_empty()
            && s["type"] != "local"
            && s["oauth"] != false
            && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("authorization"))
        {
            token = oauth::access(app, server, s).await?;
        }
        if !token.is_empty() {
            headers.push(("Authorization".into(), format!("Bearer {token}")))
        }
        let stamp = sha256_hex(&serde_json::to_vec(&(s, &headers, app.cwd(), env(app, s)?))?);
        let initial = guard.take().filter(|c| c.fingerprint == stamp);
        let mut conn = match initial {
            Some(existing) => existing,
            None => tokio::time::timeout(timeout(s, "startup"), connect(app, s, headers.clone(), stamp))
                .await
                .map_err(|_| err("MCP startup timed out"))??,
        };
        let capability = method.split('/').next().unwrap_or_default();
        let skills =
            capability == "skills" && conn.capabilities["extensions"]["io.modelcontextprotocol/skills"].is_object();
        if method != "ping" && !skills && !conn.capabilities[capability].is_object() {
            *guard = Some(conn);
            return Err(err("Server did not advertise this MCP capability"));
        }
        let name = params["name"].as_str().unwrap_or_default().to_string();
        if method == "tools/call"
            && let Some(rule) = conn.schemas.get(&name).and_then(|v| v.get("inputSchema"))
            && let Err(error) = schema::check(rule, Some(&params["arguments"]))
        {
            *guard = Some(conn);
            return Err(error);
        }
        let id = conn.next;
        conn.next += 1;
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
        let reply = tokio::time::timeout(
            wait,
            conn.transport
                .exchange(app, &conn.version, msg, &mut conn.notices, wait),
        )
        .await
        .map_err(|_| err("MCP request timed out"))??;
        let mut data = result(reply, id)?;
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
        }) || !token.is_empty() && raw.contains(&token)
        {
            return Err(err("MCP service echoed credentials"));
        }
        for kind in conn.notices.drain(..) {
            if kind == "notifications/tools/list_changed" {
                conn.schemas.clear()
            }
            if kind == "notifications/prompts/list_changed" {
                app.state::<Catalog>().0.borrow_mut().remove(server);
            }
        }
        if method == "tools/list"
            && let Some(items) = data["tools"].as_array_mut()
        {
            if msg_first_page {
                conn.schemas.clear();
            }
            items.retain(|t| allowed(s, &t["name"]));
            for item in items {
                if let Some(n) = item["name"].as_str() {
                    conn.schemas.insert(n.into(), item.clone());
                }
            }
        }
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
        Ok(data)
    };
    tokio::select! {
        _=cancel.cancelled()=>Err(Error::Interrupted{partial:None}),
        out=work=>out,
    }
}
pub(crate) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 2, |app, _| {
        app.state::<Hub>().0.borrow_mut().clear();
        app.state::<Catalog>().0.borrow_mut().clear();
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
                    let mut list = servers(app, &cfg);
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
                            lines.push(format!("{n} {status}"));
                        }
                        return ui::write(app, &lines.join("\n"));
                    }
                    let s = list.remove(name).ok_or_else(|| err("MCP server unavailable"))?;
                    match action {
                        "connect" => {
                            invoke(app, name, "ping", json!({})).await?;
                        }
                        "disconnect" | "auth" | "logout" => {
                            app.state::<Hub>().0.borrow_mut().remove(name);
                            app.state::<Catalog>().0.borrow_mut().remove(name);
                            if action == "auth" {
                                oauth::login(app, name, s).await?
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
