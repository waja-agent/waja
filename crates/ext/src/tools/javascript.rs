//! QuickJS has no module loader or direct system access. Tool calls leave the
//! realm as untrusted JSON and go through the same approval path as direct calls.
use super::{ToolResult, execute::EXECUTE_STEP, integrations, run_recorded, schema, store};
use crate::{agent, chat, llm};
mod engine;
mod jobs;
pub(super) mod receipt;
use engine::{Engine, Event};
use jobs::Journal;
pub(crate) use jobs::code_jobs;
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
#[derive(Default)]
struct Repl(tokio::sync::Mutex<Option<Machine>>);
struct Machine {
    engine: Engine,
    owner: (Option<String>, String),
    revision: Option<String>,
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
    waja_util::fs::set_private(path)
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
fn snapshots(app: &App) -> Result<bool> {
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

impl Machine {
    async fn execute(
        &mut self,
        app: &App,
        record: &mut Record,
        tools: &[Value],
        servers: &[String],
        job: Option<&Journal>,
    ) -> Result<(Value, String)> {
        let mut cell = record.cell.clone();
        cell["suspended"] = json!(record.suspended);
        self.engine.start(&cell)?;
        let cancel = kernel::cancel(app);
        let mut waiting = std::mem::take(&mut record.waiting);
        let mut remaining = 64usize.saturating_sub(record.batches.iter().map(|(q, _)| q.len()).sum());
        loop {
            let event = tokio::select! {
                _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
                event=self.engine.events.recv()=>event.ok_or_else(||err("JavaScript worker stopped"))?,
            };
            match event {
                Event::Done(done) => {
                    return done.map_err(err);
                }
                Event::Calls(requests, state, reply) => {
                    remaining = remaining
                        .checked_sub(requests.len())
                        .ok_or_else(|| err("More than 64 tool calls"))?;
                    if !waiting.is_empty() {
                        if waiting != requests {
                            return Err(err("Suspended tool calls do not match the journal"));
                        }
                        waiting.clear()
                    }
                    let checkpoint = state.is_some();
                    if let Some(state) = state {
                        if state.is_empty() {
                            return Err(err("Unable to suspend job"));
                        }
                        record.suspended = Some(state);
                        // The suspended VM already owns its bindings and source.
                        record.cell["state"] = Value::Null;
                        record.cell["baseline"] = Value::Null;
                        record.waiting = requests.clone();
                    }
                    if let Some(journal) = job {
                        journal.before(app, record, checkpoint)?
                    }
                    let answers = futures_util::future::try_join_all(
                        requests
                            .iter()
                            .map(|r| receipt::call(app, r, tools, servers, record, job)),
                    )
                    .await?;
                    record.batches.push((requests, answers.clone()));
                    reply.send(answers).map_err(|_| err("Interpreter stopped"))?;
                }
            }
        }
    }
}

pub(super) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 0, |app, _| {
        jobs::clear(app);
        if let Ok(mut state) = app.state::<Repl>().0.try_lock() {
            *state = None
        }
        Ok(())
    });
}

