//! The main loop of the keeper. It holds the program of every chat, tells the one app that is there what
//! they say, and keeps it for an app that comes later. All that happens comes to the loop as an event, one
//! after another, and nothing else changes what it holds.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::net::UnixListener;
use tokio::process::Child;
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, spawn_local};
use tokio::time::{Instant, sleep_until, timeout_at};
use waja_core::App;
use waja_ext::schedule::{self, Entry, LATE};
use waja_ext::tools::ipc;
use waja_ext::{chat, session};
use waja_protocol::keeper::{Ceiling, FromKeeper, Held, KeeperSettings, OpenChat, ToKeeper};
use waja_protocol::{FromWaja, LastRound, Missed, ToWaja, Why, decode_from, encode_to};
use waja_util::{Error, Result, child, posix};

use super::boot::{Boot, Times};
use super::clock::{AHEAD, Clock, Do, Round, State};
use super::door::{Door, Event, Events, FAREWELL, Link, Place, accept};
use super::kept::Kept;
use super::log::Log;
use super::meter::Meter;
use super::program::{Program, Said};
use super::wire;
use rooms::{Part, Rooms};

mod fresh;
mod rooms;
mod routines;
mod threads;

/// The most bytes that wait for an app. One that takes nothing any more is not there.
const BEHIND: usize = 256 * 1024 * 1024;
/// The numbers of the commands that the keeper gives by itself begin here, far above those of an app.
const OWN: u64 = 1 << 52;
/// How long a turn that is stopped has to end, and the terminals behind it.
const STOPS: Duration = Duration::from_secs(3);
const KILLS: Duration = Duration::from_secs(10);
/// How often the schedules of the chats are read, whatever is said of them. The clock of the timers stands
/// still while the computer sleeps, so this is also how late a round may be after that.
const LOOK: Duration = Duration::from_secs(60);
/// When to look again after a chat had nothing to send though its time has come.
const AGAIN: Duration = Duration::from_secs(5);
/// What the program of the app gets of the environment that the app gave for the chats. The keys of the
/// user are there too, and are not for it.
const FOR_APP: &[&str] = &["HOME", "USER", "LOGNAME", "PATH", "TMPDIR", "LANG", "WAJA_HOME"];
/// What a request for the browser of the app gets while there is no app.
const NO_BROWSER: &str = "Waja is closed, so its browser is not there";

/// The keeper of a home, whose socket lies in the folder that ends with `scope`. It ends at once when the
/// home has one.
pub async fn serve(app: &App, scope: &str) -> Result<()> {
    let (key, boot) = Boot::read(app).await?;
    let dir = wire::folder(app.home())?;
    if !dir.as_os_str().as_encoded_bytes().ends_with(scope.as_bytes()) {
        return Err(Error::Runtime("This is not the scope of the home".into()));
    }
    let Some(lease) = ipc::take(&dir).await? else {
        return Ok(());
    };
    let mut endings = posix::endings()?;
    let socket = dir.join(wire::SOCKET);
    ipc::found(std::fs::remove_file(&socket).map_err(Error::from))?; // of one that was killed
    let listener = UnixListener::bind(&socket)?;
    let (events, mut happens) = unbounded_channel();
    let door = Door {
        key,
        version: boot.version.clone(),
        proof: boot.times.proof,
        events: events.clone(),
        unproven: Rc::default(),
    };
    let unproven = door.unproven.clone();
    let listens = spawn_local(accept(listener, Rc::new(door)));
    let mut place = Place::new(dir, boot.times.idle)?;
    let mut host = Host::new(app, boot, events, Duty::All);
    host.pass(Instant::now()); // who started it may be gone by now
    while !host.over(Instant::now()) {
        let next = host.next().min(place.look);
        tokio::select! {
            Some(event) = happens.recv() => host.take(event),
            Some(()) = endings.next() => host.end(false),
            () = sleep_until(next) => {}
        }
        let now = Instant::now();
        if place.is_lost(now) && host.link.is_none() {
            host.end(false); // nobody can answer or stop anything here
        }
        host.pass(now);
    }
    // who hears that it has ended may start the next one at once
    listens.abort();
    if place.is_there() {
        let _ = std::fs::remove_file(&socket);
        let _ = std::fs::remove_dir(&place.dir);
    }
    drop(lease);
    let end = Instant::now() + FAREWELL;
    let _ = timeout_at(end, futures_util::future::join_all(host.farewell())).await;
    // and those who proved nothing but asked for the end
    while unproven.get() > 0 && Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Ok(())
}

// ---- the chats ----

/// What there is to do for it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Duty {
    All,
    /// Only the rooms, for the one app that has started it, and with which it ends. That app sees to the
    /// schedules, and tells the user itself what there is to tell.
    Rooms,
}

/// What the keeper does with a chat.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doing {
    Holds,
    /// It asked whether a command still runs, with this number.
    Asks(u64),
    /// It stopped the turn, which has until then to end. All of the end has until `over`.
    Stops {
        until: Instant,
        over: Instant,
    },
    /// It ends the terminals, with this number.
    Kills {
        asked: u64,
        over: Instant,
    },
    /// Its input is closed.
    Closes,
}

