//! QuickJS has no module loader or direct system access. Tool calls leave the
//! realm as untrusted JSON and go through the same approval path as direct calls.
use super::{ToolResult, execute::EXECUTE_STEP, integrations, run_recorded, schema, store};
use crate::{agent, chat, llm};
mod engine;
mod jobs;
mod session;
pub mod worker;
use session::Repl;
pub(crate) mod receipt;
use engine::{Engine, Event};
use jobs::Journal;
pub(crate) use jobs::{code_jobs, resolve as resolve_job};
pub(super) use jobs::{run, wait};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use waja_core::{App, config::Settings, hooks::Setup, kernel};
use waja_protocol::StepState;
use waja_util::{Error, Result};

fn err(s: impl std::fmt::Display) -> Error {
    Error::Runtime(format!(
        "Code Mode: {}",
        s.to_string().chars().take(500).collect::<String>()
    ))
}
#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct Record {
    cell: Value,
    #[serde(default)]
    revision: Option<String>,
    // Completed reads provide provenance to the permission classifier.
    #[serde(default)]
    waiting: Vec<Value>,
    batches: Vec<(Vec<Value>, Vec<Value>)>,
    #[serde(default)]
    suspended: Option<String>,
}

const CHECKPOINT_LIMIT: usize = 8 * 1024 * 1024;
fn persist(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let text = serde_json::to_string(value)?;
    if text.len() > CHECKPOINT_LIMIT || store::sensitive(&text) {
        return Err(err("Checkpoint too large or contains sensitive data"));
    }
    waja_util::fs::write_atomic(path, text.as_bytes())?;
    waja_util::fs::set_private(path)?;
    sync_folder(path)
}
fn sync_folder(path: &Path) -> Result<()> {
    let directory = path.parent().ok_or_else(|| err("Missing checkpoint directory"))?;
    std::fs::File::open(directory)?.sync_all()?;
    Ok(())
}
fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let m = std::fs::symlink_metadata(path)?;
    if !m.is_file() || m.len() > CHECKPOINT_LIMIT as u64 {
        return Err(err("Invalid REPL checkpoint"));
    }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
fn revision(state: &str) -> String {
    waja_util::hash::sha256_hex(state.as_bytes())
}
fn read_vm(path: &Path) -> Result<Option<String>> {
    if path.try_exists()? {
        Ok(Some(load(path)?))
    } else {
        Ok(None)
    }
}
pub(crate) fn snapshots(app: &App) -> Result<bool> {
    if !chat::saved(app) {
        return Ok(false);
    }
    let path = waja_core::paths::personal(app, None).join("config.json");
    let settings = waja_core::config::read(&path)?;
    Ok(settings
        .get("code_mode")
        .is_some_and(|c| c["snapshots"].as_bool().unwrap_or(c["full"] == true)))
}
fn workspace(app: &App) -> String {
    waja_util::hash::sha256_hex(app.cwd().as_os_str().as_encoded_bytes())[..24].to_string()
}

pub(super) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 0, |app, _| {
        jobs::clear(app);
        app.state::<Repl>().clear();
        Ok(())
    });
}

pub(super) fn inside() -> bool {
    EXECUTE_STEP.try_with(|s| s["name"] == "javascript").unwrap_or(false)
}
// Parse bounded structured results before presentation truncation. A recovery
// marker is not JSON. Keep the normal UI and credential protections intact.
tokio::task_local! {static CAPTURE: std::cell::RefCell<Option<String>>;}
pub(super) fn capture(tool: &str, text: &str) {
    if text.len() <= 2 * 1024 * 1024
        && (matches!(tool, "read" | "glob")
            || matches!(tool, "mcp" | "llm" | "fetch" | "websearch" | "session") && !store::sensitive(text))
    {
        let _ = CAPTURE.try_with(|v| v.replace(Some(text.to_string())));
    }
}

/// Gives a script the text of a public page. Everybody may read that, so only a key itself is held back, and not
/// the words of a guide about keys.
pub(super) fn capture_page(text: &str) {
    if !store::holds_key(text) {
        let _ = CAPTURE.try_with(|v| v.replace(Some(text.to_string())));
    }
}

