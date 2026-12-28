//! The way to `waja` through the keeper, which holds the chats and goes on with them when the app is gone.
//! The app talks with it through one child, the link. The short commands are programs of their own as ever,
//! and so is each chat while there is no keeper. See [`rooms`] for the rooms.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use waja_app::language::Language;
use waja_app::port::{Call, ConnectApp, Done, Incoming, Link, Open, Port, RoomsIn, Secret, Sink, Tie, Tied};
use waja_app::words;
use waja_protocol::ToWaja;
use waja_protocol::keeper::{
    FromKeeper, KeeperSettings, OpenChat, Rights, ToKeeper, decode_from_keeper, encode_to_keeper,
};

use crate::native::{Denied, Key, Native};
use crate::process::{Closing, GRACE, Lines, MOST, Processes, Program, not_started, spawn, write};
use rooms::{Inside, TellRooms};

mod rooms;

/// A link that ends twice within this time is not started a third time.
const AGAIN: Duration = Duration::from_secs(60);
/// How often it is looked how much a keeper that does not know this app still has to do.
const LOOK: Duration = Duration::from_secs(10);
/// How long the app waits, when it hangs up, until all that it said is on its way.
const FLUSH: Duration = Duration::from_secs(2);
/// How long it waits, when it hangs up, for a keeper that is about to come and that a chat waits for.
const COMES: Duration = Duration::from_secs(3);
/// How long the link may take to tell that the keeper is there, when that is all it is started for.
const START: Duration = Duration::from_secs(25);
/// How long the program that runs the rooms has beyond [`GRACE`], which each of its chats has.
const LEAVES: Duration = Duration::from_secs(2);
/// How long a command of the keeper may take: it ends its chats before it answers.
const COMMAND: Duration = Duration::from_secs(40);
/// How long the user has to answer whether Waja may notify, and how often it is looked whether they have.
const ANSWER: Duration = Duration::from_secs(120);
const ANSWERED: Duration = Duration::from_millis(300);
/// What stands around the line of a chat.
const AROUND: usize = 1024;

type Tell = Arc<dyn Fn(Tied) + Send + Sync>;
/// How many chats work, and how many questions wait.
type Counts = (u64, u64);

pub struct Keeper(Arc<Shared>);

struct Shared {
    processes: Processes,
    /// `None` in a build that never has a keeper.
    native: Option<Native>,
    /// The program of the app, which the keeper calls when there is something to tell.
    app: PathBuf,
    /// Whether the user has answered the system about notifications.
    answered: AtomicBool,
    now: Mutex<Now>,
    /// Something has changed that the thread waits for.
    changed: Condvar,
}

struct Now {
    settings: KeeperSettings,
    /// What a chat may do that the app would open now, once that is known.
    rights: Option<Rights>,
    tell: Option<Tell>,
    stands: Stands,
    /// The way to the thread that writes to the link.
    lines: Option<Sender<Option<String>>>,
    /// Tells when that thread has written all.
    flushed: Option<Receiver<()>>,
    chats: BTreeMap<u64, Way>,
    /// The number of the last chat.
    last: u64,
    /// The user wants all of it to end.
    stops: bool,
    /// What was told last of how the app stands to the keeper.
    tie: Tie,
    /// Whether the keeper runs rooms.
    has_rooms: bool,
    /// Whether it follows what is set for a room.
    has_room_settings: bool,
    /// The program that runs them for this app alone.
    inside: Option<Inside>,
    tell_rooms: Option<TellRooms>,
    /// What was told last of who runs them.
    told_in: Option<RoomsIn>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stands {
    /// Nobody knows yet whether there will be a keeper.
    Begins,
    Kept,
    /// Each chat is a program of the app.
    Apart,
    /// The app is about to end, and has nothing more to say.
    Left,
}

/// How a chat is reached.
enum Way {
    /// It waits until that is known.
    Waits {
        open: Box<Open>,
        sink: Sink,
        said: Vec<ToWaja>,
        closes: bool,
    },
    Kept {
        sink: Sink,
        closes: bool,
        /// Whether the one that runs the rooms of the app alone has it, and not the keeper.
        inside: bool,
    },
    Runs(Box<dyn Link>),
}

/// Why a link has ended, or did not begin.
enum End {
    Left,
    /// The keeper has another key, or the app is not given the one that it has.
    Refused(Counts),
    /// Another app has taken its place.
    Replaced,
    Broken {
        /// Whether the keeper was there.
        met: bool,
    },
}

impl Keeper {
    /// Nothing begins before [`Port::watch`].
    pub fn new(processes: Processes, native: Native, app: PathBuf, settings: KeeperSettings) -> Keeper {
        Keeper::with(processes, Some(native), app, settings)
    }

