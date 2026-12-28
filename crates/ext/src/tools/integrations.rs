//! Remote services are configured by the host. Model input can select a
//! registered service and operation, but can never supply an endpoint or key.
use super::{Tool, ToolResult, required, store};
use crate::apps::{self, Apps};
use crate::{agent::roles, agents, gate, llm};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};
use waja_ai::HttpRequest;
use waja_core::{
    App,
    config::{self, Settings},
    kernel, paths,
};
use waja_protocol::Level;
use waja_util::{Error, Result};

mod modern;
pub(crate) mod oauth;
pub use rpc::{McpPool, pool_host};
pub(crate) mod rpc;
mod web;
use rpc::invoke;
pub(super) use rpc::setup;
const LIMIT: usize = 2 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(30);
/// What is told of a server that lets nobody in whom it does not know yet.
pub(crate) const NO_SIGN_IN: &str = "The service has no sign-in that Waja knows";
/// What a server says that lets nobody in without a sign-in, and what is said once that has ended.
const UNAUTHORIZED: &str = "MCP needs authorization. Use /mcp auth <server>";
const EXPIRED: &str = "Authorization expired. Run /mcp auth <server>";
/// Whether only the user can go on, by signing in.
pub(crate) fn needs_sign_in(error: &Error) -> bool {
    [UNAUTHORIZED, EXPIRED].contains(&error.to_string().as_str())
}
fn err(msg: &str) -> Error {
    Error::Runtime(msg.into())
}
/// The file in which the servers stand.
pub(crate) fn config_file(app: &App) -> std::path::PathBuf {
    paths::personal(app, None).join("config.json")
}
fn registry(app: &App) -> Result<Value> {
    Ok(whole(config::read(&config_file(app))?))
}
/// The config with its servers in one place, and all that is left out of them filled in.
fn whole(cfg: Settings) -> Value {
    let mut cfg = Value::Object(cfg);
    if let Some(mut servers) = cfg["mcp"]["servers"].as_object().cloned() {
        for spec in servers.values_mut().filter(|s| s.is_object()) {
            if let Some(t) = cfg["mcp"]["timeout"].as_object() {
                let mut timeout = t.clone();
                if let Some(own) = spec["timeout"].as_object() {
                    timeout.extend(own.clone())
                }
                spec["timeout"] = json!(timeout);
            }
            if spec.get("protocol").is_none() {
                spec["protocol"] = json!("auto")
            }
        }
        cfg["mcp"] = Value::Object(servers);
    }
    if let Some(list) = cfg["mcp"].as_object_mut() {
        for spec in list.values_mut().filter(|s| s.is_object()) {
            defaults(spec);
        }
    }
    cfg
}

/// The servers of a config as they are used, also those that cannot be.
pub(crate) fn specs(cfg: Settings) -> Settings {
    let mut servers = whole(cfg)["mcp"].as_object().cloned().unwrap_or_default();
    servers.retain(|name, _| !RESERVED.contains(&name.as_str()));
    servers
}
/// What stands beside the servers under `mcp`, and is none.
pub(crate) const RESERVED: [&str; 2] = ["servers", "timeout"];

