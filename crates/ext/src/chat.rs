//! Chats: a terminal session records its scrollback, so it can be drawn again and resumed.
//!
//! A chat lives in `<home>/chats/<id>/` as `meta.json`, `scrollback.jsonl` (what was written and
//! what the user sent, in order) and `inputs.json` (the last inputs). It is written to disk with
//! its first message, or at once when it has a local config layer. Switching to another chat is a
//! restart. The state of the open chat is state of the `App`.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use tokio::task::AbortHandle;
use waja_core::commands::{self, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Point, Setup};
use waja_core::{App, Sink, kernel, paths, ui};
use waja_util::fs::{append_line, create_private_dir, write_atomic};
use waja_util::id::random_id;
use waja_util::time::local_time;
use waja_util::{Error, Result};

use crate::commands as builtins;
use crate::{agent, agents, input};

/// Inputs kept in `inputs.json`.
pub const INPUTS: usize = 10;
/// In the meta of the chat that an agent has in a room: `{"id": <room>, "read": <the last line of the
/// board that it knows>, "since": <the last line of the conversation before its own, if there was one>}`.
pub const ROOM: &str = "room";
/// In the meta of a thread: `{"room" or "chat": <id>, "seq", "title", "state", "says"}`, where it began,
/// and how it stands.
pub const THREAD: &str = "thread";
/// Units of an age, largest first, in seconds.
const UNITS: [(&str, u64); 7] = [
    ("y", 31_536_000),
    ("mo", 2_592_000),
    ("w", 604_800),
    ("d", 86_400),
    ("h", 3_600),
    ("m", 60),
    ("s", 1),
];

/// Release resources before exit or process replacement.
pub const END: Point<(), ()> = Point::new("extensions.chat.end");
/// Read a saved chat. With `check` nothing changes.
pub const LOAD: Point<Load, ()> = Point::new("extensions.chat.load");
/// The ids of the chats nothing was written to for this many days.
pub const OLD: Point<u64, Vec<String>> = Point::new("extensions.chat.old");
/// Leaves this session for another chat, or a new one: a restart.
pub const CHANGE: Point<Change, ()> = Point::new("extensions.chat.change");

pub const PLUGIN: Plugin = Plugin { id: "chat", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    let commands: [(&'static str, &'static str, commands::Handler, &'static [&'static str]); 3] = [
        (
            "redraw",
            "Clear the screen and draw the chat again",
            redraw_command,
            &[],
        ),
        (
            "clear",
            "Clear the screen and start a new chat",
            clear_command,
            &["new"],
        ),
        (
            "resume",
            "Continue a saved chat: resume, or resume <id> [command to run in it]",
            resume_command,
            &[],
        ),
    ];
    for (name, description, run, aliases) in commands {
        commands::register(
            setup,
            Command {
                name,
                description,
                run,
                aliases,
                options: &[],
            },
        );
    }
    setup.before(&kernel::START, 0, |app, _| begin(app));
    setup.before(&kernel::RUN, 2, |app, call| {
        // after trust: a chat opened at launch
        let id = app.state::<State>().open.take();
        match id {
            Some(id) if call.result.is_none() => new(app, &id),
            _ => Ok(()),
        }
    });
    setup.after_async(&kernel::START, 1000, |app, _| Box::pin(run_first(app))); // after the session is served
    setup.before(&input::TRACE, 0, |app, call| record(app, "in", &call.args));
    setup.after(&input::PROMPT, 0, |app, call| {
        entered(app, call.result.clone().flatten())
    });
    setup.after(&kernel::MESSAGE, -1, |app, _| {
        // after validation, ahead of the agent
        if open_id(app).is_some() && !saved(app) {
            save(app)?;
        }
        Ok(())
    });
    setup.before(&builtins::RESTART, 0, |app, call| {
        // a reload goes on with the chat when it is on disk; a command it was given runs in it
        if saved(app) && call.args.resume {
            let id = open_id(app).unwrap_or_default();
            call.args.argv.splice(0..0, ["resume".to_string(), id]);
            if isolated(app) {
                call.args.argv.insert(0, "--isolated".into());
            }
        }
        Ok(())
    });
    setup.after(&builtins::SHUTDOWN, 0, |app, call| {
        let said = if call.args { Ok(()) } else { farewell(app) };
        let ended = end(app);
        said.and(ended)
    });
    setup.after(&builtins::CLEANUP, 0, |app, call| {
        // a cleanup deletes the old chats, each with all its folder holds. A folder that cannot be
        // removed, or read, may stay like that: the others are deleted all the same, and it is named
        let mut deleted = 0;
        let mut failed = Vec::new();
        for id in old(app, call.args)? {
            match discard(app, &id) {
                Ok(None) => deleted += 1,
                Ok(Some(left)) => failed.push(left),
                Err(error) => failed.push(format!("{} could not be removed: {error}", folder(app, &id)?.display())),
            }
        }
        for id in folders(app) {
            let folder = folder(app, &id)?;
            match touched(&folder) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    failed.push(format!("{} could not be read: {error}", folder.display()));
                }
                _ => {} // what is gone by now was deleted by somebody else
            }
        }
        ui::write(app, &format!("Chats deleted: {deleted}"))?;
        if failed.is_empty() {
            return Ok(());
        }
        Err(Error::Runtime(failed.join("; ")))
    });
    Ok(())
}