struct Chat {
    open: OpenChat,
    /// The number that the app which is there has for it.
    number: Option<u64>,
    log: Log,
    program: Program,
    doing: Doing,
    /// When to ask next whether a command still runs, and whether one did.
    look: Instant,
    runs: bool,
    limit: Option<Ceiling>,
    /// Whether the app has opened it, or the keeper did for a round.
    by_app: bool,
    /// It is open for a round that it has not been told of yet.
    awaits: bool,
    /// What an app that has no number for it was told of it last.
    told: Option<Held>,
    /// When the round began that it does.
    round: Option<i64>,
    meter: Meter,
    /// What it is in a room, or as a thread.
    part: Option<Part>,
}

impl Chat {
    /// Whether it is there for an app.
    fn there(&self) -> bool {
        matches!(self.doing, Doing::Holds | Doing::Asks(_))
    }

    /// Whether it has nothing to do, and nothing waits for it.
    fn rests(&self) -> bool {
        !self.log.busy() && self.part.as_ref().is_none_or(|part| part.said.is_empty())
    }

    fn close(&mut self) {
        self.doing = Doing::Closes;
        self.program.close();
    }

    fn stops(&mut self, over: Instant) {
        let until = over.min(Instant::now() + STOPS);
        self.doing = Doing::Stops { until, over };
    }

    /// Whether an app is told of it. The app may still open one that waits for its round by itself.
    fn is_told(&self) -> bool {
        self.there() && !self.awaits
    }

    fn held(&self, key: u64) -> Held {
        Held {
            key,
            number: self.number,
            chat: self.open.chat.clone(),
            agent: self.open.agent.clone(),
            cwd: self.open.cwd.clone(),
            every: self.open.every,
            permissions: self.open.permissions.clone(),
            working: !self.rests(),
            waiting: self.log.waiting(),
            at: self.log.at(),
            last_id: self.log.last_id(),
            generation: self.log.generation(),
            limit: self.limit,
            room: self.part.as_ref().and_then(|part| part.room.clone()),
            thread: self.part.as_ref().is_some_and(|part| part.thread.is_some()),
            parent: self.part.as_ref().and_then(|part| part.thread.as_ref()?.parent.clone()),
        }
    }
}

/// What there is to tell a user who has no app open: how much, never what.
#[derive(Default)]
struct Notes {
    /// How many questions the user knows of.
    known: u64,
    /// The chats that came to the end of a turn since the last time.
    done: BTreeSet<u64>,
    /// When it is told.
    at: Option<Instant>,
}

/// A chat that the app has opened and that has no program yet, with what the app has said to it since.
struct Later {
    /// Whether the app that opened it is gone.
    alone: bool,
    open: OpenChat,
    said: Vec<ToWaja>,
    closes: bool,
}

/// A message that a chat has to send, with the folder of the chat.
struct Plan {
    round: Round,
    entry: Entry,
    cwd: String,
}

pub(super) struct Host {
    app: Rc<App>,
    duty: Duty,
    waja: PathBuf,
    env: Vec<(String, String)>,
    version: String,
    times: Times,
    /// Where the time of the meters begins.
    began: Instant,
    settings: KeeperSettings,
    /// The program of the app.
    shows: Option<PathBuf>,
    notes: Notes,
    /// Whether the computer is to stay awake, and what keeps it.
    wakes: bool,
    awake: Option<Child>,
    events: Events,
    link: Option<Link>,
    /// Those of links that are gone, which may still have something to send.
    writers: Vec<JoinHandle<()>>,
    chats: BTreeMap<u64, Chat>,
    /// Chats to be opened once the program that has them has ended.
    later: Vec<Later>,
    last_key: u64,
    last_command: u64,
    /// Since when there is nothing to do.
    idle: Option<Instant>,
    /// The app is of another version, so that a new keeper takes over once there is no work.
    retires: bool,
    /// It closes everything and ends, and these want to hear it.
    ends: bool,
    askers: Vec<oneshot::Sender<()>>,
    /// The app that was there when it began to end.
    stopper: Option<u64>,
    clock: Clock,
    kept: Kept,
    /// What the chats have to send, as it was read last, and when to read it again.
    plans: Vec<Plan>,
    look: Instant,
    rooms: Rooms,
}

impl Host {
    pub(super) fn new(app: &App, boot: Boot, events: Events, duty: Duty) -> Self {
        let mut env = boot.env;
        env.retain(|(name, _)| name != "WAJA_HOME"); // the chats have the home of the keeper
        env.push(("WAJA_HOME".into(), app.home().display().to_string()));
        Self {
            app: app.rc(),
            duty,
            waja: app.program().to_path_buf(),
            env,
            version: boot.version,
            times: boot.times,
            began: Instant::now(),
            settings: boot.settings,
            shows: boot.app,
            notes: Notes::default(),
            wakes: false,
            awake: None,
            events,
            link: None,
            writers: Vec::new(),
            chats: BTreeMap::new(),
            later: Vec::new(),
            last_key: 0,
            last_command: OWN,
            idle: None,
            retires: false,
            ends: false,
            askers: Vec::new(),
            stopper: None,
            clock: Clock::default(),
            kept: match duty {
                Duty::All => Kept::read(app.home()),
                Duty::Rooms => Kept::in_memory(),
            },
            plans: Vec::new(),
            look: Instant::now(),
            rooms: Rooms::default(),
        }
    }

