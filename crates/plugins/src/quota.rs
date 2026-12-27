//! What is left of the plans of the user, each asked of who gives it: `query quota`.
//!
//! A number is told only as the provider told it, with when that was. A plan that cannot be read says why, and
//! holds up no other.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use waja_core::{App, config, paths};
use waja_ext::llm::{self, Provider};
use waja_protocol::{Quota, QuotaState, QuotaWindow};
use waja_util::child::Tended;
use waja_util::time::rfc3339;
use waja_util::{Error, Result};

use crate::claude::{self, kept};

/// How long one plan may take to answer.
const PATIENCE: Duration = Duration::from_secs(20);
/// The part of it that Codex has. Behind that it is ended, which takes two seconds at most.
const CODEX: Duration = Duration::from_secs(17);
const LATE: &str = "It did not answer within 20 seconds";
/// What Codex gets of the environment. The rest may hold secrets, and Codex would use some of them.
const FOR_CODEX: [&str; 8] = [
    "PATH",
    "SHELL",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "USER",
    "LOGNAME",
    "CODEX_HOME",
];

const OPENCODE: &str = "https://opencode.ai/";
/// Where the use of an OpenCode Go plan is told.
const GO: &str = "https://opencode.ai/inference/go/v1";

/// Why a plan tells no numbers, and what the user can do about it.
struct Not {
    state: QuotaState,
    why: String,
    help: Option<&'static str>,
}

fn not(state: QuotaState, why: &str, help: Option<&'static str>) -> Not {
    let why = why.to_string();
    Not { state, why, help }
}

fn unreadable(why: &str) -> Not {
    not(QuotaState::Unreadable, why, None)
}

/// All plans, in the order they are shown in.
pub(crate) async fn all(app: &App) -> Result<Vec<Quota>> {
    let mut known = llm::providers(app)?;
    let (go, zen) = (known.remove("waja-go"), known.remove("waja-zen"));
    let (codex, go, mut claude) = tokio::join!(
        told(app, "codex", "ChatGPT", codex(app)),
        told(app, "opencode-go", "OpenCode Go", opencode_go(app, go)),
        told(app, "claude-code", "Claude Code", claude_code(app)),
    );
    if claude.state == QuotaState::Ok {
        claude.read = kept::windows(app).map(|(_, read)| read); // they are those of the last work
    }
    let mut all = vec![codex, go];
    if zen.is_some_and(|zen| !config::resolve(app, &zen.key).is_empty()) {
        let silent = async { Err(unreadable("OpenCode Zen does not tell what is left")) };
        all.push(told(app, "opencode-zen", "OpenCode Zen", silent).await);
    }
    all.push(claude);
    Ok(all)
}

async fn told(
    app: &App,
    id: &str,
    title: &str,
    asked: impl Future<Output = std::result::Result<Vec<QuotaWindow>, Not>>,
) -> Quota {
    let late = || Err(unreadable(LATE));
    let answer = tokio::time::timeout(PATIENCE, asked).await.unwrap_or_else(|_| late());
    let mut quota = Quota {
        id: id.into(),
        title: title.into(),
        state: QuotaState::Ok,
        windows: vec![],
        read: None,
        why: None,
        help: None,
    };
    match answer {
        Ok(windows) if !windows.is_empty() => {
            quota.windows = windows;
            quota.read = Some(app.now());
        }
        Ok(_) => {
            quota.state = QuotaState::Unreadable;
            quota.why = Some("It told of no limit".into());
        }
        Err(not) => {
            quota.state = not.state;
            quota.why = Some(not.why);
            quota.help = not.help.map(str::to_owned);
        }
    }
    quota
}

/// A window with what of it is used, in percent; `None` when that is no number.
fn window(name: &str, minutes: Option<u64>, used: &Value, resets: Option<i64>) -> Option<QuotaWindow> {
    let used = used.as_f64().filter(|used| used.is_finite())?;
    Some(QuotaWindow {
        name: name.into(),
        minutes,
        used: used.round().clamp(0.0, 100.0) as u64,
        resets,
    })
}

// ---- Codex ----

/// The plan of whoever is signed in to the Codex CLI, which is asked for it. That may be another account than the
/// one that is signed in here. Its own files are not read.
async fn codex(app: &App) -> std::result::Result<Vec<QuotaWindow>, Not> {
    let Some(program) = paths::find(app, "codex") else {
        return Err(not(
            QuotaState::Missing,
            "The Codex CLI tells what is left, and it is not installed",
            Some("npm install -g @openai/codex"),
        ));
    };
    let limits = match limits(app, &program).await {
        Ok(answer) => answer,
        Err(Error::Unavailable(_)) => return Err(unreadable(LATE)),
        Err(_) => return Err(unreadable("The Codex CLI did not answer")),
    };
    if let Some(error) = limits.get("error") {
        // `codex account authentication required to read rate limits`, and the like for an API key
        let said = error["message"].as_str().unwrap_or_default();
        return Err(if said.contains("authentication required") {
            not(
                QuotaState::SignedOut,
                "The Codex CLI is not signed in with ChatGPT",
                Some("codex login"),
            )
        } else {
            unreadable("The Codex CLI could not tell what is left")
        });
    }
    let limits = &limits["result"]["rateLimits"];
    let mut windows: Vec<QuotaWindow> = ["primary", "secondary"]
        .iter()
        .filter_map(|which| {
            let limit = &limits[*which];
            let minutes = limit["windowDurationMins"].as_u64();
            let name = match minutes {
                Some(300) => "five_hour",
                Some(10_080) => "week",
                Some(40_320..=44_640) => "month",
                _ => "other",
            };
            window(name, minutes, &limit["usedPercent"], limit["resetsAt"].as_i64())
        })
        .collect();
    windows.sort_by_key(|window| window.minutes);
    Ok(windows)
}