/// What `change` is asked to do: the chat to go on with (empty: a new one), and a command to run
/// in it.
#[derive(Clone)]
pub struct Change {
    pub id: String,
    pub command: String,
}

/// What `load` is asked to do.
#[derive(Clone)]
pub struct Load {
    pub id: String,
    pub check: bool,
}

/// A piece of scrollback. `kind` is `out`, `err` (what was written) or `in` (what was typed).
#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    pub kind: String,
    pub text: String,
}

impl Event {
    fn value(&self) -> Value {
        serde_json::json!({"kind": self.kind, "text": self.text})
    }
}

/// A saved chat as `chats` lists it.
#[derive(Clone, PartialEq, Debug)]
pub struct Listed {
    pub id: String,
    /// Unix seconds of the last change of `scrollback.jsonl`.
    pub updated: i64,
    /// The last input that was not a command, or empty.
    pub last: String,
}

#[derive(Default)]
struct State {
    /// The open chat: `id`, `created`, `cwd` and what other modules keep there.
    meta: RefCell<Settings>,
    events: RefCell<Vec<Event>>,
    saved: Cell<bool>,
    /// Work that belongs to this chat, beyond any one turn.
    tasks: RefCell<Vec<AbortHandle>>,
    /// An explicit `--isolated`.
    isolated: Cell<bool>,
    /// Whether the session runs.
    running: Cell<bool>,
    /// The launch values, saved into the chat's own layer.
    overrides: RefCell<Settings>,
    /// A command the resumed session runs when it is up.
    first: RefCell<String>,
    /// The chat to open when the program runs, chosen at launch.
    open: RefCell<Option<String>>,
    /// The new chat that the launch made for `--isolated`.
    launched: RefCell<Option<String>>,
    /// Whether the output is recorded.
    recorded: Cell<bool>,
    /// While above zero the recorders pass text on and record nothing.
    unrecorded: Cell<u32>,
}

/// A fresh chat id.
pub fn identifier() -> String {
    random_id(10)
}

/// Whether `id` can name a chat folder: not empty, alphanumeric only. Check before building a
/// path from an id.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(char::is_alphanumeric)
}

/// The id of the open chat.
pub fn open_id(app: &App) -> Option<String> {
    let meta = app.state::<State>();
    let meta = meta.meta.borrow();
    meta.get("id").and_then(Value::as_str).map(str::to_string)
}

/// `<home>/chats/<id>`; an empty `id` is the open chat's folder. No other path comes from it: an
/// invalid id is `Lookup`, and an empty one with no chat open is `Runtime("No chat is open")`.
pub fn folder(app: &App, id: &str) -> Result<PathBuf> {
    let id = if id.is_empty() {
        open_id(app).ok_or_else(|| Error::Runtime("No chat is open".into()))?
    } else {
        id.to_string()
    };
    if !is_id(&id) {
        return Err(Error::Lookup(format!("No chat with the id '{id}'")));
    }
    Ok(app.home().join("chats").join(id))
}

pub fn meta(app: &App) -> Settings {
    app.state::<State>().meta.borrow().clone()
}

/// Whether the open chat is on disk.
pub fn saved(app: &App) -> bool {
    app.state::<State>().saved.get()
}

pub fn events(app: &App) -> Vec<Event> {
    app.state::<State>().events.borrow().clone()
}