    fn say(&self, line: &FromKeeper) {
        if let Some(link) = &self.link {
            link.say(line);
        }
    }

    pub(super) fn take(&mut self, event: Event) {
        match event {
            Event::Count(asked) => {
                let _ = asked.send(self.count());
            }
            Event::StopAll(asked) => {
                self.askers.push(asked);
                self.end(true);
            }
            Event::Joined(link, version) => self.join(link, &version),
            Event::Said(from, line) if self.is_there(from) => self.obey(line),
            Event::Left(from) if self.is_there(from) => self.leaves(),
            Event::Said(..) | Event::Left(_) => {}
            Event::Heard(key, line) => self.hear(key, line),
            Event::Ended(key, said) => self.ended(key, said),
        }
    }

    /// How many chats work, and how many questions wait.
    fn count(&self) -> (u64, u64) {
        let working = self.chats.values().filter(|chat| !chat.rests() || chat.runs).count();
        (working as u64, self.chats.values().map(|chat| chat.log.waiting()).sum())
    }

    // ---- the app ----

    fn is_there(&self, number: u64) -> bool {
        self.link.as_ref().is_some_and(|link| link.number == number)
    }

    fn join(&mut self, link: Link, version: &str) {
        self.say(&FromKeeper::Replaced {});
        self.hang_up();
        self.link = Some(link);
        let time = self.began.elapsed();
        for chat in self.chats.values_mut() {
            chat.meter.attended(time);
        }
        self.retires = version != self.version;
        // one that is about to end says so, and the link starts the next one
        if !(self.ends || self.retires && self.chats.is_empty()) {
            self.say(&FromKeeper::Welcome {
                version: self.version.clone(),
                chats: self.held(),
                rooms: true,
                room_settings: true,
            });
            self.others_changed();
            self.tell_rooms();
            self.rooms.closed.clear(); // an app that still wants to delete one asks for that anew
        }
    }

    /// Whether anything has changed since the last time in what the app sees of the chats that it has no
    /// number for.
    fn others_changed(&mut self) -> bool {
        let mut changed = false;
        for (key, chat) in &mut self.chats {
            let now = (chat.number.is_none() && chat.is_told()).then(|| chat.held(*key));
            if now != chat.told {
                // one that it has attached to since is no news
                changed |= now.is_some() || !chat.there();
                chat.told = now;
            }
        }
        changed
    }

    fn held(&self) -> Vec<Held> {
        let there = self.chats.iter().filter(|(_, chat)| chat.is_told());
        there.map(|(key, chat)| chat.held(*key)).collect()
    }

    /// The app is gone. What has only the rooms goes with it.
    fn leaves(&mut self) {
        self.hang_up();
        if self.duty == Duty::Rooms {
            self.end(false);
        }
    }

    /// The app is gone, or another one has taken its place. The work goes on.
    fn hang_up(&mut self) {
        if let Some(link) = self.link.take() {
            self.writers.retain(|writer| !writer.is_finished());
            self.writers.push(link.writer);
        }
        // what was said to a chat is done without the app too
        self.later.retain(|later| !later.said.is_empty() && !later.closes);
        for later in &mut self.later {
            later.alone = true;
        }
        self.retires = false; // nobody would start the next one
        self.notes = Notes {
            known: self.count().1,
            ..Notes::default()
        };
        let time = self.began.elapsed();
        for chat in self.chats.values_mut() {
            chat.meter.alone(time);
            chat.number = None;
            chat.look = Instant::now();
            if chat.part.is_some() {
                chat.look += self.times.idle; // its room may need it again
            }
        }
    }

