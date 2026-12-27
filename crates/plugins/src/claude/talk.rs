//! The work of a team that the Claude Code of the user does. It takes the place of the model in the process of a
//! worker, so the copy of the project, the questions in the chat, the review of the answer and the count of the
//! tokens are those of every worker.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use futures_util::future::LocalBoxFuture;
use futures_util::stream::FuturesUnordered;
use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::hooks::{Call, Setup};
use waja_core::{App, kernel, paths};
use waja_ext::tools::{self, Step};
use waja_ext::{agent, agents, chat, gate};
use waja_protocol::{Runs, Sample};
use waja_util::child::{Tended, filter};
use waja_util::text::{shorten, whole};
use waja_util::{Error, Result};

use super::ask::translate;
use super::door::{self, Asked, Door};
use super::kept;
use crate::{swarm, turns};

/// The name of our server in Claude Code.
const SERVER: &str = "waja";
/// How it is told in the count of the tokens.
const PROVIDER: &str = "claude-code";
const EVERY: &str = "Bash,Read,Edit,Write,Grep,Glob";
const READING: &str = "Read,Grep,Glob";
/// What it gets of the environment. The rest may hold secrets, and it would use some of them in place of the plan
/// of the user.
const GIVEN: [&str; 8] = [
    "USER",
    "LOGNAME",
    "PATH",
    "SHELL",
    "TMPDIR",
    "LANG",
    "CLAUDE_CONFIG_DIR",
    "TZ",
];
/// A day, in milliseconds: the user may take their time to answer.
const PATIENCE: &str = "86400000";
/// How long it may take to tell how the user has signed in, and how much of that is read.
const STATUS: Duration = Duration::from_secs(10);
const STATUS_BYTES: usize = 1024 * 1024;

const OFF: &str = "Working with Claude Code is switched off. The user can switch it on in the settings, under the plans, or with waja claude on";
const MISSING: &str =
    "Claude Code is not installed: there is no program claude. npm install -g @anthropic-ai/claude-code";
const SIGNED_OUT: &str = "Claude Code is not signed in. Run claude auth login in a terminal";
/// Told on the page with the plans, too.
pub(crate) const BILLED: &str = "Claude Code is signed in to the API, which is billed by use and has no plan";
const UNASKED: &str = "Claude Code used a tool without asking Waja, so its work was stopped. The settings of an organization can switch the questions off";
const CORRECTING: &str = "No tools while you correct your answer. Nothing ran.";

/// The end of each message.
const BEGIN: &str = "Do what is asked above.";

/// What it is told of the gate, behind who it is.
const RULES: &str = "Waja has started you and asks the user before a tool runs where that is needed. When a step is refused it did not run: do not try it again and do not work around it. Finish what is independent of it and say what is missing. Work with paths in the working directory. A search with Grep that may meet a file with keys is refused, so give glob with the extension of the files you look for, such as *.rs, or a folder without such files. Wait for each command: nothing runs in the background.";

/// The parts of the system prompt that are for whoever does the work. The others tell of tools of Waja.
const SECTIONS: [&str; 5] = ["agent", "agent_memory", "context", "language", "unattended"];

#[derive(Default)]
struct State {
    /// It goes on for as long as the worker: an answer may be sent back for a correction.
    talk: RefCell<Option<Talk>>,
}

/// A Claude Code that runs, and the way it asks.
struct Talk {
    child: Tended,
    door: Door,
    /// The model it said it works with; `None` until it has begun as it was told to.
    model: Option<String>,
    /// What each reply of its model has used, by its id, until the count of the whole answer comes.
    used: BTreeMap<String, Value>,
}

pub(super) fn setup(setup: &mut Setup) {
    // behind the hook that prepares a team
    setup.before_async(&agent::TURN, 1, turn);
}

/// Whether Claude Code does the work of this chat. Only what a team gives an agent is done so.
fn is_for_claude(app: &App) -> Result<bool> {
    let own = || agents::current(app);
    Ok(chat::meta(app).contains_key("parent_chat") && own()?.is_some_and(|own| own.settings.runs == Runs::Claude))
}