/// One JSON text on one line, without a line feed. Characters beyond ASCII are not escaped.
fn json_text(value: &Value) -> String {
    value.to_string()
}

/// A JSON record as one line of a `.jsonl` file, ending with a line feed.
pub fn line(value: &Value) -> String {
    let mut text = json_text(value);
    text.push('\n');
    text
}

/// What a `.jsonl` file holds, one piece of text per record: split at line feeds only, whatever
/// the text holds, empty pieces left out. Parsing them is the caller's.
pub fn lines(file: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(file)?;
    Ok(text
        .split('\n')
        .filter(|piece| !piece.is_empty())
        .map(str::to_string)
        .collect())
}

/// The meta of a new chat: `id`, `created` (local time) and `cwd`.
pub fn fresh(app: &App, id: &str) -> Settings {
    let when = local_time(app.now());
    let mut meta = Settings::new();
    meta.insert("id".into(), id.into());
    meta.insert(
        "created".into(),
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            when.year, when.month, when.day, when.hour, when.minute, when.second
        )
        .into(),
    );
    meta.insert("cwd".into(), app.cwd().to_string_lossy().into_owned().into());
    meta
}

/// Opens an empty chat. An empty `id` is a fresh one. The chat is written at once when the
/// program has a local config layer.
pub fn new(app: &App, id: &str) -> Result<()> {
    let id = if id.is_empty() { identifier() } else { id.to_string() };
    if !is_id(&id) {
        return Err(Error::Runtime(format!("Invalid chat {id}")));
    }
    let info = fresh(app, &id);
    let state = app.state::<State>();
    enter(app, info);
    if config::local(app).is_some() {
        let overrides = state.overrides.borrow().clone();
        config::save(app, overrides, true)?;
        save(app)?;
    }
    Ok(())
}

/// Makes `info` the meta of the open chat. The fields that only the chat before it has stay, but for
/// whose that one was: it says nothing of this chat.
fn enter(app: &App, info: Settings) {
    let state = app.state::<State>();
    let mut meta = state.meta.borrow_mut();
    for whose in [agents::AGENT, agents::WITHIN, agents::TOLD_OF, ROOM, THREAD] {
        meta.shift_remove(whose);
    }
    meta.extend(info);
}

/// Adds a piece of scrollback to the chat, and to its file once the chat is saved.
pub fn record(app: &App, kind: &str, text: &str) -> Result<()> {
    let event = Event {
        kind: kind.into(),
        text: text.into(),
    };
    let record = json_text(&event.value());
    app.state::<State>().events.borrow_mut().push(event);
    if saved(app) {
        append_line(&folder(app, "")?.join("scrollback.jsonl"), &record)?;
    }
    Ok(())
}

/// Writes the chat to disk.
pub fn save(app: &App) -> Result<()> {
    let state = app.state::<State>();
    let info = meta(app);
    let history = input::history(app);
    let inputs = &history[history.len().saturating_sub(INPUTS)..];
    let first = !state.saved.get();
    let all = events(app);
    write(app, &info, inputs, first.then_some(all.as_slice()))?;
    state.saved.set(true);
    Ok(())
}

/// The folder of the chat that `info`, its meta, names.
fn place(app: &App, info: &Settings) -> Result<PathBuf> {
    let id = info.get("id").and_then(Value::as_str).unwrap_or_default();
    if id.is_empty() {
        return Err(Error::Runtime("No chat is open".into()));
    }
    if !is_id(id) {
        return Err(Error::Runtime(format!("Invalid chat {id}")));
    }
    folder(app, id)
}

/// Writes the files of a chat: the inputs, the scrollback when given, then the meta.
pub fn write(app: &App, info: &Settings, inputs: &[String], scrollback: Option<&[Event]>) -> Result<()> {
    let path = place(app, info)?;
    write_atomic(
        &path.join("inputs.json"),
        serde_json::to_string_pretty(inputs)?.as_bytes(),
    )?;
    if let Some(events) = scrollback {
        let text: String = events.iter().map(|event| line(&event.value())).collect();
        write_atomic(&path.join("scrollback.jsonl"), text.as_bytes())?;
    }
    write_meta(app, info)
}

/// Writes the meta of a chat alone, so the chat keeps its place among the others: their order is
/// that of the changes of `scrollback.jsonl`.
pub fn write_meta(app: &App, info: &Settings) -> Result<()> {
    let file = place(app, info)?.join("meta.json");
    write_atomic(&file, serde_json::to_string_pretty(info)?.as_bytes())
}