    fn obey(&mut self, line: ToKeeper) {
        match line {
            ToKeeper::List {} => self.say(&FromKeeper::Chats(self.held())),
            ToKeeper::Open(open) => self.open(open),
            ToKeeper::Attach { number, key, at } => self.attach(number, key, at),
            ToKeeper::Chat { number, line } => {
                let refused = self.refuses(number, &line).map(rooms::wrong);
                let taken = refused.map_or_else(|| self.thread_takes(number, &line), Err);
                if matches!(taken, Ok(true)) {
                    return;
                }
                if let Err(why) = taken {
                    let id = match line {
                        ToWaja::Message { id, .. } | ToWaja::Command { id, .. } => Some(id),
                        _ => None,
                    };
                    let text = why.to_string();
                    let line = FromWaja::Bad { id, text };
                    return self.say(&FromKeeper::Chat { number, line });
                }
                if let Some(chat) = self.numbered(number) {
                    // it has an answer by now
                    let late = matches!(line, ToWaja::Answer { id, .. } if !chat.log.asks(id));
                    if !late {
                        Self::room_command(chat, &line);
                        chat.log.sent(&line);
                        chat.program.send(encode_to(&line));
                    }
                } else if let Some(later) = self.later(number) {
                    later.said.push(line);
                }
            }
            ToKeeper::Close { number } => {
                let idle = self.times.idle;
                if let Some(chat) = self.numbered(number) {
                    // in a room too: whoever is called again is opened with the settings and rights of then
                    if chat.rests() {
                        chat.close();
                        return;
                    }
                    // what it does there goes on, and it ends when that is done
                    chat.number = None;
                    chat.look = Instant::now() + idle;
                    self.say(&FromKeeper::Gone { number, said: None });
                } else if let Some(later) = self.later(number) {
                    later.closes = true;
                }
            }
            ToKeeper::Detach {} => self.leaves(),
            ToKeeper::StopAll {} => self.end(true),
            ToKeeper::End {} => self.end(false),
            ToKeeper::Status {} => {
                let (working, waiting) = self.count();
                self.say(&FromKeeper::Status {
                    version: self.version.clone(),
                    working,
                    waiting,
                });
            }
            ToKeeper::Schedules {} => self.look = Instant::now(),
            ToKeeper::Settings(settings) => self.settings = settings,
            ToKeeper::Rights(now) => {
                self.kept.allows(&now);
                // one that waits for its round is opened anew, with what is left of its rights
                for chat in self.chats.values_mut().filter(|chat| chat.awaits && chat.there()) {
                    if self.kept.exceeds(chat.open.every, &chat.open.permissions) {
                        chat.close();
                    }
                }
                self.look = Instant::now();
            }
            ToKeeper::RoomSay { .. }
            | ToKeeper::RoomThread(_)
            | ToKeeper::RoomGoOn { .. }
            | ToKeeper::RoomAnswer { .. }
            | ToKeeper::RoomNewTalk { .. }
            | ToKeeper::RoomCompact { .. }
            | ToKeeper::RoomClear { .. }
            | ToKeeper::RoomStop { .. }
            | ToKeeper::RoomClose { .. }
            | ToKeeper::RoomsChanged {} => self.room_order(line),
            ToKeeper::Hello { .. } | ToKeeper::Proof { .. } | ToKeeper::Unknown(_) => {}
        }
    }

    /// The chat that the app has this number for, as long as it is there.
    fn numbered(&mut self, number: u64) -> Option<&mut Chat> {
        self.chats
            .values_mut()
            .find(|chat| chat.number == Some(number) && chat.there())
    }

    /// The one that is opened with this number once the program that has its chat is gone.
    fn later(&mut self, number: u64) -> Option<&mut Later> {
        let mut later = self.later.iter_mut();
        later.find(|later| !later.alone && later.open.number == number)
    }

    fn attach(&mut self, number: u64, key: u64, at: Option<u64>) {
        let gone = FromKeeper::Gone { number, said: None };
        let Some(chat) = self.chats.get_mut(&key).filter(|chat| chat.there()) else {
            return self.say(&gone);
        };
        if chat.log.at() != at {
            let at = chat.log.at();
            return self.say(&FromKeeper::Moved { number, at });
        }
        chat.number = Some(number);
        let (said, limit) = (chat.log.replay(number), chat.limit);
        let worked = chat.meter.worked(self.began.elapsed());
        let worked = worked.map(|worked| worked.as_millis() as u64);
        for line in &said {
            self.say(line);
        }
        let waits = self.chats[&key].part.iter().flat_map(|part| &part.said);
        for line in waits {
            let line = line.clone();
            self.say(&FromKeeper::Sent { number, line });
        }
        if let Some(why) = limit {
            self.say(&FromKeeper::Limit { number, why });
        }
        self.say(&FromKeeper::Caught { number, worked });
    }

    // ---- the chats ----

    fn open(&mut self, open: OpenChat) {
        // nothing was said yet in one that waits for its round: the round goes out from that of the app
        let awaits = |chat: &&mut Chat| chat.awaits && open.chat.is_some() && chat.open.chat == open.chat;
        if let Some(chat) = self.chats.values_mut().find(awaits) {
            chat.awaits = false;
            chat.close();
        }
        let closes = |chat: &Chat| !chat.there() && open.chat.is_some() && chat.open.chat == open.chat;
        if self.chats.values().any(closes) {
            return self.later.push(Later {
                alone: false,
                open,
                said: Vec::new(),
                closes: false,
            });
        }
        let number = open.number;
        let started = match self.numbered(number) {
            Some(_) => Err(Error::Runtime(format!("The number {number} is taken"))),
            None => self.start(open, true),
        };
        if let Err(error) = started {
            self.say(&FromKeeper::Gone {
                number,
                said: Some(error.to_string()),
            });
        }
    }

