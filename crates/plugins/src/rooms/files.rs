//! What is kept of a room: `<home>/rooms/<id>/room.json`, who is in it, and `board.jsonl`, what was said.
//! Only whoever runs the room writes the board, and only behind its end. The chats of the agents are among
//! the others, with the room in their meta.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::{Value, json};
use waja_core::config::Settings;
use waja_core::{App, paths};
use waja_ext::agents::{AGENT, files as agents};
use waja_ext::notebook::Notebook;
use waja_ext::{agent, chat, session};
use waja_protocol::{BoardLine, LineEnd, LineKind, RoomRules, RoomSave, ThreadItem, ThreadState};
use waja_util::fs::{append_line, create_private_dir, set_private, write_atomic};
use waja_util::id::{random_hex, random_id};
use waja_util::{Error, Result};

/// The most agents of a room.
pub const MOST: usize = 8;
/// The most bytes of the text of a line.
pub const LINE: usize = 32 * 1024;
/// What stands in the place of the rest.
pub const CUT: &str = "\n[The rest is in the chat of the agent.]";
/// The most characters of the name of a room, or of a thread.
pub const NAME: usize = 80;
/// The most characters that a card shows of what a thread came to.
const SAYS: usize = 400;
/// The most bytes of `room.json`.
const ROOM: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    pub id: String,
    pub name: String,
    pub folder: PathBuf,
    pub agents: Vec<String>,
    /// Who answers a message that calls nobody. `None` when no agent is left.
    pub lead: Option<String>,
    /// What the user has set for it beside that.
    pub rules: RoomRules,
    /// The last line of the conversation before this one. The agents read nothing up to it.
    pub since: u64,
    /// The last line that the user has deleted. Nobody reads one up to it, also when it still stands in the
    /// file because the computer went off.
    pub cleared: u64,
}

fn wrong(why: impl Into<String>) -> Error {
    Error::Runtime(why.into())
}

pub(crate) fn root(app: &App) -> PathBuf {
    app.home().join("rooms")
}

/// The folder of a room, there or not. No other path comes from an id.
pub(super) fn folder(app: &App, id: &str) -> Result<PathBuf> {
    let valid = (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
    if !valid {
        return Err(unknown(id));
    }
    Ok(root(app).join(id))
}

fn unknown(id: &str) -> Error {
    Error::Lookup(format!("No room with the id '{id}'"))
}

fn board_file(app: &App, id: &str) -> Result<PathBuf> {
    Ok(folder(app, id)?.join("board.jsonl"))
}

/// Makes a folder that only the user can look into, or makes the one that is there so.
pub(super) fn private(folder: &Path) -> Result<()> {
    if folder.is_symlink() {
        return Err(wrong(format!("{} is a symlink", folder.display())));
    }
    if folder.is_dir() {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        return Ok(());
    }
    create_private_dir(folder)
}

// ---- who is in it ----

/// What a file of a room holds, which has at most so many bytes. `None` when it is not there.
pub(super) fn own(app: &App, id: &str, name: &str, most: u64) -> Result<Option<Vec<u8>>> {
    let folder = folder(app, id)?;
    let file = folder.join(name);
    let found = match fs::symlink_metadata(&file) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        found => found.map_err(|error| wrong(format!("{name}: {error}")))?,
    };
    if root(app).is_symlink() || folder.is_symlink() || !found.is_file() || found.len() > most {
        return Err(wrong(format!("{name} is no file of Waja")));
    }
    let text = fs::read(&file).map_err(|error| wrong(format!("{name}: {error}")))?;
    Ok(Some(text))
}

/// The memory of a room. It is there whether or not its agents may use it.
pub fn notes<'a>(app: &'a App, room: &'a Room) -> Result<Notebook<'a>> {
    Ok(Notebook::of_room(app, &folder(app, &room.id)?, &room.id))
}

