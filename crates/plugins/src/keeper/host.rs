//! The main loop of the keeper. It holds the program of every chat, tells the one app that is there what
//! they say, and keeps it for an app that comes later. All that happens comes to the loop as an event, one
//! after another, and nothing else changes what it holds.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream, unix};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::{JoinHandle, spawn_local};
use tokio::time::{Instant, sleep_until, timeout_at};
use waja_core::App;
use waja_ext::schedule::{self, Entry, LATE};
use waja_ext::tools::ipc;
use waja_ext::{chat, session};
use waja_protocol::keeper::{Ceiling, FromKeeper, Held, OpenChat, ToKeeper, decode_to_keeper, encode_from_keeper};
use waja_protocol::{FromWaja, LastRound, Missed, ToWaja, Why, decode_from, encode_to};
use waja_util::{Error, Result, posix};

use super::boot::{Boot, Times};
use super::clock::{AHEAD, Clock, Do, Round, State};
use super::kept::Kept;
use super::lines::{Line, Lines};
use super::log::Log;
use super::program::{Program, Said};
use super::wire::{self, BEFORE_PROOF, Hello, Key, SIGNED, Session, Side};

/// How many connections may have proved nothing yet.
const UNPROVEN: usize = 8;
/// The most bytes that wait for an app. One that takes nothing any more is not there.
const BEHIND: usize = 256 * 1024 * 1024;
/// The numbers of the commands that the keeper gives by itself begin here, far above those of an app.
const OWN: u64 = 1 << 52;
/// How long a turn that is stopped has to end, and the terminals behind it.
const STOPS: Duration = Duration::from_secs(3);
const KILLS: Duration = Duration::from_secs(10);
/// How long what was said last has to reach the app when the keeper ends.
const FAREWELL: Duration = Duration::from_secs(1);
/// How often the schedules of the chats are read, whatever is said of them. The clock of the timers stands
/// still while the computer sleeps, so this is also how late a round may be after that.
const LOOK: Duration = Duration::from_secs(60);
/// When to look again after a chat had nothing to send though its time has come.
const AGAIN: Duration = Duration::from_secs(5);
/// What a request for the browser of the app gets while there is no app.
const NO_BROWSER: &str = "Waja is closed, so its browser is not there";

enum Event {
    /// Somebody who has proved nothing asks how much there is to do.
    Count(oneshot::Sender<(u64, u64)>),
    /// And that all of it stops.
    StopAll(oneshot::Sender<()>),
    Joined(Link, String),
    Said(u64, ToKeeper),
    Left(u64),
    Heard(u64, FromWaja),
    Ended(u64, Option<String>),
}

type Events = UnboundedSender<Event>;

/// The keeper of a home, whose socket lies in the folder that ends with `scope`. It ends at once when the
/// home has one.
pub async fn serve(app: &App, scope: &str) -> Result<()> {
    let boot = Boot::read(app).await?;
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
        key: boot.key.clone(),
        version: boot.version.clone(),
        proof: boot.times.proof,
        events: events.clone(),
        unproven: Rc::default(),
    };
    let unproven = door.unproven.clone();
    let listens = spawn_local(accept(listener, Rc::new(door)));
    let mut place = Place::new(dir, boot.times.idle)?;
    let mut host = Host::new(app, boot, events);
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

/// The folder of the socket. When it is moved or removed nobody finds the keeper any more, and the next app
/// starts another one at the same place.
struct Place {
    dir: PathBuf,
    /// The device and the number of the folder.
    id: (u64, u64),
    every: Duration,
    look: Instant,
    /// Whether it was gone the last time.
    gone: bool,
}

impl Place {
    fn new(dir: PathBuf, every: Duration) -> Result<Self> {
        let id = Self::id(&dir)?;
        Ok(Self {
            dir,
            id,
            every,
            look: Instant::now() + every,
            gone: false,
        })
    }

    fn id(dir: &Path) -> Result<(u64, u64)> {
        let folder = std::fs::symlink_metadata(dir)?;
        Ok((folder.dev(), folder.ino()))
    }

    fn is_there(&self) -> bool {
        Self::id(&self.dir).is_ok_and(|id| id == self.id)
    }