    /// Starts the program of a chat, for the app or for a round.
    fn start(&mut self, open: OpenChat, by_app: bool) -> Result<()> {
        if self.ends {
            return Err(Error::Runtime("The keeper is about to end".into()));
        }
        let cwd = Path::new(&open.cwd);
        if !cwd.is_dir() {
            return Err(Error::Runtime(format!("The folder {} is not there", open.cwd)));
        }
        let part = open.chat.as_ref().and_then(|id| Part::of(&self.app, id));
        let room = part.as_ref().and_then(|part| part.room.as_ref());
        if room.is_some_and(|room| self.rooms.is_closing(room)) {
            return Err(Error::Runtime("The room is about to close".into()));
        }
        let mut args = vec!["--isolated".to_string()];
        if let Some(id) = &open.chat {
            args.extend(["resume".into(), id.clone()]);
        }
        args.extend(["pipe".into(), "2".into(), "keeper".into()]);
        if let Some(agent) = &open.agent {
            args.push(format!("agent={agent}"));
        }
        let mut permissions = open.permissions.clone();
        permissions.always_ask |= open.every;
        args.push(permissions.argument()); // it may hold spaces, so it is the last
        let key = self.last_key + 1;
        let events = self.events.clone();
        let hear = move |said| {
            let _ = match said {
                Said::Line(line) => match str::from_utf8(&line).ok().and_then(|line| decode_from(line).ok()) {
                    Some(line) => events.send(Event::Heard(key, line)),
                    None => return,
                },
                Said::Ended(said) => events.send(Event::Ended(key, said)),
            };
        };
        let program = Program::start(&self.waja, &args, &self.env, cwd, hear)?;
        self.last_key = key;
        let mut meter = Meter::default();
        if self.link.is_none() {
            meter.alone(self.began.elapsed());
        }
        let chat = Chat {
            number: by_app.then_some(open.number),
            open,
            log: Log::default(),
            program,
            doing: Doing::Holds,
            look: Instant::now(),
            runs: false,
            limit: None,
            by_app,
            awaits: !by_app,
            told: None,
            round: None,
            meter,
            part,
        };
        self.chats.insert(key, chat);
        Ok(())
    }

    fn hear(&mut self, key: u64, line: FromWaja) {
        let begins = self.begins();
        let Some(chat) = self.chats.get_mut(&key) else { return };
        if let FromWaja::Reply { id, output, code } = &line
            && *id > OWN
        {
            match chat.doing {
                Doing::Asks(asked) if asked == *id => {
                    chat.doing = Doing::Holds;
                    chat.runs = *code != 0 || something_runs(output);
                    chat.look = Instant::now() + self.times.idle;
                    let there = self.link.is_some() && !self.retires && !chat.is_left();
                    let wanted = there || chat.awaits && begins;
                    if !chat.runs && chat.rests() && !wanted {
                        chat.close();
                    }
                }
                // a message that still waits gets its turn, which may start another one
                Doing::Kills { asked, over } if asked == *id && chat.log.goes_on() => chat.stops(over),
                Doing::Kills { asked, .. } if asked == *id => chat.close(),
                _ => {}
            }
            return;
        }
        let waited = chat.log.waiting();
        chat.log.heard(&line);
        chat.meter.heard(&line, self.began.elapsed());
        if chat.round.is_some() && chat.log.waiting() != waited {
            self.look = Instant::now(); // there is room for another one, or less
        }
        match &line {
            FromWaja::Session { id, agent, .. } => {
                chat.open.chat = Some(id.clone());
                chat.open.agent.clone_from(agent);
                if chat.awaits {
                    self.look = Instant::now(); // its time may have come
                }
                if chat.by_app {
                    self.kept.uses(id, chat.open.every, &chat.open.permissions);
                }
            }
            FromWaja::Due { sent: false } => self.look = Instant::now() + AGAIN,
            FromWaja::Done {} | FromWaja::Error { .. } => {
                if let (Some(at), Some(id)) = (chat.round.take(), &chat.open.chat) {
                    let tokens = chat.meter.tokens();
                    self.kept.sends(id, &LastRound { at, tokens });
                    self.look = Instant::now();
                }
                // of a room it is told when all in it have done theirs
                let own = chat.part.as_ref().is_none_or(|part| !part.works());
                if self.link.is_none() && !self.ends && own {
                    self.notes.done.insert(key);
                }
            }
            FromWaja::Turn { why, .. } => {
                chat.round = (*why == Why::Schedule).then(|| self.app.now());
                chat.limit = None;
                if let Some(id) = &chat.open.chat {
                    self.kept.limits(id, None); // also one of an earlier keeper
                }
                chat.runs = false; // nobody knows what it starts
                chat.look = Instant::now();
                if let Doing::Stops { over, .. } | Doing::Kills { over, .. } = chat.doing {
                    Self::command(chat, &mut self.last_command, "stop");
                    chat.stops(over);
                }
            }
            FromWaja::Browser { id, .. } if chat.number.is_none() => {
                chat.program.send(encode_to(&ToWaja::BrowserResult {
                    id: *id,
                    ok: false,
                    text: NO_BROWSER.into(),
                }))
            }
            _ => {}
        }
        let number = chat.number;
        self.room_heard(key, &line);
        if let Some(number) = number {
            self.say(&FromKeeper::Chat { number, line });
        }
    }

