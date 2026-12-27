//! The shell under more than ten thousand events in an order nobody thought of, with a `waja` that
//! answers sensibly, sometimes late and sometimes not at all. The seeds are fixed.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use waja_app::chat::{Chat, From, Item, Sent, Slot, Trouble, Work};
use waja_app::port::{Call, Incoming, Tie, Tied};
use waja_app::shell::{Action, Effect, Event, Page};
use waja_protocol::keeper::Held;
use waja_protocol::{
    self as protocol, Allow, Ask, ChatItem, Compose, FromWaja, Query, Reason, ScheduleItem, Step, StepState, ToWaja,
    Transcript, Why, encode_query,
};

use crate::drive::{Drive, FOLDER, NO_MODEL, NOTHING, SERVER, SETUP, held};

/// Numbers that only look like chance.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    /// True once in `sides` times.
    pub fn once_in(&mut self, sides: u64) -> bool {
        self.roll(sides) == 0
    }

    pub fn pick<T: Clone>(&mut self, all: &[T]) -> Option<T> {
        let at = self.roll(all.len().max(1) as u64) as usize;
        all.get(at).cloned()
    }
}

#[derive(Default)]
struct Turn {
    /// The answer that is being said.
    piece: String,
    /// The step that runs, and its question while that is open.
    step: Option<u64>,
    ask: Option<u64>,
}

/// One program of `waja`, as `crates/plugins/src/{front,turns}.rs` behave.
struct Program {
    id: String,
    /// What it was sent and has not read yet.
    inbox: VecDeque<ToWaja>,
    /// What the keeper tells of it first, when the app has taken it over.
    before: VecDeque<Incoming>,
    /// What it said and the app has not heard yet.
    out: VecDeque<FromWaja>,
    turn: Option<Turn>,
    /// What the turn took and is not kept yet: that was told, and is done a moment later.
    taken: Vec<String>,
    queue: VecDeque<(u64, String, Compose)>,
    /// The messages of the queue that the turn still takes, one after another.
    joining: usize,
    steps: u64,
    asks: u64,
    /// Whether something runs in its terminals.
    runs: bool,
    /// Whether the app closed it.
    closed: bool,
    /// Whether it has to go although something runs: its folder is not trusted any more.
    distrusted: bool,
    /// Whether that was so at any time: the app may have taken it over then.
    was_distrusted: bool,
    /// It has ended, with this reason. The app hears of it behind all it said.
    dead: Option<Option<String>>,
}

impl Program {
    fn new(id: String) -> Program {
        Program {
            id,
            inbox: VecDeque::new(),
            before: VecDeque::new(),
            out: VecDeque::new(),
            turn: None,
            taken: vec![],
            queue: VecDeque::new(),
            joining: 0,
            steps: 0,
            asks: 0,
            runs: false,
            closed: false,
            distrusted: false,
            was_distrusted: false,
            dead: None,
        }
    }
}

/// How often the runs came to what is interesting.
#[derive(Debug, Default)]
struct Seen {
    woken: usize,
    died: usize,
    not_kept: usize,
    not_started: usize,
    again: usize,
    elsewhere: usize,
    reopened: usize,
    closed: usize,
    kept_for_what_runs: usize,
    renewed: usize,
    deleted: usize,
    taken_away: usize,
    refused: usize,
    sent_without_trust: usize,
    held: usize,
    taken_over: usize,
    moved: usize,
    ended_before: usize,
    quit: usize,
}

/// A command that runs.
struct Running {
    number: u64,
    what: String,
    /// The chat it is about.
    chat: String,
    changes: bool,
    /// The answer it will give. It has looked already.
    result: Result<String, String>,
}

struct World {
    d: Drive,
    dice: Dice,
    programs: BTreeMap<Slot, Program>,
    /// The saved chats: the messages of the user in each, as far as `waja` has kept them.
    saved: BTreeMap<String, Vec<String>>,
    /// The chats that a terminal has open.
    terminal: BTreeSet<String>,
    calls: Vec<Running>,
    /// Whether there is a keeper, and the programs that it holds alone: what one has said since its last
    /// turn began is in `out`, and that turn began behind so many messages.
    keeps: bool,
    keeper: BTreeMap<u64, (Program, u64)>,
    keys: u64,
    /// The keeper has something to tell, or the app has asked for a chat that has moved.
    news: bool,
    moved: VecDeque<(Slot, u64)>,
    /// The app has left the programs to the keeper.
    left: bool,
    /// The app has taken back the trust in the folder of all chats.
    distrusts: bool,
    /// Every text the user typed and did not write over, with the chat it was in last.
    words: BTreeMap<String, Option<Slot>>,
    typed: usize,
    /// The texts that `waja` has kept.
    kept: BTreeSet<String>,
    /// Those that went with a chat.
    deleted: BTreeSet<String>,
    /// Those of which the app cannot know that, as the answer failed.
    unknown: BTreeSet<String>,
    ids: u64,
    /// Whether nothing new is begun: what runs comes to its end.
    calm: bool,
    /// Whether the app was told to end. It takes nothing in from the user any more.
    quitting: bool,
    seen: Seen,
}

/// The messages in a text: `waja` makes one of those that wait in the queue together.
fn parts(text: &str) -> impl Iterator<Item = &str> {
    text.split("\n\n")
}

