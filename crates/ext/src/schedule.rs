//! Messages that the user has sent at a set time, with the command `schedule`. They are kept with
//! the chat and go out while it is open. The model cannot make one: it would give itself work
//! that nobody watches.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde::{Deserialize, Serialize};
use waja_core::commands::{self, Command, word};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, kernel, ui};
use waja_util::time::local_time;
use waja_util::{Error, Result};

use crate::{agent, chat, input};

pub const PLUGIN: Plugin = Plugin { id: "schedule", setup };

/// The field of the meta of a chat.
pub const KEY: &str = "schedules";
const PACE: Duration = Duration::from_secs(1);
const DAY: i64 = 24 * 60 * 60;
const LIMIT: usize = 20;
const LENGTH: usize = 8192;
const HOW: &str = "Expected: schedule every 30m <message> | at 09:00 <message> | daily 09:00 <message> | remove <number>. The time between two is 1m to 30d.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Item {
    /// `every 30m`, `at 09:00` or `daily 09:00`.
    when: String,
    text: String,
    /// Unix seconds.
    next: i64,
}

#[derive(Default)]
struct State {
    watching: Cell<bool>,
}

/// Clears the flag of the watch when it ends, also when it is aborted.
struct Watching(Rc<State>);

impl Drop for Watching {
    fn drop(&mut self) {
        self.0.watching.set(false);
    }
}

fn setup(setup: &mut Setup) -> Result<()> {
    commands::register(
        setup,
        Command {
            name: "schedule",
            description: "Send a message at a set time while this chat is open",
            run: |app, args| -> LocalBoxFuture<'_, Result<()>> { Box::pin(async move { command(app, &args) }) },
            aliases: &[],
            options: &[
                ("every", "Again and again: every 30m <message>"),
                ("at", "Once: at 09:00 <message>"),
                ("daily", "Every day: daily 09:00 <message>"),
                ("remove", "Take one back: remove <number>"),
            ],
        },
    );
    setup.after(&kernel::START, 50, |app, call| {
        if call.error.is_none() {
            reopened(app)?;
        }
        Ok(())
    });
    Ok(())
}

fn items(app: &App) -> Vec<Item> {
    let kept = chat::meta(app).get(KEY).cloned().unwrap_or_default();
    serde_json::from_value(kept).unwrap_or_default()
}

fn keep(app: &App, items: &[Item]) -> Result<()> {
    let value = (!items.is_empty()).then(|| serde_json::to_value(items)).transpose()?;
    chat::update(app, KEY, value)
}

/// The next time after `now`; nothing when `when` is not one of the three forms.
fn next(when: &str, now: i64) -> Option<i64> {
    let (kind, value) = when.split_once(' ')?;
    if kind == "every" {
        let unit = match value.chars().last()? {
            'm' => 60,
            'h' => 60 * 60,
            'd' => DAY,
            _ => return None,
        };
        let count: u32 = value[..value.len() - 1].parse().ok()?;
        let seconds = i64::from(count) * unit;
        return (60..=30 * DAY).contains(&seconds).then_some(now + seconds);
    }
    let (hour, minute) = value.split_once(':')?;
    let part = |text: &str, end: u32| text.parse::<u32>().ok().filter(|n| *n < end);
    let (hour, minute) = (part(hour, 24)?, part(minute, 60)?);
    if !matches!(kind, "at" | "daily") {
        return None;
    }
    let today = local_time(now);
    let since = i64::from(today.hour * 3600 + today.minute * 60 + today.second);
    let wait = (i64::from(hour * 3600 + minute * 60) - since).rem_euclid(DAY);
    let at = now + if wait == 0 { DAY } else { wait };
    // the clock on the wall may be put forward or back until then
    Some(at + i64::from(today.offset_seconds - local_time(at).offset_seconds))
}

fn clock(at: i64) -> String {
    let t = local_time(at);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute
    )
}