/// The room that a chat belongs to, as the one of a member or as a thread. Whoever runs the room begins
/// each of its turns.
pub fn in_room(meta: &Settings) -> Option<String> {
    let within = |key: &str, id: &str| meta.get(key)?.get(id)?.as_str().map(str::to_string);
    within(ROOM, "id").or_else(|| within(THREAD, "room"))
}

/// Refuses a chat that is no chat of its own: one of a room, or a thread.
pub fn alone(id: &str, meta: &Settings) -> Result<()> {
    let of = match (in_room(meta), meta.contains_key(THREAD)) {
        (Some(_), _) => "belongs to a room",
        (None, true) => "is a thread",
        (None, false) => return Ok(()),
    };
    Err(Error::Runtime(format!("The chat {id} {of}")))
}

/// The meta of a saved chat. A folder whose `meta.json` names another chat is none.
pub fn stored(app: &App, id: &str) -> Result<Settings> {
    let file = folder(app, id)?.join("meta.json");
    if !file.is_file() {
        return Err(Error::Lookup(format!("No chat with the id '{id}'")));
    }
    match serde_json::from_str(&fs::read_to_string(file)?) {
        Ok(Value::Object(meta)) if meta.get("id").and_then(Value::as_str) == Some(id) => Ok(meta),
        _ => Err(Error::Runtime(format!("Invalid chat {id}"))),
    }
}

/// Takes a chat away: its folder moves to a fresh id, and is removed there with all it holds and
/// nothing that a link in it leads to. An error is one of the move, which changed nothing. With the
/// move the chat is gone, at once for whoever reads it meanwhile. What cannot be removed then keeps
/// nothing else, and the answer names the folder and says why. Such a folder, or that of a process
/// that ended here, has no `meta.json`, or one that names another chat: it is not listed and cannot
/// be opened, and `cleanup` takes it up again once it is old enough.
pub fn discard(app: &App, id: &str) -> Result<Option<String>> {
    let (folder, away) = (folder(app, id)?, folder(app, &identifier())?);
    fs::rename(folder, &away)?;
    if !away.is_symlink() {
        let _ = fs::remove_file(away.join("meta.json")); // if it cannot go, `remove` tells why
    }
    let left = remove(&away).err();
    Ok(left.map(|error| format!("{} could not be removed: {error}", away.display())))
}

/// Removes a file, a link, or a folder with as much of what it holds as can be removed.
fn remove(path: &Path) -> std::io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return fs::remove_file(path);
    }
    // it stops at the first entry that cannot go, but reaches what no path is short enough for
    if fs::remove_dir_all(path).is_ok() {
        return Ok(());
    }
    let mut failed = None;
    for entry in fs::read_dir(path)? {
        if let Err(error) = entry.and_then(|entry| remove(&entry.path())) {
            failed.get_or_insert(error);
        }
    }
    match failed {
        Some(error) => Err(error),
        None => fs::remove_dir(path),
    }
}

/// Sets a chat field, or removes it with `None`. Only a chat already on disk is saved.
pub fn update(app: &App, key: &str, value: Option<Value>) -> Result<()> {
    if key == "id" {
        return Err(Error::Runtime("The id of a chat cannot be changed".into()));
    }
    {
        let state = app.state::<State>();
        let mut meta = state.meta.borrow_mut();
        match value {
            Some(value) => meta.insert(key.to_string(), value),
            None => meta.shift_remove(key),
        };
    }
    if saved(app) { save(app) } else { Ok(()) }
}

/// As [`update`] for several fields, which reach the disk in one write.
pub(crate) fn update_all(app: &App, fields: Settings) -> Result<()> {
    app.state::<State>().meta.borrow_mut().extend(fields);
    if saved(app) { save(app) } else { Ok(()) }
}