impl World {
    fn new(seed: u64) -> World {
        World {
            d: Drive::new(),
            dice: Dice(seed),
            programs: BTreeMap::new(),
            saved: BTreeMap::new(),
            terminal: BTreeSet::new(),
            calls: vec![],
            keeps: false,
            keeper: BTreeMap::new(),
            keys: 0,
            news: false,
            moved: VecDeque::new(),
            left: false,
            distrusts: false,
            words: BTreeMap::new(),
            typed: 0,
            kept: BTreeSet::new(),
            deleted: BTreeSet::new(),
            unknown: BTreeSet::new(),
            ids: 0,
            calm: false,
            quitting: false,
            seen: Seen::default(),
        }
    }

    // ---- what the app asks for ----

    fn on(&mut self, event: Event) {
        let told = format!("{event:?}");
        let effects = self.d.on(event);
        let sends = |slot: Slot| {
            let mut all = effects.iter();
            all.any(|effect| matches!(effect, Effect::Send { slot: whose, .. } if *whose == slot))
        };
        let wakes = |effect: &&Effect| matches!(effect, Effect::Open { slot, .. } if !sends(*slot));
        self.seen.woken += effects.iter().filter(wakes).count();
        for effect in effects {
            assert_eq!(self.seen.quit, 0, "nothing comes behind the end: {effect:?}");
            self.host(effect, &told);
        }
        self.check(&told);
    }

    fn act(&mut self, action: Action) {
        self.on(Event::User(action));
    }

    /// Whether the trust in the folder of all chats is being taken back.
    fn loses_trust(&self) -> bool {
        self.calls.iter().any(|call| call.what.contains("on: false"))
    }

    fn changes(&self, id: &str) -> bool {
        self.calls.iter().any(|call| call.changes && call.chat == id)
    }

    fn host(&mut self, effect: Effect, told: &str) {
        match effect {
            Effect::Open { slot, open } => {
                let known = open.chat.is_some();
                let id = open.chat.unwrap_or_else(|| {
                    self.ids += 1;
                    format!("c{}", self.ids)
                });
                let twice = self.programs.iter().any(|(s, p)| *s == slot || p.id == id);
                assert!(!twice, "{told}: a second program for {slot} {id}");
                assert!(!self.changes(&id), "{told}: {id} is being changed");
                assert!(!self.loses_trust(), "{told}: {id} may still find the trust");
                self.seen.reopened += usize::from(known);
                let mut program = Program::new(id.clone());
                if self.terminal.contains(&id) || self.keeper.values().any(|(p, _)| p.id == id) {
                    program.dead = Some(Some(format!("The chat {id} is open in another session")));
                } else if known && !self.saved.contains_key(&id) {
                    program.dead = Some(Some(format!("No chat with the id '{id}'")));
                } else if self.dice.once_in(12) {
                    self.seen.not_started += 1;
                    program.dead = Some(Some("config.json: expected value".into()));
                } else {
                    self.saved.entry(id.clone()).or_default(); // kept before its id is told
                    program.out.push_back(FromWaja::Session {
                        id,
                        protocol: 2,
                        features: vec![],
                        agent: None,
                    });
                }
                self.programs.insert(slot, program);
            }
            Effect::Attach { slot, key, at } => {
                assert!(!self.programs.contains_key(&slot), "{told}: {slot} has a program");
                match self.keeper.get(&key) {
                    Some((_, now)) if at != Some(*now) => {
                        self.seen.moved += 1;
                        self.moved.push_back((slot, *now));
                    }
                    Some(_) => {
                        let (mut program, _) = self.keeper.remove(&key).expect("it is there");
                        let working = program.turn.is_some();
                        let said = std::mem::take(&mut program.out).into_iter().map(Incoming::Message);
                        program.before = said.collect();
                        let worked = Some(5.0);
                        program.before.push_back(Incoming::Caught { worked });
                        self.seen.taken_over += usize::from(working);
                        self.programs.insert(slot, program);
                    }
                    None => {
                        self.seen.ended_before += 1;
                        let mut program = Program::new(String::new());
                        program.dead = Some(None);
                        self.programs.insert(slot, program);
                    }
                }
            }
            Effect::SchedulesChanged => {}
            Effect::ConnectApp { .. } | Effect::StopConnect { .. } => panic!("{told}: nobody connects an app"),
            Effect::Room(order) => panic!("{told}: there is no room for {order:?}"),
            Effect::StopAll => {
                assert!(self.keeps && told.contains("Quit"), "{told}");
                self.keeper.clear();
                self.programs.values_mut().for_each(|program| program.closed = true);
            }
            Effect::HangUp => {
                assert!(self.keeps, "{told}");
                self.programs.clear();
                self.moved.clear();
                self.left = true;
            }
            // it has not been taken over, so the keeper does not know whom that is about
            Effect::Close { slot } if self.moved.iter().any(|(moved, _)| *moved == slot) => {}
            Effect::Send { slot, message } => {
                let new = matches!(message, ToWaja::Message { .. } | ToWaja::Continue {});
                let losing = self.loses_trust();
                let program = self.programs.get_mut(&slot);
                let program = program.unwrap_or_else(|| panic!("{told}: {slot} is not open for {message:?}"));
                assert!(!program.closed, "{told}: {slot} is closing, for {message:?}");
                let trusted = !losing && !program.distrusted;
                assert!(!new || trusted, "{told}: {slot} is not trusted with {message:?}");
                program.inbox.push_back(message);
            }
            Effect::Close { slot } => {
                let program = self.programs.get_mut(&slot);
                let program = program.unwrap_or_else(|| panic!("{told}: {slot} is not open to be closed"));
                assert!(!program.closed, "{told}: {slot} is closed twice");
                let by_user = ["ToTerminal", "Delete", "Renew", "Quit", "AskQuit"];
                let by_user = by_user.iter().any(|action| told.starts_with(&format!("User({action}")));
                // what it said last counts: a turn may have begun since
                let free = !program.runs || told.contains("No running terminals");
                let again = told.contains("Moved {"); // it was to be closed before it was taken over
                let may =
                    by_user || again || program.distrusted || program.was_distrusted || free || program.dead.is_some();
                assert!(may, "{told}: what runs in {slot} is ended without a word");
                program.closed = true;
                self.seen.closed += 1;
                self.seen.renewed += usize::from(told.starts_with("User(Renew"));
            }
            Effect::Call { call, what, .. } => {
                let (chat, changes) = match &what {
                    Call::Query { what } => (what.strip_prefix("chat ").unwrap_or_default().to_string(), false),
                    Call::Rules { .. } => (String::new(), false),
                    Call::Rename { chat, .. } | Call::Delete { chat } => (chat.clone(), true),
                    _ => (String::new(), true),
                };
                // a program that has not told its id yet cannot be known
                let ours = |c: &Chat| c.id.as_ref() == Some(&chat) && self.programs.contains_key(&c.slot);
                let ours = changes && self.d.shell.chats().iter().any(ours);
                assert!(!ours, "{told}: {chat} is changed while its program runs");
                let result = self.answer(&what);
                self.calls.push(Running {
                    number: call,
                    what: format!("{what:?}"),
                    chat,
                    changes,
                    result,
                });
            }
            Effect::Quit => {
                assert!(self.programs.is_empty(), "{told}: a program is left behind");
                let left = self.calls.iter().find(|call| call.changes);
                assert!(left.is_none(), "{told}: not done: {:?}", left.map(|call| &call.what));
                self.seen.quit += 1;
            }
            Effect::MakeFolder { path } => {
                let result = Ok(());
                self.on(Event::FolderMade { path, result });
            }
            Effect::Copy(_)
            | Effect::Keep(_)
            | Effect::KeepPlaces(_)
            | Effect::OpenLink(_)
            | Effect::ShowWindow
            | Effect::AskQuit { .. }
            | Effect::AskToTerminal { .. } => {}
        }
    }

