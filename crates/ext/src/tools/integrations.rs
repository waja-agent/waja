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

const VERSION: &str = "2025-11-25";
const LIMIT: usize = 2 * 1024 * 1024;
const WAIT: Duration = Duration::from_secs(30);
fn err(msg: &str) -> Error {
    Error::Runtime(msg.into())
}
fn registry(app: &App) -> Result<Value> {
    let path = paths::personal(app, None).join("config.json");
    Ok(Value::Object(config::read(&path)?))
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
                && s["url"].as_str().is_some_and(endpoint)
                && key(app, s).is_some()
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

async fn request(
    app: &App,
    url: &str,
    token: &str,
    session: Option<&str>,
    body: Value,
) -> Result<(Value, Option<String>)> {
    let id = body.get("id").cloned();
    let rpc = body.get("jsonrpc").is_some();
    let mut headers = vec![
        ("Content-Type".into(), "application/json".into()),
        ("Accept".into(), "application/json, text/event-stream".into()),
        ("User-Agent".into(), format!("waja/{}", app.version())),
    ];
    if !token.is_empty() {
        headers.push(("Authorization".into(), format!("Bearer {token}")));
    }
    if rpc && body["method"] != "initialize" {
        headers.push(("MCP-Protocol-Version".into(), VERSION.into()));
    }
    if let Some(s) = session {
        headers.push(("Mcp-Session-Id".into(), s.to_owned()));
    }
    let req = HttpRequest {
        method: "POST",
        url: url.to_owned(),
        headers,
        body: Some(serde_json::to_vec(&body)?),
        timeout: WAIT,
    };
    let cancel = kernel::cancel(app);
    let send = async {
        let mut response = llm::transport(app)?
            .send(req)
            .await
            .map_err(|_| err("Service connection failed"))?;
        if !(200..300).contains(&response.status) {
            return Err(err(&format!("Service returned HTTP {}", response.status)));
        }
        let header = |name: &str| {
            response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        let sid = header("mcp-session-id").filter(|s| s.len() < 1024 && s.bytes().all(|b| b.is_ascii_graphic()));
        if rpc && id.is_none() {
            return Ok((Value::Null, sid));
        }
        let stream = header("content-type").is_some_and(|h| h.to_ascii_lowercase().starts_with("text/event-stream"));
        let mut bytes = Vec::new();
        let mut total = 0;
        while let Some(chunk) = response.body.next().await {
            let data = chunk.map_err(|_| err("Incomplete service response"))?;
            total += data.len();
            if total > LIMIT {
                return Err(err("Service response exceeds 2 MiB"));
            }
            bytes.extend_from_slice(&data);
            if stream {
                while let Some(end) = bytes
                    .windows(2)
                    .position(|b| b == b"\n\n")
                    .map(|i| i + 2)
                    .into_iter()
                    .chain(bytes.windows(4).position(|b| b == b"\r\n\r\n").map(|i| i + 4))
                    .min()
                {
                    let event = bytes.drain(..end).collect::<Vec<_>>();
                    let raw = String::from_utf8_lossy(&event)
                        .lines()
                        .filter_map(|l| l.strip_prefix("data:"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if let Ok(item) = serde_json::from_str::<Value>(&raw)
                        && item.get("id") == id.as_ref()
                    {
                        return Ok((item, sid));
                    }
                }
            }
        }
        let value = serde_json::from_slice(&bytes).map_err(|_| err("Expected JSON service result"))?;
        Ok((value, sid))
    };
    tokio::select! {
        _=cancel.cancelled()=>Err(Error::Interrupted{partial:None}),
        r=tokio::time::timeout(WAIT,send)=>r.map_err(|_|err("Service timed out"))?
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
async fn invoke(app: &App, server: &str, method: &str, params: Value) -> Result<Value> {
    let cfg = registry(app)?;
    let s = servers(app, &cfg)
        .remove(server)
        .ok_or_else(|| err("MCP server unavailable"))?;
    if let Some(rules) = s.get("allowed_tools")
        && method == "tools/call"
        && !rules.as_array().is_some_and(|a| a.contains(&params["name"]))
    {
        return Err(err("MCP tool outside the configured allowlist"));
    }
    let url = s["url"].as_str().unwrap();
    let token = key(app, s).ok_or_else(|| err("MCP credentials unavailable"))?;
    let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":VERSION,"capabilities":{},"clientInfo":{"name":"waja","version":app.version()}}});
    let (v, sid) = request(app, url, &token, None, init).await?;
    let data = result(v, 1)?;
    if data["protocolVersion"] != VERSION {
        return Err(err("Unsupported MCP protocol version"));
    }
    let capability = method.split('/').next().unwrap_or_default();
    if !data["capabilities"][capability].is_object() {
        return Err(err("Server did not advertise this MCP capability"));
    }
    request(
        app,
        url,
        &token,
        sid.as_deref(),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await?;
    let (v, _) = request(
        app,
        url,
        &token,
        sid.as_deref(),
        json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}),
    )
    .await?;
    let mut out = result(v, 2)?;
    if method == "tools/list"
        && let Some(allowed) = s["allowed_tools"].as_array()
        && let Some(items) = out["tools"].as_array_mut()
    {
        items.retain(|t| allowed.contains(&t["name"]));
    }
    if !token.is_empty() && out.to_string().contains(&token) {
        return Err(err("Service echoed credentials"));
    }
    Ok(out)
}
pub(super) async fn mcp(app: &App, args: Settings) -> Result<ToolResult> {
    let server = required(&args, "server")?;
    let method = required(&args, "method")?;
    let params = match method {
        "tools/list" | "prompts/list" | "resources/list" => {
            args.get("cursor").map_or_else(|| json!({}), |v| json!({"cursor":v}))
        }
        "tools/call" | "prompts/get" => {
            json!({"name":required(&args,"name")?,"arguments":args.get("arguments").cloned().unwrap_or(json!({}))})
        }
        "resources/read" => json!({"uri":required(&args,"uri")?}),
        _ => return Err(err("Unknown MCP method")),
    };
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
        let (value, _) = request(
            app,
            "https://api.tavily.com/search",
            &token,
            None,
            json!({"query":q,"max_results":limit}),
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