/// One that is not there is `Error::Lookup`; one that cannot be used is `Error::Runtime` with why.
pub fn load(app: &App, id: &str) -> Result<Room> {
    let text = own(app, id, "room.json", ROOM)?.ok_or_else(|| unknown(id))?;
    let value: Value = serde_json::from_slice(&text).map_err(|error| wrong(format!("room.json: {error}")))?;
    if value["v"].as_f64().is_some_and(|v| v > 1.0) {
        return Err(wrong("room.json was written by a newer Waja"));
    }
    let rules = value.as_object().map(|value| RoomRules::read("room.json", value));
    let rules = rules.unwrap_or_else(|| Ok(RoomRules::default())).map_err(wrong)?;
    read(id, &value, rules).ok_or_else(|| wrong("room.json cannot be used"))
}

fn read(id: &str, value: &Value, rules: RoomRules) -> Option<Room> {
    let ids = value["agents"].as_array()?.iter();
    let agents: Vec<String> = ids.map(|id| id.as_str().map(str::to_string)).collect::<Option<_>>()?;
    let lead = match &value["lead"] {
        Value::Null => None,
        lead => Some(lead.as_str()?.to_string()),
    };
    let number = |name: &str| match &value[name] {
        Value::Null => Some(0),
        number => number.as_u64(),
    };
    let whole = value["v"] == 1
        && agents.len() <= MOST
        && agents.iter().all(|id| agents::valid_id(id))
        // somebody answers as long as anybody is there
        && lead.as_ref().map_or(agents.is_empty(), |lead| agents.contains(lead));
    whole.then_some(Room {
        id: id.into(),
        name: value["name"].as_str()?.into(),
        folder: value["folder"].as_str()?.into(),
        agents,
        lead,
        rules,
        since: number("since")?,
        cleared: number("cleared")?,
    })
}

/// Every room that is there, by its id, also one that cannot be used.
pub fn all(app: &App) -> Vec<(String, Result<Room>)> {
    let entries = fs::read_dir(root(app)).into_iter().flatten().flatten();
    let mut ids: Vec<String> = entries
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|id| folder(app, id).is_ok())
        .collect();
    ids.sort();
    let rooms = ids.into_iter().map(|id| {
        let room = load(app, &id);
        (id, room)
    });
    rooms
        .filter(|(_, room)| !matches!(room, Err(Error::Lookup(_))))
        .collect()
}

fn write(app: &App, room: &Room) -> Result<()> {
    let mut value = Settings::new();
    value.insert("v".into(), 1.into());
    value.insert("name".into(), room.name.as_str().into());
    value.insert("folder".into(), room.folder.display().to_string().into());
    value.insert("agents".into(), room.agents.clone().into());
    value.insert("lead".into(), room.lead.clone().into());
    room.rules.write(&mut value);
    for (name, line) in [("since", room.since), ("cleared", room.cleared)] {
        if line > 0 {
            value.insert(name.into(), line.into());
        }
    }
    let file = folder(app, &room.id)?.join("room.json");
    write_atomic(&file, serde_json::to_string_pretty(&value)?.as_bytes())?;
    set_private(&file)
}

/// A name on one line, of a length that a list can show.
pub fn named(what: &str, name: &str) -> Result<String> {
    let name = name.trim();
    let why = match name.chars().count() {
        0 => "is empty".to_string(),
        n if n > NAME => format!("has more than {NAME} characters"),
        _ if name.contains(char::is_control) => "has a control character, such as a line feed".to_string(),
        _ => return Ok(name.into()),
    };
    Err(wrong(format!("The name of a {what} {why}")))
}