    /// The answer of a short command. It looks at once, and is heard later.
    fn answer(&mut self, call: &Call) -> Result<String, String> {
        if self.dice.once_in(12) {
            return Err("waja did not answer in time".into());
        }
        if self.dice.once_in(25) {
            return Ok("{".into());
        }
        let kept = |world: &World, id: &str| world.keeper.values().any(|(p, _)| p.id == id);
        let held = |world: &World, id: &str| {
            world.terminal.contains(id) || kept(world, id) || world.programs.values().any(|p| p.id == id)
        };
        match call {
            Call::Query { what } => {
                let answer = match what.split_once(' ') {
                    Some((_, id)) => {
                        let (id, until) = id.split_once(" until=").unwrap_or((id, ""));
                        let items = self.saved.get(id).ok_or(format!("No chat with the id '{id}'"))?;
                        let items = &items[..until.parse().unwrap_or(items.len())];
                        let item = |text: &String| protocol::Item::User { text: text.clone() };
                        Query::Chat(Transcript {
                            limit: None,
                            id: id.into(),
                            title: format!("The {id}"),
                            cwd: FOLDER.into(),
                            items: items.iter().map(item).collect(),
                            undone: Default::default(),
                            context: vec![],
                        })
                    }
                    None if what == "chats" => {
                        let item = |id: &String| ChatItem {
                            id: id.clone(),
                            title: format!("The {id}"),
                            cwd: FOLDER.into(),
                            updated: 1,
                            open: held(self, id),
                            agent: None,
                            holder: kept(self, id).then(|| "keeper".into()),
                            mode: None,
                            threads: vec![],
                        };
                        Query::Chats(self.saved.keys().map(item).collect())
                    }
                    None if what == "schedules" => {
                        let plan = |id: &String| ScheduleItem {
                            chat: id.clone(),
                            title: format!("The {id}"),
                            agent: None,
                            cwd: FOLDER.into(),
                            when: "every 30m".into(),
                            text: "look".into(),
                            next: 1,
                            on: None,
                            missed: None,
                            last: None,
                        };
                        // every second chat has something to send
                        let some = |id: &&String| !self.calm && id.ends_with(['0', '2', '4', '6', '8']);
                        Query::Schedules(self.saved.keys().filter(some).map(plan).collect())
                    }
                    None if what == "setup" => {
                        let ready = !self.dice.once_in(4);
                        return Ok(if ready { SETUP } else { NO_MODEL }.into());
                    }
                    None if what == "models" => Query::Models(vec!["m".into()], Default::default()),
                    None if what == "providers" => Query::Providers(vec![]),
                    None => Query::Folder(vec![]),
                };
                Ok(encode_query(&answer))
            }
            Call::Delete { chat } => {
                if held(self, chat) {
                    return Err(format!("The chat {chat} is open in another session"));
                }
                let texts = self.saved.remove(chat);
                let texts = texts.ok_or(format!("No chat with the id '{chat}'"))?;
                self.deleted
                    .extend(texts.iter().flat_map(|text| parts(text)).map(str::to_string));
                self.seen.deleted += 1;
                if self.dice.once_in(4) {
                    return Err(format!("The chat {chat} is deleted, but /x stays"));
                }
                Ok(encode_query(&Query::Ok {}))
            }
            Call::Rename { chat, .. } if held(self, chat) => Err(format!("The chat {chat} is open in another session")),
            Call::Provider { .. } | Call::Model { .. } => Ok("Changed".into()),
            _ => Ok(encode_query(&Query::Ok {})),
        }
    }