fn turn<'a>(app: &'a App, call: &'a mut Call<'_, String, ()>) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move {
        if call.result.is_some() || call.error.is_some() || !is_for_claude(app)? {
            return Ok(());
        }
        let text = call.args.clone();
        agent::hear(app, &text)?;
        agent::work(app, move |app| {
            let text = text.clone();
            Box::pin(async move { exchange(app, &text).await })
        })
        .await?;
        call.result = Some(());
        Ok(())
    })
}

fn error(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

fn billed() -> Error {
    error(format!("{BILLED}. Sign in to your plan with claude auth login"))
}

/// What Claude Code tells of how the user has signed in; `None` when it does not. Whose account it is stands there
/// too, and is for nobody.
pub(crate) async fn sign_in(app: &App, program: &Path) -> Option<Value> {
    let command = [program.display().to_string(), "auth".into(), "status".into()];
    let answer = filter(&command, app.user_home(), environment(app), "", STATUS_BYTES).await;
    serde_json::from_slice(&answer.ok()?.text).ok()
}

/// One message and the answer to it.
async fn exchange(app: &App, text: &str) -> Result<()> {
    let state = app.state::<State>();
    let kept = state.talk.take();
    let (mut talk, said) = match kept {
        Some(talk) => (talk, text.to_string()),
        None => (Talk::begin(app).await?, format!("{}{text}", briefing(app)?)),
    };
    let (steps, begun) = (Steps::default(), Instant::now());
    match talk.answer(app, &said, &steps, begun).await {
        Ok(text) => {
            state.talk.replace(Some(talk));
            agent::say(app, &text)?;
            let answer = json!({"role": "assistant", "content": text});
            agent::keep(app, answer.as_object().cloned().unwrap_or_default())
        }
        Err(why) => {
            talk.count_the_part(app, begun);
            talk.child.stop().await;
            steps.stopped(app)?;
            Err(why)
        }
    }
}

/// Who it is, what it remembers and the rules of the project, ahead of the first message. That goes the same
/// way as the message: the arguments of a process are for everybody to see.
fn briefing(app: &App) -> Result<String> {
    let mut parts = agent::sections(app)?;
    parts.retain(|(name, _)| SECTIONS.contains(&name.as_str()));
    parts.push(("permissions".into(), RULES.into()));
    let parts: String = parts.iter().map(|(name, text)| agent::section(name, text)).collect();
    Ok(format!("{}\n\n", parts.trim_start()))
}

// ---- the program ----

fn arguments(app: &App, folder: &Path) -> Result<Vec<String>> {
    let tools = if agents::reads_only(app)? { READING } else { EVERY };
    let asks: Vec<&str> = EVERY.split(',').collect();
    let home = app.user_home().display().to_string();
    let server = json!({"mcpServers": {SERVER: {
        "type": "stdio",
        "command": app.program().display().to_string(),
        "args": [door::ARGUMENT, folder.display().to_string()],
        "env": {"HOME": home},
    }}});
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        // no settings, and with them no hooks, of the user or of the project
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--permission-mode",
        "manual",
    ]
    .map(String::from)
    .into();
    args.extend([
        "--permission-prompt-tool".into(),
        format!("mcp__{SERVER}__{}", door::TOOL),
        "--settings".into(),
        json!({"permissions": {"ask": asks}}).to_string(),
        "--mcp-config".into(),
        server.to_string(),
        "--tools".into(),
        tools.into(),
    ]);
    if let Some(steps) = agents::current(app)?.and_then(|own| own.settings.steps) {
        args.extend(["--max-turns".into(), steps.to_string()]);
    }
    Ok(args)
}

pub(crate) fn environment(app: &App) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = GIVEN
        .iter()
        .filter_map(|name| Some((name.to_string(), app.env(name)?)))
        .collect();
    env.extend(
        app.started_env()
            .into_iter()
            .filter(|(name, _)| name.starts_with("LC_")),
    );
    env.extend(
        [
            ("HOME", app.user_home().to_string_lossy().as_ref()),
            // each command begins in the folder that its question tells
            ("CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR", "1"),
            ("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1"),
            // what it notes for itself belongs to the other sessions of the user
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
            ("MCP_TOOL_TIMEOUT", PATIENCE),
            // it would give up on a question after half an hour all the same
            ("CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT", "0"),
        ]
        .map(|(name, value)| (name.to_string(), value.to_string())),
    );
    env
}