    fn ended(&mut self, key: u64, said: Option<String>) {
        let Some(mut chat) = self.chats.remove(&key) else {
            return;
        };
        self.room_ended(&mut chat, said.as_deref());
        if chat.told.is_some() {
            self.say(&FromKeeper::Chats(self.held()));
        }
        if chat.awaits
            && chat.there()
            && let Some(id) = &chat.open.chat
        {
            let why = said.clone().filter(|said| !said.trim().is_empty());
            self.skip(id, &why.unwrap_or_else(|| "Its program has ended".into()));
        }
        self.look = Instant::now(); // it may be opened again
        if let Some(number) = chat.number {
            self.say(&FromKeeper::Gone { number, said });
        }
        for later in std::mem::take(&mut self.later) {
            if later.alone {
                self.open_alone(later);
                continue;
            }
            let number = later.open.number;
            self.open(later.open); // which may have to wait for another one
            for line in later.said {
                self.obey(ToKeeper::Chat { number, line });
            }
            if later.closes {
                self.obey(ToKeeper::Close { number });
            }
        }
    }

    /// Opens a chat for an app that is gone. The number that it gave means nothing any more: the app that is
    /// there now may have given it to another chat.
    fn open_alone(&mut self, later: Later) {
        if self.start(later.open, true).is_err() {
            return; // there is nobody to tell
        }
        if let Some(chat) = self.chats.get_mut(&self.last_key) {
            chat.number = None;
            // nobody is there to be told what is refused in a room
            let alone = chat.part.as_ref().is_none_or(|part| part.room.is_none());
            for line in later.said.into_iter().filter(|_| alone) {
                chat.log.sent(&line);
                chat.program.send(encode_to(&line));
            }
        }
    }

    /// Gives a command of the keeper's own, and its number.
    fn command(chat: &Chat, last: &mut u64, line: &str) -> u64 {
        *last += 1;
        chat.program.send(encode_to(&ToWaja::Command {
            id: *last,
            line: line.into(),
        }));
        *last
    }

    // ---- the rounds ----

    /// Whether what has a set time goes out. One that is to make room for the next keeper leaves that to it, unless
    /// it has to stay: a chat may wait for its user for days.
    fn begins(&self) -> bool {
        let stays = |chat: &Chat| !chat.awaits && (chat.log.busy() || chat.runs);
        !self.ends && (!self.retires || self.chats.values().any(stays))
    }

    /// Reads what the rooms and the chats have to send.
    fn rounds(&mut self, now: Instant) {
        let app = self.app.clone();
        let time = app.now();
        self.kept.forget(|key| match routines::room_of(key) {
            Some(room) => !matches!(crate::rooms::files::load(&app, room), Err(Error::Lookup(_))),
            None => chat::stored(&app, key).is_ok(),
        });
        let routine = self.read_routines(time);
        let round = (self.duty == Duty::All).then(|| self.rounds_of_chats(time)).flatten();
        let next = routine.into_iter().chain(round).min();
        let wait = next.map(|at| Duration::from_secs(at.abs_diff(time)));
        self.look = now + wait.map_or(LOOK, |wait| LOOK.min(wait));
    }

    /// Opens the chats whose time comes, tells those whose time has come, and says when to look again.
    fn rounds_of_chats(&mut self, time: i64) -> Option<i64> {
        let app = self.app.clone();
        self.plans = schedule::everywhere(&app)
            .into_iter()
            .flat_map(|(meta, entries)| {
                let text = |name: &str| meta.get(name).and_then(|v| v.as_str()).unwrap_or_default().to_string();
                let (id, cwd) = (text("id"), text("cwd"));
                entries.into_iter().map(move |entry| Plan {
                    round: Round {
                        chat: id.clone(),
                        next: entry.next,
                    },
                    entry,
                    cwd: cwd.clone(),
                })
            })
            .collect();
        let rounds = self.all_rounds();
        let states = self.states(&rounds, time);
        for what in self.clock.plan(&rounds, &states, time) {
            match what {
                Do::Open(id) => self.wake(&id),
                Do::Due(id) => self.due(&id, time),
                Do::Missed { round, why } => self.miss(&round, why),
            }
        }
        self.clock.next(&rounds, time)
    }

    fn all_rounds(&self) -> Vec<Round> {
        self.plans.iter().map(|plan| plan.round.clone()).collect()
    }