fn history(path: &Path) -> Result<Vec<String>> {
    let id = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let value: Value = serde_json::from_str(&fs::read_to_string(path.join("inputs.json"))?)?;
    let inputs = value.as_array().and_then(|list| {
        list.iter()
            .map(|text| text.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
    });
    inputs.ok_or_else(|| Error::Runtime(format!("Invalid history for chat {id}")))
}

/// The scrollback of a chat, and whether its file ends in a line feed. A last line that does not
/// parse and has no line feed was torn as the process ended while it wrote: it is left out.
fn scrollback(path: &Path, id: &str) -> Result<(Vec<Event>, bool)> {
    let file = path.join("scrollback.jsonl");
    let text = fs::read_to_string(&file)?;
    let whole = text.is_empty() || text.ends_with('\n');
    let pieces: Vec<&str> = text.split('\n').filter(|piece| !piece.is_empty()).collect();
    let mut rows = Vec::with_capacity(pieces.len());
    for (at, piece) in pieces.iter().enumerate() {
        match serde_json::from_str::<Value>(piece) {
            Ok(row) => rows.push(row),
            Err(_) if !whole && at + 1 == pieces.len() => {}
            Err(error) => {
                let file = file.display();
                return Err(Error::Runtime(format!(
                    "Invalid scrollback for chat {id}: {file}: {error}"
                )));
            }
        }
    }
    let event = |row: &Value| {
        let kind = row
            .get("kind")?
            .as_str()
            .filter(|kind| ["in", "out", "err"].contains(kind))?;
        Some(Event {
            kind: kind.into(),
            text: row.get("text")?.as_str()?.into(),
        })
    };
    let events = rows
        .iter()
        .map(event)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Error::Runtime(format!("Invalid scrollback for chat {id}")))?;
    Ok((events, whole))
}

/// Reads a saved chat. With `check` it only validates it and changes nothing.
pub fn load(app: &App, id: &str, check: bool) -> Result<()> {
    LOAD.call(
        app,
        Load {
            id: id.to_string(),
            check,
        },
        |app, load| read(app, &load),
    )
}

fn read(app: &App, load: &Load) -> Result<()> {
    let id = load.id.as_str();
    if !is_id(id) || !folder(app, id)?.join("meta.json").is_file() {
        return Err(Error::Lookup(format!("No chat with the id '{id}'")));
    }
    let path = folder(app, id)?;
    let info: Value = serde_json::from_str(&fs::read_to_string(path.join("meta.json"))?)?;
    let Value::Object(info) = info else {
        return Err(Error::Runtime(format!("Invalid chat {id}")));
    };
    if info.get("id").and_then(Value::as_str) != Some(id) {
        return Err(Error::Runtime(format!("Invalid chat {id}")));
    }
    let (rows, whole) = scrollback(&path, id)?;
    let inputs = history(&path)?;
    if load.check {
        if let Some(root) = layer(app, id) {
            config::read(&root.join("config.json"))?;
            config::variables(&root)?;
        }
        return Ok(());
    }
    if !whole {
        // what is appended next starts a line of its own
        let text: String = rows.iter().map(|event| line(&event.value())).collect();
        write_atomic(&path.join("scrollback.jsonl"), text.as_bytes())?;
    }
    let state = app.state::<State>();
    enter(app, info);
    *state.events.borrow_mut() = rows;
    input::set_history(app, inputs);
    state.saved.set(true);
    Ok(())
}

/// Whole seconds of a time, rounded down.
fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            -i64::try_from(before.as_secs()).unwrap_or(i64::MAX) - i64::from(before.subsec_nanos() > 0)
        }
    }
}

/// The names of the folders in `chats` that are valid chat ids, sorted.
pub fn folders(app: &App) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(app.home().join("chats"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_id(name))
        .collect();
    names.sort();
    names
}

/// What the user said last in a chat, but for commands; nothing when it cannot be read.
pub fn last(app: &App, id: &str) -> String {
    let inputs = folder(app, id).and_then(|path| history(&path)).unwrap_or_default();
    last_of(&inputs)
}

fn last_of(inputs: &[String]) -> String {
    let said = inputs.iter().rev().find(|text| !text.starts_with('/'));
    said.cloned().unwrap_or_default()
}

/// Saved chats, latest first: by the full modification time of `scrollback.jsonl`, then by id.
/// A chat whose files cannot be read or are not valid is left out.
pub fn chats(app: &App) -> Vec<Listed> {
    let mut found = Vec::new();
    for id in folders(app) {
        let Ok(path) = folder(app, &id) else { continue };
        if stored(app, &id).is_err() {
            continue;
        }
        let Ok(inputs) = history(&path) else { continue };
        let Ok(time) = fs::metadata(path.join("scrollback.jsonl")).and_then(|file| file.modified()) else {
            continue;
        };
        let last = last_of(&inputs);
        found.push((
            time,
            Listed {
                id,
                updated: seconds(time),
                last,
            },
        ));
    }
    found.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.id.cmp(&y.id)));
    found.into_iter().map(|(_, listed)| listed).collect()
}