/// Writes a form: a new room without `id`, else a change of that one.
pub fn save(app: &App, id: Option<&str>, save: &RoomSave) -> Result<Room> {
    let name = named("room", &save.name)?;
    let _lock = paths::locked(app)?;
    let old = id.map(|id| load(app, id)).transpose()?;
    match save.agents.len() {
        0 => return Err(wrong("A room needs an agent")),
        n if n > MOST => return Err(wrong(format!("A room has at most {MOST} agents"))),
        _ => {}
    }
    for (at, agent) in save.agents.iter().enumerate() {
        if save.agents[..at].contains(agent) {
            return Err(wrong(format!("The agent {agent} is in the room twice")));
        }
        // one whose files broke since may stay: nobody else can be taken out otherwise
        if !old.as_ref().is_some_and(|old| old.agents.contains(agent)) {
            agents::load(app, agent)?;
        }
    }
    if !save.agents.contains(&save.lead) {
        return Err(wrong("Who answers a message that calls nobody has to be in the room"));
    }
    let folder = Path::new(&save.folder);
    match &old {
        Some(old) if old.folder != folder => {
            return Err(wrong("The folder of a room stays: its chats work there"));
        }
        None if !folder.is_absolute() || !folder.is_dir() => {
            return Err(wrong(format!("The folder {} is not there", save.folder)));
        }
        _ => {}
    }
    let before = old.as_ref().map(|old| old.rules.clone()).unwrap_or_default();
    let mut rules = before.clone();
    save.rules.clone().makes(&mut rules);
    rules.check().map_err(wrong)?;
    for (at, more) in rules.folders.iter().enumerate() {
        if Path::new(more) == folder || rules.folders[..at].contains(more) {
            return Err(wrong(format!("The folder {more} is in the room already")));
        }
        // one that is gone since may stay: nothing else can be changed otherwise
        if !before.folders.contains(more) && !Path::new(more).is_dir() {
            return Err(wrong(format!("The folder {more} is not there")));
        }
    }
    let room = Room {
        id: old.as_ref().map_or_else(|| random_id(10), |old| old.id.clone()),
        name,
        folder: folder.into(),
        agents: save.agents.clone(),
        lead: Some(save.lead.clone()),
        rules,
        since: old.as_ref().map_or(0, |old| old.since),
        cleared: old.as_ref().map_or(0, |old| old.cleared),
    };
    if old.is_none() {
        private(&root(app))?;
        private(&self::folder(app, &room.id)?)?;
        let board = board_file(app, &room.id)?;
        write_atomic(&board, b"")?;
        set_private(&board)?;
    }
    write(app, &room)?;
    Ok(room)
}

/// The names of the rooms with others in them in which this agent answers what calls nobody, and how many
/// rooms it is in.
pub fn of(app: &App, agent: &str) -> (Vec<String>, usize) {
    let rooms = all(app).into_iter().filter_map(|(_, room)| room.ok());
    let rooms: Vec<Room> = rooms.filter(|room| room.agents.iter().any(|id| id == agent)).collect();
    let leads = rooms.iter().filter(|room| room.agents.len() > 1);
    let leads = leads.filter(|room| room.lead.as_deref() == Some(agent));
    (leads.map(|room| room.name.clone()).collect(), rooms.len())
}

/// Takes an agent that is about to go out of every room. One without agents is only read from then on.
pub fn without(app: &App, agent: &str) -> Result<()> {
    let _lock = paths::locked(app)?;
    for (_, room) in all(app) {
        let Ok(mut room) = room else { continue };
        let before = room.agents.len();
        room.agents.retain(|id| id != agent);
        if room.agents.len() == before {
            continue;
        }
        if room.lead.as_deref() == Some(agent) {
            // the caller has refused one that leads others; one that was given the lead since goes all the same
            room.lead = room.agents.first().cloned();
        }
        write(app, &room)?;
    }
    Ok(())
}

/// Takes a room away with its board. Its chats are the caller's to delete, behind this: a chat without a
/// room can be deleted again, a room without its chats would make new ones.
pub fn remove(app: &App, id: &str) -> Result<()> {
    let _lock = paths::locked(app)?;
    let folder = folder(app, id)?;
    if fs::symlink_metadata(&folder).is_err() {
        return Err(unknown(id));
    }
    // moved aside first, so that a delete that stops half way leaves no half of a room
    let gone = root(app).join(format!(".gone-{}", random_hex(8)));
    fs::rename(&folder, &gone)?;
    if gone.is_symlink() {
        fs::remove_file(gone)?;
    } else {
        fs::remove_dir_all(gone)?;
    }
    Ok(())
}

// ---- a new beginning ----

/// Begins a new conversation in a room: its agents get new chats, and read nothing of what was said up to
/// here. The board stays as it is.
pub fn renew(app: &App, id: &str) -> Result<Room> {
    let _lock = paths::locked(app)?;
    let mut room = load(app, id)?;
    room.since = end(app, &room)?;
    write(app, &room)?;
    Ok(room)
}