    // ---- what has to hold always ----

    fn check(&mut self, told: &str) {
        if self.left {
            return; // it knows nothing more of them
        }
        let shell = &self.d.shell;
        let mut ids = BTreeSet::new();
        let mut found: BTreeMap<String, Vec<Option<Slot>>> = BTreeMap::new();
        let mut put = |text: &str, slot| found.entry(text.to_string()).or_default().push(slot);
        put(shell.island_draft(), None);
        put(shell.draft(None), None);
        let unlisted: BTreeSet<Slot> = shell.unlisted().iter().map(|chat| chat.slot).collect();
        for chat in shell.chats() {
            if let Some(id) = &chat.id {
                assert!(ids.insert(id), "{told}: two chats are {id}");
            }
            put(&chat.draft, Some(chat.slot));
            let said = !chat.items.is_empty() || !chat.draft.trim().is_empty();
            let listed = shell.list().iter().any(|item| Some(&item.id) == chat.id.as_ref());
            assert!(
                !said || listed || unlisted.contains(&chat.slot),
                "{told}: {} cannot be reached",
                chat.slot
            );
            for item in chat.items.iter() {
                if let Item::User { text, .. } = item {
                    parts(text).for_each(|text| put(text, Some(chat.slot)));
                }
            }
            self.check_chat(chat, told);
        }
        self.words
            .retain(|text, place| match found.get(text).map(Vec::as_slice) {
                Some([here]) => {
                    *place = *here;
                    true
                }
                Some(more) => panic!("{told}: {text} is there {} times", more.len()),
                None => {
                    let deleted = place.is_some_and(|slot| shell.chat(slot).is_none());
                    assert!(deleted, "{told}: {text} is gone");
                    false
                }
            });
        if let Some(slot) = shell.island_chat(self.d.now).filter(|_| !self.quitting) {
            let chat = shell.chat(slot).expect("it is there");
            assert_ne!(
                chat.trouble,
                Some(Trouble::OpenElsewhere),
                "{told}: nothing can be sent there"
            );
        }
    }

    fn check_chat(&self, chat: &Chat, told: &str) {
        let busy = chat.work != Work::Idle;
        assert!(chat.asks.is_empty() || busy, "{told}: a question without a turn");
        assert!(!busy || chat.works(), "{told}: {chat:?}");
        let program = self.programs.get(&chat.slot);
        assert!(program.is_some() || !busy, "{told}: work without a program");
        let quiet = program.is_none_or(|p| {
            p.inbox.is_empty()
                && p.before.is_empty()
                && p.out.is_empty()
                && p.turn.is_none()
                && p.queue.is_empty()
                && p.dead.is_none()
        });
        assert!(!quiet || !busy, "{told}: waja rests and the chat does not: {chat:?}");
        if chat.works() {
            return;
        }
        // what waja has kept may be asked for now, or the chat may be about to go
        let asked = |call: &Running| !call.chat.is_empty() && Some(&call.chat) == chat.id.as_ref();
        let asked = self.calls.iter().any(asked);
        for item in chat.items.iter() {
            let Item::User { text, state, .. } = item else { continue };
            assert_ne!(*state, Sent::Queued, "{told}: {text} waits in a chat that rests");
            for text in parts(text).filter(|_| quiet && !self.quitting) {
                if self.deleted.contains(text) {
                    continue; // whatever it says: waja has it no more
                }
                let kept = self.kept.contains(text);
                assert!(*state == Sent::Read || !kept, "{told}: {text} is not lost");
                let known = !asked && !self.unknown.contains(text);
                assert!(*state == Sent::Lost || kept || !known, "{told}: {text} is lost");
            }
        }
    }

    // ---- what happens ----

    /// One thing happens.
    fn step(&mut self) {
        if self.keeps && self.dice.once_in(6) {
            self.keep();
        }
        match self.dice.roll(12) {
            0..=2 if self.calm => self.answer_a_question(),
            0..=2 => self.user(),
            3..=5 => self.work(),
            6..=8 => self.hear(),
            9 => self.called(),
            // in the calm part a program has answered before much time goes by
            10 if self.calm && self.programs.values().any(Program::has_to_do) => {}
            10 => {
                self.d.now += [0.1, 5.0, 61.0, 601.0][self.dice.roll(4) as usize];
                self.on(Event::Tick);
            }
            _ => self.terminal(),
        }
    }

    /// Nobody begins anything. Then every chat has to come to rest and let its program go, and the
    /// list is the one of `waja`.
    fn settle(&mut self, seed: u64) {
        self.calm = true;
        // a chat that sends something by itself has no end
        for step in 0..50_000 {
            if self.d.shell.schedules().is_empty() {
                break;
            }
            if step % 200 == 0 {
                self.act(Action::LoadSchedules); // each asks anew, and only the last answer counts
            }
            self.step();
        }
        for _ in 0..50_000 {
            let list: Vec<&String> = self.d.shell.list().iter().map(|item| &item.id).collect();
            let idle = self.keeper.is_empty() && self.moved.is_empty();
            if idle && self.programs.is_empty() && self.calls.is_empty() && list.into_iter().eq(self.saved.keys()) {
                let chats = self.d.shell.chats();
                assert!(chats.iter().all(|chat| !chat.works()), "seed {seed}: {chats:#?}");
                self.calm = false;
                return;
            }
            // what somebody else deletes shows when the app looks again; a list that failed it asks
            // for by itself
            if idle && self.programs.is_empty() && self.calls.is_empty() && self.d.shell.list_note().is_none() {
                let path = self.d.shell.settings().folder.clone();
                self.act(Action::SetFolder { path });
            }
            self.step();
        }
        panic!("seed {seed}: something never ends: {:#?}", self.d.shell);
    }