impl Talk {
    async fn begin(app: &App) -> Result<Talk> {
        if !super::allowed(app) {
            return Err(error(OFF));
        }
        let program = paths::find(app, "claude").ok_or_else(|| error(MISSING))?;
        let cancel = kernel::cancel(app);
        let status = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
            status = tokio::time::timeout(STATUS, sign_in(app, &program)) => status.ok().flatten(),
        };
        // one that does not tell it here may still say so when it begins
        if let Some(status) = status {
            if status["loggedIn"] == false {
                return Err(error(SIGNED_OUT));
            }
            if bills_the_api(&status) {
                return Err(billed());
            }
        }
        let door = Door::open()?;
        let args = arguments(app, door.folder())?;
        let child = Tended::spawn(&program, &args, &environment(app), &app.cwd())?;
        Ok(Talk {
            child,
            door,
            model: None,
            used: BTreeMap::new(),
        })
    }

    /// Sends a message and sees to what Claude Code asks, until it has answered.
    async fn answer(&mut self, app: &App, text: &str, steps: &Steps, begun: Instant) -> Result<String> {
        // In the last part, and there alone, Claude Code reads each `@file` by itself without a question, and takes
        // a `/` at the beginning for a command.
        let content = json!([{"type": "text", "text": text}, {"type": "text", "text": BEGIN}]);
        let said = json!({"type": "user", "message": {"role": "user", "content": content}});
        let cancel = kernel::cancel(app);
        // a program that does not read holds up a long message
        let sent = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
            sent = async { self.child.write(&said.to_string()).await } => sent,
        };
        if sent.is_err() {
            return Err(self.gone().await);
        }
        let mut judged = FuturesUnordered::new();
        loop {
            let line = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
                Some(done) = judged.next(), if !judged.is_empty() => {
                    done?;
                    continue;
                }
                asked = self.door.next() => {
                    judged.push(judge(app, asked, steps));
                    continue;
                }
                line = self.child.read() => line?,
            };
            let Some(line) = line else {
                return Err(self.gone().await);
            };
            let read = serde_json::from_str::<Value>(&line);
            let Ok(event) = read.or_else(|_| serde_json::from_str(&whole(&line))) else {
                continue; // not of the protocol
            };
            match event["type"].as_str() {
                Some("system") if event["subtype"] == "init" => {
                    fits(&event)?;
                    self.model = Some(event["model"].as_str().unwrap_or_default().into());
                }
                // before that nobody knows whether it asks
                Some("assistant" | "user" | "result") if self.model.is_none() => {
                    return Err(error(
                        "Claude Code did not tell how it began, so Waja cannot tell whether it asks",
                    ));
                }
                Some("assistant") => {
                    let reply = &event["message"];
                    if let Some(id) = reply["id"].as_str() {
                        self.used.insert(id.into(), reply["usage"].clone());
                    }
                    steps.called(app, &event)?;
                }
                Some("user") => steps.answered(app, &event)?,
                Some("rate_limit_event") => {
                    let _ = kept::keep(app, &event["rate_limit_info"]); // the work goes on without the numbers
                }
                Some("result") => {
                    self.used.clear();
                    self.count(app, &event["usage"], begun);
                    return outcome(&event);
                }
                _ => {}
            }
        }
    }

    async fn gone(&mut self) -> Error {
        let how = self.child.ended().await;
        error(format!("Claude Code ended without an answer ({how})"))
    }

    /// What was used for an answer that did not come. What the model wrote is not among it: that is told at the
    /// end alone.
    fn count_the_part(&mut self, app: &App, begun: Instant) {
        let used = std::mem::take(&mut self.used);
        if used.is_empty() {
            return;
        }
        let sum = |name: &str| used.values().filter_map(|usage| usage[name].as_u64()).sum::<u64>();
        let names = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"];
        let usage: Value = names.map(|name| (name, sum(name))).into_iter().collect();
        self.count(app, &usage, begun);
    }

    fn count(&self, app: &App, usage: &Value, begun: Instant) {
        let tokens = |name: &str| usage[name].as_u64();
        let cached = tokens("cache_read_input_tokens").unwrap_or(0);
        let sample = Sample {
            provider: PROVIDER.into(),
            model: self.model.clone().unwrap_or_default(),
            kind: "chat".into(),
            ms: begun.elapsed().as_millis() as u64,
            // without what comes from the cache, which is part of it elsewhere
            input: tokens("input_tokens").map(|n| n + cached + tokens("cache_creation_input_tokens").unwrap_or(0)),
            output: tokens("output_tokens"),
            cached: Some(cached),
            reasoning: usage["output_tokens_details"]["thinking_tokens"].as_u64(),
            ..Default::default()
        };
        turns::accounting::of_program(app, sample);
    }
}

