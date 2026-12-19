//! The shell under some ten thousand events in an order nobody thought of, with a `waja` that
//! answers sensibly, sometimes late and sometimes not at all. The seeds are fixed.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use waja_app::chat::{From, Item, Sent, Slot, Trouble, Work};
use waja_app::port::{Call, Incoming};
use waja_app::shell::{Action, Effect, Event, Page};
use waja_protocol::{
    self as protocol, Allow, Ask, ChatItem, FromWaja, Query, Reason, Step, StepState, ToWaja, Transcript, Why,
    encode_query,
};

use crate::drive::Drive;

/// Numbers that only look like chance.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % sides
    }

    /// True once in `sides` times.
    fn once_in(&mut self, sides: u64) -> bool {
        self.roll(sides) == 0
    }

    fn pick<T: Clone>(&mut self, all: &[T]) -> Option<T> {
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
    /// What it said and the app has not heard yet.
    out: VecDeque<FromWaja>,
    turn: Option<Turn>,
    queue: Vec<(u64, String)>,
    steps: u64,
    asks: u64,
    /// Whether the app closed it.
    closed: bool,
    /// It has ended, with this reason. The app hears of it behind all it said.
    dead: Option<Option<String>>,
}

#[derive(Default)]
struct Seen {
    died: usize,
    lost: usize,
    again: usize,
    elsewhere: usize,
    reopened: usize,
    closed: usize,
    deleted: usize,
    quit: usize,
}