    /// For a build that gets no key: each chat is a program of the app, and the rooms are another one.
    pub fn without(processes: Processes, settings: KeeperSettings) -> Keeper {
        Keeper::with(processes, None, PathBuf::new(), settings)
    }

    fn with(processes: Processes, native: Option<Native>, app: PathBuf, settings: KeeperSettings) -> Keeper {
        let stands = match &native {
            Some(_) => Stands::Begins,
            None => Stands::Apart,
        };
        Keeper(Arc::new(Shared {
            processes,
            native,
            app,
            answered: AtomicBool::new(false),
            now: Mutex::new(Now {
                settings,
                rights: None,
                tell: None,
                stands,
                lines: None,
                flushed: None,
                chats: BTreeMap::new(),
                last: 0,
                stops: false,
                tie: Tie::Alone,
                has_rooms: false,
                has_room_settings: false,
                inside: None,
                tell_rooms: None,
                told_in: None,
            }),
            changed: Condvar::new(),
        }))
    }

    /// Sees to it that the keeper runs, without a chat and without an app. It blocks until that is so.
    pub fn start(&self) -> bool {
        let shared = &self.0;
        let Ok(key) = shared.key() else { return false };
        let Ok(mut program) = shared.program(key, true) else {
            return false;
        };
        let until = Instant::now() + START;
        let (mut lines, mut there) = (Lines::new(MOST), false);
        program.listen(
            || Some(until),
            |bytes| {
                lines.take(bytes, |line| {
                    let line = str::from_utf8(line).ok().and_then(|line| decode_from_keeper(line).ok());
                    there |= matches!(line, Some(FromKeeper::Status { .. }));
                });
            },
        );
        there
    }
}

impl Port for Keeper {
    fn may_have_keeper(&self) -> bool {
        self.0.native.is_some()
    }

    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String> {
        let mut now = self.0.now();
        let number = now.number();
        if now.stands == Stands::Kept {
            if open.rooms && !now.has_rooms {
                return Err(words::ROOMS_AFTER_OLDER.into());
            }
            now.say(&opens(number, open));
            now.chats.insert(number, Way::kept(sink, false));
            return Ok(self.0.link(number));
        }
        let begins = now.stands == Stands::Begins;
        let (said, closes) = (vec![], false);
        now.chats.insert(
            number,
            Way::Waits {
                open: Box::new(open),
                sink,
                said,
                closes,
            },
        );
        drop(now);
        if !begins {
            self.0.runs(number)?;
        }
        Ok(self.0.link(number))
    }

    fn call(&self, call: Call, cwd: &str, done: Done) {
        self.0.processes.call(call, cwd, done);
    }

    fn connect_app(
        &self,
        order: ConnectApp,
        cwd: &str,
        visit: Box<dyn FnOnce(String) + Send>,
        done: Done,
    ) -> Option<Box<dyn Send>> {
        self.0.processes.connect_app(order, cwd, visit, done)
    }

    fn watch(&self, tell: Tell) {
        self.0.now().tell = Some(tell);
        if self.0.native.is_none() {
            return;
        }
        let shared = self.0.clone();
        if spawn(move || shared.run()).is_err() {
            self.0.apart(Tie::Alone);
        }
    }

    fn attach(&self, key: u64, at: Option<u64>, sink: Sink) -> Result<Box<dyn Link>, String> {
        let mut now = self.0.now();
        let inside = now.stands == Stands::Apart && now.inside.is_some();
        if now.stands != Stands::Kept && !inside {
            return Err(String::new()); // that nobody holds it any more was told
        }
        let number = now.number();
        now.say_where(inside, &ToKeeper::Attach { number, key, at });
        now.chats.insert(number, Way::kept(sink, inside));
        Ok(self.0.link(number))
    }

    fn watch_rooms(&self, tell: TellRooms) {
        self.0.now().tell_rooms = Some(tell);
        self.0.tell_rooms_in();
    }

    fn room(&self, order: &ToKeeper) -> Result<(), String> {
        self.0.room(order)
    }