/// Whether it began as it was told to. Another version may take an argument for something else, and without our
/// gate nothing may go on.
fn fits(init: &Value) -> Result<()> {
    let names = |list: &Value, of: fn(&Value) -> &Value| -> Vec<String> {
        let all = list.as_array().into_iter().flatten();
        all.map(|one| of(one).as_str().unwrap_or("?").to_string()).collect()
    };
    let known: Vec<&str> = EVERY.split(',').collect();
    let tools = names(&init["tools"], |tool| tool);
    let server = format!("mcp__{SERVER}__");
    let more: Vec<&String> = tools
        .iter()
        .filter(|tool| !known.contains(&tool.as_str()) && !tool.starts_with(&server))
        .collect();
    let connected = init["mcp_servers"].as_array().is_some_and(
        |servers| matches!(servers.as_slice(), [one] if one["name"] == SERVER && one["status"] == "connected"),
    );
    let asks = matches!(init["permissionMode"].as_str(), Some("default" | "manual"));
    let version = init["claude_code_version"].as_str().unwrap_or("?");
    let why = if !more.is_empty() {
        format!("it has tools that Waja does not know: {more:?}")
    } else if !connected {
        "it does not reach the gate of Waja".into()
    } else if !asks {
        "it would not ask before it uses a tool".into()
    } else if bills_the_api(init) {
        return Err(billed());
    } else {
        return Ok(());
    };
    Err(error(format!(
        "Claude Code {version} cannot work with this Waja: {why}"
    )))
}

/// Whether the work would be billed by use, as far as Claude Code tells it: `claude auth status` with how the user
/// has signed in, and the beginning of its work with where its key is from.
pub(crate) fn bills_the_api(told: &Value) -> bool {
    let is_another = |name: &str, plans: &[&str]| told[name].as_str().is_some_and(|how| !plans.contains(&how));
    is_another("authMethod", &["claude.ai", "oauth_token", "none"]) || is_another("apiKeySource", &["none"])
}

/// The answer, or why there is none.
fn outcome(result: &Value) -> Result<String> {
    let errors = result["errors"].as_array().into_iter().flatten();
    let errors: Vec<&str> = errors.filter_map(Value::as_str).collect();
    let errors = errors.join("\n");
    let text = result["result"].as_str().unwrap_or(&errors).trim();
    let kind = result["subtype"].as_str().unwrap_or_default();
    if result["is_error"] != true && kind == "success" {
        return Ok(text.into());
    }
    Err(error(match kind {
        _ if text.contains("/login") || text.contains("Invalid API key") => SIGNED_OUT.into(),
        "error_max_turns" => "Claude Code did not finish within the steps that the agent may take".into(),
        _ if text.is_empty() => format!("Claude Code did not finish: {kind}"),
        _ => format!("Claude Code did not finish: {}", shorten(text, 1000)),
    }))
}

// ---- its tools ----

/// The steps that go on, by the id that Claude Code has for each. The question of one may come ahead of the
/// message that names it, or behind.
#[derive(Default)]
struct Steps {
    open: RefCell<BTreeMap<String, Step>>,
    /// The ids of the calls that may run.
    allowed: RefCell<HashSet<String>>,
    /// What it wrote last. It is the answer, unless a tool follows.
    wrote: RefCell<String>,
}

