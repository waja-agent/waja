//! Progress: the work of the model, written as plain lines as it happens. A reply goes out piece
//! by piece as it arrives, a row when a tool call begins and one when it fails, and a line when
//! the response ends: how it ended, the time of day, the model, the time taken, the requests and
//! the tokens sent and received.

use std::cell::{Cell, RefCell};

use serde_json::Value;
use tokio::time::Instant;
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Point, Setup};
use waja_core::{App, ui};
use waja_util::time::local_time;
use waja_util::{Error, Result};

use crate::{agent, tools};

/// A response starts: it is shown from then on, and its clock runs. Skip it and nothing of the
/// response is shown.
pub const BEGIN: Point<(), ()> = Point::new("extensions.progress.begin");
/// Characters of a line that are kept for a row.
pub const WIDE: usize = 400;

pub const PLUGIN: Plugin = Plugin { id: "progress", setup };

#[derive(Default)]
struct State {
    /// Whether a response is shown: the main function of [`BEGIN`] ran.
    shown: Cell<bool>,
    /// Of the work of the model that runs, one inside the other: the outermost is the response.
    works: Cell<u32>,
    started: Cell<Option<Instant>>,
    /// In this response: requests to the model, tokens sent, tokens received.
    tokens: Cell<[u64; 3]>,
    model: RefCell<String>,
    /// Whether pieces of the reply that arrives were written.
    streamed: Cell<bool>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    setup.before(&agent::WORK, 0, |app, _| {
        let state = app.state::<State>();
        state.works.set(state.works.get() + 1);
        if state.works.get() == 1 { begin(app) } else { Ok(()) }
    });
    setup.after(&agent::WORK, 0, |app, call| {
        let state = app.state::<State>();
        state.works.set(state.works.get().saturating_sub(1));
        if state.works.get() > 0 || !state.shown.get() {
            return Ok(());
        }
        let outcome = match &call.error {
            None => "Done",
            Some(Error::Interrupted { .. }) => "Interrupted",
            Some(_) => "Failed",
        };
        end(app, outcome)
    });
    setup.after(&agent::STREAM, 0, |app, call| shown(app, |app| stream(app, &call.args)));
    setup.after(&agent::SAY, 0, |app, call| shown(app, |app| say(app, &call.args)));
    setup.after(&agent::COUNT, 0, |app, call| shown(app, |app| count(app, &call.args)));
    setup.after(&agent::STATE, 0, |app, _| shown(app, told));
    setup.after(&tools::START, 0, |app, call| {
        let step = call.result.clone().flatten();
        shown(app, |app| step.map_or(Ok(()), |step| started(app, &step.text)))
    });
    setup.after(&tools::FINISH, 0, |app, call| {
        let (step, ok) = &call.args;
        let output = step.output.borrow().clone();
        shown(app, |app| {
            if *ok == Some(false) {
                failed(app, &output)
            } else {
                Ok(())
            }
        })
    });
    Ok(())
}

/// Runs `show` only while a response is shown.
fn shown(app: &App, show: impl FnOnce(&App) -> Result<()>) -> Result<()> {
    if app.state::<State>().shown.get() {
        show(app)
    } else {
        Ok(())
    }
}

pub fn span(seconds: f64) -> String {
    let whole = seconds as u64;
    let (minutes, seconds) = (whole / 60, whole % 60);
    if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

/// The line of the response, written once when it ends: how it ended behind its mark, then the
/// time of day, the model, the time taken, the requests and the tokens.
pub fn line(app: &App, outcome: &str) -> String {
    let state = app.state::<State>();
    let icon = match outcome {
        "Done" => "✔",
        "Interrupted" => "■",
        "Failed" => "▲",
        _ => "✻",
    };
    let when = local_time(app.now());
    let took = state
        .started
        .get()
        .map_or(0.0, |started| started.elapsed().as_secs_f64());
    let mut facts = vec![
        format!("{:02}:{:02}", when.hour, when.minute),
        state.model.borrow().clone(),
        span(took),
    ];
    let [requests, sent, received] = state.tokens.get();
    if requests > 0 {
        facts.push(format!("↻{}", ui::number(requests)));
    }
    if sent > 0 || received > 0 {
        facts.push(format!("↑{} ↓{}", ui::number(sent), ui::number(received)));
    }
    facts.retain(|fact| !fact.is_empty());
    format!("{icon} {outcome} {}", facts.join(" "))
}

/// A response starts, and its clock runs.
fn begin(app: &App) -> Result<()> {
    BEGIN.call(app, (), |app, ()| {
        let state = app.state::<State>();
        state.shown.set(true);
        state.started.set(Some(Instant::now()));
        state.tokens.set([0; 3]);
        state.streamed.set(false);
        Ok(())
    })
}

/// The response is over: its line is written on a line of its own.
fn end(app: &App, outcome: &str) -> Result<()> {
    let state = app.state::<State>();
    state.shown.set(false);
    state.streamed.set(false);
    if ui::midline(app) {
        ui::write(app, "")?;
    }
    ui::write(app, &line(app, outcome))
}

/// The model does something new: the model is the one in use then.
fn told(app: &App) -> Result<()> {
    let settings = config::load(app)?;
    let model = settings.get("model").and_then(Value::as_str).unwrap_or_default();
    let name = model.rsplit('/').next().unwrap_or_default().to_string();
    *app.state::<State>().model.borrow_mut() = name;
    Ok(())
}

/// A piece of a reply arrived: it is written as it is, without what leads a reply in white space.
fn stream(app: &App, text: &str) -> Result<()> {
    let state = app.state::<State>();
    let piece = if state.streamed.get() { text } else { text.trim_start() };
    if piece.is_empty() {
        return Ok(());
    }
    state.streamed.set(true);
    ui::write_with(
        app,
        ui::Write {
            text: piece.to_string(),
            ..ui::Write::default()
        },
    )
}

/// A reply is over: the line of what was written of it ends, or it is written whole.
fn say(app: &App, text: &str) -> Result<()> {
    if app.state::<State>().streamed.replace(false) {
        return ui::write(app, "");
    }
    let text = text.trim();
    if text.is_empty() { Ok(()) } else { ui::write(app, text) }
}

fn count(app: &App, usage: &Settings) -> Result<()> {
    let state = app.state::<State>();
    let number = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or_default();
    let [requests, sent, received] = state.tokens.get();
    state.tokens.set([
        requests + 1,
        sent + number("prompt_tokens"),
        received + number("completion_tokens"),
    ]);
    Ok(())
}

fn cut(text: &str) -> String {
    text.chars().take(WIDE).collect()
}

/// A tool call begins: its row.
fn started(app: &App, text: &str) -> Result<()> {
    if ui::midline(app) {
        ui::write(app, "")?;
    }
    ui::write(app, &format!("⬢ {}", cut(text)))
}

/// A tool call failed: the first line of what it said.
fn failed(app: &App, output: &str) -> Result<()> {
    let first = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    ui::write(app, &format!("▲ {}", cut(first)))
}
