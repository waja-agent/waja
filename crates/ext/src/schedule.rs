//! Messages that the user has sent at a set time, with the command `schedule`. They are kept with
//! the chat and go out while it is open. The model cannot make one: it would give itself work
//! that nobody watches.
//!
//! A chat of the keeper has its clock outside, see [`kept_from_outside`]: the keeper opens the chat in
//! time and says when a message may go out, and [`take`] gives the one that is due.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde::{Deserialize, Serialize};
use waja_core::commands::{self, Command, word};
use waja_core::config::Settings;
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, kernel, ui};
use waja_util::time::local_time;
use waja_util::{Error, Result};

use crate::{agent, chat, input, session};

pub const PLUGIN: Plugin = Plugin { id: "schedule", setup };

/// The field of the meta of a chat.
pub const KEY: &str = "schedules";
/// How late a message still goes out when its clock is outside: the computer was asleep or off.
pub const LATE: i64 = 12 * 60 * 60;
const PACE: Duration = Duration::from_secs(1);
const DAY: i64 = 24 * 60 * 60;
const LIMIT: usize = 20;
const LENGTH: usize = 8192;
const HOW: &str = "Expected: schedule every 30m <message> | at 09:00 <message> | daily 09:00 <message> | remove <number> | remove daily 09:00 <message>. The time between two is 1m to 30d.";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// `every 30m`, `at 09:00` or `daily 09:00`.
    pub when: String,
    pub text: String,
    /// Unix seconds.
    pub next: i64,
}

impl Entry {
    /// The next time after `now`; nothing for one that comes once.
    pub fn again(&self, now: i64) -> Option<i64> {
        next(&self.when, now).filter(|_| !self.when.starts_with("at "))
    }
}

/// What [`take`] finds.
pub enum Due {
    Nothing,
    /// This one is more than [`LATE`] behind its time, and was passed over.
    Late(Entry),
    /// This one goes out now.
    Now(Entry),
}