fn defaults(spec: &mut Value) {
    if spec.get("codemode").is_some() {
        return;
    }
    if spec["type"] == "local" {
        let program = spec["command"][0].as_str().and_then(|s| Path::new(s).file_name());
        if program == Some("executor".as_ref()) && spec["command"][1] == "mcp" {
            spec["codemode"] = json!(false);
        }
        return;
    }
    let Some(url) = spec["url"].as_str().and_then(|s| reqwest::Url::parse(s).ok()) else {
        return;
    };
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return;
    }
    let host = url.host_str().unwrap_or_default();
    let path = url.path().trim_end_matches('/');
    let workspace = host == "executor.sh"
        && path
            .strip_prefix('/')
            .and_then(|v| v.strip_suffix("/mcp"))
            .is_some_and(|s| !s.is_empty() && !s.contains('/'));
    if workspace || (host == "mcp.executor.sh" && path == "/mcp") {
        spec["codemode"] = json!(false);
    }
    let header = "x-posthog-mcp-mode";
    if matches!(
        host,
        "mcp.posthog.com" | "mcp-eu.posthog.com" | "mcp.us.posthog.com" | "mcp.eu.posthog.com"
    ) && !url.query_pairs().any(|(name, _)| name == "mode")
        && (spec["headers"].is_null()
            || spec["headers"]
                .as_object()
                .is_some_and(|h| !h.keys().any(|k| k.eq_ignore_ascii_case(header))))
    {
        spec["headers"][header] = json!("tools");
    }
}
pub(crate) fn namespaces(app: &App, code: bool) -> Result<Vec<String>> {
    Ok(servers(app, &registry(app)?)
        .into_iter()
        .filter_map(|(n, s)| ((s["codemode"] != false) == code).then_some(n))
        .collect())
}
pub(crate) fn endpoint(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    !host.is_empty()
        && !url.contains(['@', '#', '\\'])
        && !url.contains(char::is_whitespace)
        && (scheme == "https" || scheme == "http" && matches!(host.split(':').next(), Some("localhost" | "127.0.0.1")))
}
/// What opens the server besides a sign-in: empty when the config has none, `None` when it cannot be used.
pub(crate) fn key(app: &App, spec: &Value) -> Option<String> {
    match spec.get("key") {
        None => Some(String::new()),
        Some(s) => {
            let v = config::resolve(app, s.as_str()?);
            (!v.is_empty() && !v.contains(char::is_control)).then_some(v)
        }
    }
}
/// Whether there is a server of this name, whoever may use it.
pub(crate) fn connected(app: &App, name: &str) -> Result<bool> {
    Ok(every_server(app, &registry(app)?).contains_key(name))
}

/// The servers that the model may use in this chat.
fn servers<'a>(app: &App, cfg: &'a Value) -> BTreeMap<String, &'a Value> {
    let mut found = every_server(app, cfg);
    found.retain(|name, _| agents::has_app(app, name));
    found
}

fn every_server<'a>(app: &App, cfg: &'a Value) -> BTreeMap<String, &'a Value> {
    cfg["mcp"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(n, s)| {
            roles::valid_name(n)
                && s["enabled"] != false
                && s["disabled"] != true
                && if s["type"] == "local" {
                    s["command"]
                        .as_array()
                        .is_some_and(|v| !v.is_empty() && v.iter().all(Value::is_string))
                } else {
                    s["url"].as_str().is_some_and(endpoint) && key(app, s).is_some()
                }
        })
        .map(|(n, s)| (n.clone(), s))
        .collect()
}
/// Who wants something of a server.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Who {
    Model,
    /// It is a command that the user typed.
    User,
}

/// What a model wants of an app, and what the user has set for that.
#[derive(Debug)]
pub(crate) struct AppCall {
    pub server: String,
    /// Where the server is.
    pub at: String,
    pub method: String,
    /// The tool, when one is called.
    pub tool: Option<String>,
    pub level: Level,
    /// Whether Waja knows that it changes nothing.
    pub reads: bool,
}

impl AppCall {
    /// What sets it apart from any other.
    pub fn mark(&self) -> String {
        format!("{}\n{}\n{}\n{}", self.server, self.at, self.method, self.what())
    }

    /// The tool, or the kind of request.
    pub fn what(&self) -> &str {
        self.tool.as_deref().unwrap_or(&self.method)
    }
}

/// Lists tell what a server has. Everything else but a tool follows what is set for tools that are not known.
/// The agent of the chat binds its model, and not the user.
fn wanted(app: &App, who: Who, server: &str, spec: &Value, method: &str, tool: Option<&str>) -> Result<AppCall> {
    let (apps, at) = (Apps::read(app)?, apps::address(spec));
    let (level, reads) = match tool {
        Some(tool) => (apps.level(server, &at, tool), apps.reads(server, &at, tool)),
        None if method.ends_with("/list") || method == "ping" => (Level::Allow, true),
        None => (apps.other(server, &at), false),
    };
    let level = match who {
        Who::Model => agents::app_level(app, server, tool, level)?,
        Who::User => level,
    };
    Ok(AppCall {
        server: server.into(),
        at,
        method: method.into(),
        tool: tool.map(str::to_string),
        level,
        reads,
    })
}