struct World {
    d: Drive,
    dice: Dice,
    programs: BTreeMap<Slot, Program>,
    /// The saved chats: what the user said in each, as far as `waja` took it.
    saved: BTreeMap<String, Vec<String>>,
    /// The chats that a terminal has open.
    terminal: BTreeSet<String>,
    /// The calls that run, with the answer each will give.
    calls: Vec<(u64, Result<String, String>)>,
    /// Every text the user sent in the app, and the chat it went to.
    texts: BTreeMap<String, Slot>,
    taken: BTreeSet<String>,
    ids: u64,
    /// Whether nothing new is begun: what runs comes to its end.
    calm: bool,
    /// Whether the app was told to end. It takes nothing in from the user any more.
    quitting: bool,
    seen: Seen,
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
            texts: BTreeMap::new(),
            taken: BTreeSet::new(),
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
        for effect in effects {
            assert_eq!(self.seen.quit, 0, "nothing comes behind the end: {effect:?}");
            self.host(effect, &told);
        }
        self.check(&told);
    }

    fn act(&mut self, action: Action) {
        self.on(Event::User(action));
    }

    fn host(&mut self, effect: Effect, told: &str) {
        match effect {
            Effect::Open { slot, open } => {
                let id = open.chat.unwrap_or_else(|| {
                    self.ids += 1;
                    format!("c{}", self.ids)
                });
                let twice = self.programs.iter().any(|(s, p)| *s == slot || p.id == id);
                assert!(!twice, "{told}: a second program for {slot} {id}");
                self.seen.reopened += usize::from(self.saved.contains_key(&id));
                let mut program = Program {
                    id: id.clone(),
                    inbox: VecDeque::new(),
                    out: VecDeque::new(),
                    turn: None,
                    queue: vec![],
                    steps: 0,
                    asks: 0,
                    closed: false,
                    dead: None,
                };
                if self.terminal.contains(&id) {
                    program.dead = Some(Some(format!("The chat {id} is open in another session")));
                } else if self.dice.once_in(15) {
                    program.dead = Some(Some("config.json: expected value".into()));
                } else {
                    program.out.push_back(FromWaja::Session {
                        id,
                        protocol: 2,
                        features: vec![],
                    });
                }
                self.programs.insert(slot, program);
            }
            Effect::Send { slot, message } => {
                let program = self.programs.get_mut(&slot);
                let program = program.unwrap_or_else(|| panic!("{told}: {slot} is not open for {message:?}"));
                assert!(!program.closed, "{told}: {slot} is closing, for {message:?}");
                program.inbox.push_back(message);
            }
            Effect::Close { slot } => {
                let program = self.programs.get_mut(&slot);
                let program = program.unwrap_or_else(|| panic!("{told}: {slot} is not open to be closed"));
                assert!(!program.closed, "{told}: {slot} is closed twice");
                program.closed = true;
                self.seen.closed += 1;
            }
            Effect::Call { call, what, .. } => {
                let answer = self.answer(&what);
                self.calls.push((call, answer));
            }
            Effect::Quit => {
                assert!(self.programs.is_empty(), "{told}: a program is left behind");
                self.seen.quit += 1;
            }
            Effect::Copy(_) | Effect::ShowWindow | Effect::AskQuit { .. } | Effect::AskToTerminal { .. } => {}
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
        let held = |world: &World, id: &str| world.terminal.contains(id) || world.programs.values().any(|p| p.id == id);
        match call {
            Call::Query { what } => {
                let answer = match what.split_once(' ') {
                    Some((_, id)) => {
                        let items = self.saved.get(id).ok_or("No such chat")?;
                        Query::Chat(Transcript {
                            id: id.into(),
                            title: format!("The {id}"),
                            cwd: "/work".into(),
                            items: items
                                .iter()
                                .map(|text| protocol::Item::User { text: text.clone() })
                                .collect(),
                        })
                    }
                    None if what == "chats" => Query::Chats(
                        self.saved
                            .keys()
                            .map(|id| ChatItem {
                                id: id.clone(),
                                title: format!("The {id}"),
                                cwd: "/work".into(),
                                updated: 1,
                                open: held(self, id),
                            })
                            .collect(),
                    ),
                    None if what == "setup" => {
                        return Ok(
                            r#"{"setup":{"provider":"p","model":"m","url":"","key":"set","ready":true}}"#.into(),
                        );
                    }
                    None if what == "models" => Query::Models(vec!["m".into()]),
                    None if what == "providers" => Query::Providers(vec![]),
                    None => Query::Folder(vec![]),
                };
                Ok(encode_query(&answer))
            }
            Call::Delete { chat } => {
                if held(self, chat) {
                    return Err(format!("The chat {chat} is open in another session"));
                }
                self.saved.remove(chat).ok_or("No such chat")?;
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
        let shell = &self.d.shell;
        let mut ids = BTreeSet::new();
        let mut found: BTreeMap<&str, usize> = BTreeMap::new();
        for chat in shell.chats() {
            if let Some(id) = &chat.id {
                assert!(ids.insert(id), "{told}: two chats are {id}");
            }
            let busy = chat.work != Work::Idle;
            assert!(chat.asks.is_empty() || busy, "{told}: a question without a turn");
            assert!(!busy || chat.works(), "{told}: {chat:?}");
            let program = self.programs.get(&chat.slot);
            assert!(program.is_some() || !busy, "{told}: work without a program");
            let quiet = program.is_none_or(|p| {
                p.inbox.is_empty() && p.out.is_empty() && p.turn.is_none() && p.queue.is_empty() && p.dead.is_none()
            });
            assert!(!quiet || !busy, "{told}: waja rests and the chat does not: {chat:?}");
            for item in chat.items.iter() {
                let Item::User { text, state, .. } = item else { continue };
                *found.entry(text).or_default() += 1;
                if !chat.works() {
                    assert_ne!(*state, Sent::Queued, "{told}: {text} waits in a chat that rests");
                }
                if !chat.works() && quiet {
                    let taken = self.taken.contains(text);
                    assert_eq!(*state == Sent::Read, taken, "{told}: {text} is {state:?}");
                }
            }
        }
        for (text, slot) in &self.texts {
            if shell.chat(*slot).is_some() {
                assert_eq!(found.get(text.as_str()), Some(&1), "{told}: {text} is there once");
            }
        }
        if self.seen.quit == 0
            && let Some(slot) = shell.island_chat(self.d.now)
        {
            assert!(
                shell.writable(slot),
                "{told}: the island goes where nothing can be sent"
            );
        }
    }

    // ---- what happens ----

    /// One thing happens.
    fn step(&mut self) {
        match self.dice.roll(12) {
            0..=2 if self.calm => self.answer_a_question(),
            0..=2 => self.user(),
            3..=5 => self.work(),
            6..=8 => self.hear(),
            9 => self.called(),
            10 => {
                self.d.now += [0.1, 5.0, 61.0, 601.0][self.dice.roll(4) as usize];
                self.on(Event::Tick);
            }
            _ => self.terminal(),
        }
    }

    /// Nobody begins anything. Then every chat has to come to rest, and let its program go.
    fn settle(&mut self, seed: u64) {
        self.calm = true;
        for _ in 0..50_000 {
            if self.programs.is_empty() && self.calls.is_empty() {
                let chats = self.d.shell.chats();
                assert!(chats.iter().all(|chat| !chat.works()), "seed {seed}: {chats:#?}");
                self.calm = false;
                return;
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
        let from = if self.dice.once_in(2) {
            From::Island
        } else {
            From::Window
        };
        match self.dice.roll(24) {
            0..=7 => self.send(from),
            8..=9 => self.act(Action::Pick { chat }),
            10..=13 => self.answer_a_question(),
            14 => self.act(Action::Stop { slot }),
            15..=16 => self.act(Action::GoOn { slot }),
            17 => {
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
            18 => self.act(Action::Rename {
                chat,
                title: "New".into(),
            }),
            19 if self.dice.once_in(4) => self.act(Action::Delete { chat }),
            20 if self.dice.once_in(2) => self.act(Action::ToTerminalNow { slot }),
            20 => self.act(Action::ToTerminal { slot }),
            21 => self.act(Action::NewChat { from, cwd: None }),
            22 if self.dice.once_in(2) => self.act(Action::SetModel { id: "m".into() }),
            22 => self.act(Action::Trust {
                folder: "/work".into(),
                on: true,
            }),
            _ => {
                self.act(Action::Type {
                    slot: Some(slot),
                    text: "half a tho".into(),
                });
                self.act(Action::Page(Page::Needs));
            }
        }
    }

    fn answer_a_question(&mut self) {
        let asks: Vec<(Slot, u64)> = self.d.shell.chats().iter().fold(vec![], |mut all, chat| {
            all.extend(chat.asks.iter().map(|ask| (chat.slot, ask.what.id)));
            all
        });
        if let Some((slot, ask)) = self.dice.pick(&asks) {
            let allow = if self.dice.once_in(3) { Allow::No } else { Allow::Once };
            self.act(Action::Answer { slot, ask, allow });
        }
    }

    fn send(&mut self, from: From) {
        let shell = &self.d.shell;
        let slot = match from {
            From::Island => shell.island_chat(self.d.now),
            From::Window => shell.shown(),
        };
        let text = format!("text {}", self.texts.len());
        self.act(Action::Type {
            slot,
            text: text.clone(),
        });
        self.act(Action::Send { from });
        let went = self.d.shell.chats().iter().find(|chat| {
            let here = |item: &Item| matches!(item, Item::User { text: t, .. } if *t == text);
            chat.items.iter().any(here)
        });
        if let Some(chat) = went {
            self.texts.insert(text, chat.slot);
        } else if !self.quitting {
            let kept = self.d.shell.draft(slot) == text;
            assert!(kept, "what is not sent stays: {text}");
        }
    }

    /// The app hears the next thing that a program said.
    fn hear(&mut self) {
        let slots: Vec<Slot> = self.programs.keys().copied().collect();
        let Some(slot) = self.dice.pick(&slots) else { return };
        let program = self.programs.get_mut(&slot).expect("it is open");
        let what = match program.out.pop_front() {
            Some(message) => Incoming::Message(message),
            None => {
                let Some(said) = program.dead.take() else { return };
                self.programs.remove(&slot);
                let closed_by_itself = said.is_some();
                self.on(Event::Incoming {
                    slot,
                    what: Incoming::Gone { said },
                });
                if let Some(chat) = self.d.shell.chat(slot) {
                    self.seen.died += usize::from(chat.trouble == Some(Trouble::Died));
                    let elsewhere = chat.trouble == Some(Trouble::OpenElsewhere);
                    self.seen.elsewhere += usize::from(closed_by_itself && elsewhere);
                    let lost = |item: &&Item| matches!(item, Item::User { state: Sent::Lost, .. });
                    self.seen.lost += chat.items.iter().filter(lost).count();
                }
                return;
            }
        };
        self.on(Event::Incoming { slot, what });
    }

    fn called(&mut self) {
        if !self.calls.is_empty() {
            let at = self.dice.roll(self.calls.len() as u64) as usize;
            let (call, result) = self.calls.remove(at); // in any order
            self.on(Event::Called { call, result });
        }
    }

    /// Somebody opens a chat in a terminal, says something there, or leaves.
    fn terminal(&mut self) {
        let saved: Vec<String> = self.saved.keys().cloned().collect();
        let Some(id) = self.dice.pick(&saved) else { return };
        if self.terminal.contains(&id) {
            if self.dice.once_in(2) {
                let text = format!("there {}", self.dice.0);
                self.taken.insert(text.clone());
                self.saved.get_mut(&id).expect("it is saved").push(text);
            } else {
                self.terminal.remove(&id);
            }
        } else if !self.calm && self.dice.once_in(3) && !self.programs.values().any(|program| program.id == id) {
            self.terminal.insert(id);
        }
    }

    // ---- the programs ----

    /// A program does one thing: it reads a line, or goes on with its turn.
    fn work(&mut self) {
        let slots: Vec<Slot> = self.programs.keys().copied().collect();
        let Some(slot) = self.dice.pick(&slots) else { return };
        let program = self.programs.get_mut(&slot).expect("it is open");
        if program.dead.is_some() {
            return;
        }
        if !self.calm && self.dice.once_in(60) {
            program.dead = Some(None); // it dies, and what it has not read is lost
            return;
        }
        if program.closed && program.inbox.is_empty() {
            if program.turn.is_some() {
                program.interrupt();
            }
            program.dead = Some(None);
            return;
        }
        let told = &mut self.saved;
        let taken = &mut self.taken;
        let mut take = |id: &str, text: &str| {
            taken.insert(text.to_string());
            told.entry(id.to_string()).or_default().push(text.to_string());
        };
        match program.inbox.pop_front() {
            Some(message) if self.dice.once_in(2) || program.closed => match message {
                ToWaja::Message { id, text, .. } => {
                    if self.dice.once_in(20) {
                        let id = self.dice.once_in(2).then_some(id);
                        let text = "Line too long".into();
                        program.out.push_back(FromWaja::Bad { id, text });
                    } else if program.turn.is_some() || !program.queue.is_empty() {
                        program.queue.push((id, text));
                        program.out.push_back(FromWaja::Queued { id });
                    } else {
                        take(&program.id, &text);
                        program.begin(Why::Message);
                    }
                }
                ToWaja::Continue {} => {
                    if program.turn.is_some() || !self.saved.contains_key(&program.id) {
                        let text = "A message is being answered".into();
                        program.out.push_back(FromWaja::Bad { id: None, text });
                    } else {
                        program.begin(Why::Continue);
                    }
                }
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
                        "terminals" if self.dice.once_in(2) => "1  sleep 600\n",
                        "terminals" => "No running terminals\n",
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
            None if program.turn.is_some() => {
                for (id, text) in program.go_on(&mut self.dice) {
                    take(&program.id, &text);
                    program.out.push_back(FromWaja::Read { id });
                }
            }
            None if !program.queue.is_empty() => {
                program.begin(Why::Queue);
                let queue = std::mem::take(&mut program.queue);
                if self.dice.once_in(5) {
                    program.turn = None; // it fails at once, and nobody read them
                    let text = "custom answered 500".into();
                    program.out.push_back(FromWaja::Error { text });
                } else {
                    for (id, text) in queue {
                        take(&program.id, &text);
                        program.out.push_back(FromWaja::Read { id });
                    }
                }
            }
            None if !self.calm && self.dice.once_in(20) && self.saved.contains_key(&program.id) => {
                program.begin(Why::Background)
            }
            None => {}
        }
    }
}

impl Program {
    fn begin(&mut self, why: Why) {
        self.turn = Some(Turn::default());
        self.out.push_back(FromWaja::Turn { why });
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
            }));
        }
    }

    fn interrupt(&mut self) {
        self.finish(Allow::No, StepState::Failed);
        self.turn = None;
        let text = "Interrupted".into();
        self.out.push_back(FromWaja::Error { text });
    }

    /// The turn does one thing more. Gives the messages of the queue that it reads.
    fn go_on(&mut self, dice: &mut Dice) -> Vec<(u64, String)> {
        let turn = self.turn.as_mut().expect("a turn runs");
        if turn.ask.is_some() {
            return vec![]; // it waits for the user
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
                return vec![];
            }
            self.finish(Allow::No, [StepState::Ok, StepState::Open][dice.roll(2) as usize]);
            return std::mem::take(&mut self.queue);
        }
        let mut say = |message| self.out.push_back(message);
        match dice.roll(8) {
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
                }));
            }
            _ => {
                let text = "custom answered 401".into();
                let ends = [FromWaja::Done {}, FromWaja::Error { text }];
                say(ends[dice.roll(2) as usize].clone());
                self.turn = None;
            }
        }
        vec![]
    }
}