pub(super) fn inside() -> bool {
    EXECUTE_STEP.try_with(|s| s["name"] == "javascript").unwrap_or(false)
}
// Only the JS caller sees full file data. Keep UI transcripts bounded.
tokio::task_local! {static CAPTURE: std::cell::RefCell<Option<String>>;}
pub(super) fn capture(tool: &str, text: &str) {
    if matches!(tool, "read" | "glob") && text.len() <= 2 * 1024 * 1024 {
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
    if outcome != StepState::Ok {
        return Err(err(format!("{name} {outcome:?}: {text}")));
    }
    if (name == "read" && matches!(args["format"].as_str(), Some("json" | "stat")))
        || (name == "glob" && args["bun"] == true)
        || matches!(name, "mcp" | "fetch" | "llm" | "websearch" | "session")
    {
        let v = serde_json::from_str(&text).map_err(|_| err("expected a complete JSON tool result"))?;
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
    let state = app.state::<Repl>();
    let settings = waja_core::config::load(app)?;
    let persistent = settings.get("code_mode").is_none_or(|v| v["repl"] != false);
    let mut slot = if job.is_some() || !persistent {
        None
    } else {
        Some(
            state
                .0
                .try_lock()
                .map_err(|_| err("REPL busy, wait before the next program"))?,
        )
    };
    let mut tools = EXECUTE_STEP.sync_scope(json!({"name":"javascript"}), || super::schemas(app))?;
    if let Ok((provider, model)) = llm::current(app) {
        agent::profile::prepare_tools(app, &provider.name, &model, &mut tools)
    }
    if job.is_some_and(|j| !j.full) {
        tools.retain(|t| matches!(t["function"]["name"].as_str(), Some("read" | "glob" | "grep")))
    }
    let catalog: Vec<_> = tools
        .into_iter()
        .map(|v| v["function"].clone())
        .filter(|t| t["name"] != "execute" && t["name"] != "wait")
        .collect();
    let servers = if catalog.iter().any(|v| v["name"] == "mcp") {
        integrations::names(app)?
    } else {
        vec![]
    };

    let checkpoint = persistent && snapshots(app)?;
    let key = workspace(app);
    let paths = if checkpoint {
        Some((
            store::artifact(app, "repl", &key)?,
            store::artifact(app, "repl-vm", &key)?,
        ))
    } else {
        None
    };
    // Background cells run from the last committed state. Never hold a
    // process lock over an await, and never overwrite a newer foreground cell.
    let mut baseline = Value::Null;
    let mut saved = None::<String>;
    let prior = job.and_then(|j| j.prior.clone());
    if let Some((data, path)) = &paths
        && prior.is_none()
    {
        let _lease = waja_util::FileLock::exclusive(path.parent().unwrap())?;
        if reset {
            let legacy = store::artifact(app, "repl-cells", &key)?;
            for p in [path, data, &legacy] {
                if p.try_exists()? {
                    std::fs::remove_file(p)?
                }
            }
        } else {
            saved = read_vm(path)?;
            if saved.is_none() && data.try_exists()? {
                baseline = load(data)?;
            }
        }
    }
    if !baseline.is_null() {
        waja_core::ui::write(
            app,
            "Imported legacy JSON variables. Recreate functions in this interpreter.",
        )?;
    }
    let base = saved.as_deref().map(revision);
    let owner = (chat::open_id(app), key);
    let mut js = match slot.as_mut().and_then(|s| s.take()) {
        Some(js) if !reset && js.owner == owner && js.revision == base => {
            saved = None;
            js
        }
        _ => Machine {
            engine: Engine::new()?,
            owner,
            revision: base.clone(),
        },
    };
    let mut record = prior.unwrap_or_else(|| Record {
        revision:base,
        cell: json!({"id":chat::open_id(app),"catalog":catalog,"servers":servers,"inputs":inputs,
            "code":code,"snapshot":checkpoint,"baseline":baseline,"state":saved,"durable":job.is_some_and(|j| j.path.is_some())}),
        ..Default::default()
    });
    let (result, snapshot) = js.execute(app, &mut record, &catalog, &servers, job).await?;
    let value = &result["value"];
    if let Some(rule) = &validation {
        schema::validate(rule, value)?
    }
    let output = if let Some(logs) = result["logs"].as_array().filter(|v| !v.is_empty()) {
        json!({"logs":logs,"value":value})
    } else {
        value.clone()
    };
    if let Some((data, path)) = &paths {
        let notice = {
            let _lease = waja_util::FileLock::exclusive(path.parent().unwrap())?;
            if read_vm(path)?.as_deref().map(revision) != record.revision {
                // A later cell won the race. The result remains collectible.
                slot = None;
                Some("Another program updated this REPL. Its state was kept. This result is still available.")
            } else if snapshot.is_empty() || persist(path, &snapshot).is_err() {
                Some("REPL checkpoint unavailable. The previous saved state was kept.")
            } else {
                js.revision = Some(revision(&snapshot));
                let _ = std::fs::remove_file(data);
                None
            }
        };
        if let Some(message) = notice {
            waja_core::ui::write(app, message)?;
        }
    }
    if let Some(mut state) = slot {
        *state = Some(js);
    }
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
