//! QuickJS has no loader, host bindings or native I/O. Tool calls leave the
//! realm as untrusted JSON and go through the same approval path as direct calls.
use super::{ToolResult, execute::EXECUTE_STEP, integrations, run_recorded, schema, store};
use crate::{agent, chat, llm};
use rquickjs::{CatchResultExt, Context, Runtime};
use serde_json::{Value, json};
use std::{
    cell::Cell,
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
    ctx: Context,
    deadline: Rc<Cell<Instant>>,
}
// Saved chats may opt into a small data checkpoint, scoped to their working
// directory. Never deserialize engine bytecode or replay an earlier program.
const SNAPSHOT_LIMIT: usize = 256 * 1024;
fn snapshot_path(app: &App) -> Result<Option<PathBuf>> {
    if !chat::saved(app) {
        return Ok(None);
    }
    let path = waja_core::paths::personal(app, None).join("config.json");
    let settings = waja_core::config::read(&path)?;
    if !settings.get("code_mode").is_some_and(|c| c["snapshots"] == true) {
        return Ok(None);
    }
    let key = waja_util::hash::sha256_hex(app.cwd().as_os_str().as_encoded_bytes());
    store::artifact(app, "repl", &key[..24]).map(Some)
}

impl Machine {
    fn restore(&self, path: &Path) -> Result<()> {
        if !path.is_file() {
            return Ok(());
        }
        if std::fs::metadata(path)?.len() > SNAPSHOT_LIMIT as u64 {
            return Err(err("Oversized REPL checkpoint. Use reset:true"));
        }
        let data: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        if !data.is_object() {
            return Err(err("Invalid REPL checkpoint. Use reset:true"));
        }
        self.ctx.with(|cx| {
            let restore: rquickjs::Function = cx.eval("__waja.restore").map_err(err)?;
            let value = cx.json_parse(data.to_string()).map_err(err)?;
            restore.call::<_, ()>((value,)).catch(&cx).map_err(err)
        })
    }
    fn save(&self, path: &Path) -> Result<()> {
        let text = self
            .ctx
            .with(|cx| cx.eval::<String, _>("__waja.snapshot()").catch(&cx).map_err(err))?;
        if text.len() > SNAPSHOT_LIMIT || store::sensitive(&text) {
            return Err(err("REPL checkpoint too large or contains sensitive text"));
        }
        waja_util::fs::write_atomic(path, text.as_bytes())?;
        waja_util::fs::set_private(path)
    }
    fn new(app: &App) -> Result<Self> {
        let rt = Runtime::new().map_err(err)?;
        rt.set_memory_limit(32 * 1024 * 1024);
        rt.set_max_stack_size(512 * 1024);
        let deadline = Rc::new(Cell::new(Instant::now() + Duration::from_secs(2)));
        let end = deadline.clone();
        let cancel = kernel::cancel(app);
        rt.set_interrupt_handler(Some(Box::new(move || {
            Instant::now() > end.get() || cancel.is_cancelled()
        })));
        let ctx = Context::full(&rt).map_err(err)?;
        ctx.with(|cx| cx.eval::<(), _>(include_str!("repl.js")).catch(&cx).map_err(err))?;
        Ok(Self { ctx, deadline })
    }
    fn eval(&self, code: &str) -> Result<()> {
        self.ctx.with(|cx| cx.eval::<(), _>(code).catch(&cx).map_err(err))
    }
    fn begin(&self, code: &str) -> Result<()> {
        self.ctx.with(|cx| {
            // A script with an explicit return must be parsed as a function body.
            // Retry parsing only on a syntax error, never rerun a failed program.
            match cx.eval_promise(code).catch(&cx) {
                Ok(p) => {
                    cx.globals().set("__wajaProgram", p).map_err(err)?;
                    cx.eval::<(), _>("__waja.track(__wajaProgram,true);delete globalThis.__wajaProgram")
                        .catch(&cx)
                        .map_err(err)
                }
                Err(rquickjs::CaughtError::Exception(e))
                    if e.message().as_deref() == Some("return not in a function") =>
                {
                    cx.eval::<(), _>(format!("__waja.track((async()=>{{\n{code}\n}})(),false)"))
                        .catch(&cx)
                        .map_err(err)
                }
                Err(e) => Err(err(e)),
            }
        })
    }
    fn poll(&self) -> Result<Value> {
        let text = self.ctx.with(|cx| {
            cx.drain_jobs().map_err(err)?;
            cx.eval::<String, _>("__waja.poll()").catch(&cx).map_err(err)
        })?;
        if text.len() > 1024 * 1024 {
            return Err(err("response exceeds 1 MiB"));
        }
        Ok(serde_json::from_str(&text)?)
    }
}