    /// The chats that are open here, and those whose round comes and that something else has open.
    fn states(&self, rounds: &[Round], time: i64) -> Vec<State> {
        let here = self.chats.values().filter_map(|chat| {
            // no round goes to a program that may do more than the user allows by now: it waits until that is gone
            let exceeds = self.kept.exceeds(chat.open.every, &chat.open.permissions);
            Some(State {
                chat: chat.open.chat.clone()?,
                working: chat.log.busy() || !chat.there() || exceeds,
                waiting: chat.log.waiting() > 0,
                begun_by_keeper: chat.round.is_some() || chat.part.as_ref().is_some_and(Part::works),
                elsewhere: false,
            })
        });
        let mut states: Vec<State> = here.collect();
        for round in rounds.iter().filter(|round| round.next - AHEAD <= time) {
            let known = states.iter().any(|state| state.chat == round.chat);
            // a lock that cannot be looked at is not free
            if !known && !matches!(session::holder(&self.app, &round.chat), Ok(None)) {
                states.push(State {
                    chat: round.chat.clone(),
                    elsewhere: true,
                    ..State::default()
                });
            }
        }
        states
    }

    /// Opens a chat for its round, with the rights that it had when the app used it last.
    fn wake(&mut self, id: &str) {
        let Some(plan) = self.plans.iter().find(|plan| plan.round.chat == id) else {
            return;
        };
        let (every, permissions) = self.kept.used(id);
        let open = OpenChat {
            number: 0, // no app has one for it
            chat: Some(id.into()),
            agent: None,
            cwd: plan.cwd.clone(),
            every,
            permissions,
        };
        if let Err(error) = self.start(open, false) {
            self.skip(id, &error.to_string());
        }
    }

    /// Tells a chat that it may send what is due.
    fn due(&mut self, id: &str, time: i64) {
        // the chat passes these over and says so
        let late = self
            .plans
            .iter()
            .rfind(|plan| plan.round.chat == id && time - plan.round.next > LATE);
        if let Some(plan) = late {
            let missed = Missed {
                on: None,
                at: plan.round.next,
                why: "late".into(),
            };
            self.kept.misses(id, &missed);
        }
        let mut chats = self.chats.values_mut();
        if let Some(chat) = chats.find(|chat| chat.open.chat.as_deref() == Some(id)) {
            chat.awaits = false;
            chat.log.sent(&ToWaja::Due {});
            chat.program.send(encode_to(&ToWaja::Due {}));
        }
    }

    /// The chat cannot be opened: the rounds that it was to be opened for are over.
    fn skip(&mut self, id: &str, why: &str) {
        let time = self.app.now();
        let these = self.all_rounds().into_iter();
        for round in these.filter(|round| round.chat == id && round.next - AHEAD <= time) {
            self.miss(&round, why);
        }
    }

    /// A round did not go out. The message waits for its next time; one that comes once stays as it is, for
    /// the user to see.
    fn miss(&mut self, round: &Round, why: &str) {
        let missed = Missed {
            on: None,
            at: round.next,
            why: why.into(),
        };
        self.kept.misses(&round.chat, &missed);
        let plans = self.plans.iter().filter(|plan| plan.round == *round);
        let mut again = None;
        for plan in plans {
            again = plan.entry.again(self.app.now().max(round.next));
            if let Some(next) = again {
                // when it cannot be written the clock still knows it, as long as this keeper runs
                let _ = schedule::postpone(&self.app, &round.chat, &plan.entry, next);
            }
        }
        self.clock.failed(round.clone(), again);
    }

    // ---- the end ----

    /// Closes every chat, and then the keeper ends. With `terminals` those with an owner of their own end
    /// too, which would go on otherwise.
    pub(super) fn end(&mut self, terminals: bool) {
        if !self.ends {
            self.stopper = self.link.as_ref().map(|link| link.number);
        }
        self.ends = true;
        self.later.clear();
        self.stop_rooms();
        for chat in self.chats.values_mut() {
            match chat.doing {
                Doing::Holds | Doing::Asks(_) if terminals => {
                    if chat.log.busy() {
                        Self::command(chat, &mut self.last_command, "stop");
                    }
                    chat.stops(Instant::now() + STOPS + KILLS);
                }
                _ if !terminals => chat.close(),
                _ => {}
            }
        }
    }

    /// What is to be done because of the time, or because of what has just happened.
    pub(super) fn pass(&mut self, now: Instant) {
        if let Some(link) = &self.link
            && link.waiting.get() > BEHIND
        {
            link.writer.abort();
            self.leaves();
        }
        if self.look <= now && self.begins() {
            self.rounds(now);
        }
        self.measure();
        if self.begins() {
            self.send_routines();
        }
        self.rooms_pass();
        self.tell_user(now);
        self.stay_awake();
        let (leaves, begins) = (self.link.is_none() || self.retires, self.begins());
        for chat in self.chats.values_mut() {
            let awaits = chat.awaits && begins;
            let leaves = leaves || chat.is_left();
            match chat.doing {
                Doing::Holds if leaves && !awaits && chat.rests() && chat.look <= now => {
                    chat.doing = Doing::Asks(Self::command(chat, &mut self.last_command, "terminals"));
                }
                Doing::Stops { over, .. } | Doing::Kills { over, .. } if over <= now => chat.close(),
                Doing::Stops { until, over } if !chat.log.goes_on() || until <= now => {
                    let asked = Self::command(chat, &mut self.last_command, "terminals kill all");
                    chat.doing = Doing::Kills { asked, over };
                }
                _ => {}
            }
        }
        if self.link.is_some() && self.others_changed() {
            self.say(&FromKeeper::Chats(self.held()));
        }
        let rounds = self.clock.goes_on(&self.all_rounds()) || !self.rooms.routines.is_empty();
        match self.link.is_none() && self.chats.is_empty() && !rounds {
            true => _ = self.idle.get_or_insert(now),
            false => self.idle = None,
        }
    }