/// The ids, sorted, of the chats other than the open one that nothing was written to for `days`
/// days: the newest change of the folder and of its entries is that old. A folder that cannot be
/// read is left out.
pub fn old(app: &App, days: u64) -> Result<Vec<String>> {
    OLD.call(app, days, |app, days| {
        let span = i64::try_from(days).unwrap_or(i64::MAX).saturating_mul(86_400);
        let before = app.now().saturating_sub(span);
        let open = open_id(app);
        let mut found = Vec::new();
        for id in folders(app).into_iter().filter(|id| Some(id) != open.as_ref()) {
            if touched(&folder(app, &id)?).is_ok_and(|newest| seconds(newest) < before) {
                found.push(id);
            }
        }
        Ok(found)
    })
}

/// The newest change of a folder and of its entries.
fn touched(folder: &Path) -> std::io::Result<SystemTime> {
    let mut newest = fs::metadata(folder)?.modified()?;
    for entry in fs::read_dir(folder)? {
        newest = newest.max(entry?.metadata()?.modified()?);
    }
    Ok(newest)
}

/// A time span in its two largest units, such as `9d 5h`.
pub fn age(seconds: u64) -> String {
    for (&(unit, size), &(below, part)) in UNITS.iter().zip(&UNITS[1..]) {
        if seconds >= size {
            return format!("{}{unit} {}{below}", seconds / size, seconds % size / part);
        }
    }
    format!("{seconds}s")
}

/// Writes the table of saved chats, one per line, cut where it is laid out for a window.
pub fn list_chats(app: &App) -> Result<()> {
    let found = chats(app);
    if found.is_empty() {
        return ui::write(app, "No saved chats");
    }
    ui::write(
        app,
        &ui::paint(
            app,
            &format!("{:10}  {:>7}  last message", "id", "updated"),
            "muted",
            false,
        ),
    )?;
    for chat in found {
        let ago = u64::try_from(app.now() - chat.updated).unwrap_or(0);
        let message = chat.last.split_whitespace().collect::<Vec<_>>().join(" ");
        ui::write(app, &format!("{}  {:>7}  {message}{}", chat.id, age(ago), ui::CUT))?;
    }
    Ok(())
}

/// Runs `work` for this chat, independent of the command or turn that started it. Must run in a
/// `LocalSet`.
pub fn start(app: &App, work: LocalBoxFuture<'static, ()>) {
    let task = tokio::task::spawn_local(work).abort_handle();
    let state = app.state::<State>();
    let mut tasks = state.tasks.borrow_mut();
    tasks.retain(|task| !task.is_finished());
    tasks.push(task);
}

/// Releases resources before exit or process replacement: aborts the work of the chat that still
/// runs, except the task that calls this, and forgets it all.
pub fn end(app: &App) -> Result<()> {
    END.call(app, (), |app, ()| {
        let tasks = std::mem::take(&mut *app.state::<State>().tasks.borrow_mut());
        let me = tokio::task::try_id();
        for task in tasks.iter().filter(|task| !task.is_finished() && Some(task.id()) != me) {
            task.abort();
        }
        Ok(())
    })
}

/// Stands in for stdout or stderr: passes text on and records it line by line. It holds the
/// `App` weakly; without it, it only passes text on.
pub struct Recorder {
    app: Weak<App>,
    inner: Rc<dyn Sink>,
    kind: &'static str,
    pending: RefCell<String>,
    /// Whether the last `record` failed and was shown.
    failing: Cell<bool>,
}

impl Recorder {
    pub fn new(app: &App, inner: Rc<dyn Sink>, kind: &'static str) -> Recorder {
        Recorder {
            app: Rc::downgrade(&app.rc()),
            inner,
            kind,
            pending: RefCell::new(String::new()),
            failing: Cell::new(false),
        }
    }
}

impl Sink for Recorder {
    fn write(&self, text: &str) {
        self.inner.write(text); // first: a command echoed on the way is recorded ahead of what it wrote
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if app.state::<State>().unrecorded.get() > 0 {
            return;
        }
        let whole = {
            let mut pending = self.pending.borrow_mut();
            pending.push_str(text);
            pending.rfind('\n').map(|end| pending.drain(..=end).collect::<String>())
        };
        if let Some(whole) = whole {
            // Shown on the inner sink, never recorded; once while it keeps failing.
            match record(&app, self.kind, &whole) {
                Ok(()) => self.failing.set(false),
                Err(error) if !self.failing.replace(true) => self.inner.write(&format!("Error: {error}\n")),
                Err(_) => {}
            }
        }
    }