/// Deletes for good what was said in a room, with the chats of its agents and its threads. Nothing is changed
/// while one of them is open. As soon as `room.json` says so nobody reads any of it, and what is left of it
/// goes the next time, see [`finish`]. Tells what stays, and why.
pub fn clear(app: &App, id: &str) -> Result<Vec<String>> {
    let room = {
        let _lock = paths::locked(app)?;
        let mut room = load(app, id)?;
        // a chat may be of a line that never came to the board, as when the computer went off
        let began = unused(app, id)?.into_iter().map(|(_, meta)| {
            let number = |key: &str, name: &str| meta.get(key).and_then(|of| of[name].as_u64());
            number(chat::THREAD, "seq").unwrap_or_else(|| number(chat::ROOM, "since").unwrap_or_default() + 1)
        });
        room.cleared = began.max().unwrap_or_default().max(end(app, &room)?);
        room.since = room.cleared;
        write(app, &room)?;
        room
    };
    Ok(finish(app, &room))
}

/// Takes away what is still there of what the user has deleted. Tells what stays, and why.
pub fn finish(app: &App, room: &Room) -> Vec<String> {
    if room.cleared == 0 {
        return Vec::new();
    }
    let mut left = Vec::new();
    if let Err(error) = empty(app, room) {
        left.push(format!("the board stays: {error}"));
    }
    let metas: Vec<(String, Settings)> = metas(app).collect();
    let of = |meta: &Settings, key: &str| meta.get(key).cloned().unwrap_or_default();
    let is_gone = |meta: &Settings| {
        let began = of(meta, chat::THREAD);
        let member = of(meta, chat::ROOM);
        match began["room"] == room.id.as_str() {
            true => began["seq"].as_u64().unwrap_or_default() <= room.cleared,
            false => member["id"] == room.id.as_str() && member["since"].as_u64().unwrap_or_default() < room.cleared,
        }
    };
    let gone = metas.iter().filter(|(_, meta)| is_gone(meta));
    left.extend(discard(app, gone.map(|(id, _)| id.clone())));
    left
}

/// These chats with those of their helpers, each with the one that it helps. What a helper was told is a part of
/// that one, and nothing else leads there: so a helper stands before it.
fn with_helpers(app: &App, chats: impl IntoIterator<Item = String>) -> Vec<(String, Option<String>)> {
    let helpers: Vec<(String, String)> = metas(app)
        .filter_map(|(id, meta)| Some((id, meta.get("parent_chat")?.as_str()?.to_string())))
        .collect();
    let mut all: Vec<(String, Option<String>)> = chats.into_iter().map(|chat| (chat, None)).collect();
    let mut at = 0;
    while at < all.len() {
        let helped = all[at].0.clone();
        for (id, _) in helpers.iter().filter(|(_, parent)| *parent == helped) {
            if !all.iter().any(|(known, _)| known == id) {
                all.push((id.clone(), Some(helped.clone())));
            }
        }
        at += 1;
    }
    all.reverse();
    all
}

/// Takes the lines out of a board that the user has deleted. When none is left, one without their words stays
/// for the count: Waja 0.2.7 knows no other place for it, and what is said there would be hidden here later.
fn empty(app: &App, room: &Room) -> Result<()> {
    let file = board_file(app, &room.id)?;
    let text = stored(&file)?;
    let stays = &text[deleted(&text, room.cleared)..];
    if !stays.is_empty() {
        return match stays.len() == text.len() {
            true => Ok(()),
            false => write_atomic(&file, stays.as_bytes()),
        };
    }
    let mut lines = text
        .lines()
        .map(|line| BoardLine::read(&serde_json::from_str(line).unwrap_or_default()));
    let counts = |line: BoardLine| line.seq == room.cleared && line.from.is_none() && line.kind == LineKind::Inform;
    if lines.next().is_some_and(|line| line.is_ok_and(counts)) && lines.next().is_none() {
        return Ok(());
    }
    let line = BoardLine {
        seq: room.cleared,
        at: app.now(),
        from: None,
        to: vec![],
        kind: LineKind::Inform, // no user says this, and nobody answers it
        text: "The history was deleted".into(),
        about: None,
        thread: None,
        title: None,
        end: None,
        on: None,
        routine: false,
    };
    write_atomic(&file, format!("{}\n", stored_line(&line)).as_bytes())
}