fn show(app: &App) -> Result<()> {
    let items = items(app);
    if items.is_empty() {
        return ui::write(app, "Nothing is scheduled");
    }
    let line =
        |(i, item): (usize, &Item)| format!("{}. {}, next {}: {}", i + 1, item.when, clock(item.next), item.text);
    ui::write(app, &items.iter().enumerate().map(line).collect::<Vec<_>>().join("\n"))
}

fn command(app: &App, args: &str) -> Result<()> {
    let wrong = || Error::Runtime(HOW.into());
    let (kind, rest) = word(args.trim());
    let (value, text) = word(rest);
    let mut items = items(app);
    match kind {
        "" => return show(app),
        "remove" => {
            let at = value.parse::<usize>().ok().filter(|n| (1..=items.len()).contains(n));
            items.remove(at.ok_or_else(wrong)? - 1);
            keep(app, &items)?;
            return show(app);
        }
        _ => {}
    }
    let when = format!("{kind} {value}");
    let next = next(&when, app.now()).ok_or_else(wrong)?;
    let text = text.trim();
    if text.is_empty() || text.len() > LENGTH || text.starts_with('/') {
        return Err(wrong());
    }
    if items.len() >= LIMIT {
        return Err(Error::Runtime(format!(
            "Up to {LIMIT} messages can be scheduled in a chat"
        )));
    }
    items.push(Item {
        when,
        text: text.to_string(),
        next,
    });
    keep(app, &items)?;
    watch(app);
    show(app)?;
    ui::write(app, "Scheduled messages go out only while this chat is open")
}

/// The chat is open again. What fell due meanwhile does not run all at once: one that comes again
/// waits for its next time, and the user is told of the others.
fn reopened(app: &App) -> Result<()> {
    let now = app.now();
    let mut kept = items(app);
    if kept.is_empty() {
        return Ok(());
    }
    let mut missed = Vec::new();
    kept.retain_mut(|item| {
        if item.next > now {
            return true;
        }
        if item.when.starts_with("at ") {
            missed.push(format!("Scheduled message missed, {}: {}", clock(item.next), item.text));
            return false;
        }
        next(&item.when, now).inspect(|at| item.next = *at).is_some()
    });
    keep(app, &kept)?;
    for line in missed {
        ui::write(app, &line)?;
    }
    watch(app);
    Ok(())
}

fn watch(app: &App) {
    let state = app.state::<State>();
    if state.watching.replace(true) {
        return;
    }
    let watching = Watching(state);
    let owned = app.rc();
    chat::start(
        app,
        Box::pin(async move {
            let _watching = watching;
            while !items(&owned).is_empty() && !kernel::quitting(&owned) {
                tokio::time::sleep(PACE).await;
                match send(&owned).await {
                    Err(Error::Exit(_)) => return,
                    // the next one has its own chance
                    Err(error) => _ = ui::fail(&owned, &error),
                    Ok(()) => {}
                }
            }
        }),
    );
}

/// Sends the first message that is due, once nothing else runs.
async fn send(app: &App) -> Result<()> {
    let due = |app: &App| items(app).iter().position(|item| item.next <= app.now());
    if due(app).is_none() {
        return Ok(());
    }
    agent::ready(app).await?;
    // meanwhile it may have been taken back
    let Some(at) = due(app).filter(|_| !kernel::quitting(app)) else {
        return Ok(());
    };
    let mut kept = items(app);
    let item = kept[at].clone();
    let again = |now| next(&item.when, now).filter(|_| !item.when.starts_with("at "));
    match again(app.now()) {
        Some(next) => kept[at].next = next,
        None => _ = kept.remove(at),
    }
    keep(app, &kept)?;
    ui::write(
        app,
        &ui::paint(app, &format!("Scheduled, {}", item.when), "muted", false),
    )?;
    input::refresh(app)?;
    let sent = kernel::answer(app, &item.text, false).await;
    // an answer that took longer than the time between two is not followed by the next at once
    let mut kept = items(app);
    let same = kept
        .iter_mut()
        .find(|other| other.when == item.when && other.text == item.text && other.next <= app.now());
    if let Some(same) = same
        && let Some(next) = again(app.now())
    {
        same.next = next;
        keep(app, &kept)?;
    }
    sent.map(|_| ())
}
