//! Where everything that happens meets: what `waja` says, what the user does and what time it is.
//! It goes into the shell and into the hands, and what is to be done comes out. The desk does itself
//! what concerns `waja`; what concerns the screen it gives back, so it needs none.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread;

use waja_app::card::{Card, card};
use waja_app::chat::Slot;
use waja_app::island::{Hands, Island, LEAVE, Touch, is_open, island, until};
use waja_app::port::{Incoming, Link, Port, RoomNews};
use waja_app::shell::{Action, Effect, Event, Places, Settings, Shell};
use waja_app::views::island::{FOLD, Shown};
use waja_app::words;
use waja_protocol::keeper::ToKeeper;

use crate::folder;
use crate::log::{self, Log};

/// Brings an event to the desk, from any thread. It is never handled before this returns.
pub type Post = Arc<dyn Fn(Event) + Send + Sync>;

/// Something to be done with the screen, in the order given.
#[derive(Debug, PartialEq)]
pub enum Do {
    /// The island looks like this from now on.
    Show(Box<Shown>),
    /// Whether there is room around the island for every state, where only the island itself takes the
    /// pointer. Without it the overlay is as large as the state, and nothing has to follow the pointer.
    Room(bool),
    /// The island gets the keyboard, or the program in front has it back.
    TakeKeys,
    GiveKeys,
    /// The field of the island does not hold this text any more: it was sent.
    Took(String),
    /// Looks whether the pointer is on the island.
    Look,
    /// Whether it is told when the mouse goes down or is let go anywhere on the screen.
    Watch(bool),
    Copy(String),
    /// Opens an address in the program of the user for it.
    OpenLink(String),
    /// The window asks whether the chat is to be stopped for the terminal.
    AskToTerminal(Slot),
    /// The window asks whether to quit while so many chats are `working`, or something runs in others that
    /// was left `open` there. [`Do::Window`] comes with it.
    AskToQuit {
        working: usize,
        open: bool,
        /// How many schedules go on without the app, when nothing else is asked.
        schedules: usize,
    },
    /// The window comes to the front, wherever it is.
    Window,
    /// These are the settings when the app starts again.
    Keep(Box<Settings>),
    KeepPlaces(Places),
    /// Nothing of the app is seen any more. It ends as soon as its programs have.
    Leave,
    Quit,
}

/// How many seconds after the mouse was let go every press on a button has come.
const PRESSES: f64 = 0.1;
/// How long the app waits for its programs when it quits. They are ended before that.
const ENDS: f64 = 4.0;

pub struct Desk {
    /// `None` until it is known where the programs of the user are.
    port: Option<Arc<dyn Port>>,
    /// What `waja` is to be told as soon as it can be.
    early: Vec<Effect>,
    links: BTreeMap<Slot, Box<dyn Link>>,
    /// The apps that are being connected. One that is dropped is given up.
    connects: BTreeMap<u64, Box<dyn Send>>,
    post: Post,
    home: String,
    hands: Hands,
    /// What is on the screen.
    shown: Shown,
    room: bool,
    /// When an island that folds has come to rest.
    folds: Option<f64>,
    /// Whether the pointer is on the island. One that was gone for a moment only did not come again.
    over: bool,
    /// When to look whether it is.
    look: Option<f64>,
    /// Whether the island has the keyboard.
    keys: bool,
    /// Whether it has asked for it and not got it yet.
    asks_keys: bool,
    /// Whether something on it needs the keyboard.
    needs_keys: bool,
    /// When it gives back one that nothing needs.
    gives_keys: Option<f64>,
    watches: bool,
    /// When the shell was last told that time went by.
    ticked: f64,
    /// Whether the app is about to end, and when it does although a program of it does not.
    left: bool,
    ends: Option<f64>,
    log: Option<Log>,
    /// When [`due`](Desk::due) has something to do.
    wakes: Option<f64>,
}

impl Desk {
    /// `home` is the folder that is written as `~`.
    pub fn new(post: Post, home: String) -> Desk {
        Desk {
            port: None,
            early: vec![],
            links: BTreeMap::new(),
            connects: BTreeMap::new(),
            post,
            home,
            hands: Hands::default(),
            shown: Shown {
                now: Island::Rest,
                card: Card::Rest,
                ready: false,
                called: false,
                covers: false,
            },
            room: false,
            folds: None,
            over: false,
            look: None,
            keys: false,
            asks_keys: false,
            needs_keys: false,
            gives_keys: None,
            watches: false,
            ticked: f64::NEG_INFINITY,
            left: false,
            ends: None,
            log: None,
            wakes: None,
        }
    }

    /// The computer is turned off, or the user logs out: the keeper is not to go on either.
    pub fn end(&self) {
        if let Some(port) = &self.port {
            port.end();
        }
    }