/// The next pages of lists that servers have told of: the server, the list and the cursor.
#[derive(Default)]
struct Pages(std::cell::RefCell<BTreeSet<[String; 3]>>);

/// Keeps the next page that a list tells of. Only such a cursor is no word of the model.
fn given(app: &App, server: &str, method: &str, page: &Value) {
    if let Some(cursor) = page["nextCursor"].as_str() {
        let next = [server, method, cursor].map(str::to_string);
        app.state::<Pages>().0.borrow_mut().insert(next);
    }
}

/// What another process was told by a server, as this chat may see it.
pub(super) fn told(app: &App, args: &Settings, page: &mut Value) -> Result<()> {
    let (server, method) = (required(args, "server")?, required(args, "method")?);
    if method == "tools/list" {
        let cfg = registry(app)?;
        let list = servers(app, &cfg);
        let spec = list.get(server).ok_or_else(|| err("MCP server unavailable"))?;
        leave_out(app, Who::Model, server, spec, page);
    }
    given(app, server, method, page);
    Ok(())
}

/// Takes the tools that are off out of a list.
fn leave_out(app: &App, who: Who, server: &str, spec: &Value, page: &mut Value) {
    if let Some(items) = page["tools"].as_array_mut() {
        items.retain(|item| {
            let name = item["name"].as_str().unwrap_or_default();
            let call = wanted(app, who, server, spec, "tools/call", Some(name));
            call.is_ok_and(|call| call.level != Level::Off)
        });
    }
}

/// What of the arguments of the tool `mcp` goes to the server, and which one that is.
pub(crate) fn sent(args: &Settings) -> Settings {
    let fields: &[&str] = match args.get("method").and_then(Value::as_str) {
        Some("tools/call" | "prompts/get") => &["name", "arguments"],
        Some("resources/read" | "skills/get") => &["uri"],
        _ => &["cursor"],
    };
    let goes = |name: &str| matches!(name, "server" | "method") || fields.contains(&name);
    let all = args.iter().filter(|(name, _)| goes(name));
    all.map(|(name, value)| (name.clone(), value.clone())).collect()
}

/// What a call of the tool `mcp` or `websearch` wants of an app; `None` for a search that asks none.
pub(crate) fn app_call(app: &App, tool: &str, args: &Settings) -> Result<Option<AppCall>> {
    let cfg = registry(app)?;
    let (server, method, name) = if tool == "websearch" {
        let engine = &cfg["websearch"]["providers"][engine(app, &cfg, args)?];
        if engine["type"] != "mcp" {
            return Ok(None);
        }
        let named = |field: &str| engine[field].as_str().unwrap_or_default();
        (named("server"), "tools/call", Some(named("tool")))
    } else {
        let method = required(args, "method")?;
        let name = (method == "tools/call").then(|| required(args, "name")).transpose()?;
        (required(args, "server")?, method, name)
    };
    let list = servers(app, &cfg);
    let spec = list.get(server).ok_or_else(|| err("MCP server unavailable"))?;
    let mut call = wanted(app, Who::Model, server, spec, method, name)?;
    // the cursor goes to the server as it is, so in a list it is one that the server gave, and nothing else
    // stands there
    let pages = app.state::<Pages>();
    let plain = |(name, value): (&String, &Value)| match name.as_str() {
        "server" | "method" => true,
        "cursor" => value.as_str().is_some_and(|cursor| {
            let page = [server, method, cursor].map(str::to_string);
            pages.0.borrow().contains(&page)
        }),
        _ => false,
    };
    if tool == "mcp" && name.is_none() && call.reads && !args.iter().all(plain) {
        let apps = Apps::read(app)?;
        let level = apps.other(server, &apps::address(spec));
        (call.level, call.reads) = (agents::app_level(app, server, None, level)?, false);
    }
    Ok(Some(call))
}