    fn user(&mut self) {
        let slots: Vec<Slot> = self.d.shell.chats().iter().map(|chat| chat.slot).collect();
        let slot = self.dice.pick(&slots).unwrap_or(0);
        let saved: Vec<String> = self.saved.keys().cloned().collect();
        let chat = self.dice.pick(&saved).unwrap_or_default();
        let from = [From::Island, From::Window][self.dice.roll(2) as usize];
        let folder = ["/home/me/Waja", "/home/me/Other"][self.dice.roll(2) as usize].to_string();
        match self.dice.roll(38) {
            0..=8 => self.send(from),
            9..=10 => self.act(Action::Pick { chat }),
            11..=12 => self.act(Action::Show { slot }),
            13..=16 => self.answer_a_question(),
            17 => self.act(Action::Stop { slot }),
            18 => self.act(Action::GoOn { slot }),
            19 => {
                // also of a turn that changed nothing
                let turn = "0123456789abcdef01234567".into();
                self.act(Action::Undo { slot, turn });
            }
            20 => {
                let lost = self.d.shell.chats().iter().fold(vec![], |mut all, chat| {
                    all.extend(chat.items.iter().filter_map(|item| match item {
                        Item::User {
                            id, state: Sent::Lost, ..
                        } => Some((chat.slot, *id)),
                        _ => None,
                    }));
                    all
                });
                if let Some((slot, id)) = self.dice.pick(&lost) {
                    self.seen.again += 1;
                    self.act(Action::SendAgain { slot, id });
                }
            }
            21..=22 => self.act(Action::Rename {
                chat,
                title: "New".into(),
            }),
            23 if self.dice.once_in(3) => self.act(Action::Delete { chat }),
            24 if self.dice.once_in(2) => self.act(Action::ToTerminalNow { slot }),
            24 => self.act(Action::ToTerminal { slot }),
            25 => self.act(Action::NewChat { from, cwd: None }),
            26 | 33 => self.act(Action::SetModel { id: "m".into() }),
            27 => {
                let on = !self.dice.once_in(3);
                let folder = "/home/me".into();
                self.act(Action::Trust { folder, on });
            }
            28..=29 | 34..=36 => {
                let chats = self.d.shell.chats().iter();
                let old = chats.filter(|c| c.has_old_settings() && !c.works());
                let old: Vec<Slot> = old.map(|c| c.slot).collect();
                let slot = self.dice.pick(&old).unwrap_or(slot);
                self.act(Action::Renew { slot });
            }
            30 => self.act(Action::SetFolder { path: folder }),
            31 => self.act(Action::SetChatFolder { slot, path: folder }),
            32 => self.act(Action::Page(Page::Needs)),
            _ => self.types(from),
        }
    }

    fn answer_a_question(&mut self) {
        let asks: Vec<(Slot, u64)> = self.d.shell.chats().iter().fold(vec![], |mut all, chat| {
            all.extend(chat.asks.iter().map(|ask| (chat.slot, ask.id)));
            all
        });
        if let Some((slot, ask)) = self.dice.pick(&asks) {
            let allow = if self.dice.once_in(3) { Allow::No } else { Allow::Once };
            self.act(Action::Answer { slot, ask, allow });
        }
    }

    /// Types another text into a field, over the one that stands there.
    fn types(&mut self, from: From) {
        if self.quitting {
            return;
        }
        let shell = &self.d.shell;
        let old = match from {
            From::Island => shell.island_draft(),
            From::Window => shell.draft(shell.shown()),
        };
        if from == From::Window && shell.shown().is_some_and(|slot| shell.is_being_deleted(slot)) {
            let old = old.to_string();
            let (slot, text) = (shell.shown(), "more".to_string());
            self.act(Action::Type { slot, text });
            assert_eq!(self.d.shell.draft(slot), old, "a chat that goes takes no text");
            self.seen.refused += 1;
            return;
        }
        self.words.remove(old);
        self.typed += 1;
        let text = format!("text {}", self.typed);
        let action = match from {
            From::Island => Action::TypeIsland { text: text.clone() },
            From::Window => Action::Type {
                slot: shell.shown(),
                text: text.clone(),
            },
        };
        self.words.insert(text, None);
        self.act(action);
    }

    fn send(&mut self, from: From) {
        self.types(from);
        let calls = self.calls.len();
        self.act(Action::Send { from });
        let slot = match from {
            From::Island => self.d.shell.island_chat(self.d.now),
            From::Window => self.d.shell.shown(),
        };
        let program = slot.and_then(|slot| self.programs.get(&slot));
        let distrusted = program.is_some_and(|program| program.distrusted && program.turn.is_some());
        self.seen.sent_without_trust += usize::from(distrusted);
        let held = self.calls[calls..].iter().any(|call| call.what.contains("setup"));
        self.seen.held += usize::from(held);
    }