/// Deletes chats that nothing leads to any more. Tells what stays, and why.
pub fn discard(app: &App, chats: impl IntoIterator<Item = String>) -> Vec<String> {
    let (mut left, mut stay) = (Vec::new(), BTreeSet::new());
    for (chat, helps) in with_helpers(app, chats) {
        if !stay.contains(&chat) {
            // one that was opened since stays, and says so; the others go
            match session::lock(app, &chat).and_then(|_lock| chat::discard(app, &chat)) {
                Ok(None) => continue,
                Ok(Some(what)) => {
                    left.push(what);
                    continue;
                }
                Err(error) => left.push(format!("the chat {chat} stays: {error}")),
            }
        }
        stay.extend(helps); // it leads to the one that stays
    }
    left
}

/// The chats of a room, when neither one of them nor one of their helpers is open.
pub fn unused(app: &App, id: &str) -> Result<Vec<(String, Settings)>> {
    let chats = chats(app, id);
    let all = with_helpers(app, chats.iter().map(|(chat, _)| chat.clone()));
    nobody_has(app, all.iter().map(|(chat, _)| chat))?;
    Ok(chats)
}

/// Refuses a room when somebody else than the one with these chats has one of it open.
pub fn unused_beside(app: &App, id: &str, own: &BTreeSet<String>) -> Result<()> {
    let chats = chats(app, id);
    nobody_has(
        app,
        chats.iter().map(|(chat, _)| chat).filter(|chat| !own.contains(*chat)),
    )
}

fn nobody_has<'a>(app: &App, chats: impl Iterator<Item = &'a String>) -> Result<()> {
    for chat in chats {
        if session::held(app, chat)? {
            return Err(wrong(format!(
                "The chat {chat} of this room is open. Stop the room first"
            )));
        }
    }
    Ok(())
}

// ---- what was said ----

/// The end of a board, for the one that runs the room.
pub struct Board {
    app: Rc<App>,
    file: PathBuf,
    /// The number of the last line.
    last: u64,
}

impl Board {
    /// A line that was cut off, as when the computer went off, is closed: the next one stands by itself.
    pub fn open(app: &App, room: &str) -> Result<Board> {
        let own = load(app, room)?;
        let file = board_file(app, room)?;
        if !file.exists() {
            write_atomic(&file, b"")?;
            set_private(&file)?;
        }
        let last = end(app, &own)?;
        if !fs::read(&file)?.ends_with(b"\n") && file.metadata()?.len() > 0 {
            append_line(&file, "")?;
        }
        Ok(Board {
            app: app.rc(),
            file,
            last,
        })
    }

    pub fn last(&self) -> u64 {
        self.last
    }

    /// Puts a line behind the others, with its number and the time. When it fails the board is as it was.
    pub fn write(&mut self, line: BoardLine) -> Result<BoardLine> {
        if !self.file.is_file() {
            return Err(wrong("The board of the room is gone"));
        }
        let line = BoardLine {
            seq: self.last + 1,
            at: self.app.now(),
            text: cut(line.text),
            on: None,
            ..line
        };
        append_line(&self.file, &stored_line(&line))?;
        self.last = line.seq;
        Ok(line)
    }
}

fn stored_line(line: &BoardLine) -> String {
    let mut kept = json!({"v": 1});
    for (name, value) in line.value().as_object().into_iter().flatten() {
        kept[name] = value.clone();
    }
    kept.to_string()
}

/// As much of a text as a line of the board holds.
pub(super) fn cut(mut text: String) -> String {
    if text.len() > LINE {
        let end = (0..=LINE - CUT.len()).rev().find(|at| text.is_char_boundary(*at));
        text.truncate(end.unwrap_or_default());
        text.push_str(CUT);
    }
    text
}