impl Steps {
    fn step(&self, app: &App, id: &str, tool: &str, input: &Settings) -> Result<Step> {
        if let Some(step) = self.open.borrow().get(id) {
            return Ok(step.clone());
        }
        let step = match wanted(app, tool, input) {
            Ok((own, args)) => tools::start(app, &tools::title(app, own, &args)?, own)?,
            Err(_) => tools::start(app, tool, tool)?,
        };
        self.open.borrow_mut().insert(id.into(), step.clone());
        Ok(step)
    }

    fn called(&self, app: &App, event: &Value) -> Result<()> {
        for part in event["message"]["content"].as_array().into_iter().flatten() {
            match (part["type"].as_str(), &part["input"]) {
                (Some("text"), _) => {
                    let text = part["text"].as_str().unwrap_or_default();
                    self.wrote.replace(text.into());
                }
                (Some("tool_use"), Value::Object(input)) => {
                    let wrote = self.wrote.take();
                    if !wrote.trim().is_empty() {
                        agent::say(app, &wrote)?;
                    }
                    let text = |name: &str| part[name].as_str().unwrap_or_default();
                    self.step(app, text("id"), text("name"), input)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn answered(&self, app: &App, event: &Value) -> Result<()> {
        for part in event["message"]["content"].as_array().into_iter().flatten() {
            let id = part["tool_use_id"].as_str().unwrap_or_default();
            let (is_result, went_well) = (part["type"] == "tool_result", part["is_error"] != true);
            if is_result && went_well && !self.allowed.borrow().contains(id) {
                return Err(error(UNASKED));
            }
            let step = self.open.borrow_mut().remove(id);
            let Some(step) = step.filter(|_| is_result) else {
                continue;
            };
            let content = &part["content"];
            let parts = content.as_array().into_iter().flatten();
            let texts: Vec<&str> = content
                .as_str()
                .into_iter()
                .chain(parts.filter_map(|part| part["text"].as_str()))
                .collect();
            step.output.replace(shorten(&texts.join("\n"), tools::LIMIT));
            tools::finish(app, &step, Some(went_well))?;
        }
        Ok(())
    }

    /// None goes on any more.
    fn stopped(&self, app: &App) -> Result<()> {
        for step in self.open.take().into_values() {
            step.mark_stopped();
            tools::finish(app, &step, Some(false))?;
        }
        Ok(())
    }
}

/// The call as the gate judges it and the user sees it: a path in the folder of the work is told from there.
fn wanted(app: &App, tool: &str, input: &Settings) -> std::result::Result<(&'static str, Settings), String> {
    let (own, mut args) = translate(tool, input)?;
    let cwd = app.cwd();
    let real = cwd.canonicalize().unwrap_or_else(|_| cwd.clone());
    let path = args.get("path").and_then(Value::as_str).map(Path::new);
    let below = path.and_then(|path| path.strip_prefix(&real).or_else(|_| path.strip_prefix(&cwd)).ok());
    let below = below.map(|below| below.to_string_lossy().into_owned());
    // the folder itself stays as it is, and `~` would be somewhere else
    if let Some(below) = below.filter(|below| !below.is_empty() && !below.starts_with('~')) {
        args.insert("path".into(), below.into());
    }
    Ok((own, args))
}

/// Has the gate decide on one tool, and tells Claude Code.
async fn judge(app: &App, asked: Asked, steps: &Steps) -> Result<()> {
    let step = steps.step(app, &asked.id, &asked.tool, &asked.input)?;
    let refused = if swarm::is_correcting(app) {
        Some(CORRECTING.to_string())
    } else {
        match wanted(app, &asked.tool, &asked.input) {
            Ok((own, args)) => gate::foreign(app, Some(step.clone()), own, args).await?,
            Err(why) => Some(why),
        }
    };
    if refused.is_some() {
        step.mark_blocked();
    } else {
        steps.allowed.borrow_mut().insert(asked.id.clone());
    }
    asked.answer(refused.as_deref()).await;
    Ok(())
}