    /// Writes down from now on what kinds of events there are, and when.
    pub fn log(&mut self, log: Log) {
        self.log = Some(log);
    }

    /// Writes something down that is no event.
    pub fn note(&mut self, kind: &'static str) {
        if let Some(log) = &mut self.log {
            log.say(kind);
        }
    }

    // ---- what happens ----

    /// The way to `waja` is there.
    pub fn begin(&mut self, port: Arc<dyn Port>, shell: &mut Shell, now: f64) -> Vec<Do> {
        if shell.ends() {
            return vec![]; // too late
        }
        // it may start the keeper as soon as it is watched
        port.keep(&shell.settings().background.keeper);
        port.allows(&shell.settings().rights());
        let post = self.post.clone();
        port.watch(Arc::new(move |tied| post(Event::Tied(tied))));
        let post = self.post.clone();
        port.watch_rooms(Arc::new(move |news| post(Event::Rooms(news))));
        let alone = !port.may_have_keeper();
        self.port = Some(port);
        let mut out = vec![];
        for effect in std::mem::take(&mut self.early) {
            self.carry_out(effect, &mut out);
        }
        if alone {
            out.extend(self.on(shell, Event::NoKeeper, now));
        }
        out.extend(self.on(shell, Event::Started, now));
        out
    }

    pub fn on(&mut self, shell: &mut Shell, event: Event, now: f64) -> Vec<Do> {
        if let Event::Incoming {
            slot,
            what: Incoming::Gone { .. },
        } = &event
        {
            self.links.remove(slot); // the shell may open the next one at once
        }
        if let Event::Called { call, .. } = &event {
            self.connects.remove(call); // its program has ended
        }
        if let Some(kind) = log::kind(&event) {
            self.note(kind);
        }
        let user = matches!(event, Event::User(_));
        let typed = matches!(event, Event::User(Action::TypeIsland { .. }));
        let draft = shell.island_draft().to_string();
        let mut out = vec![];
        let effects = shell.on(event, now);
        if shell.ends() && !std::mem::replace(&mut self.left, true) {
            // nothing runs before it is known where the programs are
            self.ends = Some(if self.port.is_some() { now + ENDS } else { now });
            out.push(Do::Leave);
        }
        for effect in effects {
            if matches!(effect, Effect::ShowWindow | Effect::AskQuit { .. }) {
                self.gives_way(shell, user, now, &mut out);
            }
            self.carry_out(effect, &mut out);
        }
        if !typed && !draft.is_empty() && shell.island_draft().is_empty() {
            out.push(Do::Took(draft));
        }
        self.refresh(shell, user, now, &mut out);
        out
    }

    /// The window is wanted, and nothing in it has asked for that: from the menu bar, the Dock or
    /// another start of the app.
    pub fn window(&mut self, shell: &Shell, now: f64) -> Vec<Do> {
        let mut out = vec![];
        if !shell.ends() {
            self.gives_way(shell, true, now, &mut out);
            out.push(Do::Window);
        }
        out
    }

    /// The island folds for the window, which is what gets the keyboard.
    fn gives_way(&mut self, shell: &Shell, user: bool, now: f64, out: &mut Vec<Do>) {
        self.hands.on(Touch::OpenedWindow, &self.shown.now, shell, now);
        self.refresh(shell, user, now, out);
    }

    /// The user touched the island when it showed `current`.
    pub fn touch(&mut self, shell: &mut Shell, touch: Touch, current: &Island, now: f64) -> Vec<Do> {
        match touch {
            Touch::Enter => {
                self.look = None;
                if std::mem::replace(&mut self.over, true) {
                    return vec![];
                }
            }
            Touch::Leave { really: false } => self.look = self.over.then_some(now + LEAVE),
            Touch::Leave { really: true } => (self.over, self.look) = (false, None),
            _ => {}
        }
        if let Touch::LetGo { on_button } = touch {
            self.gives_keys = Some(if on_button { now + PRESSES } else { now });
        }
        self.hands.on(touch, current, shell, now);
        let mut out = vec![];
        // a button may still be down while these come
        let done = !matches!(
            touch,
            Touch::Enter | Touch::Leave { .. } | Touch::LetGo { .. } | Touch::Typing(_)
        );
        self.refresh(shell, done, now, &mut out);
        out
    }

    /// The island has the keyboard, or has it no more.
    pub fn keys(&mut self, shell: &mut Shell, has: bool, now: f64) -> Vec<Do> {
        let had = std::mem::replace(&mut self.keys, has);
        if has && std::mem::take(&mut self.asks_keys) {
            self.gives_keys = Some(now); // unless it is still needed
        } else {
            // a click may be over before the keyboard is there, but not for long
            self.gives_keys = self.gives_keys.filter(|at| now < at + PRESSES);
        }
        if had && !has {
            self.hands.on(Touch::Away, &self.shown.now, shell, now);
        }
        let mut out = vec![];
        self.refresh(shell, false, now, &mut out);
        out
    }