/// The lines of a board from the last one to the first. What was cut off is none.
fn backwards(text: &str) -> impl Iterator<Item = Result<BoardLine>> + '_ {
    text.rsplit('\n').filter_map(|line| {
        let value: Value = serde_json::from_str(line).ok()?;
        if value["v"].as_f64().is_some_and(|v| v > 1.0) {
            return Some(Err(wrong("The board was written by a newer Waja")));
        }
        Some(BoardLine::read(&value).map_err(|error| wrong(format!("board.jsonl: {error}"))))
    })
}

fn stored(board: &Path) -> Result<String> {
    match fs::read(board) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        // half a character may stand at its end
        text => Ok(String::from_utf8_lossy(&text?).into_owned()),
    }
}

/// What a board tells, which is nothing that the user has deleted.
fn text(app: &App, room: &Room) -> Result<String> {
    let mut text = stored(&board_file(app, &room.id)?)?;
    text.drain(..deleted(&text, room.cleared));
    Ok(text)
}

/// How many bytes at the beginning of a board are lines up to this one.
fn deleted(text: &str, cleared: u64) -> usize {
    if cleared == 0 {
        return 0;
    }
    let stays = |line: &str| {
        let line: Option<Value> = serde_json::from_str(line).ok();
        line.and_then(|line| line["seq"].as_u64())
            .is_some_and(|seq| seq > cleared)
    };
    let lines = text.split_inclusive('\n');
    lines.take_while(|line| !stays(line)).map(str::len).sum()
}

/// The number of the last line that was ever written on a board.
pub(super) fn end(app: &App, room: &Room) -> Result<u64> {
    let last = backwards(&text(app, room)?).next().transpose()?;
    Ok(ended(room, last.as_ref()))
}

/// No number is used twice, also when the computer went off before the last lines were on the disk.
fn ended(room: &Room, last: Option<&BoardLine>) -> u64 {
    last.map_or(0, |line| line.seq).max(room.since)
}

/// The lines with these numbers, both ends among them.
pub fn lines(app: &App, room: &Room, from: u64, upto: u64) -> Result<Vec<BoardLine>> {
    let text = text(app, room)?;
    let mut lines = Vec::new();
    for line in backwards(&text) {
        let line = line?;
        if line.seq < from {
            break;
        }
        if line.seq <= upto {
            lines.push(line);
        }
    }
    lines.reverse();
    Ok(lines)
}

/// The last `most` lines before the one with the number `before`, and whether there are others before them.
pub fn page(app: &App, room: &Room, before: u64, most: usize) -> Result<(Vec<BoardLine>, bool)> {
    let text = text(app, room)?;
    let mut lines = Vec::new();
    for line in backwards(&text) {
        let line = line?;
        if line.seq >= before {
            continue;
        }
        if lines.len() == most {
            lines.reverse();
            return Ok((lines, true));
        }
        lines.push(line);
    }
    lines.reverse();
    Ok((lines, false))
}

/// What the list of rooms tells of a board.
pub struct Sum {
    /// The number of the last line that was ever written there.
    pub last: u64,
    /// Unix seconds of the last line.
    pub updated: Option<i64>,
    pub unanswered: Option<(u64, Vec<String>)>,
    pub threads: Vec<ThreadItem>,
}

pub fn sum(app: &App, room: &Room) -> Result<Sum> {
    let text = text(app, room)?;
    let last = backwards(&text).next().transpose()?;
    let mut recent = Vec::new();
    for line in backwards(&text) {
        let line = line?;
        if line.seq <= room.since {
            break; // nobody answers what a conversation that is over has asked
        }
        let asks = is_asked(&line);
        recent.push(line);
        if asks {
            break;
        }
    }
    recent.reverse();
    Ok(Sum {
        last: ended(room, last.as_ref()),
        updated: last.map(|line| line.at),
        unanswered: unanswered(&recent),
        threads: threads(&text)?,
    })
}

/// Whether the user asks the room by it.
fn is_asked(line: &BoardLine) -> bool {
    line.from.is_none() && line.kind == LineKind::Message && line.thread.is_none()
}