#[derive(Default)]
struct State {
    watching: Cell<bool>,
    /// Whether the clock is outside.
    outside: Cell<bool>,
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

/// The schedules that the meta of a chat holds.
pub fn of(meta: &Settings) -> Vec<Entry> {
    let kept = meta.get(KEY).cloned().unwrap_or_default();
    serde_json::from_value(kept).unwrap_or_default()
}

/// The meta of every chat that has schedules, with them. A worker has none, and what cannot be read is left
/// out.
pub fn everywhere(app: &App) -> Vec<(Settings, Vec<Entry>)> {
    let ids = chat::folders(app).into_iter();
    let metas = ids.filter_map(|id| chat::stored(app, &id).ok());
    metas
        .filter(|meta| !meta.contains_key("parent_chat"))
        .map(|meta| (of(&meta), meta))
        .filter(|(entries, _)| !entries.is_empty())
        .map(|(entries, meta)| (meta, entries))
        .collect()
}

/// Moves a message of a chat that nobody has open on to this time.
pub fn postpone(app: &App, id: &str, entry: &Entry, next: i64) -> Result<()> {
    let _lock = session::lock(app, id)?;
    let mut meta = chat::stored(app, id)?;
    let mut entries = of(&meta);
    for same in entries.iter_mut().filter(|other| *other == entry) {
        same.next = next;
    }
    meta.extend(field(&entries)?.map(|field| (KEY.to_string(), field)));
    chat::write_meta(app, &meta)
}

/// The field of the meta for these; nothing when there are none.
pub fn field(entries: &[Entry]) -> Result<Option<serde_json::Value>> {
    let some = (!entries.is_empty()).then(|| serde_json::to_value(entries));
    Ok(some.transpose()?)
}

fn items(app: &App) -> Vec<Entry> {
    of(&chat::meta(app))
}

fn keep(app: &App, items: &[Entry]) -> Result<()> {
    chat::update(app, KEY, field(items)?)
}

/// The clock of this chat is outside: nothing goes out by itself, and nothing is passed over as the chat
/// opens. It is said before that.
pub fn kept_from_outside(app: &App) {
    app.state::<State>().outside.set(true);
}

/// What the user is told of a message that did not go out in time.
pub fn missed(item: &Entry) -> String {
    format!("Scheduled message missed, {}: {}", clock(item.next), item.text)
}

/// The line above a message that goes out.
pub fn announce(app: &App, item: &Entry) -> Result<()> {
    ui::write(
        app,
        &ui::paint(app, &format!("Scheduled, {}", item.when), "muted", false),
    )
}

/// Adds a message, by the rules of the command.
pub fn add(entries: &mut Vec<Entry>, when: &str, text: &str, now: i64) -> Result<()> {
    let wrong = || Error::Runtime(HOW.into());
    let (kind, value) = word(when.trim());
    let when = format!("{kind} {}", value.trim());
    let next = next(&when, now).ok_or_else(wrong)?;
    let text = text.trim();
    if text.is_empty() || text.len() > LENGTH || text.starts_with('/') {
        return Err(wrong());
    }
    if entries.len() >= LIMIT {
        return Err(Error::Runtime(format!(
            "Up to {LIMIT} messages can be scheduled in a chat"
        )));
    }
    entries.push(Entry {
        when,
        text: text.to_string(),
        next,
    });
    Ok(())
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

/// A time as a clock on the wall here tells it, such as `2026-12-27 09:00`.
pub fn clock(at: i64) -> String {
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
        |(i, item): (usize, &Entry)| format!("{}. {}, next {}: {}", i + 1, item.when, clock(item.next), item.text);
    ui::write(app, &items.iter().enumerate().map(line).collect::<Vec<_>>().join("\n"))
}

fn command(app: &App, args: &str) -> Result<()> {
    let meta = chat::meta(app);
    chat::alone(&chat::open_id(app).unwrap_or_default(), &meta)?;
    let wrong = || Error::Runtime(HOW.into());
    let (kind, rest) = word(args.trim());
    let (value, text) = word(rest);
    let mut items = items(app);
    match kind {
        "" => return show(app),
        "remove" => {
            let at = match value.parse::<usize>() {
                Ok(number) if text.trim().is_empty() => number.checked_sub(1).filter(|at| *at < items.len()),
                Ok(_) => None,
                // as it was set: a number may be another one by now, as a message that comes once goes
                Err(_) => {
                    let (time, text) = word(text);
                    let when = format!("{value} {time}");
                    let same = |item: &Entry| item.when == when && item.text == text.trim();
                    items.iter().position(same)
                }
            };
            items.remove(at.ok_or_else(wrong)?);
            keep(app, &items)?;
            return show(app);
        }
        _ => {}
    }
    add(&mut items, &format!("{kind} {value}"), text, app.now())?;
    keep(app, &items)?;
    watch(app);
    show(app)?;
    let told = match app.state::<State>().outside.get() {
        true => "Scheduled messages go out also while the app is closed",
        false => "Scheduled messages go out only while this chat is open",
    };
    ui::write(app, told)
}

/// The chat is open again. What fell due meanwhile does not run all at once: one that comes again
/// waits for its next time, and the user is told of the others.
fn reopened(app: &App) -> Result<()> {
    if app.state::<State>().outside.get() {
        return Ok(());
    }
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
            missed.push(self::missed(item));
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
    if state.outside.get() || state.watching.replace(true) {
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
    let item = pass(app, at)?;
    announce(app, &item)?;
    input::refresh(app)?;
    let sent = kernel::answer(app, &item.text, false).await;
    answered(app, &item)?;
    sent.map(|_| ())
}

/// Moves the message at this place on to its next time, or takes one away that comes once. It is given
/// as it was.
fn pass(app: &App, at: usize) -> Result<Entry> {
    let mut kept = items(app);
    let item = kept[at].clone();
    match item.again(app.now()) {
        Some(next) => kept[at].next = next,
        None => _ = kept.remove(at),
    }
    keep(app, &kept)?;
    Ok(item)
}

/// The first message that is due, for a clock outside. By then it has been moved on to its next time.
pub fn take(app: &App) -> Result<Due> {
    let now = app.now();
    let Some(at) = items(app).iter().position(|item| item.next <= now) else {
        return Ok(Due::Nothing);
    };
    let item = pass(app, at)?;
    Ok(match now - item.next > LATE {
        true => Due::Late(item),
        false => Due::Now(item),
    })
}

/// The message has its answer. One that took longer than the time between two is not followed by the
/// next at once.
pub fn answered(app: &App, item: &Entry) -> Result<()> {
    let mut kept = items(app);
    let same = kept
        .iter_mut()
        .find(|other| other.when == item.when && other.text == item.text && other.next <= app.now());
    if let Some(same) = same
        && let Some(next) = item.again(app.now())
    {
        same.next = next;
        keep(app, &kept)?;
    }
    Ok(())
}