#[test]
fn what_has_to_hold_holds_whatever_happens() {
    let mut all = Seen::default();
    for seed in 1..=12_u64 {
        let mut world = World::new(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        world.on(Event::Started);
        for _ in 0..1000 {
            world.step();
        }
        world.settle(seed);
        for _ in 0..100 {
            world.step();
        }
        // the app ends in the middle of it, and everything ends with it
        world.quitting = true;
        world.act(Action::Quit);
        for _ in 0..20_000 {
            if world.seen.quit > 0 {
                break;
            }
            world.step();
        }
        assert_eq!(world.seen.quit, 1, "seed {seed}: the app ends");
        let seen = &world.seen;
        for (sum, one) in [
            (&mut all.died, seen.died),
            (&mut all.lost, seen.lost),
            (&mut all.again, seen.again),
            (&mut all.elsewhere, seen.elsewhere),
            (&mut all.reopened, seen.reopened),
            (&mut all.closed, seen.closed),
            (&mut all.deleted, seen.deleted),
        ] {
            *sum += one;
        }
    }
    // the runs went where it is interesting
    let seen = [
        all.died,
        all.lost,
        all.again,
        all.elsewhere,
        all.reopened,
        all.closed,
        all.deleted,
    ];
    assert!(seen.iter().all(|count| *count >= 10), "{seen:?}");
}