/// The last message of the user and those whom it calls and who have not answered it. One that failed or was
/// stopped has not.
pub fn unanswered(lines: &[BoardLine]) -> Option<(u64, Vec<String>)> {
    let at = lines.iter().rposition(is_asked)?;
    let asked = &lines[at];
    let answers = |agent: &String, line: &BoardLine| {
        line.kind == LineKind::Reply
            && line.to.is_empty()
            && line.end.is_none()
            && line.from.as_ref() == Some(agent)
            && line.about == Some(asked.seq)
    };
    let owes = |agent: &&String| !lines[at..].iter().any(|line| answers(agent, line));
    let left: Vec<String> = asked.to.iter().filter(owes).cloned().collect();
    (!left.is_empty()).then_some((asked.seq, left))
}

/// The threads of a board in the order in which they began.
fn threads(text: &str) -> Result<Vec<ThreadItem>> {
    let mut threads: Vec<ThreadItem> = Vec::new();
    // most lines are about none, and a board may be long
    let about: Vec<&str> = text.split('\n').filter(|line| line.contains("\"thread\":")).collect();
    for line in about.iter().flat_map(|line| backwards(line)) {
        let line = line?;
        let Some(chat) = line.thread else { continue };
        match (line.kind, line.title) {
            (LineKind::Message, Some(title)) => threads.push(ThreadItem {
                chat,
                title,
                agent: line.to.into_iter().next().unwrap_or_default(),
                seq: line.seq,
                state: ThreadState::Open,
                says: None,
            }),
            (LineKind::Result, _) => {
                if let Some(thread) = threads.iter_mut().find(|thread| thread.chat == chat) {
                    thread.state = match line.end {
                        None => ThreadState::Done,
                        Some(LineEnd::Failed) => ThreadState::Failed,
                        Some(LineEnd::Stopped) => ThreadState::Stopped,
                    };
                    thread.says = brief(&line.text);
                }
            }
            _ => {}
        }
    }
    Ok(threads)
}

/// As much of a text as a card shows, `None` when it is empty.
pub fn brief(text: &str) -> Option<String> {
    let text: String = text.trim().chars().take(SAYS).collect();
    (!text.is_empty()).then_some(text)
}

// ---- the chats ----

/// The metas of all chats.
fn metas(app: &App) -> impl Iterator<Item = (String, Settings)> + '_ {
    let chats = chat::folders(app).into_iter();
    chats.filter_map(|id| Some((id.clone(), chat::stored(app, &id).ok()?)))
}

/// The metas of all chats that belong to a room: those of its agents, also of one that has left or of a
/// conversation that is over, and its threads.
pub fn chats(app: &App, room: &str) -> Vec<(String, Settings)> {
    metas(app)
        .filter(|(_, meta)| chat::in_room(meta).as_deref() == Some(room))
        .collect()
}

/// Whose chat this is in the conversation that goes on in a room.
fn member<'a>(room: &Room, meta: &'a Settings) -> Option<&'a str> {
    let own = meta.get(chat::ROOM)?;
    let since = own["since"].as_u64().unwrap_or_default();
    (own["id"] == room.id.as_str() && since == room.since).then(|| meta.get(AGENT)?.as_str())?
}

/// The agents of a room that have a chat in which something was said, with that.
pub fn talks(app: &App, room: &Room) -> Vec<(String, String)> {
    let chats = chats(app, &room.id);
    let said = |id: &str| {
        let file = chat::folder(app, id).map(|folder| folder.join("messages.jsonl"));
        file.is_ok_and(|file| file.metadata().is_ok_and(|file| file.len() > 0))
    };
    let own = room.agents.iter().filter_map(|agent| {
        let (id, _) = chats.iter().find(|(_, meta)| member(room, meta) == Some(agent))?;
        said(id).then(|| (agent.clone(), id.clone()))
    });
    own.collect()
}

/// The chat of an agent in a room, a new one when it has none. One that was away gets its own back.
pub fn chat_of(app: &App, room: &Room, agent: &str) -> Result<String> {
    let mut chats = chats(app, &room.id).into_iter();
    if let Some((id, _)) = chats.find(|(_, meta)| member(room, meta) == Some(agent)) {
        return Ok(id);
    }
    let mut place = json!({"id": room.id, "read": room.since});
    if room.since > 0 {
        place["since"] = room.since.into();
    }
    let mut more = Settings::new();
    more.insert("title".into(), room.name.as_str().into());
    more.insert("cwd".into(), room.folder.display().to_string().into());
    more.insert(AGENT.into(), agent.into());
    more.insert(chat::ROOM.into(), place);
    chat::make(app, more)
}