    /// Looks from time to time. What was moved may come back, so it is lost when it is gone twice.
    fn is_lost(&mut self, now: Instant) -> bool {
        if self.look > now {
            return false;
        }
        self.look = now + self.every;
        let gone = !self.is_there();
        std::mem::replace(&mut self.gone, gone) && gone
    }
}

// ---- those who come ----

struct Door {
    key: Key,
    version: String,
    proof: Duration,
    events: Events,
    unproven: Rc<Cell<usize>>,
}

/// Counts a connection as long as it has proved nothing.
struct Unproven(Rc<Cell<usize>>);

impl Drop for Unproven {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

async fn accept(listener: UnixListener, door: Rc<Door>) {
    let mut number = 0;
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            // too many files are open, as a rule; that passes
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        if ipc::peer(&stream).is_err() || door.unproven.get() >= UNPROVEN {
            continue;
        }
        door.unproven.set(door.unproven.get() + 1);
        let counted = Unproven(door.unproven.clone());
        number += 1;
        spawn_local(meet(stream, number, door.clone(), counted));
    }
}

async fn meet(stream: UnixStream, number: u64, door: Rc<Door>, unproven: Unproven) {
    let (from, mut to) = stream.into_split();
    let mut lines = Lines::new(from, BEFORE_PROOF);
    let Some((session, version)) = proved(&mut lines, &mut to, &door).await else {
        return;
    };
    drop(unproven);
    lines.allow(SIGNED);
    let session = Rc::new(std::cell::RefCell::new(session));
    let (out, queue) = unbounded_channel();
    let waiting = Rc::new(Cell::new(0));
    let (stay, mut left) = oneshot::channel();
    let link = Link {
        number,
        out,
        waiting: waiting.clone(),
        writer: spawn_local(tell(to, queue, session.clone(), waiting)),
        _stay: stay,
    };
    let _ = door.events.send(Event::Joined(link, version));
    loop {
        let line = tokio::select! {
            biased;
            _ = &mut left => return,
            line = lines.next() => line,
        };
        let signed = match &line {
            Ok(Some(Line::Whole(line))) => signed(&session, line),
            _ => None,
        };
        let Some(line) = signed else { break };
        // an app of a later version may say what cannot be read here
        if let Ok(said) = decode_to_keeper(&line) {
            let _ = door.events.send(Event::Said(number, said));
        }
    }
    let _ = door.events.send(Event::Left(number));
}

/// What is in a line that the app signed; `None` for any other line.
fn signed(session: &std::cell::RefCell<Session>, line: &[u8]) -> Option<String> {
    let line = str::from_utf8(line).ok()?;
    Some(session.borrow_mut().open(line).ok()?.to_string())
}

/// Talks with somebody until it has proved that it has the key, which gives the version of its app.
/// `None` when it did not, or wanted something else.
async fn proved(
    lines: &mut Lines<unix::OwnedReadHalf>,
    to: &mut unix::OwnedWriteHalf,
    door: &Door,
) -> Option<(Session, String)> {
    let until = Instant::now() + door.proof;
    let mut begun: Option<(Session, String)> = None;
    loop {
        let line = match timeout_at(until, lines.next()).await {
            Ok(Ok(Some(Line::Whole(line)))) => line,
            _ => return None,
        };
        let answer = match decode_to_keeper(str::from_utf8(&line).ok()?).ok()? {
            ToKeeper::Status {} => {
                let (working, waiting) = count(door).await?;
                FromKeeper::Status {
                    version: door.version.clone(),
                    working,
                    waiting,
                }
            }
            ToKeeper::StopAll {} => {
                let (stopped, done) = oneshot::channel();
                door.events.send(Event::StopAll(stopped)).ok()?;
                done.await.ok()?; // as long as it takes
                say(to, &FromKeeper::Stopped {}, Instant::now() + FAREWELL).await;
                return None;
            }
            ToKeeper::Hello { version, nonce } if begun.is_none() => {
                let theirs = Hello { version, nonce };
                if !theirs.sound() {
                    return None;
                }
                let mine = Hello::new(&door.version);
                let session = Session::new(&door.key, &theirs, &mine, Side::Keeper);
                let mac = session.proof();
                begun = Some((session, theirs.version));
                FromKeeper::Hello {
                    version: mine.version,
                    nonce: mine.nonce,
                    mac,
                }
            }
            ToKeeper::Proof { mac } => {
                let (session, version) = begun.take()?;
                if session.proves(&mac) {
                    return Some((session, version));
                }
                let (working, waiting) = count(door).await?;
                let refused = FromKeeper::Refused {
                    version: door.version.clone(),
                    working,
                    waiting,
                };
                say(to, &refused, until).await;
                return None;
            }
            _ => return None,
        };
        say(to, &answer, until).await?;
    }
}