pub(super) fn setup(setup: &mut Setup) {
    setup.after(&chat::END, 0, |app, _| {
        app.state::<Jobs>().0.borrow_mut().clear();
        if let Ok(mut state) = app.state::<Repl>().0.try_lock() {
            *state = None
        }
        Ok(())
    });
}

async fn child(app: &App, request: &Value, catalog: &[Value], servers: &[String]) -> Result<Value> {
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
    let context = json!({"name":"javascript","resolved_arguments":{},"schema":args["schema"]});
    let (text, outcome) = EXECUTE_STEP.scope(context, run_recorded(app, raw)).await;
    let text = text?;
    if outcome != StepState::Ok {
        return Err(err(format!("{name} {outcome:?}: {text}")));
    }
    if (name == "read" && args["format"] == "json") || matches!(name, "mcp" | "fetch" | "llm" | "websearch" | "session")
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

async fn program(app: &App, mut args: Settings, background: bool) -> Result<ToolResult> {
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
    let mut slot = if background || !persistent {
        None
    } else {
        Some(
            state
                .0
                .try_lock()
                .map_err(|_| err("REPL busy, wait before the next program"))?,
        )
    };
    let checkpoint = if slot.is_some() { snapshot_path(app)? } else { None };
    let previous = slot.as_mut().and_then(|s| s.take());
    let js = match previous {
        Some(js) if !reset => js,
        _ => {
            let js = Machine::new(app)?;
            if let Some(path) = &checkpoint {
                if reset {
                    if path.try_exists()? {
                        std::fs::remove_file(path)?;
                    }
                } else {
                    js.restore(path)?;
                }
            }
            js
        }
    };
    let mut tools = EXECUTE_STEP.sync_scope(json!({"name":"javascript"}), || super::schemas(app))?;
    if let Ok((provider, model)) = llm::current(app) {
        agent::profile::prepare_tools(app, &provider.name, &model, &mut tools)
    }
    if background {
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
    js.deadline.set(Instant::now() + Duration::from_secs(2));
    js.eval(&format!(
        "__waja.init({},{},{},{})",
        json!(chat::open_id(app)),
        json!(catalog),
        json!(servers),
        inputs
    ))?;
    js.begin(&code)?;
    let mut remaining = 64usize;
    loop {
        if kernel::cancel(app).is_cancelled() {
            return Err(Error::Interrupted { partial: None });
        }
        let result = js.poll()?;
        if let Some(failure) = result["failure"].as_str() {
            return Err(err(failure));
        }
        let requests = result["requests"].as_array().ok_or_else(|| err("invalid tool queue"))?;
        if result["done"] == true {
            if !requests.is_empty() {
                return Err(err("await all tool calls before returning"));
            }
            let value = &result["value"];
            if let Some(rule) = &validation {
                schema::validate(rule, value)?;
            }
            let logs = result["logs"].as_array().filter(|v| !v.is_empty());
            let output = if let Some(logs) = logs {
                json!({"logs":logs,"value":value})
            } else {
                value.clone()
            };
            if let Some(mut state) = slot {
                if let Some(path) = &checkpoint
                    && js.save(path).is_err()
                {
                    // Side effects have completed. Don't trigger a retry or restore stale data.
                    let _ = std::fs::remove_file(path);
                    waja_core::ui::write(app, "REPL checkpoint unavailable. State is in memory only.")?;
                }
                *state = Some(js)
            }
            return Ok(ToolResult::text(output.to_string()));
        }
        if requests.is_empty() || requests.len() > remaining {
            return Err(err("unresolved promise or more than 64 tool calls"));
        }
        remaining -= requests.len();
        let answers = futures_util::future::join_all(requests.iter().map(|r| child(app, r, &catalog, &servers))).await;
        js.deadline.set(Instant::now() + Duration::from_secs(2));
        for (r, v) in requests.iter().zip(answers) {
            let id = r["id"].as_u64().ok_or_else(|| err("invalid request id"))?;
            let ok = v.is_ok();
            let data = v.unwrap_or_else(|e| json!(e.to_string()));
            js.eval(&format!("__waja.settle({id},{ok},{data})"))?;
        }
    }
}

// Jobs are chat-owned. A detached task must not inherit ambient shell,
// mutation or service authority from a different turn.
#[derive(Default)]
struct Jobs(std::cell::RefCell<std::collections::BTreeMap<String, Rc<Job>>>);
struct Job {
    done: tokio::sync::Notify,
    result: std::cell::RefCell<Option<Result<ToolResult>>>,
    stop: waja_util::Cancel,
}
pub(super) fn pending(app: &App) -> bool {
    !app.state::<Jobs>().0.borrow().is_empty()
}
async fn collect(app: &App, id: &str, job: Rc<Job>) -> Result<ToolResult> {
    let cancel = kernel::cancel(app);
    loop {
        let notified = job.done.notified();
        if let Some(result) = job.result.borrow_mut().take() {
            app.state::<Jobs>().0.borrow_mut().remove(id);
            return result;
        }
        if !app.state::<Jobs>().0.borrow().contains_key(id) {
            return Err(err("Job already collected"));
        }
        tokio::select! {
            _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
            _=notified=>{}
        }
    }
}
pub(super) async fn wait(app: &App, args: Settings) -> Result<ToolResult> {
    let id = super::required(&args, "id")?;
    let entry = app
        .state::<Jobs>()
        .0
        .borrow()
        .get(id)
        .cloned()
        .ok_or_else(|| err("Unknown Code Mode job"))?;
    if args.get("cancel") == Some(&Value::Bool(true)) {
        entry.stop.cancel()
    }
    collect(app, id, entry).await
}
pub(super) async fn run(app: &App, mut args: Settings) -> Result<ToolResult> {
    let background = args.remove("background") == Some(Value::Bool(true));
    let wait = args.remove("timeout").and_then(|t| t.as_u64());
    if !background && wait.is_none() {
        return program(app, args, false).await;
    }
    if agent::roles::scoped() || app.state::<Jobs>().0.borrow().len() >= 8 {
        return Err(err(
            "Use foreground code for scoped roles or collect outstanding jobs first",
        ));
    }
    let worker = agent::jobs::Worker::start(app, "code_mode");
    let id = worker.id().to_owned();
    let job = Rc::new(Job {
        result: Default::default(),
        stop: waja_util::Cancel::new(),
        done: tokio::sync::Notify::new(),
    });
    app.state::<Jobs>().0.borrow_mut().insert(id.clone(), job.clone());
    let owned = app.rc();
    let task = job.clone();
    chat::start(
        app,
        Box::pin(async move {
            let result = tokio::select! {
                biased;
                _=task.stop.cancelled()=>Err(err("Cancelled")),
                r=program(&owned,args,true)=>r
            };
            worker.finish(result.is_ok());
            *task.result.borrow_mut() = Some(result);
            task.done.notify_waiters();
        }),
    );
    if !background
        && let Some(ms) = wait
        && let Ok(done) = tokio::time::timeout(Duration::from_millis(ms.min(600000)), collect(app, &id, job)).await
    {
        return done;
    }
    Ok(ToolResult::text(
        json!({"id":id,"status":"running","message":"Use wait with id to collect this result."}).to_string(),
    ))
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