    fn hang_up(&self) {
        self.0.leave(None);
    }

    fn stop_all(&self) {
        let mut now = self.0.now();
        now.stops = true;
        now.say(&ToKeeper::StopAll {});
        self.0.changed.notify_all();
    }

    fn end(&self) {
        self.0.leave(Some(&ToKeeper::End {}));
    }

    fn keep(&self, settings: &KeeperSettings) {
        let mut now = self.0.now();
        now.settings = settings.clone();
        now.say_all(&ToKeeper::Settings(settings.clone()));
    }

    fn allows(&self, rights: &Rights) {
        let mut now = self.0.now();
        if now.rights.as_ref() != Some(rights) {
            now.rights = Some(rights.clone());
            now.say_all(&ToKeeper::Rights(rights.clone()));
        }
    }

    fn login(&self, on: Option<bool>, told: Box<dyn FnOnce(Result<bool, String>) + Send>) {
        let shared = self.0.clone();
        let _ = spawn(move || {
            if let Some(native) = &shared.native {
                told(native.login(on));
            }
        });
    }

    fn ask_to_notify(&self, answered: Box<dyn FnOnce() + Send>) -> bool {
        if self.0.native.is_none() || self.0.answered.load(Ordering::Relaxed) {
            return false;
        }
        let shared = self.0.clone();
        let asks = move || {
            let Some(native) = &shared.native else { return };
            native.ask_to_notify();
            let until = Instant::now() + ANSWER;
            while !native.notify_answered() && Instant::now() < until {
                thread::sleep(ANSWERED);
            }
            shared.answered.store(true, Ordering::Relaxed);
            answered();
        };
        spawn(asks).is_ok()
    }

    fn schedules_changed(&self) {
        self.0.now().say(&ToKeeper::Schedules {});
    }

    fn follow_up(&self, cwd: &str, user: &str, answer: &str, done: Done) -> bool {
        self.0.processes.follow_up(cwd, user, answer, done)
    }

    fn title(&self, cwd: &str, user: &str, done: Done) -> bool {
        self.0.processes.title(cwd, user, done)
    }

    fn draft_agent(&self, cwd: &str, name: &str, job: &str, done: Done) -> bool {
        self.0.processes.draft_agent(cwd, name, job, done)
    }
}

impl Now {
    fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Says something to the keeper, if there is one.
    fn say(&self, what: &ToKeeper) {
        if self.stands == Stands::Kept
            && let Some(lines) = &self.lines
        {
            let _ = lines.send(Some(encode_to_keeper(what) + "\n"));
        }
    }

    /// Says it to the one that holds a chat.
    fn say_where(&self, inside: bool, what: &ToKeeper) {
        match &self.inside {
            Some(runs) if inside => runs.say(what),
            _ if inside => {}
            _ => self.say(what),
        }
    }