    /// The app hears the next thing that a program said.
    fn hear(&mut self) {
        let slots: Vec<Slot> = self.programs.keys().copied().collect();
        let Some(slot) = self.dice.pick(&slots) else { return };
        let program = self.programs.get_mut(&slot).expect("it is open");
        if let Some(what) = program.before.pop_front() {
            self.on(Event::Incoming { slot, what });
            return;
        }
        if let Some(message) = program.out.pop_front() {
            let runs = program.runs && matches!(&message, FromWaja::Reply { output, .. } if output == SERVER);
            let what = Incoming::Message(message);
            self.on(Event::Incoming { slot, what });
            let old = self.d.shell.chat(slot).is_some_and(|chat| chat.has_old_settings());
            self.seen.kept_for_what_runs += usize::from(runs && old);
            return;
        }
        let Some(said) = program.dead.take() else { return };
        let not_kept = !program.taken.is_empty();
        self.programs.remove(&slot);
        let what = Incoming::Gone { said };
        self.on(Event::Incoming { slot, what });
        if let Some(chat) = self.d.shell.chat(slot) {
            let died = chat.trouble == Some(Trouble::Died);
            self.seen.died += usize::from(died);
            self.seen.not_kept += usize::from(died && not_kept);
            self.seen.elsewhere += usize::from(chat.trouble == Some(Trouble::OpenElsewhere));
        }
    }

    fn called(&mut self) {
        if self.calls.is_empty() {
            return;
        }
        let at = self.dice.roll(self.calls.len() as u64) as usize; // in any order
        let Running {
            number: call,
            what,
            chat,
            changes,
            result,
        } = self.calls.remove(at);
        if what.contains("on: false") && result.as_ref().is_ok_and(|text| text != "{") {
            self.programs.values_mut().for_each(|program| program.distrusted = true);
            let held = self.keeper.values_mut();
            held.for_each(|(program, _)| (program.distrusted, program.was_distrusted) = (true, true));
            self.distrusts = true;
        }
        if what.contains("on: true") && result.as_ref().is_ok_and(|text| text != "{") {
            // those that the app has not taken over yet do not go for that any more
            let held = self.keeper.values_mut();
            held.for_each(|(program, _)| program.distrusted = false);
            self.distrusts = false;
        }
        let failed = result.as_ref().is_ok_and(|text| text == "{")
            || result.as_ref().is_err_and(|why| !why.starts_with("No chat"));
        if failed && !changes {
            // so nobody can tell the app which messages were kept
            let here = |other: &&Chat| !chat.is_empty() && other.id.as_ref() == Some(&chat);
            for item in self
                .d
                .shell
                .chats()
                .iter()
                .filter(here)
                .flat_map(|chat| chat.items.iter())
            {
                if let Item::User { text, .. } = item {
                    self.unknown.extend(parts(text).map(str::to_string));
                }
            }
        }
        self.on(Event::Called { call, result });
    }

    /// Somebody opens a chat in a terminal, says something there, or leaves.
    fn terminal(&mut self) {
        let saved: Vec<String> = self.saved.keys().cloned().collect();
        let Some(id) = self.dice.pick(&saved) else { return };
        if self.terminal.contains(&id) {
            if self.dice.once_in(2) {
                let text = format!("there {}", self.dice.0);
                self.kept.insert(text.clone());
                self.saved.get_mut(&id).expect("it is saved").push(text);
            } else {
                self.terminal.remove(&id);
            }
        } else if !self.calm
            && self.dice.once_in(3)
            && !self.changes(&id)
            && !self.programs.values().any(|program| program.id == id)
            && !self.keeper.values().any(|(program, _)| program.id == id)
        {
            if self.dice.once_in(6) {
                let texts = self.saved.remove(&id).unwrap_or_default(); // or deletes it
                let texts = texts.iter().flat_map(|text| parts(text));
                self.deleted.extend(texts.map(str::to_string));
                self.seen.taken_away += 1;
            } else {
                self.terminal.insert(id);
            }
        }
    }

    // ---- the keeper ----

    /// The keeper does one thing: it tells the app what it holds, begins a round, or goes on with one.
    fn keep(&mut self) {
        if let Some((slot, at)) = self.moved.pop_front_if(|_| self.dice.once_in(2)) {
            let what = Incoming::Moved { at: Some(at) };
            self.on(Event::Incoming { slot, what });
            return;
        }
        if self.news && self.dice.once_in(2) {
            self.news = false;
            let held = self.keeper.iter().map(|(key, (program, at))| Held {
                working: program.turn.is_some(),
                ..held(*key, &program.id, Some(*at))
            });
            let held = held.collect();
            self.on(Event::Tied(Tied { tie: Tie::Kept, held }));
            return;
        }
        let keys: Vec<u64> = self.keeper.keys().copied().collect();
        if let Some(key) = self.dice.pick(&keys).filter(|_| !self.dice.once_in(4)) {
            let (mut program, mut at) = self.keeper.remove(&key).expect("it is there");
            self.news = true;
            if !program.taken.is_empty() {
                let text = std::mem::take(&mut program.taken);
                self.kept.extend(text.iter().cloned());
                self.saved
                    .entry(program.id.clone())
                    .or_default()
                    .push(text.join("\n\n"));
            } else if !self.calm && self.dice.once_in(20) {
                return; // it ends
            } else if program.turn.is_some() {
                program.go_on(&mut self.dice);
            } else if !self.calm {
                at = self.round(&mut program);
            }
            self.keeper.insert(key, (program, at));
            return;
        }
        let saved: Vec<String> = self.saved.keys().cloned().collect();
        let Some(id) = self.dice.pick(&saved).filter(|_| !self.calm && !self.quitting) else {
            return;
        };
        let taken = self.terminal.contains(&id)
            || self.changes(&id)
            || self.programs.values().any(|program| program.id == id)
            || self.keeper.values().any(|(program, _)| program.id == id);
        if !taken {
            let mut program = Program::new(id);
            program.distrusted = self.distrusts; // as far as the app can know
            program.was_distrusted = self.distrusts;
            let at = self.round(&mut program);
            self.keys += 1;
            self.keeper.insert(self.keys, (program, at));
            self.news = true;
        }
    }