/// Where a thread begins: at a line of a room, or behind so many messages of a chat.
#[derive(Clone, Copy)]
pub enum Of<'a> {
    Room(&'a Room, u64),
    Chat(&'a str, u64),
}

pub struct NewThread<'a> {
    pub of: Of<'a>,
    pub agent: &'a str,
    pub title: &'a str,
}

/// Makes the chat of a thread.
pub fn new_thread(app: &App, thread: &NewThread<'_>) -> Result<String> {
    let title = named("thread", thread.title)?;
    let (cwd, mut began) = match thread.of {
        Of::Room(room, seq) => (
            room.folder.display().to_string().into(),
            json!({"room": room.id, "seq": seq}),
        ),
        Of::Chat(id, seq) => {
            let parent = chat::stored(app, id)?;
            chat::alone(id, &parent)?; // a thread begins none
            if !parent.contains_key(AGENT) {
                return Err(wrong(format!("The chat {id} is not one of an agent")));
            }
            let cwd = parent.get("cwd").cloned().unwrap_or_default();
            (cwd, json!({"chat": id, "seq": seq}))
        }
    };
    began["title"] = title.as_str().into();
    began["state"] = ThreadState::Open.code().into();
    let mut more = Settings::new();
    more.insert("title".into(), title.into());
    more.insert("cwd".into(), cwd);
    more.insert(AGENT.into(), thread.agent.into());
    more.insert(chat::THREAD.into(), began);
    chat::make(app, more)
}

/// How many messages a chat had once this was said in it. One that is not found stands at the end.
pub fn place(app: &App, id: &str, said: &str) -> Result<u64> {
    let file = chat::folder(app, id)?.join("messages.jsonl");
    let (all, _) = agent::stored(&file, id)?;
    let is = |message: &Settings| match message.get("content") {
        Some(Value::String(text)) => text == said,
        Some(Value::Array(parts)) => parts.first().is_some_and(|part| part["text"] == said),
        _ => false,
    };
    let shown = |message: &Settings| matches!(message["role"].as_str(), Some("user" | "assistant"));
    let at = all.iter().rposition(|message| shown(message) && is(message));
    Ok(at.map_or(all.len(), |at| at + 1) as u64)
}

/// Writes into a thread how it stands, for a program of it that cannot do it any more.
pub fn stands(app: &App, thread: &str, state: ThreadState, says: &str) -> Result<()> {
    let _lock = session::lock(app, thread)?;
    let mut meta = chat::stored(app, thread)?;
    if let Some(began) = meta.get_mut(chat::THREAD) {
        began["state"] = state.code().into();
        began["says"] = brief(says).into();
        chat::write_meta(app, &meta)?;
    }
    Ok(())
}

/// The threads that began from chats, by the chat that they began from, in the order in which they did.
pub fn by_chat<'a>(metas: impl Iterator<Item = &'a Settings>) -> BTreeMap<String, Vec<ThreadItem>> {
    let mut threads: BTreeMap<String, Vec<ThreadItem>> = BTreeMap::new();
    for meta in metas {
        let Some(began) = meta.get(chat::THREAD) else { continue };
        let Some(parent) = began["chat"].as_str() else { continue };
        let text = |value: Option<&Value>| value.and_then(Value::as_str).unwrap_or_default().to_string();
        threads.entry(parent.into()).or_default().push(ThreadItem {
            chat: text(meta.get("id")),
            title: text(began.get("title")),
            agent: text(meta.get(AGENT)),
            seq: began["seq"].as_u64().unwrap_or_default(),
            state: began["state"]
                .as_str()
                .and_then(ThreadState::parse)
                .unwrap_or(ThreadState::Open),
            says: began["says"].as_str().and_then(brief),
        });
    }
    for threads in threads.values_mut() {
        threads.sort_by(|a, b| (a.seq, &a.chat).cmp(&(b.seq, &b.chat)));
    }
    threads
}