/// Refuses what is switched off, and what has to be asked for when the gate stands and has not let it through.
fn admit(app: &App, who: Who, call: &AppCall) -> Result<()> {
    let refused = match call.level {
        Level::Off => true,
        Level::Ask => who == Who::Model && gate::policy(app).is_some() && !gate::passed(call),
        Level::Allow => false,
    };
    if !refused {
        return Ok(());
    }
    let (what, server) = (call.what(), &call.server);
    Err(err(&format!("The user has not allowed {what} of the app {server}")))
}

/// As [`admit`], for a call that another process makes: that one knows neither the chat nor its agent.
pub(super) fn admit_elsewhere(app: &App, tool: &str, args: &Settings) -> Result<()> {
    app_call(app, tool, args)?.map_or(Ok(()), |call| admit(app, Who::Model, &call))
}

/// The search provider that a call names, or the first one there is.
fn engine(app: &App, cfg: &Value, args: &Settings) -> Result<String> {
    let names = engines(app, cfg);
    let name = args
        .get("provider")
        .and_then(Value::as_str)
        // the agent of the chat may lack the app that it goes through
        .or_else(|| {
            let usual = cfg["websearch"]["default"].as_str()?;
            names.iter().map(String::as_str).find(|name| *name == usual)
        })
        .or_else(|| names.first().map(String::as_str))
        .ok_or_else(|| err("No web search provider"))?;
    if !names.iter().any(|n| n == name) {
        return Err(err("Unknown web search provider"));
    }
    Ok(name.into())
}
fn engines(app: &App, cfg: &Value) -> Vec<String> {
    let allowed = servers(app, cfg);
    cfg["websearch"]["providers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, s)| {
            roles::valid_name(name)
                && s["enabled"] != false
                && match s["type"].as_str() {
                    Some("tavily") => key(app, s).is_some_and(|k| !k.is_empty()),
                    Some("mcp") => {
                        s["server"].as_str().is_some_and(|id| allowed.contains_key(id)) && s["tool"].is_string()
                    }
                    _ => false,
                }
        })
        .map(|(name, _)| name.clone())
        .collect()
}
pub(super) fn available(app: &App, name: &str) -> Result<bool> {
    let cfg = registry(app)?;
    Ok(if name == "mcp" {
        !servers(app, &cfg).is_empty()
    } else {
        !engines(app, &cfg).is_empty()
    })
}
/// What the config says that a server is for, in one line.
fn about(server: &Value) -> Option<String> {
    let words: Vec<&str> = server["description"].as_str()?.split_whitespace().collect();
    Some(words.join(" ").chars().take(256).collect()).filter(|text: &String| !text.is_empty())
}
/// The servers of these names, one per line, each with what it is for.
pub(crate) fn abouts<'a>(app: &App, names: impl Iterator<Item = &'a String>) -> Result<Vec<String>> {
    let cfg = registry(app)?;
    let line = |name: &String| match about(&cfg["mcp"][name]) {
        Some(text) => format!("{name}: {text}"),
        None => name.clone(),
    };
    Ok(names.map(line).collect())
}
pub(super) fn describe(app: &App, t: &mut Tool) -> Result<()> {
    let cfg = registry(app)?;
    if t.name == "mcp" {
        let list = servers(app, &cfg);
        t.parameters["properties"]["server"]["enum"] = json!(list.keys().collect::<Vec<_>>());
        for (name, s) in list {
            if let Some(h) = about(s) {
                t.description.push_str(&format!("\n{name}: {h}"));
            }
        }
    } else {
        t.parameters["properties"]["provider"]["enum"] = json!(engines(app, &cfg));
    }
    Ok(())
}
#[derive(Default)]
struct Catalog(std::cell::RefCell<BTreeMap<String, Vec<String>>>);