async fn count(door: &Door) -> Option<(u64, u64)> {
    let (asked, told) = oneshot::channel();
    door.events.send(Event::Count(asked)).ok()?;
    told.await.ok()
}

/// `None` when it was not taken by then: who proves nothing may also be one who does not listen.
async fn say(to: &mut unix::OwnedWriteHalf, line: &FromKeeper, until: Instant) -> Option<()> {
    let line = encode_from_keeper(line) + "\n";
    timeout_at(until, to.write_all(line.as_bytes())).await.ok()?.ok()
}

/// Signs the lines in their order and sends them, until there are no more.
async fn tell(
    mut to: unix::OwnedWriteHalf,
    mut queue: UnboundedReceiver<String>,
    session: Rc<std::cell::RefCell<Session>>,
    waiting: Rc<Cell<usize>>,
) {
    while let Some(line) = queue.recv().await {
        let sealed = session.borrow_mut().seal(&line) + "\n";
        if to.write_all(sealed.as_bytes()).await.is_err() {
            break; // the reader sees it too
        }
        waiting.set(waiting.get() - line.len());
    }
}

/// The app that is there. When it is dropped nothing more is read of it, and what waits for it is still
/// sent.
struct Link {
    number: u64,
    out: UnboundedSender<String>,
    /// The bytes that wait.
    waiting: Rc<Cell<usize>>,
    writer: JoinHandle<()>,
    _stay: oneshot::Sender<()>,
}

impl Link {
    fn say(&self, line: &FromKeeper) {
        let line = encode_from_keeper(line);
        self.waiting.set(self.waiting.get() + line.len());
        let _ = self.out.send(line);
    }
}

// ---- the chats ----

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
}

impl Chat {
    /// Whether it is there for an app.
    fn there(&self) -> bool {
        matches!(self.doing, Doing::Holds | Doing::Asks(_))
    }

    fn close(&mut self) {
        self.doing = Doing::Closes;
        self.program.close();
    }

    fn stops(&mut self, over: Instant) {
        let until = over.min(Instant::now() + STOPS);
        self.doing = Doing::Stops { until, over };
    }

    fn held(&self, key: u64) -> Held {
        Held {
            key,
            chat: self.open.chat.clone(),
            agent: self.open.agent.clone(),
            cwd: self.open.cwd.clone(),
            every: self.open.every,
            permissions: self.open.permissions.clone(),
            working: self.log.busy(),
            waiting: self.log.waiting(),
            at: self.log.at(),
            last_id: self.log.last_id(),
            generation: self.log.generation(),
            limit: self.limit,
        }
    }
}

/// A message that a chat has to send, with the folder of the chat.
struct Plan {
    round: Round,
    entry: Entry,
    cwd: String,
}

struct Host {
    app: Rc<App>,
    waja: PathBuf,
    env: Vec<(String, String)>,
    version: String,
    times: Times,
    events: Events,
    link: Option<Link>,
    /// Those of links that are gone, which may still have something to send.
    writers: Vec<JoinHandle<()>>,
    chats: BTreeMap<u64, Chat>,
    /// Chats to be opened once the program that has them has ended.
    later: Vec<(u64, OpenChat)>,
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
}

impl Host {
    fn new(app: &App, boot: Boot, events: Events) -> Self {
        let mut env = boot.env;
        env.retain(|(name, _)| name != "WAJA_HOME"); // the chats have the home of the keeper
        env.push(("WAJA_HOME".into(), app.home().display().to_string()));
        Self {
            app: app.rc(),
            waja: app.program().to_path_buf(),
            env,
            version: boot.version,
            times: boot.times,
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
            kept: Kept::read(app.home()),
            plans: Vec::new(),
            look: Instant::now(),
        }
    }

