//! Remote services are configured by the host. Model input can select a
//! registered service and operation, but can never supply an endpoint or key.
use super::{Tool, ToolResult, required, store};
use crate::{agent::roles, gate, llm};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use waja_ai::HttpRequest;
use waja_core::{
    App,
    config::{self, Settings},
    kernel, paths,
};
use waja_util::{Error, Result};

mod modern;
mod oauth;
pub use rpc::{McpPool, pool_host};
mod rpc;
use rpc::invoke;
pub(super) use rpc::setup;
const LIMIT: usize = 2 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(30);
fn err(msg: &str) -> Error {
    Error::Runtime(msg.into())
}
fn registry(app: &App) -> Result<Value> {
    let path = paths::personal(app, None).join("config.json");
    let mut cfg = Value::Object(config::read(&path)?);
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
    Ok(cfg)
}
fn endpoint(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    !host.is_empty()
        && !url.contains(['@', '#', '\\'])
        && !url.contains(char::is_whitespace)
        && (scheme == "https" || scheme == "http" && matches!(host.split(':').next(), Some("localhost" | "127.0.0.1")))
}
fn key(app: &App, spec: &Value) -> Option<String> {
    match spec.get("key") {
        None => Some(String::new()),
        Some(s) => {
            let v = config::resolve(app, s.as_str()?);
            (!v.is_empty() && !v.contains(char::is_control)).then_some(v)
        }
    }
}
fn servers<'a>(app: &App, cfg: &'a Value) -> BTreeMap<String, &'a Value> {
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
pub(super) fn describe(app: &App, t: &mut Tool) -> Result<()> {
    let cfg = registry(app)?;
    if t.name == "mcp" {
        let list = servers(app, &cfg);
        t.parameters["properties"]["server"]["enum"] = json!(list.keys().collect::<Vec<_>>());
        for (name, s) in list {
            if let Some(h) = s["description"].as_str() {
                t.description
                    .push_str(&format!("\n{name}: {}", h.chars().take(256).collect::<String>()));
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
        let page = invoke(app, server, "prompts/list", params).await?;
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
    for (name, s) in servers(app, &cfg) {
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

pub(super) fn pooled(app: &App, args: &Settings) -> Result<bool> {
    let cfg = registry(app)?;
    let server = required(args, "server")?;
    Ok(rpc::pool_host::enabled(app) && rpc::shareable(&cfg["mcp"][server]))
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
    Ok(ToolResult::text(invoke(app, server, method, params).await?.to_string()))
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
    let names = engines(app, &cfg);
    let name = args
        .get("provider")
        .and_then(Value::as_str)
        .or_else(|| cfg["websearch"]["default"].as_str())
        .or_else(|| names.first().map(String::as_str))
        .ok_or_else(|| err("No web search provider"))?;
    if !names.iter().any(|n| n == name) {
        return Err(err("Unknown web search provider"));
    }
    let engine = &cfg["websearch"]["providers"][name];
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(5).clamp(1, 10);
    let value = if engine["type"] == "mcp" {
        invoke(
            app,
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
    Ok(servers(app, &registry(app)?)
        .into_iter()
        .filter_map(|(n, s)| (s["codemode"] != false).then_some(n))
        .collect())
}
pub(super) async fn fetch(app: &App, args: Settings) -> Result<ToolResult> {
    let url = required(&args, "url")?;
    if !endpoint(url) {
        return Err(err("Only HTTPS or loopback URLs are allowed"));
    }
    let dest = reqwest::Url::parse(url).map_err(|_| err("Invalid URL"))?;
    let cfg = registry(app)?;
    let origin = dest.origin().ascii_serialization();
    if !cfg["code_mode"]["fetch_origins"]
        .as_array()
        .is_some_and(|a| a.contains(&json!(origin)))
    {
        return Err(err("URL origin not enabled in personal code_mode.fetch_origins"));
    }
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
    let cancel = kernel::cancel(app);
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
        let text = String::from_utf8(bytes).map_err(|_| err("Expected UTF-8 body"))?;
        Ok(ToolResult::text(
            json!({"status":response.status,"body":text}).to_string(),
        ))
    };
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