    fn is_tty(&self) -> bool {
        self.inner.is_tty()
    }
}

/// Runs `body` while the recorders pass text on and record nothing, also when it fails: while a
/// chat is replayed.
fn unrecorded<T>(app: &App, body: impl FnOnce() -> Result<T>) -> Result<T> {
    struct Resume(Rc<State>);
    impl Drop for Resume {
        fn drop(&mut self) {
            self.0.unrecorded.set(self.0.unrecorded.get() - 1);
        }
    }
    let state = app.state::<State>();
    state.unrecorded.set(state.unrecorded.get() + 1);
    let _resume = Resume(state);
    body()
}

/// Selects the config layer of the launch, before the plugins are found. Only an opened chat
/// writes it.
pub fn launch(app: &App, argv: &[String], isolate: bool, values: Settings) -> Result<()> {
    let state = app.state::<State>();
    state.isolated.set(isolate);
    let line = argv.join(" ");
    let (command, args) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    if command.trim_start_matches(['/', '-']) == "resume" {
        let id = args.trim().split(' ').next().unwrap_or_default();
        if is_id(id) {
            config::set_local(app, layer(app, id));
        }
    } else if isolate {
        let id = identifier();
        config::set_local(app, layer(app, &id));
        *state.launched.borrow_mut() = Some(id.clone());
        *state.open.borrow_mut() = Some(id);
    }
    let local = config::local(app).is_some();
    if local {
        *state.overrides.borrow_mut() = values.clone();
    }
    if !values.is_empty() || local {
        config::save(app, values, false)?;
    }
    Ok(())
}

/// The chat's own writable config layer: its folder, with an explicit `--isolated` or a saved
/// `config.json`.
pub fn layer(app: &App, id: &str) -> Option<PathBuf> {
    let root = folder(app, id).ok()?;
    (isolated(app) || root.join("config.json").is_file()).then_some(root)
}

/// Whether the program was launched with `--isolated`.
pub fn isolated(app: &App) -> bool {
    app.state::<State>().isolated.get()
}

/// Takes away the chat that the launch made, while nothing was said in it: for a launch that is
/// refused. A chat that was there before stays.
pub fn discard_launched(app: &App) -> Result<()> {
    let launched = app.state::<State>().launched.borrow().clone();
    if let Some(id) = launched
        && open_id(app).as_ref() == Some(&id)
        && agent::messages(app).borrow().is_empty()
    {
        discard(app, &id)?;
    }
    Ok(())
}

/// Whether the session runs.
pub fn running(app: &App) -> bool {
    app.state::<State>().running.get()
}

/// A new chat with only the settings and secrets of the layer `source`: its `config.json` and its
/// `.env`. Returns its id. On failure nothing of it is left.
pub fn clone(app: &App, source: &Path) -> Result<String> {
    create(app, Some(source), Settings::new())
}

/// A new, empty chat on disk with the fields `more` in its meta. As one that follows the open chat
/// it gets the layer of that one, if it has its own, as [`clone`] copies it. Returns its id. On
/// failure nothing of it is left.
pub fn make(app: &App, more: Settings) -> Result<String> {
    create(app, config::local(app).as_deref(), more)
}

fn create(app: &App, source: Option<&Path>, more: Settings) -> Result<String> {
    let id = identifier();
    let root = folder(app, &id)?;
    create_private_dir(&root)?;
    let made = (|| -> Result<()> {
        if let Some(source) = source {
            let settings = fs::read_to_string(source.join("config.json"))?;
            write_atomic(&root.join("config.json"), settings.as_bytes())?;
            let secrets = source.join(".env");
            if secrets.is_file() {
                write_atomic(&root.join(".env"), fs::read_to_string(secrets)?.as_bytes())?;
            }
        }
        let mut info = fresh(app, &id);
        info.extend(more);
        write(app, &info, &[], Some(&[]))
    })();
    if let Err(error) = made {
        let _ = fs::remove_dir_all(&root); // the error that matters is the one returned
        return Err(error);
    }
    Ok(id)
}