    fn say(&self, line: &FromKeeper) {
        if let Some(link) = &self.link {
            link.say(line);
        }
    }

    fn take(&mut self, event: Event) {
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
            Event::Left(from) if self.is_there(from) => self.hang_up(),
            Event::Said(..) | Event::Left(_) => {}
            Event::Heard(key, line) => self.hear(key, line),
            Event::Ended(key, said) => self.ended(key, said),
        }
    }

    /// How many chats work, and how many questions wait.
    fn count(&self) -> (u64, u64) {
        let working = self.chats.values().filter(|chat| chat.log.busy() || chat.runs).count();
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
        self.retires = version != self.version;
        // one that is about to end says so, and the link starts the next one
        if !(self.ends || self.retires && self.chats.is_empty()) {
            self.say(&FromKeeper::Welcome {
                version: self.version.clone(),
                chats: self.held(),
            });
            self.others_changed();
        }
    }

    /// Whether anything has changed since the last time in what the app sees of the chats that it has no
    /// number for.
    fn others_changed(&mut self) -> bool {
        let mut changed = false;
        for (key, chat) in &mut self.chats {
            let now = (chat.number.is_none() && chat.there()).then(|| chat.held(*key));
            if now != chat.told {
                // one that it has attached to since is no news
                changed |= now.is_some() || !chat.there();
                chat.told = now;
            }
        }
        changed
    }

    fn held(&self) -> Vec<Held> {
        let there = self.chats.iter().filter(|(_, chat)| chat.there());
        there.map(|(key, chat)| chat.held(*key)).collect()
    }

    /// The app is gone, or another one has taken its place. The work goes on.
    fn hang_up(&mut self) {
        if let Some(link) = self.link.take() {
            self.writers.retain(|writer| !writer.is_finished());
            self.writers.push(link.writer);
        }
        self.later.clear();
        self.retires = false; // nobody would start the next one
        for chat in self.chats.values_mut() {
            chat.number = None;
            chat.look = Instant::now();
        }
    }

    fn obey(&mut self, line: ToKeeper) {
        match line {
            ToKeeper::List {} => self.say(&FromKeeper::Chats(self.held())),
            ToKeeper::Open(open) => self.open(open),
            ToKeeper::Attach { number, key, at } => self.attach(number, key, at),
            ToKeeper::Chat { number, line } => {
                if let Some(chat) = self.numbered(number) {
                    // it has an answer by now
                    let late = matches!(line, ToWaja::Answer { id, .. } if !chat.log.asks(id));
                    if !late {
                        chat.log.sent(&line);
                        chat.program.send(encode_to(&line));
                    }
                }
            }
            ToKeeper::Close { number } => {
                if let Some(chat) = self.numbered(number) {
                    chat.close();
                }
            }
            ToKeeper::Detach {} => self.hang_up(),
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
            ToKeeper::Settings(_) | ToKeeper::Hello { .. } | ToKeeper::Proof { .. } | ToKeeper::Unknown(_) => {}
        }
    }

    /// The chat that the app has this number for, as long as it is there.
    fn numbered(&mut self, number: u64) -> Option<&mut Chat> {
        self.chats
            .values_mut()
            .find(|chat| chat.number == Some(number) && chat.there())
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
        for line in &said {
            self.say(line);
        }
        if let Some(why) = limit {
            self.say(&FromKeeper::Limit { number, why });
        }
        self.say(&FromKeeper::Caught { number });
    }

    // ---- the chats ----

    fn open(&mut self, open: OpenChat) {
        let closes = |chat: &Chat| !chat.there() && open.chat.is_some() && chat.open.chat == open.chat;
        if self.chats.values().any(closes) {
            let link = self.link.as_ref().map_or(0, |link| link.number);
            return self.later.push((link, open));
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
        };
        self.chats.insert(key, chat);
        Ok(())
    }

    fn hear(&mut self, key: u64, line: FromWaja) {
        let Some(chat) = self.chats.get_mut(&key) else { return };
        if let FromWaja::Reply { id, output, code } = &line
            && *id > OWN
        {
            match chat.doing {
                Doing::Asks(asked) if asked == *id => {
                    chat.doing = Doing::Holds;
                    chat.runs = *code != 0 || something_runs(output);
                    chat.look = Instant::now() + self.times.idle;
                    let wanted = self.link.is_some() && !self.retires || chat.awaits;
                    if !chat.runs && !chat.log.busy() && !wanted {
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
                    self.kept.sends(id, &LastRound { at, tokens: 0 });
                    self.look = Instant::now();
                }
            }
            FromWaja::Turn { why, .. } => {
                chat.round = (*why == Why::Schedule).then(|| self.app.now());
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
        if let Some(number) = chat.number {
            self.say(&FromKeeper::Chat { number, line });
        }
    }

    fn ended(&mut self, key: u64, said: Option<String>) {
        let Some(chat) = self.chats.remove(&key) else { return };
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
        for (link, open) in std::mem::take(&mut self.later) {
            if self.is_there(link) {
                self.open(open); // which may have to wait for another one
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

    /// Reads what the chats have to send, opens those whose time comes, and tells those whose time has come.
    fn rounds(&mut self, now: Instant) {
        let app = self.app.clone();
        let time = app.now();
        self.kept.forget(|id| chat::stored(&app, id).is_ok());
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
        let wait = self.clock.next(&rounds, time).map(|at| at.abs_diff(time));
        self.look = now + wait.map_or(LOOK, |seconds| LOOK.min(Duration::from_secs(seconds)));
    }

    fn all_rounds(&self) -> Vec<Round> {
        self.plans.iter().map(|plan| plan.round.clone()).collect()
    }

    /// The chats that are open here, and those whose round comes and that something else has open.
    fn states(&self, rounds: &[Round], time: i64) -> Vec<State> {
        let here = self.chats.values().filter_map(|chat| {
            Some(State {
                chat: chat.open.chat.clone()?,
                working: chat.log.busy() || !chat.there(),
                waiting: chat.log.waiting() > 0,
                begun_by_keeper: chat.round.is_some(),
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
    fn end(&mut self, terminals: bool) {
        if !self.ends {
            self.stopper = self.link.as_ref().map(|link| link.number);
        }
        self.ends = true;
        self.later.clear();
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
    fn pass(&mut self, now: Instant) {
        if let Some(link) = &self.link
            && link.waiting.get() > BEHIND
        {
            link.writer.abort();
            self.hang_up();
        }
        let begins = !self.ends && !self.retires;
        if begins && self.look <= now {
            self.rounds(now);
        }
        let leaves = self.link.is_none() || self.retires;
        for chat in self.chats.values_mut() {
            let awaits = chat.awaits && begins;
            match chat.doing {
                Doing::Holds if leaves && !awaits && !chat.log.busy() && chat.look <= now => {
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
        let rounds = self.clock.goes_on(&self.all_rounds());
        match self.link.is_none() && self.chats.is_empty() && !rounds {
            true => _ = self.idle.get_or_insert(now),
            false => self.idle = None,
        }
    }

    /// When there is something to be done without anything happening.
    fn next(&self) -> Instant {
        let begins = !self.ends && !self.retires;
        let leaves = self.link.is_none() || self.retires;
        let chats = self.chats.values().filter_map(|chat| match chat.doing {
            Doing::Holds if leaves && !(chat.awaits && begins) && !chat.log.busy() => Some(chat.look),
            Doing::Stops { until, .. } => Some(until),
            Doing::Kills { over, .. } => Some(over),
            _ => None,
        });
        let idle = self.idle.map(|since| since + self.times.idle);
        let far = Instant::now() + Duration::from_secs(24 * 60 * 60);
        let look = begins.then_some(self.look);
        chats.chain(idle).chain(look).min().unwrap_or(far)
    }

    fn over(&self, now: Instant) -> bool {
        let idle = self.idle.is_some_and(|since| since + self.times.idle <= now);
        self.chats.is_empty() && (self.ends || self.retires || idle)
    }

    /// Tells all who wait for it that the keeper has ended. What is given ends when they have been told.
    fn farewell(mut self) -> Vec<JoinHandle<()>> {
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