    /// A round begins. What was said before is in the past of the chat.
    fn round(&mut self, program: &mut Program) -> u64 {
        program.out = [FromWaja::Session {
            id: program.id.clone(),
            protocol: 2,
            features: vec![],
            agent: None,
        }]
        .into();
        program.begin(Why::Schedule);
        program.taken = vec![format!("round {}", self.dice.0)];
        self.saved[&program.id].len() as u64
    }

    // ---- the programs ----

    /// A program does one thing: it keeps what it took, reads a line, or goes on with its turn.
    fn work(&mut self) {
        let slots: Vec<Slot> = self.programs.keys().copied().collect();
        let Some(slot) = self.dice.pick(&slots) else { return };
        let program = self.programs.get_mut(&slot).expect("it is open");
        if program.dead.is_some() {
            return;
        }
        let risk = if program.taken.is_empty() { 50 } else { 10 }; // the moment that matters most
        if !self.calm && self.dice.once_in(risk) {
            program.dead = Some(None); // it dies, and what it has not read or kept is lost
            return;
        }
        if !program.taken.is_empty() {
            let text = std::mem::take(&mut program.taken);
            self.kept.extend(text.iter().cloned());
            let chat = self.saved.entry(program.id.clone()).or_default();
            chat.push(text.join("\n\n"));
            program.join();
            return;
        }
        if program.closed && program.inbox.is_empty() {
            if program.turn.is_some() {
                program.interrupt();
            }
            program.dead = Some(None);
            return;
        }
        match program.inbox.pop_front() {
            Some(message) if self.dice.once_in(2) || program.closed => match message {
                ToWaja::Message { id, text, compose, .. } => {
                    if self.dice.once_in(20) {
                        let id = self.dice.once_in(2).then_some(id);
                        let text = "Line too long".into();
                        program.out.push_back(FromWaja::Bad { id, text });
                    } else if program.turn.is_some() || !program.queue.is_empty() {
                        program.queue.push_back((id, text, compose));
                        program.out.push_back(FromWaja::Queued { id });
                    } else {
                        program.begin(Why::Message);
                        program.taken = vec![text];
                    }
                }
                ToWaja::Continue {} => {
                    if program.turn.is_some() || self.saved.get(&program.id).is_none_or(Vec::is_empty) {
                        let text = "A message is being answered".into();
                        program.out.push_back(FromWaja::Bad { id: None, text });
                    } else {
                        program.begin(Why::Continue);
                    }
                }
                ToWaja::Due {} | ToWaja::Room(_) | ToWaja::RoomResult { .. } => {
                    panic!("only the keeper says that")
                }
                ToWaja::Compact { .. } => panic!("no manual compaction in this model"),
                ToWaja::BrowserResult { .. } => panic!("no browser in this model"),
                ToWaja::Choose { .. } => panic!("no choices in this model"),
                ToWaja::TurnAccess { .. } => panic!("turn access was not advertised"),
                ToWaja::Answer { id, allow } => {
                    let turn = program.turn.as_mut().filter(|turn| turn.ask == Some(id));
                    if let Some(turn) = turn {
                        turn.ask = None;
                        program.out.push_back(FromWaja::Asked { id, allow });
                    } else {
                        let text = format!("No question {id} is open");
                        program.out.push_back(FromWaja::Bad { id: Some(id), text });
                    }
                }
                ToWaja::Command { id, line } => {
                    let stops = line == "stop" && program.turn.is_some();
                    let output = match line.as_str() {
                        "terminals" if program.runs => SERVER,
                        "terminals" => NOTHING,
                        _ if line.starts_with("revert") => "Updated a\nSnapshot 89abcdef0123456789abcdef",
                        _ => "",
                    };
                    let code = i32::from(line == "stop" && !stops);
                    let output = output.to_string();
                    program.out.push_back(FromWaja::Reply { id, output, code });
                    if stops {
                        program.interrupt();
                    }
                }
            },
            Some(message) => program.inbox.push_front(message),
            None if program.turn.is_some() => program.go_on(&mut self.dice),
            None if !program.queue.is_empty() => {
                program.begin(Why::Queue);
                let queue = program.queue.iter();
                let count = Compose::joined(queue.map(|(_, text, compose)| (compose, compose.is_goal(text))));
                let queue: Vec<_> = program.queue.drain(..count).collect();
                if self.dice.once_in(5) {
                    program.turn = None; // it fails at once, and nobody read them
                    let text = "custom answered 500".into();
                    program.out.push_back(FromWaja::Error { text });
                } else {
                    for (id, text, _) in queue {
                        program.taken.push(text); // as one message
                        program.out.push_back(FromWaja::Read { id });
                    }
                }
            }
            None if !self.calm && self.dice.once_in(20) => {
                program.begin([Why::Background, Why::Schedule][self.dice.roll(2) as usize]);
            }
            None if program.runs && self.dice.once_in(if self.calm { 8 } else { 100 }) => program.runs = false,
            None => {}
        }
    }
}

impl Program {
    fn has_to_do(&self) -> bool {
        !self.inbox.is_empty() || !self.out.is_empty() || self.dead.is_some()
    }

    fn begin(&mut self, why: Why) {
        self.turn = Some(Turn::default());
        self.out.push_back(FromWaja::Turn {
            why,
            at: None,
            text: None,
            from: None,
        });
    }

    /// The turn takes the next message of those that join it.
    fn join(&mut self) {
        if self.joining > 0
            && let Some((id, text, _)) = self.queue.pop_front()
        {
            self.joining -= 1;
            self.taken = vec![text];
            self.out.push_back(FromWaja::Read { id });
        }
    }