/// Explicit discovery keeps command completion offline until requested.
pub(crate) async fn discover(app: &App, server: &str) -> Result<()> {
    let mut names = Vec::new();
    let mut params = json!({});
    for _ in 0..8 {
        let page = invoke(app, Who::User, server, "prompts/list", params).await?;
        for item in page["prompts"].as_array().ok_or_else(|| err("Invalid prompts list"))? {
            if let Some(name) = item["name"].as_str()
                && roles::valid_name(&format!("{server}-{name}"))
                && names.len() < 128
            {
                names.push(name.to_owned());
            }
        }
        let Some(cursor) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
            break;
        };
        params = json!({"cursor":cursor});
    }
    app.state::<Catalog>().0.borrow_mut().insert(server.into(), names);
    Ok(())
}

pub(crate) fn commands(app: &App) -> Result<BTreeMap<String, (String, String)>> {
    let cfg = registry(app)?;
    let mut out = BTreeMap::new();
    for (name, s) in every_server(app, &cfg) {
        if let Some(names) = app.state::<Catalog>().0.borrow().get(&name) {
            for prompt in names {
                out.insert(format!("{name}-{prompt}"), (name.clone(), prompt.clone()));
            }
        }
        for (alias, prompt) in s["prompts"].as_object().into_iter().flatten() {
            if roles::valid_name(alias)
                && let Some(p) = prompt.as_str()
            {
                out.insert(alias.clone(), (name.clone(), p.to_owned()));
            }
        }
    }
    Ok(out)
}

/// Whether a server is asked from the process of the chat, and not from one that is there for the call alone. That
/// goes for those that are shared, and for those that run on this computer: a browser is what it was at the last
/// call, and one that is started anew for each has lost its page.
pub(super) fn stays(app: &App, args: &Settings) -> Result<bool> {
    let cfg = registry(app)?;
    let spec = &cfg["mcp"][required(args, "server")?];
    Ok(rpc::kept(spec) || rpc::pool_host::enabled(app) && rpc::shareable(spec))
}
/// Whether a server runs for as long as the chat is open, and ends with it.
pub(super) fn kept(app: &App, server: &str) -> Result<bool> {
    Ok(rpc::kept(&registry(app)?["mcp"][server]))
}
pub(super) async fn mcp(app: &App, args: Settings) -> Result<ToolResult> {
    let server = required(&args, "server")?;
    let method = required(&args, "method")?;
    let mut params = match method {
        "tools/list" | "prompts/list" | "resources/list" | "resources/templates/list" | "skills/list" | "ping" => {
            args.get("cursor").map_or_else(|| json!({}), |v| json!({"cursor":v}))
        }
        "tools/call" | "prompts/get" => {
            json!({"name":required(&args,"name")?,"arguments":args.get("arguments").cloned().unwrap_or(json!({}))})
        }
        "resources/read" => json!({"uri":required(&args,"uri")?}),
        "skills/get" => json!({"uri":required(&args,"uri")?}),
        _ => return Err(err("Unknown MCP method")),
    };
    if method == "tools/call"
        && let Some(call) = super::receipt::current().filter(|c| c.tool == "mcp" && c.has_lookup(app))
    {
        params["_meta"] = json!({"waja.dev/callId":call.operation_id()});
    }
    let data = invoke(app, Who::Model, server, method, params).await?;
    given(app, server, method, &data);
    let mut result = ToolResult::text(data.to_string());
    if method == "tools/list"
        && !store::fits(&result.text)
        && let Some(preview) = catalog_preview(data)
    {
        result.extras.insert("output_preview".into(), preview.into());
    }
    Ok(result)
}