    /// The question has come to the screen.
    pub fn drawn(&mut self, shell: &Shell, ask: u64, now: f64) -> Vec<Do> {
        let mut out = vec![];
        self.hands.seen(ask, now);
        self.refresh(shell, false, now, &mut out);
        out
    }

    /// When [`due`](Desk::due) has something to do, though nothing else happens. `None` at rest.
    pub fn until(&self) -> Option<f64> {
        self.wakes
    }

    /// Does what is due by now, if anything is.
    pub fn due(&mut self, shell: &mut Shell, now: f64) -> Vec<Do> {
        if self.wakes.is_none_or(|at| now < at) {
            return vec![];
        }
        let mut out = vec![];
        if self.ends.take_if(|at| now >= *at).is_some() {
            self.note("quit: not all have ended");
            out.push(Do::Quit);
        }
        if self.look.take_if(|at| now >= *at).is_some() {
            out.push(Do::Look);
        }
        if self.folds.take_if(|at| now >= *at).is_some() {
            self.room = false;
            out.push(Do::Room(false));
        }
        if shell.until().is_some_and(|at| now >= at.max(self.ticked + 1.0)) {
            self.ticked = now;
            out.extend(self.on(shell, Event::Tick, now));
        }
        self.refresh(shell, false, now, &mut out);
        out
    }

    // ---- what comes of it ----

    /// The one place where the effects of the shell are carried out.
    fn carry_out(&mut self, effect: Effect, out: &mut Vec<Do>) {
        let post = self.post.clone();
        match (effect, self.port.clone()) {
            (
                effect @ (Effect::Open { .. }
                | Effect::Send { .. }
                | Effect::Close { .. }
                | Effect::Call { .. }
                | Effect::ConnectApp { .. }),
                None,
            ) => self.early.push(effect),
            (Effect::Open { slot, open }, Some(port)) => {
                let sink = {
                    let post = post.clone();
                    Arc::new(move |what| post(Event::Incoming { slot, what }))
                };
                match port.open(open, sink) {
                    Ok(link) => drop(self.links.insert(slot, link)),
                    Err(why) => post(Event::Incoming {
                        slot,
                        what: Incoming::Gone { said: Some(why) },
                    }),
                }
            }
            (Effect::Attach { slot, key, at }, Some(port)) => {
                let sink = {
                    let post = post.clone();
                    Arc::new(move |what| post(Event::Incoming { slot, what }))
                };
                match port.attach(key, at, sink) {
                    Ok(link) => drop(self.links.insert(slot, link)),
                    Err(why) => post(Event::Incoming {
                        slot,
                        what: Incoming::Gone { said: Some(why) },
                    }),
                }
            }
            (Effect::HangUp, Some(port)) => {
                port.hang_up();
                self.links.clear();
            }
            (Effect::StopAll, Some(port)) => port.stop_all(),
            (Effect::SchedulesChanged, Some(port)) => port.schedules_changed(),
            (Effect::Room(order), Some(port)) => {
                if let Err(text) = port.room(&order) {
                    let room = room_of(&order);
                    post(Event::Rooms(RoomNews::Refused { room, text }));
                }
            }
            // only a port tells of a keeper and of who runs the rooms
            (
                Effect::Attach { .. } | Effect::HangUp | Effect::StopAll | Effect::SchedulesChanged | Effect::Room(_),
                None,
            ) => {}
            (Effect::Send { slot, message }, _) => {
                if let Some(link) = self.links.get(&slot) {
                    link.send(&message);
                }
            }
            (Effect::Close { slot }, _) => {
                if let Some(link) = self.links.get(&slot) {
                    link.close();
                }
            }
            (Effect::Call { call, what, cwd }, Some(port)) => {
                port.call(what, &cwd, Box::new(move |result| post(Event::Called { call, result })));
            }
            (Effect::ConnectApp { call, order, cwd }, Some(port)) => {
                let (visits, ends) = (post.clone(), post.clone());
                let visit = Box::new(move |url| visits(Event::Visit { call, url }));
                let done = Box::new(move |result| ends(Event::Called { call, result }));
                match port.connect_app(order, &cwd, visit, done) {
                    Some(connects) => drop(self.connects.insert(call, connects)),
                    None => {
                        let result = Err(words::CANNOT_CONNECT.into());
                        post(Event::Called { call, result });
                    }
                }
            }
            (Effect::StopConnect { call: gone }, _) => {
                self.connects.remove(&gone);
                self.early
                    .retain(|effect| !matches!(effect, Effect::ConnectApp { call, .. } if *call == gone));
            }
            (Effect::MakeFolder { path }, _) => {
                let made = {
                    let path = path.clone();
                    move |result| post(Event::FolderMade { path, result })
                };
                let answer = made.clone();
                // one on another computer may take its time, and the screens do not wait for it
                let makes = thread::Builder::new().spawn(move || made(folder::make(&path)));
                if let Err(error) = makes {
                    answer(Err(error.to_string()));
                }
            }
            (Effect::Keep(settings), port) => {
                if let Some(port) = port {
                    port.keep(&settings.background.keeper);
                    port.allows(&settings.rights());
                }
                out.push(Do::Keep(Box::new(settings)));
            }
            (Effect::Copy(text), _) => out.push(Do::Copy(text)),
            (Effect::ShowWindow, _) => out.push(Do::Window),
            (Effect::KeepPlaces(places), _) => out.push(Do::KeepPlaces(places)),
            (
                Effect::AskQuit {
                    working,
                    open,
                    schedules,
                },
                _,
            ) => out.extend([
                Do::AskToQuit {
                    working,
                    open,
                    schedules,
                },
                Do::Window,
            ]),
            (Effect::OpenLink(url), _) => out.push(Do::OpenLink(url)),
            (Effect::AskToTerminal { slot }, _) => out.push(Do::AskToTerminal(slot)),
            (Effect::Quit, _) => {
                self.ends = None;
                out.push(Do::Quit);
            }
        }
    }