// Attach evidence from successful reads only. Never infer permission from
// the proposed script, or disclose additional file contents to the classifier.
fn provenance(record: &Record, content: &Value) -> Value {
    let Some(output) = content.as_str().filter(|s| !s.is_empty() && s.len() <= 32768) else {
        return json!({});
    };
    for (batch, replies) in record.batches.iter().rev() {
        for (call, reply) in batch.iter().zip(replies) {
            if call["tool"] != "read" || reply[0] != true {
                continue;
            }
            let Some(value) = reply[1].as_str().filter(|s| s.len() <= 65536) else {
                continue;
            };
            let source = match call["args"]["format"].as_str() {
                Some("raw") => value.to_owned(),
                Some("bytes") if value.is_ascii() && value.len() % 2 == 0 => {
                    let Ok(bytes) = value
                        .as_bytes()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16))
                        .collect::<std::result::Result<Vec<_>, _>>()
                    else {
                        continue;
                    };
                    let Ok(text) = String::from_utf8(bytes) else { continue };
                    text
                }
                _ => continue,
            };
            let relation = if output == source {
                "identical"
            } else if output == source.to_uppercase() {
                "uppercase"
            } else if output == source.to_lowercase() {
                "lowercase"
            } else if output == source.trim() {
                "trimmed"
            } else {
                continue;
            };
            return json!({"content":{"source":{"tool":"read","path":call["args"]["path"]},"verified_transformation":relation}});
        }
    }
    json!({})
}
async fn child(app: &App, request: &Value, catalog: &[Value], servers: &[String], record: &Record) -> Result<Value> {
    let name = request["tool"].as_str().ok_or_else(|| err("missing tool"))?;
    let args = &request["args"];
    if !args.is_object() || !catalog.iter().any(|item| item["name"] == name) || name == "execute" {
        return Err(err("tool is not available to this script"));
    }
    if name == "mcp" && !servers.iter().any(|n| args["server"] == *n) {
        return Err(err("MCP server unavailable in Code Mode"));
    }
    if name == "llm" {
        schema::check(args.get("schema").ok_or_else(|| err("llm requires a schema"))?, None)?;
    }
    let raw = json!({"function":{"name":name,"arguments":args.to_string()}});
    let refs = if name == "write" && args["encoding"] != "hex" {
        provenance(record, &args["content"])
    } else {
        json!({})
    };
    let context =
        json!({"name":"javascript","resolved_arguments":refs,"schema":args["schema"],"format":args["format"]});
    let (text, outcome) = CAPTURE
        .scope(Default::default(), async {
            let (out, outcome) = EXECUTE_STEP.scope(context, run_recorded(app, raw)).await;
            let value = CAPTURE.with(|v| v.take());
            (out.map(|t| value.unwrap_or(t)), outcome)
        })
        .await;
    let text = text?;
    if outcome != StepState::Ok && !(name == "terminal" && outcome == StepState::Open) {
        return Err(err(format!("{name} {outcome:?}: {text}")));
    }
    if (name == "read" && matches!(args["format"].as_str(), Some("json" | "stat")))
        || (name == "glob" && args["bun"] == true)
        || matches!(name, "mcp" | "fetch" | "llm" | "websearch" | "session")
    {
        let v = serde_json::from_str(&text).map_err(|_| {
            err("expected a complete JSON tool result. It was too long, or withheld as it seems to hold a key")
        })?;
        if name == "llm" {
            schema::check(&args["schema"], Some(&v))?
        }
        Ok(v)
    } else {
        Ok(Value::String(text))
    }
}