    /// The end of what the turn has open.
    fn finish(&mut self, allow: Allow, state: StepState) {
        let Some(turn) = &mut self.turn else { return };
        if let Some(id) = turn.ask.take() {
            self.out.push_back(FromWaja::Asked { id, allow });
        }
        if let Some(id) = turn.step.take() {
            self.out.push_back(FromWaja::Step(Step {
                id,
                state,
                tool: None,
                text: None,
                took: None,
                output: Some("out".into()),
                parent: None,
                again: false,
                diff: None,
                turn: None,
                about: None,
                plan: None,
            }));
        }
    }

    fn interrupt(&mut self) {
        self.finish(Allow::No, StepState::Stopped);
        self.turn = None;
        let text = "Interrupted".into();
        self.out.push_back(FromWaja::Error { text });
    }

    /// The turn does one thing more.
    fn go_on(&mut self, dice: &mut Dice) {
        let turn = self.turn.as_mut().expect("a turn runs");
        if turn.ask.is_some() {
            return; // it waits for the user
        }
        if let Some(step) = turn.step {
            if dice.once_in(2) {
                self.asks += 1;
                turn.ask = Some(self.asks);
                self.out.push_back(FromWaja::Ask(Ask {
                    id: self.asks,
                    step: Some(step),
                    tool: "terminal".into(),
                    args: Default::default(),
                    cwd: String::new(),
                    reason: Reason::Change,
                    member: None,
                }));
                return;
            }
            let state = [StepState::Ok, StepState::Open][dice.roll(2) as usize];
            self.runs |= state == StepState::Open;
            self.finish(Allow::No, state);
            self.joining = self.queue.len();
            self.join();
            return;
        }
        let mut say = |message| self.out.push_back(message);
        match dice.roll(9) {
            8 => say(FromWaja::Thinking { text: "hm ".into() }),
            0..=2 => {
                turn.piece += "la ";
                say(FromWaja::Delta { text: "la ".into() });
            }
            3 => {
                let text = std::mem::take(&mut turn.piece);
                if !text.is_empty() {
                    say(FromWaja::Assistant { text });
                }
                let text = "cannot be reached".into();
                say(FromWaja::Waiting { text });
            }
            4..=5 => {
                say(FromWaja::Usage(Default::default()));
                let text = std::mem::take(&mut turn.piece);
                if !text.is_empty() {
                    say(FromWaja::Assistant { text });
                }
                self.steps += 1;
                turn.step = Some(self.steps);
                say(FromWaja::Step(Step {
                    id: self.steps,
                    state: StepState::Running,
                    tool: Some("terminal".into()),
                    text: Some("ls".into()),
                    took: None,
                    output: None,
                    parent: None,
                    again: false,
                    diff: None,
                    turn: None,
                    about: None,
                    plan: None,
                }));
            }
            _ => {
                let text = "custom answered 401".into();
                let ends = [FromWaja::Done {}, FromWaja::Error { text }];
                say(ends[dice.roll(2) as usize].clone());
                self.turn = None;
            }
        }
    }
}

#[test]
fn what_has_to_hold_holds_whatever_happens() {
    let mut all: BTreeMap<String, usize> = BTreeMap::new();
    for seed in 1..=48_u64 {
        let mut world = World::new(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        world.on(Event::Started);
        world.keeps = seed % 2 == 0;
        if world.keeps {
            let (tie, held) = (Tie::Kept, vec![]);
            world.on(Event::Tied(Tied { tie, held }));
        } else if seed % 4 == 1 {
            world.on(Event::NoKeeper);
        }
        for step in 0..1000 {
            if step % 50 == 49 {
                world.act(Action::LoadSchedules);
            }
            world.step();
        }
        world.settle(seed);
        for _ in 0..100 {
            world.step();
        }
        // the app ends in the middle of it, and everything ends with it
        world.quitting = true;
        let keeps = seed % 4 == 0;
        world.act(if keeps { Action::QuitKeeping } else { Action::Quit });
        for _ in 0..20_000 {
            if world.seen.quit > 0 {
                break;
            }
            world.step();
        }
        // one that leaves the keeper alone waits for what the user has sent, which may wait for them
        let waits = keeps && world.d.shell.chats().iter().any(Chat::works);
        assert!(world.seen.quit == 1 || waits, "seed {seed}: the app ends");
        let seen = &world.seen;
        for (what, count) in [
            ("a program died in a turn", seen.died),
            ("and had not kept what it took", seen.not_kept),
            ("a program did not start", seen.not_started),
            ("a message was sent again", seen.again),
            ("a terminal had the chat", seen.elsewhere),
            ("a chat was opened again", seen.reopened),
            ("a program was closed", seen.closed),
            ("one stayed for what runs there", seen.kept_for_what_runs),
            ("and was closed by the user", seen.renewed),
            ("a chat was deleted", seen.deleted),
            ("somebody else deleted one", seen.taken_away),
            ("a message waited for the setup", seen.held),
            ("a chat that goes took no text", seen.refused),
            ("a message was sent in a turn without trust", seen.sent_without_trust),
            ("the app took over a round", seen.taken_over),
            ("the next one had begun", seen.moved),
            ("it had ended before", seen.ended_before),
            ("a chat was opened for its clock", seen.woken),
        ] {
            *all.entry(what.into()).or_default() += count;
        }
    }
    // the runs went where it is interesting
    assert!(all.values().all(|count| *count >= 10), "{all:#?}");
}