/// Starts `codex app-server`, asks it one thing and ends it with all that it has started.
async fn limits(app: &App, program: &Path) -> Result<Value> {
    let mut env: Vec<(String, String)> = FOR_CODEX
        .iter()
        .filter_map(|name| Some((name.to_string(), app.env(name)?)))
        .collect();
    env.push(("HOME".into(), app.user_home().display().to_string()));
    // not in the folder of a project, whose settings Codex would read
    let mut codex = Tended::spawn(program, &["app-server".into()], &env, app.user_home())?;
    let answer = tokio::time::timeout(CODEX, rate_limits(app, &mut codex)).await;
    codex.stop().await;
    answer.map_err(|_| Error::Unavailable("Codex did not answer in time".into()))?
}

async fn rate_limits(app: &App, codex: &mut Tended) -> Result<Value> {
    let info = json!({"name": "waja", "title": "Waja", "version": app.version()});
    let hello = json!({"method": "initialize", "id": 0, "params": {"clientInfo": info}});
    codex.write(&hello.to_string()).await?;
    let hello = answer(codex, 0).await?;
    if hello.get("error").is_some() {
        return Err(Error::Runtime("Codex did not begin".into()));
    }
    codex
        .write(&json!({"method": "initialized", "params": {}}).to_string())
        .await?;
    codex
        .write(&json!({"method": "account/rateLimits/read", "id": 1}).to_string())
        .await?;
    answer(codex, 1).await
}

/// The answer with this number; what Codex says beside it is passed over.
async fn answer(codex: &mut Tended, id: u64) -> Result<Value> {
    loop {
        let line = codex.read().await?;
        let line = line.ok_or_else(|| Error::Runtime("Codex ended without an answer".into()))?;
        let line: Value = serde_json::from_str(&line)?;
        if line["id"] == id && line.get("method").is_none() {
            return Ok(line);
        }
    }
}

// ---- Claude Code ----

/// The plan of whoever is signed in to Claude Code, as it told of it when it last worked for an agent. It is asked
/// only whether somebody is signed in, and nothing else of its answer is used.
async fn claude_code(app: &App) -> std::result::Result<Vec<QuotaWindow>, Not> {
    if !claude::allowed(app) {
        return Err(not(QuotaState::Off, "No agent works with Claude Code", None));
    }
    let Some(program) = paths::find(app, "claude") else {
        return Err(not(
            QuotaState::Missing,
            "Claude Code is not installed",
            Some("npm install -g @anthropic-ai/claude-code"),
        ));
    };
    let status = claude::talk::sign_in(app, &program).await.unwrap_or_default();
    match status["loggedIn"].as_bool() {
        Some(true) if claude::talk::bills_the_api(&status) => {
            return Err(not(
                QuotaState::Unreadable,
                claude::talk::BILLED,
                Some("claude auth login"),
            ));
        }
        Some(true) => {}
        Some(false) => {
            return Err(not(
                QuotaState::SignedOut,
                "Claude Code is not signed in",
                Some("claude auth login"),
            ));
        }
        None => return Err(unreadable("Claude Code did not answer")),
    }
    let kept = kept::windows(app).map(|(windows, _)| windows);
    kept.ok_or_else(|| unreadable("Claude Code tells what is left only while it works"))
}

// ---- OpenCode Go ----

/// The plan that the key of `waja-go` belongs to. The key goes to OpenCode alone.
async fn opencode_go(app: &App, provider: Option<Provider>) -> std::result::Result<Vec<QuotaWindow>, Not> {
    let help = Some("https://opencode.ai/auth");
    let Some(provider) = provider.filter(|provider| provider.url.starts_with(OPENCODE)) else {
        return Err(unreadable("The provider waja-go has another address in the config"));
    };
    if config::resolve(app, &provider.key).is_empty() {
        return Err(not(QuotaState::SignedOut, "There is no key of OpenCode Go", help));
    }
    let provider = Provider {
        url: GO.into(),
        headers: Default::default(),
        ..provider
    };
    let answer = match llm::fetch(app, &provider, "/usage", None).await {
        Ok(response) => llm::json(app, &provider, response).await,
        Err(error) => Err(error),
    };
    let usage = answer.map_err(|_| match llm::last_status(app) {
        Some(401) => not(QuotaState::SignedOut, "OpenCode did not accept the key", help),
        Some(403) => not(QuotaState::Unreadable, "The key has no OpenCode Go plan", help),
        Some(status) => unreadable(&format!("OpenCode answered {status}")),
        None => unreadable("OpenCode cannot be reached"),
    })?;
    let windows = [
        ("rolling", "five_hour", Some(300)),
        ("weekly", "week", Some(10_080)),
        ("monthly", "month", None),
    ];
    let windows = windows.iter().filter_map(|(theirs, name, minutes)| {
        let limit = &usage["usage"][*theirs];
        let resets = limit["resetsAt"].as_str().and_then(rfc3339);
        window(name, *minutes, &limit["percent"], resets)
    });
    Ok(windows.collect())
}