    /// Stops the turns that have come to a ceiling.
    fn measure(&mut self) {
        let time = self.began.elapsed();
        let mut rest = Vec::new();
        for chat in self
            .chats
            .values_mut()
            .filter(|chat| chat.there() && chat.limit.is_none())
        {
            let Some(why) = chat.meter.reached(&self.settings, time) else {
                continue;
            };
            chat.limit = Some(why);
            if let Some(id) = &chat.open.chat {
                self.kept.limits(id, Some((self.app.now(), why)));
            }
            match chat.part.as_ref().and_then(|part| part.room.clone()) {
                Some(room) => rest.push((room, why)),
                None => _ = Self::command(chat, &mut self.last_command, "stop"),
            }
        }
        for (room, why) in rest {
            self.rest_room(&room, why);
        }
    }

    /// Has the app say how much waits and how much is done, when that is news and no app is there.
    fn tell_user(&mut self, now: Instant) {
        if self.link.is_some() || self.ends {
            return;
        }
        let waiting = self.count().1;
        let notes = &mut self.notes;
        notes.known = notes.known.min(waiting);
        if waiting == notes.known && notes.done.is_empty() {
            notes.at = None; // it was answered, or there is nothing
            return;
        }
        if *notes.at.get_or_insert(now + self.times.notes) > now {
            return;
        }
        let done = std::mem::take(&mut notes.done).len() as u64;
        (notes.known, notes.at) = (waiting, None);
        if let Some(app) = &self.shows {
            let env = self.env.iter().filter(|(name, _)| FOR_APP.contains(&name.as_str()));
            let env: Vec<_> = env.cloned().collect();
            let _ = child::notify(app, &env, waiting, done); // the work goes on without it
        }
    }

    /// Who waits for the user does not work.
    fn stay_awake(&mut self) {
        let mut chats = self.chats.values();
        let works = chats.any(|chat| chat.log.goes_on() && chat.log.waiting() == 0);
        let wakes = self.settings.awake && works;
        if wakes != self.wakes {
            self.wakes = wakes;
            self.awake = wakes.then(child::awake).flatten();
        }
    }

    /// When there is something to be done without anything happening.
    pub(super) fn next(&self) -> Instant {
        let begins = !self.ends && !self.retires;
        let leaves = self.link.is_none() || self.retires;
        let chats = self.chats.values().filter_map(|chat| match chat.doing {
            Doing::Holds if (leaves || chat.is_left()) && !(chat.awaits && begins) && chat.rests() => Some(chat.look),
            Doing::Stops { until, .. } => Some(until),
            Doing::Kills { over, .. } => Some(over),
            _ => None,
        });
        let idle = self.idle.map(|since| since + self.times.idle);
        let far = Instant::now() + Duration::from_secs(24 * 60 * 60);
        let time = self.began.elapsed();
        let limits = self.chats.values().filter(|chat| chat.limit.is_none());
        let limits = limits.filter_map(|chat| chat.meter.left(&self.settings, time));
        let limits = limits.filter_map(|left| Instant::now().checked_add(left));
        let look = begins.then_some(self.look);
        let all = chats.chain(idle).chain(look).chain(limits).chain(self.notes.at);
        all.min().unwrap_or(far)
    }

    pub(super) fn over(&self, now: Instant) -> bool {
        let idle = self.idle.is_some_and(|since| since + self.times.idle <= now);
        let clears = !self.rooms.clears.is_empty(); // which goes on as soon as the last chat has ended
        self.chats.is_empty() && !clears && (self.ends || self.retires || idle)
    }

    /// Tells all who wait for it that the keeper has ended. What is given ends when they have been told.
    pub(super) fn farewell(mut self) -> Vec<JoinHandle<()>> {
        // an app that came later wants a keeper, and its link starts the next one
        let knows = self.stopper.is_some_and(|number| self.is_there(number));
        self.say(&match self.ends && knows {
            true => FromKeeper::Stopped {},
            false => FromKeeper::Retired {},
        });
        for asker in self.askers.drain(..) {
            let _ = asker.send(());
        }
        self.hang_up();
        self.writers
    }
}

/// Whether `terminals` tells of a command that runs. A prompt that is only kept, to be there again when
/// the chat is opened, has no time.
fn something_runs(told: &str) -> bool {
    let rows = told.lines().skip(1); // behind the line that names the columns
    rows.filter(|row| !row.trim().is_empty())
        .any(|row| row.split_whitespace().nth(2) != Some("-"))
}