    /// Brings the screen to what there is now. `done` says that the user has done something, and not
    /// only begun it.
    fn refresh(&mut self, shell: &Shell, done: bool, now: f64, out: &mut Vec<Do>) {
        if self.left {
            self.wakes = self.ends; // there is no island any more
            return;
        }
        let before = self.shown.now;
        let state = island(shell, &self.hands, now);
        self.hands.shows(&state, shell);
        let (ready, called) = match state {
            Island::Ask { ask, .. } => (self.hands.takes_press(ask, now), self.hands.called(ask)),
            _ => (false, false),
        };
        let shown = Shown {
            now: state,
            card: card(shell, &state, &self.home, now),
            ready,
            called,
            covers: self.hands.panel && state != Island::Panel,
        };
        let changes = state != before;
        if changes {
            if !std::mem::replace(&mut self.room, true) {
                out.push(Do::Room(true));
            }
            self.folds = matches!(state, Island::Rest | Island::Compact).then_some(now + FOLD);
        }
        if shown != self.shown {
            self.shown = shown.clone();
            out.push(Do::Show(Box::new(shown)));
        }
        let needs = self.needs_keys(shell, &state);
        let needed = std::mem::replace(&mut self.needs_keys, needs);
        let gives = changes || done || self.gives_keys.is_some_and(|at| now >= at);
        if needs {
            self.gives_keys = None;
        }
        if needs && !needed {
            self.asks_keys = !self.keys;
            out.push(Do::TakeKeys);
        } else if self.keys && !needs && gives {
            (self.keys, self.gives_keys) = (false, None);
            out.push(Do::GiveKeys);
        }
        // a click can fold something, or it has brought a keyboard that is given back when it is over
        let watches = matches!(state, Island::Ask { .. } | Island::Panel) || (self.keys && !needs);
        if std::mem::replace(&mut self.watches, watches) != watches {
            out.push(Do::Watch(watches));
        }
        self.wakes = self.next(shell, now);
    }

    /// The next time at which there is something to do.
    fn next(&self, shell: &Shell, now: f64) -> Option<f64> {
        let times = [
            until(shell, &self.hands, now),
            self.hands.fresh_until(now),
            self.folds,
            self.look,
            self.gives_keys.filter(|_| self.keys),
            self.ends,
            shell.until().map(|at| at.max(self.ticked + 1.0)),
            self.shown.card.ticks().then(|| now.floor() + 1.0),
        ];
        times.into_iter().flatten().min_by(f64::total_cmp)
    }

    /// Whether the island keeps the keyboard that it has. A question over the panel does: the user
    /// was typing to Waja. One that they have called it to does, until it is answered.
    fn needs_keys(&self, shell: &Shell, state: &Island) -> bool {
        match *state {
            Island::Panel => true,
            Island::Ask { slot, ask } => self.hands.panel || (self.hands.called(ask) && is_open(shell, slot, ask)),
            _ => false,
        }
    }
}

/// The room that an order is for.
fn room_of(order: &ToKeeper) -> Option<String> {
    match order {
        ToKeeper::RoomSay { room, .. }
        | ToKeeper::RoomGoOn { room, .. }
        | ToKeeper::RoomAnswer { room, .. }
        | ToKeeper::RoomNewTalk { room }
        | ToKeeper::RoomCompact { room, .. }
        | ToKeeper::RoomClear { room }
        | ToKeeper::RoomStop { room }
        | ToKeeper::RoomClose { room } => Some(room.clone()),
        ToKeeper::RoomThread(thread) => thread.room.clone(),
        _ => None,
    }
}
