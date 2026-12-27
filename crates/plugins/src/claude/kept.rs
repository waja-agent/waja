//! What Claude Code tells of the limits of the plan. It tells them only while it works, so the last numbers are
//! kept, each with when it was read. Nothing of the account is kept.

use serde_json::{Map, Value, json};
use waja_core::{App, paths};
use waja_protocol::QuotaWindow;
use waja_util::Result;
use waja_util::fs::write_atomic;

const FILE: &str = "claude-code-quota.json";

/// The windows that are shown: the names that Claude Code may have for one, ours and its minutes.
const WINDOWS: [(&[&str], &str, u64); 2] = [
    (&["five_hour", "5h"], "five_hour", 300),
    (&["seven_day", "7d"], "week", 10_080),
];

/// Keeps what an event tells: every window of the plan, or the one that is meant.
pub(super) fn keep(app: &App, told: &Value) -> Result<()> {
    let mut news = Map::new();
    for (theirs, ours, _) in WINDOWS {
        let of_all = theirs.iter().map(|name| &told["unifiedWindows"][*name]);
        let alone = theirs.iter().any(|name| told["rateLimitType"] == *name).then_some(told);
        let mut windows = of_all.chain(alone);
        if let Some((used, window)) = windows.find_map(|window| Some((used(&window["utilization"])?, window))) {
            let window = json!({"used": used, "resets": window["resetsAt"].as_i64(), "read": app.now()});
            news.insert(ours.into(), window);
        }
    }
    if news.is_empty() {
        return Ok(());
    }
    let _lock = paths::locked(app)?;
    let mut all = read(app);
    all.extend(news);
    write_atomic(&app.home().join(FILE), format!("{}\n", Value::Object(all)).as_bytes())
}

/// What is used, in percent. It is told as a part of one, which may be a little more than one.
fn used(told: &Value) -> Option<u64> {
    let used = told.as_f64().filter(|used| used.is_finite() && *used >= 0.0)?;
    let percent = if used < 2.0 { used * 100.0 } else { used };
    Some(percent.round().min(100.0) as u64)
}

/// The windows that were kept, and when the oldest of them was read.
pub(crate) fn windows(app: &App) -> Option<(Vec<QuotaWindow>, i64)> {
    let all = read(app);
    let kept = WINDOWS.iter().filter_map(|(_, name, minutes)| {
        let window = &all.get(*name)?;
        let shown = QuotaWindow {
            name: name.to_string(),
            minutes: Some(*minutes),
            used: window["used"].as_u64()?.min(100),
            resets: window["resets"].as_i64(),
        };
        Some((shown, window["read"].as_i64()?))
    });
    let (windows, read): (Vec<QuotaWindow>, Vec<i64>) = kept.unzip();
    Some((windows, read.into_iter().min()?))
}

fn read(app: &App) -> Map<String, Value> {
    let text = std::fs::read(app.home().join(FILE)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}