    fn say_all(&self, what: &ToKeeper) {
        self.say(what);
        self.say_where(true, what);
    }
}

impl Way {
    fn kept(sink: Sink, inside: bool) -> Way {
        Way::Kept {
            sink,
            closes: false,
            inside,
        }
    }
}

fn opens(number: u64, open: Open) -> ToKeeper {
    ToKeeper::Open(OpenChat {
        number,
        chat: open.chat,
        agent: open.agent,
        cwd: open.cwd,
        every: open.every,
        permissions: open.permissions,
    })
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn link(self: &Arc<Self>, number: u64) -> Box<dyn Link> {
        let shared = self.clone();
        Box::new(Chat { number, shared })
    }

    /// Tells how the app stands to the keeper. Nothing is locked while it is told.
    fn tell(&self, tied: Tied) {
        let tell = self.now().tell.clone();
        if let Some(tell) = tell {
            tell(tied);
        }
    }

    // ---- the thread ----

    /// Keeps a link to the keeper as long as that is of use.
    fn run(self: Arc<Self>) {
        let answered = self.native.as_ref().is_some_and(Native::notify_answered);
        self.answered.store(answered, Ordering::Relaxed);
        let mut broke: Option<Instant> = None;
        loop {
            let end = match self.key() {
                Ok(key) => self.serve(key),
                Err(why) => why,
            };
            let (counts, foreign) = match end {
                End::Left => return,
                End::Replaced => return self.apart(Tie::Alone),
                End::Refused(counts) => (counts, true),
                End::Broken { met: true } if broke.is_none_or(|at| at.elapsed() >= AGAIN) => {
                    broke = Some(Instant::now());
                    continue;
                }
                End::Broken { .. } => match self.counts() {
                    // it goes on all the same, and the user has to know that
                    Ok(Some(counts)) => (counts, false),
                    _ => return self.apart(Tie::Alone),
                },
            };
            if !self.outlasts(counts, foreign) {
                return;
            }
        }
    }

    /// The key of the keeper of this home, or why there is no use in a link.
    fn key(&self) -> Result<Key, End> {
        let home = home(self.processes.starts().1);
        let none = End::Broken { met: false };
        let Some(native) = &self.native else { return Err(none) };
        match native.key(&home, false) {
            Ok(key) => return Ok(key),
            Err(Denied::Now) => return Err(none), // it may be a good one, so it stays, and so does its keeper
            Err(Denied::Foreign) => {}
        }
        match self.counts() {
            Ok(Some(counts)) => Err(End::Refused(counts)),
            // nothing is lost with a key that opens nothing
            Ok(None) => native.key(&home, true).map_err(|_| none),
            Err(_) => Err(none),
        }
    }

    /// Asks as anybody may, without a key. `None` when no keeper runs.
    fn counts(&self) -> Result<Option<Counts>, String> {
        self.command("status").map(|said| counts(&said))
    }

    fn command(&self, what: &str) -> Result<String, String> {
        self.processes.run_command(&["keeper", what], None, "/", false, COMMAND)
    }

    /// How the keeper is set, as the first line of a program has it.
    fn settings(&self) -> Value {
        let settings = encode_to_keeper(&ToKeeper::Settings(self.now().settings.clone()));
        let settings: Value = serde_json::from_str(&settings).unwrap_or_default();
        settings["settings"].clone()
    }

    /// The link, started with a first line that holds the key. It is in no argument and no variable.
    fn program(&self, key: Key, only_start: bool) -> Result<Program, String> {
        let env = self.processes.starts().1;
        let rest = json!({
            "env": env,
            "app": self.app,
            "settings": self.settings(),
            "only_start": only_start,
        })
        .to_string();
        let secret = key.secret.reveal();
        let mut boot = String::with_capacity(rest.len() + secret.len() + 16);
        boot.extend([r#"{"key":""#, secret, r#"","#, &rest[1..], "\n"]);
        let boot = Secret::new(boot);
        let program = Program::start(&key.waja, &["--keeper-link"], env, Path::new("/"))?;
        let mut input = &*program.input;
        input.write_all(boot.reveal().as_bytes()).map_err(not_started)?;
        Ok(program)
    }

    /// Goes on with a link until that has ended.
    fn serve(self: &Arc<Self>, key: Key) -> End {
        let Ok(mut program) = self.program(key, false) else {
            return End::Broken { met: false };
        };
        let (lines, queue) = mpsc::channel();
        let (tells, flushed) = mpsc::channel();
        let closing = Closing::default();
        let (input, closes) = (program.input.clone(), closing.clone());
        let writes = spawn(move || {
            write(&input, queue, &closes);
            closes.get_or_init(Instant::now); // from now on it is to end
            let _ = tells.send(());
        });
        if writes.is_err() {
            return End::Broken { met: false };
        }
        {
            let mut now = self.now();
            (now.lines, now.flushed) = (Some(lines), Some(flushed));
        }
        let (mut end, mut met) = (None, false);
        let mut said = Lines::new(MOST + AROUND);
        let mut hear = |line: &[u8]| {
            let line = str::from_utf8(line).ok().and_then(|line| decode_from_keeper(line).ok());
            let Some(line) = line else { return };
            met |= matches!(line, FromKeeper::Welcome { .. });
            if let Some(why) = self.hears(line) {
                end = Some(why);
                closing.get_or_init(Instant::now);
            }
        };
        program.listen(
            || closing.get().map(|since| *since + GRACE),
            |bytes| said.take(bytes, &mut hear),
        );
        said.end(&mut hear);
        drop(program);
        let (gone, left) = {
            let mut now = self.now();
            (now.lines, now.flushed) = (None, None);
            if now.stands == Stands::Kept {
                now.stands = Stands::Begins;
            }
            (now.gone(false), now.stands == Stands::Left)
        };
        for sink in gone {
            sink(Incoming::Gone { said: None });
        }
        if met && !left {
            self.rooms_end();
        }
        match end {
            _ if left => End::Left,
            Some(end) => end,
            None => End::Broken { met },
        }
    }

    /// The keeper tells something. When the link has nothing more to do for it, why.
    fn hears(&self, line: FromKeeper) -> Option<End> {
        match line {
            FromKeeper::Welcome {
                chats,
                rooms,
                room_settings,
                ..
            } => {
                self.now().has_room_settings = room_settings;
                let Some(refused) = self.now().begins(rooms) else {
                    return Some(End::Left);
                };
                for sink in refused {
                    let said = Some(words::ROOMS_AFTER_OLDER.into());
                    sink(Incoming::Gone { said });
                }
                self.changed.notify_all();
                self.tell(Tied {
                    tie: Tie::Kept,
                    held: chats,
                });
                self.tell_rooms_in();
            }
            FromKeeper::Chats(held) => self.tell(Tied { tie: Tie::Kept, held }),
            FromKeeper::Refused { working, waiting, .. } => return Some(End::Refused((working, waiting))),
            FromKeeper::Replaced {} => return Some(End::Replaced),
            FromKeeper::Stopped {} => {
                let mut now = self.now();
                if std::mem::take(&mut now.stops) {
                    now.stands = Stands::Left;
                    return Some(End::Left);
                }
                return Some(End::Broken { met: true });
            }
            // the link has told what became of the chats, and looks for the next keeper
            FromKeeper::Retired {} => {}
            // it ends now, and what it was to say is only what its end says too
            FromKeeper::Failed { .. } => {}
            FromKeeper::Status { .. } | FromKeeper::Hello { .. } | FromKeeper::Unknown(_) => {}
            line => self.passes_on(line),
        }
        None
    }

    /// What is told of a chat or of the rooms, in the same way by the keeper and by the program of the app.
    fn passes_on(&self, line: FromKeeper) {
        match line {
            FromKeeper::Chat { number, line } => self.says(number, Incoming::Message(line)),
            FromKeeper::Sent { number, line } => self.says(number, Incoming::Sent(line)),
            FromKeeper::Caught { number, worked } => {
                let worked = worked.map(|worked| Duration::from_millis(worked).as_secs_f64());
                self.says(number, Incoming::Caught { worked });
            }
            FromKeeper::Limit { number, why } => self.says(number, Incoming::Limit(why)),
            FromKeeper::Moved { number, at } => self.lets_go(number, Incoming::Moved { at }),
            FromKeeper::Gone { number, said } => self.lets_go(number, Incoming::Gone { said }),
            line => self.tells_of_rooms(line),
        }
    }

    fn says(&self, number: u64, what: Incoming) {
        let sink = match self.now().chats.get(&number) {
            Some(Way::Kept { sink, .. }) => sink.clone(),
            _ => return,
        };
        sink(what);
    }

    /// The last thing that the keeper tells of a chat under this number. What the app does with the link of
    /// it from then on is nothing for the keeper.
    fn lets_go(&self, number: u64, what: Incoming) {
        let way = self.now().chats.remove(&number);
        if let Some(Way::Kept { sink, .. }) = way {
            sink(what);
        }
    }

    /// Waits until a keeper that nobody can talk with is gone. It goes on as long as it has something to do,
    /// until the user stops it. One whose key is a good one, or may be, is asked again after some time. False
    /// when the app is about to end.
    fn outlasts(self: &Arc<Self>, counts: Counts, foreign: bool) -> bool {
        let (mut left, mut waited) = (Some(counts), false);
        loop {
            let stops = std::mem::take(&mut self.now().stops);
            // one that never lets the app in and has nothing to do is only in the way of the next one
            if stops || (foreign && left == Some((0, 0))) {
                let _ = self.command("stop");
                left = self.counts().unwrap_or(left);
            }
            if (left.is_none() || (waited && !foreign)) && self.now().begins_again() {
                return true;
            }
            self.apart(match left {
                Some((working, waiting)) => Tie::Refused { working, waiting },
                None => Tie::Alone,
            });
            let now = self.now();
            if now.stands == Stands::Left {
                return false;
            }
            if now.stops {
                drop(now); // it is locked for as long as it is there
            } else {
                drop(self.changed.wait_timeout(now, LOOK));
            }
            waited = true;
            left = self.counts().unwrap_or(left);
        }
    }

    /// From now on each chat is a program of the app, with those that have waited.
    fn apart(self: &Arc<Self>, tie: Tie) {
        let (waiting, held) = {
            let mut now = self.now();
            if now.stands == Stands::Left {
                return;
            }
            now.tie = tie;
            // what is opened when they are apart already is on its way
            let already = std::mem::replace(&mut now.stands, Stands::Apart) == Stands::Apart;
            let waits = |way: &Way| !already && matches!(way, Way::Waits { .. });
            let waiting = now.chats.iter().filter(|(_, way)| waits(way));
            let waiting = waiting.map(|(number, _)| *number).collect::<Vec<_>>();
            let held = now.inside.as_ref().map(|inside| inside.held.clone());
            (waiting, held.unwrap_or_default())
        };
        self.changed.notify_all();
        self.tell(Tied { tie, held });
        self.tell_rooms_in();
        for number in waiting {
            let sink = match self.now().chats.get(&number) {
                Some(Way::Waits { sink, .. }) => sink.clone(),
                _ => continue,
            };
            if let Err(why) = self.runs(number) {
                sink(Incoming::Gone { said: Some(why) });
            }
        }
    }

    /// Opens a chat that has waited as a program of the app.
    fn runs(self: &Arc<Self>, number: u64) -> Result<(), String> {
        let (open, sink) = match self.now().chats.get(&number) {
            Some(Way::Waits { open, sink, .. }) => (open.clone(), sink.clone()),
            _ => return Ok(()),
        };
        if open.rooms {
            return self.runs_inside(number);
        }
        let shared = Arc::downgrade(self);
        let link = self.processes.open(
            *open,
            Arc::new(move |what| {
                let gone = matches!(what, Incoming::Gone { .. });
                sink(what);
                if let Some(shared) = shared.upgrade().filter(|_| gone) {
                    let way = shared.now().chats.remove(&number);
                    drop(way); // it has nothing to close any more
                    shared.changed.notify_all();
                }
            }),
        );
        let mut now = self.now();
        // it may have ended by now
        let Some(Way::Waits { said, closes, .. }) = now.chats.remove(&number) else {
            return Ok(());
        };
        let link = link?;
        said.iter().for_each(|message| link.send(message));
        if closes {
            link.close();
        }
        now.chats.insert(number, Way::Runs(link));
        Ok(())
    }

    /// The app is about to end. What it has said is on its way when this returns.
    fn leave(&self, last: Option<&ToKeeper>) {
        let flushed = {
            let mut now = self.now();
            let until = Instant::now() + COMES;
            // what they have sent is not lost only because the keeper is late
            while last.is_none() && now.stands == Stands::Begins && now.waits() {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let waited = self.changed.wait_timeout(now, left);
                now = waited.unwrap_or_else(PoisonError::into_inner).0;
            }
            if let Some(last) = last {
                now.say(last);
            }
            let kept = now.stands == Stands::Kept;
            now.stands = Stands::Left;
            now.chats.retain(|_, way| matches!(way, Way::Runs(_)));
            if let Some(inside) = &now.inside {
                inside.close();
            }
            let lines = now.lines.take();
            if let Some(lines) = lines.filter(|_| kept) {
                let _ = lines.send(None);
            }
            self.changed.notify_all();
            now.flushed.take()
        };
        if let Some(flushed) = flushed {
            let _ = flushed.recv_timeout(FLUSH);
        }
    }
}

impl Now {
    /// Whether a chat waits until it is known how it is reached.
    fn waits(&self) -> bool {
        self.chats.values().any(|way| matches!(way, Way::Waits { .. }))
    }

    /// Another link is tried. Not as long as a chat is a program of the app: it would end with the app
    /// although the user was told that the work goes on.
    fn begins_again(&mut self) -> bool {
        let runs = self.chats.values().any(|way| matches!(way, Way::Runs(_)));
        let begun = self.stands == Stands::Apart && self.waits();
        if self.stands == Stands::Left || runs || begun {
            return false;
        }
        // the same with the rooms: they end first, and only once nothing goes on there
        if let Some(inside) = &self.inside {
            let used = |way: &Way| matches!(way, Way::Kept { inside: true, .. });
            if inside.rests() && !self.chats.values().any(used) {
                inside.close();
            }
            return false;
        }
        self.stands = Stands::Begins;
        true
    }

    /// The keeper is there, and gets the chats that have waited for it. Those that it cannot have are told.
    /// `None` when the app is about to end.
    fn begins(&mut self, rooms: bool) -> Option<Vec<Sink>> {
        if self.stands == Stands::Left {
            return None;
        }
        let mut refused = vec![];
        (self.stands, self.tie, self.has_rooms) = (Stands::Kept, Tie::Kept, rooms);
        // the link told it only to a keeper that it has started
        self.say(&ToKeeper::Settings(self.settings.clone()));
        if let Some(rights) = &self.rights {
            self.say(&ToKeeper::Rights(rights.clone()));
        }
        for (number, way) in std::mem::take(&mut self.chats) {
            let way = match way {
                Way::Waits { open, sink, .. } if open.rooms && !rooms => {
                    refused.push(sink);
                    continue;
                }
                Way::Waits {
                    open,
                    sink,
                    said,
                    closes,
                } => {
                    self.say(&opens(number, *open));
                    for line in said {
                        self.say(&ToKeeper::Chat { number, line });
                    }
                    if closes {
                        self.say(&ToKeeper::Close { number });
                    }
                    let inside = false;
                    Way::Kept { sink, closes, inside }
                }
                way => way,
            };
            self.chats.insert(number, way);
        }
        Some(refused)
    }

    /// Those whose chat has ended with the keeper, or with the program that runs the rooms of the app.
    fn gone(&mut self, with: bool) -> Vec<Sink> {
        let mut gone = vec![];
        self.chats.retain(|_, way| match way {
            Way::Kept { sink, inside, .. } if *inside == with => {
                gone.push(sink.clone());
                false
            }
            _ => true,
        });
        gone
    }
}

/// A chat, as the app holds it.
struct Chat {
    number: u64,
    shared: Arc<Shared>,
}

impl Link for Chat {
    fn send(&self, message: &ToWaja) {
        let mut now = self.shared.now();
        match now.chats.get_mut(&self.number) {
            Some(Way::Waits { said, .. }) => said.push(message.clone()),
            Some(Way::Runs(link)) => link.send(message),
            Some(Way::Kept {
                closes: false, inside, ..
            }) => {
                let (inside, number, line) = (*inside, self.number, message.clone());
                now.say_where(inside, &ToKeeper::Chat { number, line });
            }
            _ => {}
        }
    }

    fn close(&self) {
        let mut now = self.shared.now();
        let (closed, inside) = match now.chats.get_mut(&self.number) {
            Some(Way::Waits { closes, .. }) => {
                *closes = true;
                return;
            }
            Some(Way::Runs(link)) => return link.close(),
            Some(Way::Kept { closes, inside, .. }) => (std::mem::replace(closes, true), *inside),
            None => return,
        };
        if !closed {
            now.say_where(inside, &ToKeeper::Close { number: self.number });
        }
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.close();
    }
}

/// Reads what `waja keeper status` prints.
fn counts(said: &str) -> Option<Counts> {
    let (_, counts) = said.rsplit_once(": ")?;
    let (working, waiting) = counts.split_once(", ")?;
    let number = |text: &str, word: &str| text.strip_suffix(word)?.trim().parse().ok();
    Some((number(working, "working")?, number(waiting, "waiting")?))
}

/// The real path of the home that programs with this environment use. It is the name of the key.
fn home(env: &[(String, String)]) -> String {
    let of = |name: &str| {
        env.iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| PathBuf::from(value))
    };
    let home = of("WAJA_HOME")
        .or_else(|| Some(of("HOME")?.join(".waja")))
        .unwrap_or_default();
    let real = home.canonicalize().or_else(|_| {
        // before the first use there is none
        let folder = home.parent().unwrap_or(Path::new("/")).canonicalize()?;
        std::io::Result::Ok(folder.join(home.file_name().unwrap_or_default()))
    });
    real.unwrap_or(home).display().to_string()
}

/// What a notification says. It names no chat, as it may be read by anyone who sees the screen.
pub fn note(language: Language, waiting: u64, done: u64) -> Option<String> {
    let waits = (waiting > 0).then(|| language.wait_for_you(waiting));
    let done = (done > 0).then(|| language.are_done(done));
    let all: Vec<String> = waits.into_iter().chain(done).collect();
    (!all.is_empty()).then(|| all.join(" · "))
}