/// Leaves this session for the chat `id` and runs `command` in it, or, with no id, for a new chat
/// with this chat's own layer. The destination is checked first: a switch that is refused leaves
/// the running chat as it is.
pub fn change(app: &App, id: &str, command: &str) -> Result<()> {
    let args = Change {
        id: id.to_string(),
        command: command.to_string(),
    };
    CHANGE.call(app, args, |app, change| {
        let mut id = change.id;
        if id.is_empty() {
            if let Some(local) = config::local(app) {
                id = clone(app, &local)?;
            }
            ui::clear(app)?;
        } else {
            load(app, &id, true)?;
        }
        let mut argv = Vec::new();
        if isolated(app) {
            argv.push("--isolated".to_string());
        }
        if !id.is_empty() {
            argv.extend(["resume".to_string(), id]);
            if !change.command.is_empty() {
                argv.push(change.command);
            }
        }
        builtins::restart(app, argv, false)
    })
}

/// Writes the chat again, event by event, without recording it again.
pub fn redraw(app: &App) -> Result<()> {
    let events = events(app);
    unrecorded(app, || {
        events
            .iter()
            .try_for_each(|event| input::replay(app, &event.kind, &event.text))
    })
}

/// A session with a saved chat ends: it says how to resume it.
pub fn farewell(app: &App) -> Result<()> {
    let recorded = app.state::<State>().recorded.get();
    let (true, true, Some(id)) = (recorded, saved(app), open_id(app)) else {
        return Ok(());
    };
    let text = format!(
        "To resume the conversation run:\n\x1b[1m{} resume {id}\x1b[0m\n",
        paths::command(app)
    );
    app.terminal().write(&text); // past the recorder: no part of the chat
    Ok(())
}

/// The session begins: on a terminal it records the chat it was given, or opens its first one.
fn begin(app: &App) -> Result<()> {
    let state = app.state::<State>();
    state.running.set(true);
    if !input::on_terminal(app) {
        return Ok(());
    }
    if !state.recorded.replace(true) {
        app.set_stdout(Rc::new(Recorder::new(app, app.stdout(), "out")));
        app.set_stderr(Rc::new(Recorder::new(app, app.stderr(), "err")));
    }
    if open_id(app).is_none() {
        new(app, "")?;
    } else if saved(app) && !state.events.borrow().is_empty() {
        redraw(app)?;
    }
    Ok(())
}

/// Runs the command a resumed session was given, as work of the chat. Off a terminal it waits
/// for it, before piped input can end the session.
async fn run_first(app: &App) -> Result<()> {
    let first = std::mem::take(&mut *app.state::<State>().first.borrow_mut());
    if first.is_empty() {
        return Ok(());
    }
    let line = format!("/{}", first.trim_start_matches('/'));
    let (done, finished) = tokio::sync::oneshot::channel();
    let me = app.rc();
    start(
        app,
        Box::pin(async move {
            if let Err(Error::Exit(code)) = kernel::attempt(&me, &line).await {
                kernel::quit(&me, code);
            }
            let _ = done.send(()); // nobody waits on a terminal
        }),
    );
    if !input::on_terminal(app) {
        let _ = finished.await; // also when the work was ended
    }
    Ok(())
}

/// A line was entered and is in [`input::history`]: a message is recorded (a command is recorded
/// when it is traced), and a saved chat keeps its inputs.
pub fn entered(app: &App, line: Option<String>) -> Result<()> {
    let Some(line) = line else { return Ok(()) };
    if !line.starts_with('/') {
        record(app, "in", &line)?;
    }
    if saved(app) { save(app) } else { Ok(()) }
}

fn redraw_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        ui::clear(app)?;
        redraw(app)
    })
}

fn clear_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if running(app) {
            return change(app, "", "");
        }
        ui::clear(app)?;
        kernel::session(app).await
    })
}

fn resume_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args.is_empty() {
            return list_chats(app);
        }
        let (id, command) = args.split_once(' ').unwrap_or((&args, ""));
        if running(app) {
            return change(app, id, command);
        }
        load(app, id, false)?;
        let state = app.state::<State>();
        if let Some(local) = config::local(app) {
            let overrides = state.overrides.borrow().clone();
            if !overrides.is_empty() || !local.join("config.json").exists() {
                config::save(app, overrides, true)?;
            }
        }
        *state.first.borrow_mut() = command.to_string();
        kernel::session(app).await
    })
}
