//! QuickJS has no module loader or direct system access. Tool calls leave the
//! realm as untrusted JSON and go through the same approval path as direct calls.
use super::{ToolResult, execute::EXECUTE_STEP, integrations, run_recorded, schema, store};
use crate::{agent, chat, llm};
mod engine;
mod jobs;
use engine::{Engine, Event};
use jobs::Journal;
pub(super) use jobs::{pending, run, wait};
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
    history: Vec<Record>,
    data_only: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct Record {
    cell: Value,
    // Match complete batches, including arguments. Reconstitution cannot
    // dispatch a tool, even if the runtime or the saved source has changed.
    batches: Vec<(Vec<Value>, Vec<Value>)>,
    #[serde(default)]
    completed: Option<String>,
}

const HISTORY_LIMIT: usize = 8 * 1024 * 1024;
fn persist(path: &Path, value: &impl serde::Serialize) -> Result<()> {
    let text = serde_json::to_string(value)?;
    if text.len() > HISTORY_LIMIT || store::sensitive(&text) {
        return Err(err("Checkpoint too large or contains sensitive data"));
    }
    waja_util::fs::write_atomic(path, text.as_bytes())?;
    waja_util::fs::set_private(path)
}
fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let m = std::fs::symlink_metadata(path)?;
    if !m.is_file() || m.len() > HISTORY_LIMIT as u64 {
        return Err(err("Invalid REPL checkpoint"));
    }
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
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
        self.engine.start(&record.cell)?;
        let replay = record.completed.is_some();
        let cancel = kernel::cancel(app);
        let mut index = 0;
        let mut remaining = 64usize;
        loop {
            let event = tokio::select! {
                _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
                event=self.engine.events.recv()=>event.ok_or_else(||err("JavaScript worker stopped"))?,
            };
            match event {
                Event::Done(done) => {
                    let (result, snapshot) = done.map_err(err)?;
                    let digest = waja_util::hash::sha256_hex(&serde_json::to_vec(&result)?);
                    if index != record.batches.len() || record.completed.as_ref().is_some_and(|d| d != &digest) {
                        return Err(err("Incompatible REPL state. Use reset:true"));
                    }
                    record.completed = Some(digest);
                    return Ok((result, snapshot));
                }
                Event::Calls(requests, reply) => {
                    remaining = remaining
                        .checked_sub(requests.len())
                        .ok_or_else(|| err("More than 64 tool calls"))?;
                    let answers = if let Some((expected, answers)) = record.batches.get(index) {
                        if *expected != requests || answers.len() != requests.len() {
                            return Err(err("REPL history mismatch. Use reset:true"));
                        }
                        answers.clone()
                    } else {
                        if replay {
                            return Err(err("Unexpected tool during restoration. Use reset:true"));
                        }
                        if let Some(journal) = job {
                            journal.before(app, record, &requests)?;
                        }
                        let outcomes = futures_util::future::join_all(
                            requests.iter().map(|r| child(app, r, tools, servers, record)),
                        )
                        .await;
                        let answers: Vec<_> = outcomes
                            .into_iter()
                            .map(|outcome| match outcome {
                                Ok(v) => json!([true, v]),
                                Err(e) => json!([false, e.to_string()]),
                            })
                            .collect();
                        record.batches.push((requests, answers.clone()));
                        if let Some(journal) = job {
                            journal.save(record, false)?
                        }
                        answers
                    };
                    index += 1;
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

    let checkpoint = slot.is_some() && snapshots(app)?;
    let key = workspace(app);
    let paths = if checkpoint {
        Some((
            store::artifact(app, "repl", &key)?,
            store::artifact(app, "repl-cells", &key)?,
        ))
    } else {
        None
    };
    let mut baseline = Value::Null;
    let owner = (chat::open_id(app), key.clone());
    let previous = slot
        .as_mut()
        .and_then(|s| s.take())
        .filter(|js| !reset && js.owner == owner);
    let mut js = if let Some(js) = previous {
        js
    } else {
        let mut machine = Machine {
            engine: Engine::new()?,
            owner,
            history: vec![],
            data_only: false,
        };
        if let Some((data, path)) = &paths {
            if reset {
                for p in [path, data] {
                    if p.try_exists()? {
                        std::fs::remove_file(p)?
                    }
                }
            } else if path.try_exists()? {
                let mut history: Vec<Record> = load(path)?;
                if history.len() > 128 {
                    return Err(err("Invalid REPL history"));
                }
                for prior in &mut history {
                    if prior.completed.is_none() {
                        return Err(err("Incomplete REPL checkpoint"));
                    }
                    machine.execute(app, prior, &[], &[], None).await?;
                }
                machine.history = history;
            } else if data.try_exists()? {
                baseline = load(data)?;
            }
        }
        machine
    };
    let mut record = job.and_then(|j| j.prior.clone()).unwrap_or_else(|| Record {
        cell: json!({"id":chat::open_id(app),"catalog":catalog,"servers":servers,"inputs":inputs,
            "code":code,"snapshot":checkpoint,"baseline":baseline,"now":app.now()*1000,
            "seed":waja_util::id::random_hex(4)}),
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
    if let Some(mut state) = slot {
        if let Some((data, path)) = &paths {
            if !js.data_only {
                js.history.push(record);
            }
            if !js.data_only && (js.history.len() > 128 || persist(path, &js.history).is_err()) {
                // Later programs depend on discarded cells. Do not silently
                // persist a partial history that cannot be reconstructed.
                js.data_only = true;
                let _ = std::fs::remove_file(path);
                js.history.clear();
                waja_core::ui::write(
                    app,
                    "Full REPL history unavailable. Use reset:true to start a fresh checkpoint.",
                )?;
            }
            if snapshot.len() > 256 * 1024
                || store::sensitive(&snapshot)
                || waja_util::fs::write_atomic(data, snapshot.as_bytes())
                    .and_then(|_| waja_util::fs::set_private(data))
                    .is_err()
            {
                let _ = std::fs::remove_file(data);
            }
        }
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