async fn program(app: &App, mut args: Settings, job: Option<&Journal>) -> Result<ToolResult> {
    let code = args
        .remove("code")
        .or_else(|| args.remove("script"))
        .ok_or_else(|| err("missing code"))?;
    let code = code
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 65536)
        .ok_or_else(|| err("expected 1–65536 bytes of JavaScript"))?;
    let spec = args.remove("schema");
    let mut options = json!({});
    for key in ["externalSchemas", "validateFormats", "schemaDraft"] {
        if let Some(v) = args.remove(key) {
            options[key] = v
        }
    }
    let validation = spec.as_ref().map(|v| schema::configured(v, &options)).transpose()?;
    let mut inputs = args.remove("inputs").unwrap_or(json!({}));
    let code = input_blocks(
        code,
        inputs.as_object_mut().ok_or_else(|| err("Expected inputs object"))?,
    )?;
    let reset = args.remove("reset").and_then(|v| v.as_bool()).unwrap_or(false);
    if !args.is_empty() {
        return Err(err("use code or steps, not both"));
    }
    let settings = waja_core::config::load(app)?;
    let persistent = settings.get("code_mode").is_none_or(|v| v["repl"] != false);
    let (catalog, servers) = catalog(app, job.is_some_and(|j| !j.full))?;
    let mut record = job.and_then(|j| j.prior.clone()).unwrap_or_else(|| Record {
        cell: json!({"id":chat::open_id(app),"catalog":catalog,"servers":servers,"inputs":inputs,
            "code":code,"reset":reset}),
        ..Default::default()
    });
    let repl = if persistent {
        app.state::<Repl>()
    } else {
        Rc::new(Repl::default())
    };
    // Revalidate a restored call against today's catalog and server policy.
    record.cell["catalog"] = json!(catalog);
    record.cell["servers"] = json!(servers);
    let result = repl
        .execute(app, &mut record, job, persistent, |value| {
            if let Some(rule) = &validation {
                schema::validate(rule, value)?
            }
            Ok(())
        })
        .await?;
    let value = &result["value"];
    let output = if let Some(logs) = result["logs"].as_array().filter(|v| !v.is_empty()) {
        json!({"logs":logs,"value":value})
    } else {
        value.clone()
    };
    Ok(ToolResult::text(output.to_string()))
}

/// Remove literal input blocks before parsing code. Never execute a malformed block.
fn input_blocks(code: &str, inputs: &mut Settings) -> Result<String> {
    let mut program = String::new();
    let mut lines = code.lines();
    let ident = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .enumerate()
                .all(|(i, c)| c.is_ascii_alphabetic() || matches!(c, b'_' | b'$') || (i > 0 && c.is_ascii_digit()))
    };
    while let Some(line) = lines.next() {
        if let Some(block) = line
            .trim_start()
            .strip_prefix("//")
            .and_then(|s| s.trim_start().strip_prefix("@input:"))
        {
            let (name, tag) = block
                .split_once("<<")
                .ok_or_else(|| err("Expected // @input: name <<'END'"))?;
            let name = name.trim();
            let tag = tag.trim();
            let tag = tag
                .strip_prefix('\'')
                .and_then(|t| t.strip_suffix('\''))
                .or_else(|| tag.strip_prefix('"').and_then(|t| t.strip_suffix('"')))
                .unwrap_or(tag);
            if !ident(name) || !ident(tag) || inputs.contains_key(name) {
                return Err(err("Invalid or duplicate input block"));
            }
            let mut contents = vec![];
            loop {
                let row = lines.next().ok_or_else(|| err("Unterminated input block"))?;
                program.push('\n');
                if row == tag {
                    break;
                }
                contents.push(row)
            }
            inputs.insert(name.into(), Value::String(contents.join("\n")));
        } else {
            program.push_str(line)
        }
        program.push('\n');
    }
    Ok(program)
}

pub(super) fn catalog(app: &App, read_only: bool) -> Result<(Vec<Value>, Vec<String>)> {
    let mut tools = EXECUTE_STEP.sync_scope(json!({"name":"javascript"}), || super::schemas(app))?;
    if let Ok((provider, model)) = llm::current(app) {
        agent::profile::prepare_tools(app, &provider.name, &model, &mut tools)
    }
    if read_only {
        tools.retain(|t| matches!(t["function"]["name"].as_str(), Some("read" | "glob" | "grep")))
    }
    let catalog: Vec<_> = tools
        .into_iter()
        .map(|v| v["function"].clone())
        .filter(|t| !matches!(t["name"].as_str(), Some("execute" | "wait" | "todo")))
        .collect();
    let servers = if catalog.iter().any(|v| v["name"] == "mcp") {
        integrations::names(app)?
    } else {
        vec![]
    };

    let mut catalog = catalog;
    if let Some(mcp) = catalog.iter_mut().find(|v| v["name"] == "mcp") {
        mcp["parameters"]["properties"]["server"]["enum"] = json!(servers);
    }
    if servers.is_empty() {
        catalog.retain(|v| v["name"] != "mcp");
    }
    Ok((catalog, servers))
}