/// Prefer every tool name and the next cursor to fragments of a few schemas.
/// JavaScript and read_output still get the original response.
fn catalog_preview(mut page: Value) -> Option<String> {
    page.as_object_mut()?
        .retain(|k, _| matches!(k.as_str(), "tools" | "nextCursor"));
    for fields in [&["name", "description", "inputSchema"][..], &["name"]] {
        for item in page.get_mut("tools")?.as_array_mut()? {
            item.as_object_mut()?.retain(|k, _| fields.contains(&k.as_str()));
        }
        let view = page.to_string();
        if store::fits(&view) {
            return Some(view);
        }
    }
    None
}
pub(crate) async fn prompt(app: &App, name: &str, args: &str) -> Result<String> {
    let (server, command) = commands(app)?.remove(name).ok_or_else(|| err("Unknown prompt"))?;
    let arguments = if args.is_empty() {
        json!({})
    } else if args.starts_with('{') {
        serde_json::from_str(args)?
    } else {
        json!({"input":args})
    };
    let out = invoke(
        app,
        Who::User,
        &server,
        "prompts/get",
        json!({"name":command,"arguments":arguments}),
    )
    .await?;
    let body = out["messages"]
        .as_array()
        .ok_or_else(|| err("Invalid prompt"))?
        .iter()
        .filter_map(|v| v["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if body.is_empty() || body.len() > 32768 {
        return Err(err("Expected a bounded text prompt"));
    }
    Ok(body)
}
pub(super) async fn search(app: &App, args: Settings) -> Result<ToolResult> {
    let q = required(&args, "query")?.trim();
    if q.is_empty() || q.len() > 1024 || store::sensitive(q) || gate::secret(q) {
        return Err(err("Use a short public search query"));
    }
    let cfg = registry(app)?;
    let name = engine(app, &cfg, &args)?;
    let engine = &cfg["websearch"]["providers"][&name];
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(5).clamp(1, 10);
    let value = if engine["type"] == "mcp" {
        invoke(
            app,
            Who::Model,
            engine["server"].as_str().unwrap(),
            "tools/call",
            json!({"name":engine["tool"],"arguments":{"query":q,"limit":limit}}),
        )
        .await?
    } else {
        let token = key(app, engine).ok_or_else(|| err("Missing search key"))?;
        let value = rpc::http_json(
            app,
            HttpRequest {
                method: "POST",
                url: "https://api.tavily.com/search".into(),
                headers: vec![
                    ("Content-Type".into(), "application/json".into()),
                    ("Authorization".into(), format!("Bearer {token}")),
                ],
                body: Some(json!({"query":q,"max_results":limit}).to_string().into_bytes()),
                timeout: WAIT,
            },
        )
        .await?;
        let rows = value["results"]
            .as_array()
            .ok_or_else(|| err("Missing search results"))?
            .iter()
            .take(limit as usize)
            .filter(|v| v["url"].as_str().is_some_and(endpoint))
            .map(|v| json!({"title":v["title"],"url":v["url"],"snippet":v["content"]}))
            .collect::<Vec<_>>();
        json!(rows)
    };
    Ok(ToolResult::text(
        json!({"provider":name,"untrusted_results":value}).to_string(),
    ))
}

pub(super) fn names(app: &App) -> Result<Vec<String>> {
    namespaces(app, true)
}
/// The origins that the user has set up for `fetch`. Any request may go there, also in the own network. A page
/// elsewhere is only read, see [`web`].
pub(crate) fn fetches(app: &App) -> Result<Vec<String>> {
    let origins = &registry(app)?["code_mode"]["fetch_origins"];
    let origins = origins.as_array().into_iter().flatten();
    Ok(origins.filter_map(Value::as_str).map(str::to_owned).collect())
}
pub(super) async fn fetch(app: &App, args: Settings) -> Result<ToolResult> {
    let url = required(&args, "url")?;
    let own = fetches(app)?;
    let dest = reqwest::Url::parse(url)
        .ok()
        .filter(|dest| endpoint(url) && own.contains(&dest.origin().ascii_serialization()));
    let Some(dest) = dest else {
        return web::read(app, &args).await;
    };
    let method = args
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_uppercase();
    let method = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"]
        .into_iter()
        .find(|m| *m == method)
        .ok_or_else(|| err("Unsupported method"))?;
    let headers = custom_headers(app, args.get("headers"), false)?;
    let req = HttpRequest {
        method,
        url: url.into(),
        headers,
        body: args.get("body").and_then(Value::as_str).map(|s| s.as_bytes().to_vec()),
        timeout: WAIT,
    };
    let send = async {
        let transport = llm::transport(app)?;
        super::receipt::pending(true);
        let mut response = transport.send(req).await.map_err(|_| err("Fetch failed"))?;
        if let Some(call) = super::receipt::current()
            && let Some((_, url)) = response.headers.iter().find(|(k, _)| {
                k.eq_ignore_ascii_case("operation-location")
                    || (response.status == 202 && k.eq_ignore_ascii_case("location"))
            })
        {
            call.location(app, &dest, url)?;
        }
        let mut bytes = Vec::new();
        while let Some(part) = response.body.next().await {
            bytes.extend_from_slice(&part.map_err(|_| err("Fetch failed"))?);
            if bytes.len() > LIMIT {
                return Err(err("Fetch result too large"));
            }
        }
        super::receipt::pending(false);
        let mut text = String::from_utf8(bytes).map_err(|_| err("Expected UTF-8 body"))?;
        if matches!(args.get("format").and_then(Value::as_str), Some("text" | "markdown")) {
            text = waja_util::html::text(&text, LIMIT, |to| Some(dest.join(to).ok()?.into()));
            if text.len() > LIMIT {
                return Err(err("Fetch result too large"));
            }
        }
        Ok(ToolResult::text(
            json!({"status":response.status,"body":text}).to_string(),
        ))
    };
    in_time(app, send).await
}

/// What a request brings, unless the user stops it or it takes too long.
async fn in_time<T>(app: &App, send: impl Future<Output = Result<T>>) -> Result<T> {
    let cancel = kernel::cancel(app);
    tokio::select! {
        _=cancel.cancelled()=>Err(Error::Interrupted{partial:None}),
        r=tokio::time::timeout(WAIT,send)=>r.map_err(|_|err("Fetch timed out"))?
    }
}

fn custom_headers(app: &App, spec: Option<&Value>, resolve: bool) -> Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    if let Some(section) = spec {
        for (name, value) in section.as_object().ok_or_else(|| err("Expected headers object"))? {
            let value = value.as_str().ok_or_else(|| err("Expected header string"))?;
            let value = if resolve {
                config::resolve(app, value)
            } else {
                value.to_owned()
            };
            let lower = name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "host"
                    | "connection"
                    | "content-length"
                    | "transfer-encoding"
                    | "upgrade"
                    | "proxy-authorization"
                    | "mcp-session-id"
                    | "mcp-protocol-version"
            ) || lower.starts_with("mcp-")
                || !resolve && matches!(lower.as_str(), "authorization" | "cookie")
                || name.is_empty()
                || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                || value.is_empty()
                || value.chars().any(char::is_control)
            {
                return Err(err("Invalid or unavailable header"));
            }
            headers.push((name.clone(), value))
        }
    }
    Ok(headers)
}

#[derive(Default)]
struct ToolVersions(std::cell::RefCell<BTreeMap<String, String>>);

pub(crate) fn versions(app: &App, names: &[String]) -> Result<BTreeMap<String, String>> {
    let cfg = registry(app)?;
    let observed = app.state::<ToolVersions>();
    let known = observed.0.borrow();
    Ok(names
        .iter()
        .map(|n| {
            let hash = waja_util::hash::sha256_hex(cfg["mcp"][n].to_string().as_bytes());
            (n.clone(), format!("{hash}:{}", known.get(n).map_or("", String::as_str)))
        })
        .collect())
}

#[cfg(test)]
mod defaults_tests {
    use super::*;
    /// The programs set the way to the model, and that one reaches everything.
    #[test]
    fn the_way_to_the_model_is_not_the_way_to_the_web() {
        use std::rc::Rc;
        use waja_core::testing::World;
        let app = App::new(World::new().boot());
        llm::set_transport(&app, Rc::new(waja_ai::ReqwestTransport::new().unwrap()));
        let web = llm::web_transport(&app).unwrap();
        assert!(!Rc::ptr_eq(&web, &llm::transport(&app).unwrap()));
        assert!(Rc::ptr_eq(&web, &llm::web_transport(&app).unwrap()));
    }
    #[test]
    fn a_list_is_a_read_and_nothing_beside_it() {
        use waja_core::{boot, testing::World};
        let world = World::new();
        let app = boot::boot(
            world.boot(),
            &boot::Table {
                modules: crate::MODULES,
                plugins: &[],
            },
            None,
        )
        .unwrap();
        let dir = paths::personal(&app, None);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            json!({"mcp":{"servers":{
                "trusted":{"url":"https://test.invalid"},
                "local":{"type":"local","command":["executor","mcp"]},
                "off":{"url":"https://test.invalid","enabled":false},
                "disabled":{"url":"https://test.invalid","disabled":true,"auto_catalog":true}
            }}})
            .to_string(),
        )
        .unwrap();
        let wanted = |v: Value| app_call(&app, "mcp", v.as_object().unwrap()).map(Option::unwrap);
        let eligible = |v: Value| wanted(v).is_ok_and(|call| call.reads && call.level == Level::Allow);
        assert!(eligible(json!({"server":"trusted","method":"tools/list"})));
        let next = json!({"server":"trusted","method":"tools/list","cursor":"page-2"});
        assert!(!eligible(next.clone()), "nobody gave it");
        given(
            &app,
            "trusted",
            "tools/list",
            &json!({"tools":[],"nextCursor":"page-2"}),
        );
        assert!(eligible(next));
        assert!(eligible(json!({"server":"local","method":"tools/list"})));
        assert!(eligible(json!({"server":"trusted","method":"prompts/list"})));
        for args in [
            json!({}),
            json!({"server":"trusted"}),
            json!({"server":"trusted","method":"tools/call"}),
        ] {
            assert!(wanted(args).is_err());
        }
        for args in [
            json!({"server":"trusted","method":"tools/list","cursor":{}}),
            json!({"server":"trusted","method":"tools/list","cursor":"page-2","name":"write"}),
            json!({"server":"trusted","method":"tools/list","arguments":{}}),
            json!({"server":"off","method":"tools/list"}),
            json!({"server":"disabled","method":"tools/list"}),
            json!({"server":"trusted","method":"tools/call"}),
            json!({"server":"trusted","method":"resources/read","uri":"a"}),
            json!({"server":"unknown","method":"tools/list"}),
        ] {
            assert!(!eligible(args));
        }
    }

    #[test]
    fn defaults_preserve_operator_settings() {
        for mut spec in [
            json!({"type":"local","command":["executor","mcp"]}),
            json!({"type":"local","command":["/opt/bin/executor","mcp","--host","https://example.test"]}),
            json!({"url":"https://mcp.executor.sh/mcp"}),
            json!({"url":"https://executor.sh/abc/mcp/?x=1"}),
        ] {
            defaults(&mut spec);
            assert_eq!(spec["codemode"], false);
        }
        for mut spec in [
            json!({"url":"https://mcp.posthog.com.evil.test"}),
            json!({"type":"local","command":["/opt/bin/not-executor","mcp"]}),
            json!({"type":"local","command":["executor","search"]}),
            json!({"url":"https://mcp.executor.sh/mcp/other"}),
            json!({"url":"https://executor.sh/a/b/mcp"}),
            json!({"url":"https://mcp.posthog.com?mode=x"}),
            json!({"url":"https://mcp.posthog.com","headers":{"X-PostHog-Mcp-Mode":"other"}}),
            json!({"url":"https://executor.sh/a/mcp","codemode":true}),
        ] {
            let old = spec.clone();
            defaults(&mut spec);
            assert_eq!(spec, old);
        }
        let mut spec = json!({"url":"https://mcp.us.posthog.com/mcp"});
        defaults(&mut spec);
        assert_eq!(spec["headers"]["x-posthog-mcp-mode"], "tools");
    }
}
