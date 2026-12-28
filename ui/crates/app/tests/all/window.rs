//! The window with its chats, as it is drawn, and what it sends when it is used. The shell is the
//! real one; a test speaks for `waja`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use rune::{ElementInfo, Env, Ime, Key, KeyEvent, Mods, Runtime, Tx};
use waja_app::chat::{Chat, From, Sent, Slot, Trouble, Work};
use waja_app::port::{Call, Incoming, Tie, Tied};
use waja_app::shell::{Action, Effect, Event, Page, Settings, Shell};
use waja_app::views::chat;
use waja_app::views::unfit::Unfit;
use waja_app::views::window::{self, Host};
use waja_app::{SCENES, Screen, words};
use waja_protocol::{self as protocol, ChatItem, FromWaja, Query, ToWaja, Transcript, decode_from, encode_query};

use crate::agents::{agents, six};
use crate::drive::{
    DONE, FOLDER, NO_MODEL, NOTHING, OK, SERVER, SETUP, TURN, WAJA, brief, call, chats, held, item, kept, opened,
    session,
};
use crate::look::side_by_side;

pub const WIDE: (f32, f32) = (1140.0, 780.0);
const ASK: &str = r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"rm a"}}
    {"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm a"},"cwd":"/home/me/Waja","reason":"change"}}"#;

/// The program around the window, without a screen or a `waja`.
struct Fake {
    replies: Rc<RefCell<Vec<String>>>,
    now: Rc<Cell<f64>>,
    /// Whether the window is closed.
    hidden: Rc<Cell<bool>>,
    heard: Rc<RefCell<Vec<Effect>>>,
    /// What each program answers at once when it is asked what runs in its terminals. Nothing when it
    /// hangs.
    runs: Rc<Cell<&'static str>>,
    /// How often the app was to be tried again.
    tried: Rc<Cell<usize>>,
    predict: Rc<Cell<bool>>,
    notifies: Rc<Cell<bool>>,
    connects: Rc<Cell<bool>>,
    images: rune::ImageCache,
    /// The files there are, by their whole paths.
    files: Rc<RefCell<Vec<String>>>,
    /// The first messages that were to be named.
    titles: Rc<RefCell<Vec<String>>>,
}

impl Host for Fake {
    fn login(&mut self, on: Option<bool>) {
        self.replies.borrow_mut().push(format!("login {on:?}"));
    }
    fn ask_to_notify(&mut self) -> bool {
        self.replies.borrow_mut().push("ask to notify".into());
        self.notifies.get()
    }
    fn title(&mut self, _slot: Slot, _cwd: &str, user: &str) {
        self.titles.borrow_mut().push(user.to_owned());
    }
    fn file(&self, path: &str) -> Option<String> {
        self.files.borrow().iter().find(|file| *file == path).cloned()
    }
    fn named(&self, root: &str, name: &str) -> Vec<String> {
        let files = self.files.borrow();
        let same = files.iter().filter(|file| file.starts_with(root));
        same.filter(|file| file.ends_with(&format!("/{name}")))
            .cloned()
            .collect()
    }
    fn visible_time(&self) -> Option<f64> {
        (!self.hidden.get()).then(|| self.now.get())
    }
    fn read_file(&self, path: &str) -> bool {
        self.replies.borrow_mut().push(format!("read {path}"));
        true
    }
    fn connects_apps(&self) -> bool {
        self.connects.get()
    }
    fn reveal(&self, path: &str) -> bool {
        self.replies.borrow_mut().push(format!("reveal {path}"));
        true
    }
    fn draft_agent(&mut self, number: u64, _cwd: &str, name: &str, job: &str) -> bool {
        self.replies.borrow_mut().push(format!("draft {number} {name} | {job}"));
        true
    }
    fn follow_up(&mut self, _talk: window::Talk, _number: u64, _cwd: &str, user: &str, answer: &str) -> bool {
        if !self.predict.get() {
            return false;
        }
        self.replies.borrow_mut().push(format!("follow-up {user} | {answer}"));
        true
    }
    fn thumbnail(&self, path: &str, _root: Option<&str>) -> Option<rune::Image> {
        matches!(path, "/tmp/preview.png" | "/tmp/second.jpg")
            .then(|| self.images.rgba(1, 1, vec![0_u8, 128, 255, 255]))
    }
    fn image_preview(&self, path: &str, root: Option<&str>) -> Option<rune::Image> {
        self.thumbnail(path, root)?;
        let image = self.images.rgba(800, 600, vec![255; 800 * 600 * 4]);
        image.wait().unwrap();
        Some(image)
    }
    fn save_image(&self, path: &str, _root: Option<&str>, dest: &std::path::Path) -> bool {
        self.replies
            .borrow_mut()
            .push(format!("copy {path} to {}", dest.display()));
        true
    }
    fn save_text(&self, text: &str, dest: &std::path::Path) -> bool {
        self.replies
            .borrow_mut()
            .push(format!("write {} {text}", dest.display()));
        true
    }
    fn bookmarks(&mut self, source: &str, _thai: bool) {
        self.replies.borrow_mut().push(format!("bookmarks {source}"));
    }
    fn pair(&mut self, action: window::PairAction, generation: u64, _folder: &str) -> bool {
        let name = match action {
            window::PairAction::Start => "start",
            window::PairAction::Remote => "remote",
            window::PairAction::Accept => "accept",
            window::PairAction::Stop => "stop",
        };
        self.replies.borrow_mut().push(format!("{name} {generation}"));
        true
    }
    fn install_release(&mut self, release: &waja_app::views::updates::Release) -> bool {
        self.replies
            .borrow_mut()
            .push(format!("install {}", release.installer().unwrap().0));
        true
    }
    fn check_release(&mut self) -> bool {
        self.replies.borrow_mut().push("check-release".into());
        true
    }
    fn browser_command(&mut self, ticket: u64, _msg: &waja_protocol::FromWaja) -> bool {
        self.replies.borrow_mut().push(format!("browser {ticket}"));
        true
    }
    fn navigate(&mut self, url: &str) {
        self.replies.borrow_mut().push(format!("web {url}"));
    }
    fn save_team(&mut self, view: window::TeamView) {
        self.replies.borrow_mut().push(format!("team {}", view.code()));
    }
    fn read_back(&mut self, text: &str, _: f32) {
        self.replies.borrow_mut().push(text.to_owned());
    }
    fn on(&mut self, shell: &mut Shell, event: Event, _: &mut Tx) {
        let mut effects = shell.on(event, self.now.get());
        while let Some(at) = effects
            .iter()
            .position(asks_terminals)
            .filter(|_| !self.runs.get().is_empty())
        {
            let Effect::Send {
                slot,
                message: ToWaja::Command { id, .. },
            } = effects.remove(at)
            else {
                unreachable!()
            };
            let output = self.runs.get().to_string();
            let what = Incoming::Message(FromWaja::Reply { id, output, code: 0 });
            effects.extend(shell.on(Event::Incoming { slot, what }, self.now.get()));
        }
        self.heard.borrow_mut().extend(effects);
    }

    fn tries_again(&mut self) {
        self.tried.set(self.tried.get() + 1);
    }
}

fn asks_terminals(effect: &Effect) -> bool {
    matches!(effect, Effect::Send { message: ToWaja::Command { line, .. }, .. } if line == "terminals")
}

pub struct Window {
    pub replies: Rc<RefCell<Vec<String>>>,
    pub rt: Runtime<Screen>,
    heard: Rc<RefCell<Vec<Effect>>>,
    runs: Rc<Cell<&'static str>>,
    tried: Rc<Cell<usize>>,
    pub predict: Rc<Cell<bool>>,
    /// Whether the system asks the user when the app wants to notify.
    pub notifies: Rc<Cell<bool>>,
    /// Whether apps can be connected there.
    pub connects: Rc<Cell<bool>>,
    files: Rc<RefCell<Vec<String>>>,
    titles: Rc<RefCell<Vec<String>>>,
    now: Rc<Cell<f64>>,
    pub hidden: Rc<Cell<bool>>,
    /// The question for the models that was asked last.
    asks_models: Option<u64>,
    asks_agents: Option<u64>,
    /// What can be seen of the answers of each question, frame by frame.
    pub seen: Vec<Seen>,
}

/// The answers as they are drawn in one frame, as somebody sees them who does not know the code: what
/// each button is called, and where it can be seen when nothing covers it.
pub struct Seen {
    pub at: f64,
    pub buttons: BTreeMap<String, [f32; 4]>,
    /// Whether a menu or a dialog is open, which takes every press.
    pub closed: bool,
}

/// Whether two places are the same for a person.
fn same(one: [f32; 4], other: [f32; 4]) -> bool {
    one.iter().zip(other).all(|(one, other)| (one - other).abs() <= 1.5)
}

impl Window {
    /// The app has begun, and `waja` has told these chats.
    pub fn new(size: (f32, f32), items: Vec<ChatItem>) -> Window {
        Window::with(size, SETUP, items)
    }

    pub fn with(size: (f32, f32), setup: &str, items: Vec<ChatItem>) -> Window {
        Window::begins(size, true, setup, items)
    }

    /// The first time the app is there, when nobody has confirmed a folder.
    pub fn first(size: (f32, f32), setup: &str) -> Window {
        Window::begins(size, false, setup, vec![])
    }

    fn begins(size: (f32, f32), made: bool, setup: &str, items: Vec<ChatItem>) -> Window {
        let (heard, tried) = (Rc::default(), Rc::default());
        let runs = Rc::new(Cell::new(NOTHING));
        let now = Rc::new(Cell::new(1000.0));
        let hidden = Rc::new(Cell::new(false));
        let replies = Rc::default();
        let predict = Rc::new(Cell::new(false));
        let notifies = Rc::new(Cell::new(false));
        let connects = Rc::new(Cell::new(true));
        let (files, titles) = (Rc::default(), Rc::default());
        let host = Fake {
            replies: Rc::clone(&replies),
            now: Rc::clone(&now),
            hidden: Rc::clone(&hidden),
            heard: Rc::clone(&heard),
            runs: Rc::clone(&runs),
            tried: Rc::clone(&tried),
            predict: Rc::clone(&predict),
            notifies: Rc::clone(&notifies),
            connects: Rc::clone(&connects),
            files: Rc::clone(&files),
            titles: Rc::clone(&titles),
            images: rune::ImageCache::new(std::sync::Arc::new(|| {})),
        };
        let settings = Settings {
            language: waja_app::language::Language::Thai,
            folder: FOLDER.into(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made,
        };
        let shell = Shell::new(settings, WAJA.into());
        let screen = Screen::new(shell, "/home/me".into(), Some(Box::new(host)));
        let rt = window::spec()
            .with_state(screen)
            .tab_visits_controls(true)
            .headless_runtime(size, Env::new(false, 2.0));
        let mut w = Window {
            replies,
            rt,
            heard,
            runs,
            tried,
            predict,
            notifies,
            connects,
            files,
            titles,
            now,
            hidden,
            asks_models: None,
            asks_agents: None,
            seen: vec![],
        };
        w.rt.frame(0.0);
        w.on(Event::Started);
        let effects = w.did();
        w.answer(call(&effects, "query setup"), Ok(setup));
        w.answer(call(&effects, "query chats"), Ok(&chats(items)));
        w.did();
        w.settle();
        w
    }

    /// A wide window with one chat that has a turn running.
    pub fn working() -> (Window, Slot) {
        let mut w = Window::new(WIDE, vec![]);
        let slot = w.begin("a1");
        (w, slot)
    }

    /// The page of the agents, once `waja` has told of the six that come with it.
    pub fn with_agents() -> Window {
        let six = agents(six());
        let mut w = Window::new(WIDE, vec![]);
        w.agents(Ok(&six));
        w.button("เอเจนต์");
        w.agents(Ok(&six));
        w
    }

    // ---- what happens ----

    pub fn on(&mut self, event: Event) {
        self.rt.update(|s, tx| s.on(event, tx));
        self.frame();
    }

    pub fn act(&mut self, action: Action) {
        self.on(Event::User(action));
    }

    /// What was to be done since this was last asked.
    pub fn did(&mut self) -> Vec<Effect> {
        let effects: Vec<Effect> = self.heard.borrow_mut().drain(..).collect();
        for effect in &effects {
            if let Effect::Call {
                call,
                what: Call::Query { what },
                ..
            } = effect
            {
                match what.as_str() {
                    "models" => self.asks_models = Some(*call),
                    "agents" => self.asks_agents = Some(*call),
                    _ => {}
                }
            }
        }
        effects
    }

    /// The provider tells its models, or why it does not.
    pub fn models(&mut self, result: Result<&str, &str>) {
        self.did();
        let asked = self.asks_models.take().expect("the models are asked for");
        self.answer(asked, result);
        self.settle();
    }

    /// `waja` tells its agents, or why it does not.
    pub fn agents(&mut self, result: Result<&str, &str>) {
        self.did();
        let asked = self.asks_agents.take().expect("the agents are asked for");
        self.answer(asked, result);
        self.settle();
    }

    pub fn answer(&mut self, call: u64, result: Result<&str, &str>) {
        let result = result.map(str::to_string).map_err(str::to_string);
        self.on(Event::Called { call, result });
    }

    pub fn says(&mut self, slot: Slot, lines: &str) {
        self.hears(slot, lines);
        self.settle();
    }

    /// As [`says`](Self::says), and no time has passed since.
    pub fn hears(&mut self, slot: Slot, lines: &str) {
        for line in lines.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let what = Incoming::Message(decode_from(line).unwrap_or_else(|e| panic!("{line}: {e}")));
            self.on(Event::Incoming { slot, what });
        }
    }

    pub fn gone(&mut self, slot: Slot, said: Option<&str>) {
        let said = said.map(str::to_string);
        let what = Incoming::Gone { said };
        self.on(Event::Incoming { slot, what });
        self.settle();
    }

    /// A new chat of the window that has an id, with a turn that runs. Its first message is `begin`.
    pub fn begin(&mut self, id: &str) -> Slot {
        self.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        self.did();
        let slot = self.shown();
        let text = "begin".to_string();
        self.act(Action::Type { slot: Some(slot), text });
        self.act(Action::Send { from: From::Window });
        assert_eq!(opened(&self.did()), slot);
        self.says(slot, &session(id));
        self.says(slot, TURN);
        self.did();
        slot
    }

    /// A saved chat that holds these pieces, each `user <text>` or `said <text>`.
    pub fn saved(&mut self, id: &str, lines: &[&str]) -> Slot {
        self.act(Action::Pick { chat: id.into() });
        let effects = self.did();
        self.answer(call(&effects, &format!("query chat {id}")), Ok(&kept(id, lines)));
        self.settle();
        self.shown()
    }

    pub fn frame(&mut self) {
        self.rt.frame(1.0 / 60.0);
        self.look();
    }

    /// Keeps what of the answers can be seen now.
    fn look(&mut self) {
        let at = self.rt.clock();
        let (mut buttons, mut closed) = (BTreeMap::new(), false);
        let asks = |chat: &Chat| !chat.asks.is_empty();
        let all = if self.rt.state.shell.chats().iter().any(asks) {
            self.all()
        } else {
            vec![]
        };
        for e in all {
            closed |= ["menu", "dialog", "alertdialog"].contains(&e.role);
            let answers = |key: &String| {
                ["once-", "whole-turn-", "refuse-"]
                    .iter()
                    .any(|what| key.starts_with(what))
            };
            let Some(key) = e.key.filter(answers).filter(|_| !e.exiting) else {
                continue;
            };
            let [x, y, w, h] = e.visible;
            let over = |[a, b, c, d]: [f32; 4]| a < x + w && a + c > x && b < y + h && b + d > y;
            let mut above = self.rt.drawn_above(&e.path).into_iter();
            if w > 0.0 && h > 0.0 && !above.any(|above| above.alpha > 0.05 && over(above.rect)) {
                buttons.insert(key, e.visible);
            }
        }
        self.seen.retain(|seen| seen.at > at - 3.0);
        self.seen.push(Seen { at, buttons, closed });
    }

    /// For how many seconds a button whose name begins so has been seen at the place where it is now.
    pub fn stood(&self, what: &str) -> f64 {
        let find = |seen: &Seen| {
            let mut found = seen.buttons.iter().filter(|(key, _)| key.starts_with(what));
            found.next().map(|(_, place)| *place)
        };
        let Some(now) = self.seen.last().and_then(find) else {
            return 0.0;
        };
        let there = self.seen.iter().rev();
        let there = there.take_while(|seen| find(seen).is_some_and(|place| same(place, now)));
        self.rt.clock() - there.last().map_or(self.rt.clock(), |seen| seen.at)
    }

    pub fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.0).round() as usize {
            self.frame();
        }
    }

    /// So many seconds pass for the shell, in which nothing happens.
    pub fn later(&mut self, seconds: f64) {
        self.now.set(self.now.get() + seconds);
    }

    /// Nothing moves any more, and a question takes a press.
    pub fn settle(&mut self) {
        for frames in 0..120 {
            self.frame();
            if frames > 3 && !self.rt.animating() {
                break;
            }
        }
        assert!(!self.rt.animating(), "nothing moves for ever");
        self.rt.frame(0.7);
        self.look();
        self.frame();
    }

    // ---- what the user does ----

    /// A click in the middle of it. Rune's own function for this would bring the conversation to its
    /// end first.
    pub fn click(&mut self, role: &str, name: &str) {
        let found = self.rt.find_by_role(role, name);
        let [x, y, w, h] = found.unwrap_or_else(|e| panic!("{e}")).visible;
        assert!(w > 0.0 && h > 0.0, "{name} is not seen");
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.frame();
    }

    /// Clicks the uppermost one of the buttons with this name that are seen.
    pub fn first_button(&mut self, name: &str) {
        let all = self.rt.find_all_by_role("button", name);
        let seen = all.iter().map(|e| e.visible).filter(|[.., w, h]| *w > 0. && *h > 0.);
        let first = seen.min_by(|a, b| a[1].total_cmp(&b[1]));
        let [x, y, w, h] = first.unwrap_or_else(|| panic!("{name} is not seen"));
        let (x, y) = (x + w / 2., y + h / 2.);
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.settle();
    }

    pub fn press(&mut self, role: &str, name: &str) {
        self.click(role, name);
        self.settle();
    }

    /// Presses the row of so many steps.
    pub fn unfold(&mut self, steps: usize) {
        let name = self.activity_button("tools-");
        if steps > 1 {
            assert!(name.contains(&words::commands(steps)));
        }
        self.button(&name);
    }

    fn activity_button(&self, prefix: &str) -> String {
        self.all()
            .into_iter()
            .find(|e| e.role == "button" && e.key.as_ref().is_some_and(|k| k.starts_with(prefix)))
            .and_then(|e| e.accessible_name)
            .unwrap_or_else(|| panic!("missing {prefix}: {:?}", self.texts()))
    }

    fn reveal_command(&mut self, command: &str) {
        let name = self
            .all()
            .into_iter()
            .filter(|e| e.role == "button")
            .filter_map(|e| e.accessible_name)
            .find(|n| (n.starts_with("Shell") || n.starts_with("เชลล์")) && n.contains(command))
            .unwrap();
        self.button(&name);
    }

    /// Says yes for the whole task, in the list beside the button for once.
    pub fn allows_all(&mut self) {
        self.button(words::ALLOW_OTHERS);
        self.press("menuitem", words::ALLOW_TURN);
    }

    /// Presses the last line in the list of permissions, which may have to be scrolled to.
    /// The control that chooses the folder of a new chat, by the name of the folder it has now.
    fn chooser(&self) -> Option<ElementInfo> {
        self.all().into_iter().find(|e| {
            let name = e.accessible_name.as_deref().unwrap_or_default();
            e.role == "button" && name.ends_with(words::CHOOSE_FOLDER)
        })
    }

    fn choose_folder(&mut self) {
        let name = self.chooser().and_then(|e| e.accessible_name).unwrap();
        self.button(&name);
    }

    pub fn button(&mut self, name: &str) {
        self.press("button", name);
    }

    pub fn key(&mut self, key: Key) {
        self.key_with(key, Mods::default());
    }

    pub fn key_with(&mut self, key: Key, mods: Mods) {
        self.rt.key(KeyEvent { key, mods });
        self.frame();
        self.frame();
    }

    pub fn types(&mut self, text: &str) {
        if !self.focused().contains("message") {
            self.rt.click("message");
        }
        self.key(Key::Text(text.into()));
    }

    /// Types where the keyboard is.
    pub fn types_anywhere(&mut self, text: &str) {
        self.key(Key::Text(text.into()));
    }

    /// Clears the field with this name and types there.
    pub fn fills(&mut self, name: &str, text: &str) {
        self.press("textbox", name);
        let cmd = Mods {
            cmd: true,
            ..Mods::default()
        };
        self.key_with(Key::Command('a'), cmd);
        self.key(Key::Backspace);
        self.types_anywhere(text);
        self.settle();
    }

    /// What the host was asked for since this was last asked.
    pub fn asked_host(&mut self) -> Vec<String> {
        self.replies.borrow_mut().drain(..).collect()
    }

    /// A screen reader presses it.
    pub fn told_to_press(&mut self, role: &str, name: &str) {
        let click = rune::a11y::Action::Click;
        let pressed = self.rt.accessibility_action_by_role(role, name, click, None);
        assert!(pressed.is_ok(), "{role} {name}: {pressed:?}");
        self.settle();
    }

    // ---- what is there ----

    pub fn shown(&self) -> Slot {
        self.rt.state.shell.shown().expect("a chat is shown")
    }

    pub fn chat(&self) -> &Chat {
        self.rt.state.shell.chat(self.shown()).expect("the chat is there")
    }

    pub fn all(&self) -> Vec<ElementInfo> {
        self.rt.elements()
    }

    /// The texts on the screen, from the top to the bottom.
    pub fn texts(&self) -> Vec<String> {
        self.all().into_iter().filter_map(|e| e.text).collect()
    }

    pub fn says_it(&self, text: &str) -> bool {
        // where a long name may break is no part of it
        let seen = |all: &String| all.replace('\u{200b}', "").contains(text);
        self.texts().iter().any(seen)
    }

    /// Where a text stands, top and bottom.
    pub fn place(&self, text: &str) -> [f32; 4] {
        let found = self.all().into_iter().find(|e| e.text.as_deref() == Some(text));
        found.unwrap_or_else(|| panic!("no {text}: {:?}", self.texts())).rect
    }

    pub fn has(&self, role: &str, name: &str) -> bool {
        !self.rt.find_all_by_role(role, name).is_empty()
    }

    pub fn has_button(&self, name: &str) -> bool {
        self.has("button", name)
    }

    /// The path of what has the keyboard.
    pub fn focused(&self) -> String {
        let found = self.all().into_iter().find(|e| e.focused);
        found.map(|e| e.path).unwrap_or_default()
    }

    /// How far the conversation is scrolled, and how far it can be.
    pub fn scrolled(&self) -> (f64, f64) {
        let log = chat::log(self.shown());
        let offset = self.rt.scroll_offset_f64(&log).expect("it scrolls").1;
        (offset, self.rt.scroll_max_f64(&log).expect("it scrolls").1)
    }

    pub fn wheel(&mut self, lines: f32) {
        let [x, y, w, h] = self.rt.presented(&chat::log(self.shown())).expect("the conversation").0;
        self.rt.pointer_move(x + w / 2.0, y + h / 2.0);
        self.rt.wheel(x + w / 2.0, y + h / 2.0, lines);
        self.settle();
    }

    pub fn announced(&mut self) -> Vec<String> {
        self.rt.take_announcements().into_iter().map(|(text, _)| text).collect()
    }
}

/// The number of the last command that was called.
pub fn last_call(effects: &[Effect]) -> u64 {
    let mut calls = effects.iter().filter_map(|effect| match effect {
        Effect::Call { call, .. } => Some(*call),
        _ => None,
    });
    calls
        .next_back()
        .unwrap_or_else(|| panic!("nothing is called: {effects:?}"))
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn answer(text: &str) -> String {
    format!("{{\"usage\":{{}}}}\n{}", serde_json::json!({"assistant":{"text":text}}))
}

// ---- the conversation ----

#[test]
fn a_conversation_is_shown_in_order() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved(
        "a1",
        &["user first question", "said first answer", "user second", "said last"],
    );
    let places = ["first question", "first answer", "second", "last"].map(|text| w.place(text)[1]);
    assert!(places.is_sorted(), "{places:?}");
    assert!(
        w.place("first question")[0] > w.place("first answer")[0],
        "what the user said stands at the right"
    );
}

/// The chat is on the screen, and the keeper begins to tell what was said there without the app.
pub fn kept_chat(w: &mut Window, id: &str) -> Slot {
    let held = vec![held(7, id, Some(0))];
    w.on(Event::Tied(Tied { tie: Tie::Kept, held }));
    let effects = w.did();
    let past = call(&effects, &format!("query chat {id} until=0"));
    w.answer(past, Ok(&kept(id, &[])));
    w.act(Action::Pick { chat: id.into() });
    let slot = w.shown();
    w.says(slot, &session(id));
    slot
}

/// The keeper tells it again when the app comes back. It is there to be read, with the time that it took.
#[test]
fn what_was_said_while_the_app_was_away_is_no_news() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", "/work", false)]);
    let slot = kept_chat(&mut w, "a1");
    w.announced();
    w.says(slot, TURN);
    w.says(
        slot,
        r#"{"usage":{"waja":{"provider":"p","model":"model1","ms":1000,"decode_ms":500,"kind":"chat","input":120,"output":20}}}"#,
    );
    w.says(slot, "{\"assistant\":{\"text\":\"all done\"}}\n{\"done\":{}}");
    let what = Incoming::Caught { worked: Some(75.0) };
    w.on(Event::Incoming { slot, what });
    w.settle();
    assert_eq!(w.announced(), Vec::<String>::new());
    assert!(w.says_it("all done"), "{:?}", w.texts());
    let names: Vec<String> = w.all().into_iter().filter_map(|e| e.accessible_name).collect();
    assert!(names.iter().any(|name| name.contains(&words::lasted(75))), "{names:?}");
    // from now on it is
    w.says(slot, TURN);
    w.says(slot, "{\"assistant\":{\"text\":\"and this\"}}\n{\"done\":{}}");
    assert_eq!(w.announced(), ["and this"]);
}

/// A page that was asked for in an old message was opened then, or nobody wants it any more.
#[test]
fn what_was_asked_for_while_the_app_was_away_opens_no_page() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", "/work", false)]);
    w.rt.update(|s, _| *s = std::mem::take(s).with_browser(true));
    let (slot, asks) = (kept_chat(&mut w, "a1"), "open http://localhost:3000");
    let sent = |w: &mut Window, id: u64| {
        let what = Incoming::Sent(ToWaja::Message {
            id,
            text: asks.into(),
            hints: vec![],
            compose: Default::default(),
        });
        w.on(Event::Incoming { slot, what });
        w.says(slot, TURN);
        w.says(slot, &format!(r#"{{"read":{{"id":{id}}}}}"#));
    };
    w.replies.borrow_mut().clear();
    sent(&mut w, 1_000_002);
    w.says(slot, DONE);
    let what = Incoming::Caught { worked: Some(5.0) };
    w.on(Event::Incoming { slot, what });
    w.settle();
    assert!(w.replies.borrow().is_empty(), "{:?}", w.replies.borrow());
    // now it is
    w.act(Action::Type {
        slot: Some(slot),
        text: asks.into(),
    });
    w.act(Action::Send { from: From::Window });
    w.says(slot, TURN);
    assert_eq!(*w.replies.borrow(), ["web http://localhost:3000"]);
}

#[test]
fn what_the_model_says_stands_between_its_steps() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"assistant":{"text":"ขอตรวจโฟลเดอร์ก่อน"}}
         {"step":{"id":1,"state":"running","tool":"terminal","text":"ls src"}}"#,
    );
    assert!(w.says_it("กำลังรอเชลล์"));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"ok","output":"a.txt"}}
        {"step":{"id":2,"state":"running","tool":"terminal","text":"pwd"}}
        {"step":{"id":2,"state":"ok","output":"here"}}
        {"delta":{"text":"พบไฟล์แล้ว"}}
        {"usage":{}}
        {"assistant":{"text":"พบไฟล์แล้ว"}}
        {"step":{"id":3,"state":"running","tool":"terminal","text":"cat a.txt"}}"#,
    );
    let steps = |w: &Window| w.texts().iter().filter(|text| text.contains("คำสั่ง")).count();
    assert_eq!(steps(&w), 2, "each run of steps has its own line: {:?}", w.texts());
    w.unfold(2);
    let positions = ["ขอตรวจโฟลเดอร์ก่อน", "ls src", "pwd", "พบไฟล์แล้ว"].map(|v| w.place(v)[1]);
    assert!(positions.is_sorted(), "{positions:?}");
    assert!(!w.says_it("cat a.txt"), "the other one is still folded");
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"ok","output":"hello"}}
            {"delta":{"text":"สรุป"}}
            {"usage":{}}
            {"assistant":{"text":"สรุปผลเรียบร้อย"}}"#,
    );
    w.says(slot, DONE);
    for says in ["ขอตรวจโฟลเดอร์ก่อน", "ls src", "พบไฟล์แล้ว", "สรุปผลเรียบร้อย"]
    {
        assert_eq!(w.texts().iter().filter(|text| text.contains(says)).count(), 1, "{says}");
    }
    assert!(!w.says_it("hello"));
    w.unfold(2);
    assert!(!w.says_it("ls src") && w.says_it("พบไฟล์แล้ว") && w.says_it("สรุปผลเรียบร้อย"));
}

#[test]
fn waiting_for_one_shell_command_does_not_inflate_the_count() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(
        slot,
        r#"{"assistant":{"text":"Checking the disk"}}
        {"step":{"id":1,"state":"running","tool":"terminal","text":"df -h /"}}
        {"step":{"id":1,"state":"ok","output":"85GiB"}}
        {"step":{"id":2,"state":"running","tool":"terminal","text":"du -sh ~"}}
        {"step":{"id":2,"state":"open","output":"[To wait without restarting this command, call terminal with {\"session\":0} only.]"}}
        {"step":{"id":3,"state":"running","tool":"terminal","text":"Waiting for session 0"}}
        {"step":{"id":3,"state":"open","output":"[To wait without restarting this command, call terminal with {\"session\":0} only.]"}}
        {"step":{"id":4,"state":"running","tool":"terminal","text":"Waiting for session 0"}}"#,
    );
    assert!(w.has_button("Ran 2 commands"), "{:?}", w.texts());
    assert!(w.says_it("Checking the disk"));
    w.says(
        slot,
        r#"{"step":{"id":4,"state":"partial","output":"52 GiB"}}
    {"delta":{"text":"Summary"}}"#,
    );
    let group = w.activity_button("tools-");
    assert_eq!(group, "Ran 2 commands");
    assert!(w.says_it("Summary"));
    w.button(&group);
    w.reveal_command("du -sh ~");
    assert!(w.says_it("Summary"));
}

#[test]
fn saved_steps_are_grouped_between_what_was_said() {
    use serde_json::json;
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    let mut entries = vec![json!({"user":{"text":"Check folder sizes"}})];
    for id in 1..=8 {
        entries.push(json!({"step":{"tool":"terminal","text":format!("du -sh {id}"),"state":"ok","output":"4M"}}));
    }
    entries.extend([
        json!({"step":{"tool":"terminal","text":"Waiting for session 0","state":"partial","output":"6M"}}),
        json!({"assistant":{"text":"Comparing totals"}}),
        json!({"step":{"tool":"terminal","text":"df -h /","state":"stopped","output":"cancelled"}}),
        json!({"user":{"text":"Summarize now"}}),
        json!({"assistant":{"text":"The largest folder is 6M"}}),
    ]);
    let history = json!({"chat":{"id":"a1","title":"One","cwd":FOLDER,"items":entries}});
    w.answer(call(&effects, "query chat a1"), Ok(&history.to_string()));
    w.settle();
    assert_eq!(w.activity_button("tools-"), "Ran 8 commands", "a wait is none");
    for says in ["Comparing totals", "Summarize now", "The largest folder is 6M"] {
        assert!(w.says_it(says), "{says}");
    }
    assert!(w.has_button("Ran 1 command") && !w.says_it("df -h /"));
    w.button("Ran 1 command");
    assert!(w.says_it("df -h /") && w.says_it("Stopped") && !w.says_it("Failed"));
}

#[test]
fn saved_steps_never_hide_what_was_said() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    let history = r#"{"chat":{"id":"a1","title":"One","cwd":"/home/me/Waja","items":[
        {"user":{"text":"First task"}},{"assistant":{"text":"Working on one"}},
        {"step":{"tool":"terminal","text":"pwd","output":"here"}},{"assistant":{"text":"First result","worked_ms":83000}},
        {"user":{"text":"Follow up"}},{"step":{"tool":"terminal","text":"ls","output":"there"}},
        {"assistant":{"text":"Second result"}}]}}"#;
    w.answer(call(&effects, "query chat a1"), Ok(history));
    w.settle();
    for line in [
        "First task",
        "Working on one",
        "First result",
        "Follow up",
        "Second result",
    ] {
        assert!(w.says_it(line), "{line}");
    }
    assert!(!w.says_it("there") && !w.says_it("ใช้เวลา"), "{:?}", w.texts());
}

#[test]
fn steps_fold_and_open() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls src"}}
           {"step":{"id":1,"state":"ok","took":0.11,"output":"main.rs\nlib.rs"}}
           {"step":{"id":2,"state":"running","tool":"terminal","text":"make"}}
           {"step":{"id":2,"state":"failed","took":75.0,"output":"no rule"}}
           {"step":{"id":3,"state":"running","tool":"terminal","text":"npm start"}}
           {"step":{"id":3,"state":"open","output":"[Running in the background]"}}"#,
    );
    w.says(slot, &answer("it runs"));
    w.says(slot, DONE);
    assert_eq!(w.activity_button("tools-"), "เรียกใช้ 2 คำสั่ง · เริ่มแล้ว เชลล์ 1 ตัว");
    assert!(w.says_it("it runs") && !w.says_it("ls src"), "they are folded");
    w.unfold(2);
    assert!(!w.says_it("main.rs") && !w.says_it("no rule"));
    w.reveal_command("ls src");
    w.reveal_command("make");
    for text in ["ls src", "main.rs\nlib.rs", "make", "no rule", "npm start"] {
        assert!(w.says_it(text), "{text}: {:?}", w.texts());
    }
    for word in [words::STEP_FAILED, words::STEP_OPEN] {
        assert!(w.texts().iter().any(|text| text == word), "{word}");
    }
    let told = |w: &Window, name: &str| w.has_button(name);
    let took = [words::took(0.11), words::took(75.0)];
    assert!(told(&w, &format!("เชลล์ ls src {} {}", words::STEP_DONE, took[0])));
    assert!(told(&w, &format!("เชลล์ make {} {}", words::STEP_FAILED, took[1])));
    assert!(w.place("ls src")[1] < w.place("it runs")[1], "above the answer");
    w.unfold(2);
    assert!(!w.says_it("main.rs"));
}

#[test]
fn permission_outcomes_stay_distinct_and_the_totals_are_not_repeated() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"du -sh ~"}}
        {"step":{"id":1,"state":"blocked","took":0.0,"output":"Outside allowed folders"}}
        {"step":{"id":2,"state":"running","tool":"terminal","text":"make"}}
        {"step":{"id":2,"state":"skipped","took":0.0,"output":"Unable to verify"}}
        {"step":{"id":3,"state":"running","tool":"terminal","text":"ls missing"}}
        {"step":{"id":3,"state":"failed","took":0.23,"output":"Not found"}}
        {"step":{"id":4,"state":"running","tool":"terminal","text":"du -sh ."}}
        {"step":{"id":4,"state":"partial","took":2.5,"output":"4 MiB accessible"}}"#,
    );
    assert_eq!(w.activity_button("tools-"), "เรียกใช้ 2 คำสั่ง", "two of them did not run");
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(slot, &answer("Finished"));
    w.says(slot, DONE);
    let group = w.activity_button("tools-");
    assert_eq!(group, "Ran 2 commands");
    w.button(&group);
    for label in ["Partial", "Blocked", "Skipped", "Failed"] {
        assert_eq!(w.texts().iter().filter(|v| *v == label).count(), 1, "{:?}", w.texts());
    }
    w.reveal_command("du -sh .");
    assert!(w.says_it("Partial") && w.says_it("4 MiB accessible"));
    let took = waja_app::language::Language::English.took(2.5);
    assert!(w.has_button(&format!("Shell du -sh . Partial {took}")));
    w.reveal_command("du -sh ~");
    assert!(w.says_it("Outside allowed folders"));
}

#[test]
fn saved_permission_outcomes_preserve_recorded_states_and_recognize_legacy_denials() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    let old = "Auto skipped this call. Nothing ran. The operation is outside the allowed working directories. Continue the allowed parts of the task. Do not retry the blocked operation or wait for approval.";
    let opaque = "Auto skipped this call. Nothing ran. The command could not be safely inspected. Keep independent checks in separate calls. Submit one change at a time and verify it in another call. Continue the allowed parts of the task. Do not retry the blocked operation or wait for approval.";
    let history = serde_json::json!({"chat":{"id":"a1","title":"One","cwd":FOLDER,"items":[
        {"user":{"text":"Disk space"}},
        {"step":{"tool":"terminal","text":"du -sh ~","output":old}},
        {"step":{"tool":"terminal","text":"make && ls","output":opaque}},
        {"step":{"tool":"terminal","text":"cat output.txt","state":"ok","output":old}},
        {"step":{"tool":"terminal","text":"echo","output":"Auto skipped this call. Nothing ran."}},
        {"step":{"tool":"terminal","text":"ls","output":"Denied","state":"blocked"}},
        {"step":{"tool":"terminal","text":"make","output":"Uncertain","state":"skipped"}},
        {"step":{"tool":"terminal","text":"ls missing","output":"Missing","state":"failed"}},
        {"step":{"tool":"terminal","text":"sleep 3","output":"[Interrupted by the user]","state":"stopped"}},
        {"step":{"tool":"terminal","text":"du -sh .","output":"4 MiB accessible","state":"partial"}},
        {"step":{"tool":"terminal","text":"cat log","output":"Partial: 4 MiB accessible"}},
        {"assistant":{"text":"Ready"}}
    ]}});
    w.answer(call(&effects, "query chat a1"), Ok(&history.to_string()));
    w.settle();
    w.button(&w.activity_button("tools-"));
    for (label, count) in [
        ("Partial", 1),
        ("Blocked", 2),
        ("Skipped", 2),
        ("Stopped", 1),
        ("Failed", 1),
    ] {
        let found = w.texts().iter().filter(|text| *text == label).count();
        assert_eq!(found, count, "{label}: {:?}", w.texts());
    }
}

#[test]
fn disk_checks_show_the_shell_commands_that_ran() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"df -h /"}}
        {"step":{"id":1,"state":"ok","output":"Free space 12 GiB"}}
        {"step":{"id":2,"state":"running","tool":"terminal","text":"du -sh ."}}
        {"step":{"id":2,"state":"ok","output":"4 MiB"}}"#,
    );
    assert!(w.has_button("เรียกใช้ 2 คำสั่ง"));
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.settle();
    w.button("Ran 2 commands");
    assert!(w.says_it("Shell") && w.says_it("df -h /") && w.says_it("du -sh ."));
}

#[test]
fn different_tools_are_told_side_by_side() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"read","text":"read a.rs"}}
        {"step":{"id":1,"state":"ok","output":"1 fn main"}}
        {"step":{"id":2,"state":"running","tool":"edit","text":"edit src/a.rs"}}
        {"step":{"id":2,"state":"ok","output":"snapshot 1"}}
        {"step":{"id":3,"state":"running","tool":"terminal","text":"cargo test"}}"#,
    );
    assert!(w.has_button("Edited a.rs · Ran 1 command · Read 1 file"));
    w.says(slot, r#"{"step":{"id":3,"state":"ok","output":"passed"}}"#);
    assert!(w.has_button("Edited a.rs · Ran 1 command · Read 1 file"));
}

/// The user reads what the model is at, and the command when they ask for it.
#[test]
fn a_command_is_told_by_what_it_is_for() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"wc -l *.log","about":"Count the lines of each log"}}"#,
    );
    let count = "Count the lines of each log";
    assert_eq!(w.activity_button("tools-"), count, "the last line stands for it");
    assert!(!w.says_it("Waiting for shell") && !w.says_it("wc -l") && !w.says_it("Ran 1 command"));
    assert!(w.has_button("Move to background"));
    w.button(count);
    assert!(w.says_it("wc -l *.log"), "{:?}", w.texts());
    w.button(count);
    assert!(!w.says_it("wc -l *.log"));
    w.says(slot, r#"{"step":{"id":1,"state":"ok","output":"12 a.log"}}"#);
    assert_eq!(w.activity_button("tools-"), count);
    assert!(w.says_it("Working"));
    // the only call of a group opens with it
    w.button(count);
    assert!(w.says_it("wc -l *.log") && w.says_it("12 a.log"), "{:?}", w.texts());
    w.button(count);
    w.says(
        slot,
        r#"{"step":{"id":2,"state":"running","tool":"terminal","text":"sort a.log","about":"Find the longest log"}}
           {"step":{"id":2,"state":"ok","output":"a.log"}}
           {"step":{"id":3,"state":"running","tool":"read","text":"read a.log"}}
           {"step":{"id":3,"state":"ok","output":"1: a"}}"#,
    );
    w.says(slot, &answer("a.log"));
    w.says(slot, DONE);
    let group = "Find the longest log · 1 more step · Read 1 file";
    assert_eq!(w.activity_button("tools-"), group);
    w.button(group);
    for purpose in [count, "Find the longest log"] {
        assert!(
            w.has_button(&format!("Shell {purpose} Done")),
            "{purpose}: {:?}",
            w.texts()
        );
    }
    assert!(!w.says_it("sort a.log"), "each of several opens by itself");
}

/// Each call that began took the head of its group away and put it back, and the plan below it jumped.
#[test]
fn the_head_of_a_group_stays_while_its_next_step_runs() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let step = |id: u32, about: &str| {
        format!(r#"{{"step":{{"id":{id},"state":"running","tool":"terminal","text":"make","about":"{about}"}}}}"#)
    };
    let ends = |id: u32| format!(r#"{{"step":{{"id":{id},"state":"ok","output":"made"}}}}"#);
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"todo","text":"todo","plan":{"title":"Do it","items":[{"text":"one","status":"in_progress"}]}}}
           {"step":{"id":1,"state":"ok","output":""}}"#,
    );
    w.says(slot, &step(2, "Open the first page"));
    w.says(slot, &ends(2));
    let head = |w: &Window| {
        let all = w.all().into_iter();
        let mut heads = all.filter(|e| e.role == "button" && e.key.as_ref().is_some_and(|k| k.starts_with("tools-")));
        let head = heads.next().unwrap_or_else(|| panic!("no head: {:?}", w.texts()));
        assert!(heads.next().is_none(), "one line stands for the group");
        (head.accessible_name.unwrap(), head.rect[1])
    };
    let (name, top) = head(&w);
    let plan = w.place("Do it")[1];
    assert_eq!(name, "Open the first page");
    for (id, about, done) in [
        (3, "Read the second page", "Open the first page"),
        (4, "Read the third page", "Read the second page · 1 more step"),
    ] {
        // it is told by the last line, and by the head once it is done
        w.says(slot, &step(id, about));
        assert_eq!(head(&w), (done.to_string(), top));
        assert_eq!(w.place("Do it")[1], plan, "{about}");
        assert!(w.place(about)[1] > plan, "{about}");
        w.says(slot, &ends(id));
        assert_eq!(w.place("Do it")[1], plan, "{about} is done");
    }
    assert_eq!(head(&w), ("Read the third page · 2 more steps".to_string(), top));
    // an open group keeps its rows below its head
    w.button("Read the third page · 2 more steps");
    w.says(slot, &step(5, "Read the last page"));
    let row = w.place("Read the last page")[1];
    assert!(row > top && row < w.place("Do it")[1], "{:?}", w.texts());
}

/// What is the same before and after stands still, and what is new comes in softly instead of all at once.
#[test]
fn the_head_of_a_group_changes_without_a_jump() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let step = |id: u32, about: &str| {
        format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"terminal","text":"make","about":"{about}"}}}}
               {{"step":{{"id":{id},"state":"ok","output":"made"}}}}"#
        )
    };
    w.says(slot, &step(1, "One"));
    w.says(slot, &step(2, "Two"));
    let more = |w: &Window| {
        let all = w.all().into_iter();
        let found = all.filter(|e| e.text.as_deref() == Some(" more step") || e.text.as_deref() == Some(" more steps"));
        found.filter(|e| !e.exiting).map(|e| e.rect[0]).next().unwrap()
    };
    let from = more(&w);
    // without the frames that `says` lets pass
    w.hears(slot, &step(3, "A purpose with quite a few more words"));
    w.frame();
    let (mut last, mut frames) = (from, 0);
    while w.rt.animating() && frames < 120 {
        w.frame();
        let now = more(&w);
        assert!(now - last < 60.0, "it glides: {last} to {now}");
        (last, frames) = (now, frames + 1);
    }
    assert!(last > from + 100.0 && frames > 5, "{from} to {last} in {frames} frames");
}

/// What a script calls stands in its place. The words for what it is all for are those of the script.
#[test]
fn a_script_is_told_by_what_it_is_for_and_opens_to_its_calls() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let fix = "Fix the average and run the tests";
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"execute","text":"execute","about":"Fix the average and run the tests"}}"#,
    );
    assert_eq!(w.activity_button("tools-"), fix);
    w.says(
        slot,
        r#"{"step":{"id":2,"state":"running","tool":"edit","text":"edit sales.py","parent":1}}
           {"step":{"id":2,"state":"ok","output":"Updated","diff":"--- a/sales.py\n+++ b/sales.py\n@@ -1 +1,2 @@\n-one\n+two\n+three\n"}}
           {"step":{"id":3,"state":"running","tool":"terminal","text":"python3 -m unittest","parent":1}}"#,
    );
    assert_eq!(w.activity_button("tools-"), fix, "while one of its calls runs");
    assert!(!w.says_it("Waiting for shell"), "{:?}", w.texts());
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"ok","output":"OK"}}
           {"step":{"id":1,"state":"ok","output":"done"}}"#,
    );
    w.says(slot, &answer("It is right now."));
    w.says(slot, DONE);
    let group = format!("Edited sales.py +2 -1 · {fix}");
    assert_eq!(
        w.activity_button("tools-"),
        group,
        "its commands are not counted beside it"
    );
    w.button(&group);
    assert!(
        w.says_it("python3 -m unittest") && w.says_it("sales.py"),
        "{:?}",
        w.texts()
    );
}

/// What a step is for is told nowhere else, so a narrow window has it in as many lines as it takes.
#[test]
fn a_long_purpose_is_not_cut_in_a_narrow_window() {
    let mut w = Window::new((360.0, 780.0), vec![]);
    let slot = w.begin("a1");
    let purpose = "Line up every microphone press with the permission question";
    w.says(
        slot,
        &format!(
            r#"{{"step":{{"id":1,"state":"running","tool":"terminal","text":"log","about":"{purpose}"}}}}
            {{"step":{{"id":1,"state":"ok","output":""}}}}"#
        ),
    );
    w.says(slot, &answer("Done."));
    w.says(slot, DONE);
    let said = w
        .all()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(purpose))
        .unwrap();
    assert!(
        !said.text_cut && said.rect[3] > 24.0 && said.rect[0] + said.rect[2] <= 360.0,
        "{said:?}"
    );
}

/// A row never says that a file was edited when it was not.
#[test]
fn a_change_that_failed_is_told_by_its_purpose_alone() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"execute","text":"execute","about":"Write the new tests"}}
           {"step":{"id":2,"state":"running","tool":"write","text":"write sales.py","parent":1}}
           {"step":{"id":2,"state":"failed","output":"Error: Read the current file before overwriting it"}}
           {"step":{"id":1,"state":"failed","output":"Error: write Failed"}}"#,
    );
    w.says(slot, &answer("I read it first."));
    w.says(slot, DONE);
    assert_eq!(w.activity_button("tools-"), "Write the new tests");
}

/// The command is what is allowed, so a question never shows the words of the model in its place.
#[test]
fn a_question_shows_the_command_and_not_what_the_model_says_of_it() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"rm -r old","about":"Tidy up"}}
           {"ask":{"id":1,"step":1,"tool":"terminal","args":{"command":"rm -r old"},"cwd":"/home/me/Waja","reason":"critical"}}"#,
    );
    assert!(w.says_it("rm -r old"), "{:?}", w.texts());
    assert!(!w.says_it("Tidy up"), "{:?}", w.texts());
}

#[test]
fn the_plan_is_a_card_above_what_goes_on() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let plan = |id: u32, title: &str, states: [&str; 3]| {
        let items: Vec<_> = ["Read the logs", "Fix the cause", "Run the tests"]
            .into_iter()
            .zip(states)
            .map(|(text, status)| serde_json::json!({"text":text,"status":status}))
            .collect();
        let mut plan = serde_json::json!({ "items": items });
        if !title.is_empty() {
            plan["title"] = title.into();
        }
        let begun = serde_json::json!({"step":{"id":id,"state":"running","tool":"todo","text":"todo","plan":plan}});
        format!("{begun}\n{{\"step\":{{\"id\":{id},\"state\":\"ok\",\"output\":\"done\"}}}}")
    };
    let title = "I will find out why it stops";
    w.says(slot, &plan(1, title, ["in_progress", "pending", "pending"]));
    assert!(w.has("list", title) && w.has("listitem", "Running: Read the logs"));
    assert!(w.has("listitem", "To do: Run the tests"));
    assert!(!w.texts().iter().any(|text| text.contains("todo")), "{:?}", w.texts());
    w.says(
        slot,
        r#"{"step":{"id":2,"state":"running","tool":"terminal","text":"cat log","about":"Look at the log"}}
           {"step":{"id":2,"state":"ok","output":"stopped"}}"#,
    );
    w.says(slot, &plan(3, "", ["completed", "in_progress", "cancelled"]));
    w.says(
        slot,
        r#"{"assistant":{"text":"The timer is too short."}}
           {"step":{"id":4,"state":"running","tool":"terminal","text":"make","about":"Build it again"}}"#,
    );
    assert!(w.has("list", title), "the title stays");
    assert_eq!(
        w.rt.find_all_by_role("list", title).len(),
        1,
        "a newer one takes its place"
    );
    assert!(w.has("listitem", "Done: Read the logs") && w.has("listitem", "Dropped: Run the tests"));
    let order = [
        "Look at the log",
        "The timer is too short.",
        title,
        "Fix the cause",
        "Build it again",
    ];
    let places = order.map(|text| w.place(text)[1]);
    assert!(places.is_sorted(), "{places:?}");
    w.says(slot, r#"{"step":{"id":4,"state":"ok","output":"built"}}"#);
    w.says(slot, &plan(5, "", ["completed", "completed", "cancelled"]));
    assert!(!w.has("list", title), "all of it is done");
    // the model may forget to say so: with the turn the plan is over
    w.says(slot, &plan(6, "", ["completed", "in_progress", "pending"]));
    assert!(w.has("list", title));
    w.says(slot, &answer("It is fixed."));
    w.says(slot, DONE);
    assert!(!w.has("list", title) && !w.says_it("Run the tests"), "{:?}", w.texts());
    // the next turn has none, until the model makes one
    w.types("thanks");
    w.act(Action::Send { from: From::Window });
    w.says(slot, r#"{"turn":{"why":"message"}}"#);
    assert!(!w.has("list", title));
}

/// Steps that changed files in the turn `turn`: each file gets two lines and loses one, and the last one
/// is new.
fn changes(turn: &str, first: u32, paths: &[&str]) -> String {
    let steps = (first..).zip(paths).map(|(id, path)| {
        let diff = if id as usize == first as usize + paths.len() - 1 {
            format!("--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+new\n")
        } else {
            format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1,2 @@\n-one\n+two\n+three\n")
        };
        let begun = serde_json::json!({"step":{"id":id,"state":"running","tool":"edit","text":format!("edit {path}")}});
        let ended = serde_json::json!({"step":{"id":id,"state":"ok","output":"Updated","diff":diff,"turn":turn}});
        format!("{begun}\n{ended}\n")
    });
    steps.collect()
}

const CHANGED_IN: &str = "0123456789abcdef01234567";
const SNAPSHOT: &str = "89abcdef0123456789abcdef";

/// What the user ordered of the program since this was last asked: the number and the line.
fn ordered(w: &mut Window) -> Option<(u64, String)> {
    w.did().into_iter().find_map(|effect| match effect {
        Effect::Send {
            message: ToWaja::Command { id, line },
            ..
        } => Some((id, line)),
        _ => None,
    })
}

#[test]
fn a_turn_ends_with_the_files_that_it_changed() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let paths = ["src/label.rs", "src/window.rs", "docs/a.md", "docs/b.md", "src/new.rs"];
    w.says(slot, &changes(CHANGED_IN, 1, &paths));
    w.says(slot, &answer("It is done."));
    assert!(!w.says_it("Changed 5 files"), "not before the turn has ended");
    w.says(slot, DONE);
    assert!(w.has("group", "Changed 5 files +9 -4"), "{:?}", w.texts());
    assert!(w.place("It is done.")[1] < w.place("Changed 5 files")[1]);
    assert!(w.has_button("View changes") && w.has_button("Undo"));
    assert!(!w.says_it("Some changes may not be listed."));
    // the first of them, by their names alone
    assert!(w.has_button("label.rs +2 -1, src/label.rs") && w.says_it("window.rs") && w.says_it("a.md"));
    assert!(!w.says_it("b.md") && !w.says_it("new.rs"));
    w.button("Show 2 more");
    assert!(w.has_button("b.md +2 -1, docs/b.md") && w.has_button("new.rs Created, src/new.rs"));
    // the next turn changes nothing, and what a command did is not known
    w.types("run it");
    w.act(Action::Send { from: From::Window });
    w.says(slot, r#"{"turn":{"why":"message"}}"#);
    w.says(slot, &answer("It runs."));
    w.says(slot, DONE);
    assert_eq!(w.rt.find_all_by_role("button", "Undo").len(), 1);
    w.types("format it");
    w.act(Action::Send { from: From::Window });
    w.says(slot, r#"{"turn":{"why":"message"}}"#);
    w.says(slot, &changes(SNAPSHOT, 20, &["one.rs"]));
    w.says(
        slot,
        r#"{"step":{"id":30,"state":"running","tool":"terminal","text":"cargo fmt"}}
           {"step":{"id":30,"state":"ok","output":""}}"#,
    );
    w.says(slot, &answer("Tidy."));
    w.says(slot, DONE);
    assert!(w.has("group", "Changed 1 file +1"), "{:?}", w.texts());
    assert!(w.says_it("Some changes may not be listed."));
}

/// A message can join the turn that goes on, and a turn can begin without one.
#[test]
fn each_turn_has_its_changed_files_after_its_own_last_words() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(slot, &changes(CHANGED_IN, 1, &["a.rs"]));
    w.types("And b.rs.");
    w.act(Action::Send { from: From::Window });
    let sent = w.did().into_iter().find_map(|effect| match effect {
        Effect::Send {
            message: ToWaja::Message { id, .. },
            ..
        } => Some(id),
        _ => None,
    });
    w.says(slot, &format!(r#"{{"read":{{"id":{}}}}}"#, sent.expect("it is sent")));
    w.says(slot, &changes(CHANGED_IN, 5, &["b.rs", "c.rs"]));
    w.says(slot, &answer("Both are done."));
    w.says(
        slot,
        r#"{"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"chat","input":100,"output":15,"ms":410,"decode_ms":300}}}"#,
    );
    w.says(slot, DONE);
    let first = w.place("Changed 3 files")[1];
    assert!(w.place("And b.rs.")[1] < first && w.place("Both are done.")[1] < first);
    // what ran in the background has ended, and the model goes on by itself
    w.says(slot, r#"{"turn":{"why":"background"}}"#);
    w.says(slot, &answer("Now the last."));
    w.says(slot, &changes(SNAPSHOT, 20, &["d.rs"]));
    w.says(slot, &answer("The last one too."));
    w.says(slot, DONE);
    w.types("Thanks.");
    w.act(Action::Send { from: From::Window });
    let ys = [
        "Both are done.",
        "Changed 3 files",
        "Now the last.",
        "The last one too.",
        "Changed 1 file",
    ];
    let ys = ys.map(|words| w.place(words)[1]);
    assert!(ys.is_sorted() && ys[4] < w.place("Thanks.")[1], "{ys:?}");
}

#[test]
fn the_changes_of_a_turn_can_be_undone_and_done_again() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(slot, &changes(CHANGED_IN, 1, &["a.rs", "b.rs"]));
    w.says(slot, &answer("It is done."));
    w.says(slot, DONE);
    w.did();
    w.button("Undo");
    let (id, line) = ordered(&mut w).expect("it is ordered");
    assert_eq!(line, format!("revert turn {CHANGED_IN}"));
    w.button("Undo");
    assert_eq!(ordered(&mut w), None, "once");
    // a file is another one by now
    let refused = "Error: a.rs has changed. Refusing to overwrite a later edit.\n";
    let reply = |id: u64, code: i32, output: &str| {
        serde_json::json!({"reply":{"id":id,"code":code,"output":output}}).to_string()
    };
    w.says(slot, &reply(id, 1, refused));
    assert!(w.says_it("a.rs has changed") && w.has_button("Undo"), "{:?}", w.texts());
    w.button("Undo");
    let (id, _) = ordered(&mut w).expect("it is ordered again");
    w.says(
        slot,
        &reply(id, 0, &format!("Updated a.rs, b.rs\nSnapshot {SNAPSHOT}\n")),
    );
    assert!(w.has("group", "Undid 2 files +3 -1"), "{:?}", w.texts());
    assert!(!w.says_it("a.rs has changed") && !w.has_button("Undo"));
    w.button("Redo");
    let (id, line) = ordered(&mut w).expect("it is ordered");
    assert_eq!(line, format!("revert {SNAPSHOT}"));
    w.says(
        slot,
        &reply(id, 0, "Updated a.rs, b.rs\nSnapshot 0a0a0a0a0a0a0a0a0a0a0a0a\n"),
    );
    assert!(w.has("group", "Changed 2 files +3 -1") && w.has_button("Undo"));
    // it is not known what became of it when the program ends
    w.button("Undo");
    w.gone(slot, None);
    assert!(w.has_button("Undo"));
    w.did();
    w.button("Undo");
    let effects = w.did();
    assert!(
        effects.iter().any(|effect| matches!(effect, Effect::Open { .. })),
        "{effects:?}"
    );
    // while the model works, its files are its own
    w.gone(slot, None);
    w.types("go on");
    w.act(Action::Send { from: From::Window });
    w.did();
    w.button("Undo");
    assert_eq!(ordered(&mut w), None);
}

#[test]
fn the_changes_of_a_turn_are_seen_beside_the_chat() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(slot, &changes(CHANGED_IN, 1, &["src/a.rs", "src/b.rs"]));
    w.says(slot, &answer("It is done."));
    w.says(slot, DONE);
    assert!(!w.says_it("three"));
    w.button("View changes");
    let seen = |w: &Window, line: &str| w.texts().iter().filter(|text| text.trim_end() == line).count();
    assert_eq!((seen(&w, "three"), seen(&w, "new")), (1, 1), "{:?}", w.texts());
    // a file by itself
    w.button("b.rs Created, src/b.rs");
    assert_eq!((seen(&w, "three"), seen(&w, "new")), (0, 1), "{:?}", w.texts());
}

/// A chat from before the app was told of turns has nothing to undo by.
#[test]
fn a_saved_chat_tells_what_its_turns_changed_and_what_was_undone() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let edit = |path: &str, turn: &str| {
        let diff = format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-one\n+two\n");
        serde_json::json!({"step":{"tool":"edit","text":format!("edit {path}"),"state":"ok","output":"","diff":diff,"turn":turn}})
    };
    let mut old = edit("old.rs", "");
    old["step"].as_object_mut().unwrap().remove("turn");
    let script = serde_json::json!({"step":{"tool":"execute","text":"execute","state":"ok","output":"",
        "calls":[edit("c.rs", SNAPSHOT)["step"], edit("d.rs", SNAPSHOT)["step"]]}});
    let user = |text: &str| serde_json::json!({"user":{"text":text}});
    let said = |text: &str| serde_json::json!({"assistant":{"text":text}});
    let chat = serde_json::json!({"chat":{"id":"a1","title":"One","cwd":FOLDER,"items":[
        user("one"), old, said("First."),
        user("two"), edit("a.rs", CHANGED_IN), edit("b.rs", CHANGED_IN), said("Second."),
        user("three"), script, said("Third."),
    ],"undone":{CHANGED_IN:SNAPSHOT}}});
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    w.answer(call(&effects, "query chat a1"), Ok(&chat.to_string()));
    w.settle();
    let heads = ["Changed 1 file +1 -1", "Undid 2 files +2 -2", "Changed 2 files +2 -2"];
    for head in heads {
        assert!(w.has("group", head), "{head}: {:?}", w.texts());
    }
    let count = |w: &Window, name: &str| w.rt.find_all_by_role("button", name).len();
    assert_eq!((count(&w, "Undo"), count(&w, "Redo")), (1, 1));
}

/// One line tells what goes on, also while that is a thought.
#[test]
fn a_thought_that_goes_on_is_the_last_line_below_the_plan() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"todo","text":"todo","plan":{"title":"Do it","items":[{"text":"one","status":"in_progress"}]}}}
           {"step":{"id":1,"state":"ok","output":""}}
           {"thinking":{"text":"**Look for the cause**\n\nIt may be"}}"#,
    );
    w.now.set(w.now.get() + 5.0);
    w.rt.frame(1.1);
    w.settle();
    let places = ["Do it", "Thinking", "Look for the cause", "5s"].map(|text| w.place(text));
    assert!(places[0][1] < places[1][1], "{places:?}");
    assert!(
        places[1..].windows(2).all(|two| two[0][0] < two[1][0]),
        "side by side: {places:?}"
    );
    let middle = |at: [f32; 4]| at[1] + at[3] / 2.0;
    assert!(
        places[2..]
            .iter()
            .all(|at| (middle(*at) - middle(places[1])).abs() < 2.0),
        "{places:?}"
    );
    assert!(!w.says_it("Working"));
    w.says(slot, r#"{"delta":{"text":"Found it."}}"#);
    assert!(w.says_it("Working") || w.says_it("5s"), "{:?}", w.texts());
}

#[test]
fn a_plan_that_was_refused_or_taken_back_is_no_card() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    let begun = |id: u32, items: &str| {
        format!(
            r#"{{"step":{{"id":{id},"state":"running","tool":"todo","text":"todo","plan":{{"title":"Do it","items":{items}}}}}}}"#
        )
    };
    w.says(slot, &begun(1, r#"[{"text":"one","status":"pending"}]"#));
    w.says(slot, r#"{"step":{"id":1,"state":"failed","output":"Error"}}"#);
    assert!(!w.has("list", "Do it") && w.has_button("Used todo"), "{:?}", w.texts());
    w.says(slot, &begun(2, r#"[{"text":"one","status":"pending"}]"#));
    assert!(w.has("list", "Do it"));
    w.says(
        slot,
        &format!("{}\n{}", r#"{"step":{"id":2,"state":"ok"}}"#, begun(3, "[]")),
    );
    assert!(!w.has("list", "Do it"));
}

/// The time goes on by itself, and stands still with the turn.
#[test]
fn the_last_line_tells_how_long_the_turn_takes() {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    assert!(
        !w.texts().iter().any(|text| text == "0s"),
        "nothing is counted yet: {:?}",
        w.texts()
    );
    w.now.set(w.now.get() + 126.5);
    w.rt.frame(1.1);
    w.settle();
    assert!(w.says_it("2m 6s"), "{:?}", w.texts());
    w.now.set(w.now.get() + 1.0);
    w.rt.frame(1.1);
    w.settle();
    assert!(w.says_it("2m 7s"), "{:?}", w.texts());
    w.says(slot, ASK);
    assert!(!w.says_it("2m 7s"), "the user is waited for: {:?}", w.texts());
    w.says(slot, r#"{"asked":{"id":4,"allow":"once"}}"#);
    assert!(w.says_it("2m 7s"), "{:?}", w.texts());
    w.says(slot, &answer("done"));
    w.says(slot, DONE);
    assert!(!w.says_it("2m 7s"), "{:?}", w.texts());
}

#[test]
fn a_step_that_went_well_says_so_only_to_a_screen_reader() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"first"}}
        {"step":{"id":1,"state":"ok","took":3.0,"output":"one"}}
        {"step":{"id":2,"state":"running","tool":"terminal","text":"second"}}
        {"step":{"id":2,"state":"failed","took":4.0,"output":"two"}}"#,
    );
    w.unfold(2);
    let says = |w: &Window, word: &str| w.texts().iter().any(|text| text == word);
    assert!(says(&w, words::STEP_FAILED) && !says(&w, words::STEP_DONE));
    assert!(!says(&w, &words::took(3.0)) && !says(&w, &words::took(4.0)));
    let told = format!("เชลล์ first {}", words::STEP_DONE);
    assert!(w.has_button(&told), "it is told");
    w.reveal_command("first");
    assert!(!says(&w, words::STEP_DONE) && !says(&w, &words::took(3.0)));
    assert!(w.has_button(&format!("{told} {}", words::took(3.0))));
}

#[test]
fn a_long_command_leaves_the_name_of_its_tool_whole() {
    for size in [WIDE, (360.0, 780.0)] {
        for state in ["ok", "failed", "running"] {
            let width = |command: &str| {
                let (mut w, slot) = Window::working();
                w.rt.set_viewport(size, 2.0);
                let step = serde_json::json!({"step":{"id":1,"state":"running","tool":"terminal","text":command}});
                w.says(slot, &step.to_string());
                if state != "running" {
                    w.says(
                        slot,
                        &serde_json::json!({"step":{"id":1,"state":state,"output":""}}).to_string(),
                    );
                }
                if !w.texts().iter().any(|text| text == "เชลล์") {
                    w.unfold(1);
                }
                w.place("เชลล์")[2]
            };
            let (short, long) = (width("ls"), width(&"cd /a/long/folder && ".repeat(20)));
            assert!((short - long).abs() < 0.5, "{size:?} {state}: {long} of {short}");
        }
    }
}

/// What a tool does is told with its name in front, as a terminal shows it. A row has the name already.
#[test]
fn a_step_tells_the_name_of_its_tool_once() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"write","text":"write a.py"}}
        {"step":{"id":1,"state":"failed","output":"no"}}
        {"step":{"id":2,"state":"running","tool":"execute","text":"execute"}}
        {"step":{"id":2,"state":"failed","output":"no"}}
        {"step":{"id":3,"state":"running","tool":"read","text":"reader.rs"}}
        {"step":{"id":3,"state":"failed","output":"no"}}
        {"step":{"id":4,"state":"running","tool":"terminal","text":"terminal --version"}}
        {"step":{"id":4,"state":"failed","output":"no"}}"#,
    );
    let group = w.activity_button("tools-");
    w.button(&group);
    let count = |w: &Window, word: &str| w.texts().iter().filter(|text| *text == word).count();
    assert_eq!(count(&w, "เขียน"), 1, "{:?}", w.texts());
    assert_eq!(count(&w, "a.py"), 2, "the group names the file too: {:?}", w.texts());
    assert_eq!(count(&w, "write"), 0, "{:?}", w.texts());
    assert_eq!((count(&w, "read"), count(&w, "reader.rs")), (0, 1), "{:?}", w.texts());
    assert_eq!(count(&w, "terminal --version"), 1, "a command is told as it is");
    for name in ["เขียน a.py", "สคริปต์", "อ่าน reader.rs", "เชลล์ terminal --version"]
    {
        assert!(w.has_button(&format!("{name} {}", words::STEP_FAILED)), "{name}");
    }
}

/// The lines of a step that begins and ends, as a script called it when `parent` is told.
fn ran(id: u64, tool: &str, text: &str, state: &str, parent: Option<u64>) -> String {
    let parent = parent.map_or(String::new(), |parent| format!(r#","parent":{parent}"#));
    let begins = format!(r#"{{"step":{{"id":{id},"state":"running","tool":"{tool}","text":"{text}"{parent}}}}}"#);
    if state == "running" {
        return begins;
    }
    format!("{begins}\n{}", ended(id, state))
}

fn ended(id: u64, state: &str) -> String {
    format!(r#"{{"step":{{"id":{id},"state":"{state}","output":"out {id}"}}}}"#)
}

#[test]
fn what_a_script_called_stands_in_place_of_the_script() {
    let (mut w, slot) = Window::working();
    let head = |w: &Window| w.activity_button("tools-");
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    assert_eq!(head(&w), "เรียกใช้ 1 คำสั่ง", "nothing is known of it yet");
    w.says(slot, &ran(2, "read", "read a.rs", "ok", Some(1)));
    w.says(slot, &ran(3, "terminal", "ls", "ok", Some(1)));
    assert_eq!(head(&w), "เรียกใช้ 1 คำสั่ง · อ่าน 1 ไฟล์", "the script is no command more");
    w.button(&head(&w));
    let row = |w: &Window, name: &str| w.has_button(&format!("{name} {}", words::STEP_DONE));
    w.says(slot, &ended(1, "ok"));
    assert!(row(&w, "อ่าน a.rs") && row(&w, "เชลล์ ls"), "{:?}", w.texts());
    assert!(!w.says_it("สคริปต์"), "{:?}", w.texts());
}

#[test]
fn a_script_that_failed_is_told_ahead_of_what_it_called() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    w.says(slot, &ran(2, "read", "read a.rs", "ok", Some(1)));
    w.says(slot, &ended(1, "failed"));
    assert_eq!(w.activity_button("tools-"), "อ่าน 1 ไฟล์", "it is no work of its own");
    w.unfold(1);
    assert!(
        w.has_button(&format!("สคริปต์ {}", words::STEP_FAILED)),
        "{:?}",
        w.texts()
    );
    assert!(w.place("สคริปต์")[1] < w.place("a.rs")[1]);
}

#[test]
fn a_question_of_a_script_stands_without_the_script() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    let question = asked(2, "ok", r#"{"selected":["PDF"],"text":""}"#);
    w.says(slot, &question.replacen("\"text\"", "\"parent\":1,\"text\"", 1));
    w.says(slot, &ended(1, "ok"));
    assert!(w.says_it("ส่งออกแบบไหน") && w.says_it("PDF"));
    let heads = |key: &String| key.starts_with("tools-");
    assert!(
        !w.all().iter().any(|e| e.key.as_ref().is_some_and(heads)),
        "{:?}",
        w.texts()
    );
}

#[test]
fn a_script_that_called_many_tools_is_one_line_that_counts_them() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    for id in 2..=11 {
        w.says(slot, &ran(id, "read", &format!("read {id}.rs"), "ok", Some(1)));
    }
    assert_eq!(w.activity_button("tools-"), "อ่าน 10 ไฟล์");
    w.says(slot, &ran(12, "grep", "grep main", "ok", Some(1)));
    w.says(slot, &ran(13, "terminal", "ls", "ok", Some(1)));
    w.says(slot, &ended(1, "ok"));
    assert_eq!(w.activity_button("tools-"), "เรียกใช้ 1 คำสั่ง");
    w.unfold(1);
    let row = format!("สคริปต์ อ่าน 10 ครั้ง, ค้นหา 1 ครั้ง, 1 คำสั่ง {}", words::STEP_DONE);
    assert!(w.has_button(&row), "{:?}", w.texts());
    assert!(!w.says_it("2.rs") && !w.says_it("ls"));
}

/// As [`ran`], by the script 1, in the same way as the call before it.
fn ran_again(id: u64, tool: &str, text: &str, state: &str) -> String {
    ran(id, tool, text, state, Some(1)).replacen("\"parent\":1", "\"parent\":1,\"again\":true", 1)
}

/// The code says more than that it failed.
#[test]
fn a_command_that_failed_tells_its_exit_code() {
    let (mut w, slot) = Window::working();
    let failed = |id: u64, tool: &str, text: &str, output: &str| {
        let began = ran(id, tool, text, "running", None);
        let output = serde_json::Value::from(output);
        format!(
            r#"{began}{}{{"step":{{"id":{id},"state":"failed","output":{output}}}}}"#,
            "\n"
        )
    };
    w.says(slot, &failed(1, "terminal", "make", "no rule\n[exit code 2]"));
    w.says(slot, &failed(2, "terminal", "false", "[exit code 1]"));
    w.says(slot, &failed(3, "terminal", "vi", "[exit code 3]\nnot at its end"));
    w.says(slot, &failed(4, "fetch", "a page", "it says [exit code 4]"));
    w.says(slot, &answer("Done."));
    w.says(slot, DONE);
    let group = w.activity_button("tools-");
    w.button(&group);
    w.settle();
    for name in [
        "เชลล์ make ออกด้วยรหัส 2",
        "เชลล์ false ออกด้วยรหัส 1",
        "เชลล์ vi ล้มเหลว",
        "ดึงข้อมูล a page ล้มเหลว",
    ] {
        assert!(w.has_button(name), "{name}: {:?}", w.texts());
    }
    // below each other at the end of the line, however long the command is
    let end = |[x, _, wide, _]: [f32; 4]| x + wide;
    let row = w.rt.find_by_role("button", "เชลล์ make ออกด้วยรหัส 2").unwrap().rect;
    for code in ["ออกด้วยรหัส 2", "ออกด้วยรหัส 1"] {
        let left = end(row) - end(w.place(code));
        assert!((left - 27.0).abs() < 1.0, "{code}: {left} before the end of {row:?}");
    }
    assert!(row[2] > 600.0, "{row:?}");
    w.button("เชลล์ make ออกด้วยรหัส 2");
    w.settle();
    assert_eq!(
        end(w.place("ออกด้วยรหัส 2")),
        end(w.place("ออกด้วยรหัส 1")),
        "also once it is open"
    );
}

#[test]
fn calls_that_a_script_repeats_are_one_line_that_counts_them() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    w.says(slot, &ran(2, "terminal", "ls", "running", Some(1)));
    w.unfold(1);
    assert!(!w.says_it("×"), "one is not counted");
    w.says(slot, &ran_again(3, "terminal", "ls", "running"));
    w.says(slot, &ran_again(4, "terminal", "ls", "running"));
    assert_eq!(w.activity_button("tools-"), "เรียกใช้ 1 คำสั่ง");
    let threes = |w: &Window| w.texts().iter().filter(|text| *text == "×3").count();
    assert_eq!(threes(&w), 1, "{:?}", w.texts());
    let row = |how: &str| format!("เชลล์ ls {how} ×3");
    // it goes on while one of them does, and then stands as the last of them does
    w.says(slot, &format!("{}\n{}", ended(2, "ok"), ended(4, "failed")));
    assert!(w.has_button(&row(words::STEP_RUNS)), "{:?}", w.texts());
    w.says(slot, &ended(3, "ok"));
    assert!(w.has_button(&row(words::STEP_FAILED)), "{:?}", w.texts());
    w.button(&row(words::STEP_FAILED));
    assert!(w.says_it("out 4") && !w.says_it("out 2"), "{:?}", w.texts());
    // another call in between begins anew
    w.says(slot, &ran(5, "read", "read a.rs", "ok", Some(1)));
    w.says(slot, &ran(6, "terminal", "ls", "ok", Some(1)));
    assert_eq!(threes(&w), 1);
    assert!(
        w.has_button(&format!("เชลล์ ls {}", words::STEP_DONE)),
        "{:?}",
        w.texts()
    );
}

/// The steps of a turn that wrote a file, read one, and changed two, the first of them twice.
const CHANGES: &str = r#"
    {"step":{"id":1,"state":"running","tool":"write","text":"write notes.txt"}}
    {"step":{"id":1,"state":"ok","took":0.1,"output":"Saved","diff":"--- /dev/null\n+++ b/notes.txt\n@@ -0,0 +1,2 @@\n+first note\n+second note\n"}}
    {"step":{"id":2,"state":"running","tool":"read","text":"read src/main.rs"}}
    {"step":{"id":2,"state":"ok","took":0.1,"output":"1: fn main() {}"}}
    {"step":{"id":3,"state":"running","tool":"edit","text":"edit src/main.rs"}}
    {"step":{"id":3,"state":"ok","took":0.1,"output":"Saved","diff":"--- a/src/main.rs\n+++ b/src/main.rs\n@@ -8,3 +8,4 @@\n fn main() {\n-\tlet total = 1;\n+\tlet total = 2;\n+\tshow(total);\n }\n"}}
    {"step":{"id":4,"state":"running","tool":"patch","text":"patch"}}
    {"step":{"id":4,"state":"ok","took":0.1,"output":"Saved","diff":"--- a/old.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n--- a/src/main.rs\n+++ b/src/main.rs\n@@ -20 +21 @@\n-// the end\n+// the very end\n"}}
    {"step":{"id":5,"state":"running","tool":"edit","text":"edit src/lib.rs"}}
    {"step":{"id":5,"state":"failed","took":0.1,"output":"old_text is not there"}}"#;

#[test]
fn steps_that_change_files_are_a_card_with_a_row_for_each_file() {
    let (mut w, slot) = Window::working();
    w.says(slot, CHANGES);
    w.says(slot, &answer("changed"));
    w.says(slot, DONE);
    let group = w.activity_button("tools-");
    w.button(&group);
    let rows = |w: &Window| -> Vec<String> {
        let rows = w.all().into_iter().filter(|e| e.role == "button" && !e.exiting);
        let of = |key: &Option<String>| key.as_ref().is_some_and(|key| key.starts_with("file-"));
        rows.filter(|e| of(&e.key)).filter_map(|e| e.accessible_name).collect()
    };
    let main = "src/main.rs +3 -2";
    assert_eq!(rows(&w), ["notes.txt สร้าง", main, "old.txt ลบ"], "{:?}", w.texts());
    // what did not change a file is a line, and so is what went wrong
    assert!(w.has_button("อ่าน src/main.rs เสร็จ") && w.has_button("แก้ไข src/lib.rs ล้มเหลว"));
    // the rows of one card share their edge, and those of another stand apart
    let area = |name: &str| w.all().into_iter().find(|e| e.accessible_name.as_deref() == Some(name));
    let [first, second, third] = ["notes.txt สร้าง", main, "old.txt ลบ"].map(|name| area(name).unwrap().rect);
    assert_eq!((second[3], third[1]), (32.0, second[1] + 31.0));
    assert!(second[1] > first[1] + 60.0);

    // only the row that is pressed opens
    assert!(!w.says_it("show(total);") && !w.says_it("first note"));
    w.button(main);
    for line in [
        "  let total = 1;",
        "  let total = 2;",
        "  show(total);",
        "// the very end",
    ] {
        assert!(w.says_it(line), "{line}: {:?}", w.texts());
    }
    assert!(!w.says_it("first note") && !w.says_it("gone"));
    // the numbers are those of the file as it is now, and for what went as it was
    let (gone, came) = (w.place("  let total = 1;"), w.place("  show(total);"));
    let number = |w: &Window, line: [f32; 4]| {
        let of = |e: &&rune::runtime::ElementInfo| (e.rect[1] - line[1]).abs() < 1.0 && e.rect[0] < line[0];
        let text = |e: rune::runtime::ElementInfo| e.text.filter(|text| text.parse::<u32>().is_ok());
        w.all().into_iter().filter(|e| of(&e)).find_map(text)
    };
    assert_eq!(number(&w, gone).as_deref(), Some("9"));
    assert_eq!(number(&w, came).as_deref(), Some("10"));
    assert_eq!(came[1] - gone[1], 48.0, "a line is 24 points high");
    w.button(main);
    assert!(!w.says_it("  show(total);"));
}

#[test]
fn a_card_of_a_saved_chat_opens_too() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    let patch = "--- a/plan.md\n+++ b/plan.md\n@@ -1 +1 @@\n-one\n+two\n";
    let edit = serde_json::json!({"tool":"edit","text":"edit plan.md","state":"ok","output":"Saved","diff":patch});
    let script = serde_json::json!({"tool":"execute","text":"execute","state":"ok","output":"1","calls":[edit]});
    let history = serde_json::json!({"chat":{"id":"a1","title":"One","cwd":FOLDER,"items":[
        {"user":{"text":"Change the plan"}}, {"step":edit}, {"step":script}, {"assistant":{"text":"Ready"}}
    ]}});
    w.answer(call(&effects, "query chat a1"), Ok(&history.to_string()));
    w.settle();
    w.button(&w.activity_button("tools-"));
    // what a script changed stands in the same card
    w.button("plan.md +2 -2");
    let twos = w.texts().iter().filter(|text| *text == "two").count();
    assert_eq!(twos, 2, "{:?}", w.texts());
}

#[test]
fn a_long_change_draws_only_the_lines_that_are_seen() {
    let (mut w, slot) = Window::working();
    let lines: String = (1..=3000).map(|n| format!("+line {n}\n")).collect();
    let patch = format!("--- /dev/null\n+++ b/long.txt\n@@ -0,0 +1,3000 @@\n{lines}");
    let end = serde_json::json!({"step":{"id":1,"state":"ok","took":0.1,"output":"Saved","diff":patch}});
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"write","text":"write long.txt"}}"#,
    );
    w.says(slot, &end.to_string());
    w.says(slot, &answer("written"));
    w.says(slot, DONE);
    w.button(&w.activity_button("tools-"));
    w.button("long.txt สร้าง");
    let drawn = w.texts().iter().filter(|text| text.starts_with("line ")).count();
    assert!((10..200).contains(&drawn), "{drawn}");
}

#[test]
fn a_repeated_call_that_was_stopped_stands_as_the_one_before_it() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    w.says(slot, &ran(2, "terminal", "ls", "ok", Some(1)));
    w.says(slot, &ran_again(3, "terminal", "ls", "stopped"));
    w.unfold(1);
    assert!(
        w.has_button(&format!("เชลล์ ls {} ×2", words::STEP_DONE)),
        "{:?}",
        w.texts()
    );
}

#[test]
fn a_repeated_call_of_a_script_that_nobody_knows_is_not_lost() {
    let (mut w, slot) = Window::working();
    // the script goes on in the background, and its line is over
    w.says(slot, &ran(1, "execute", "execute", "open", None));
    w.says(slot, &ran(2, "terminal", "ls", "ok", Some(1)));
    w.says(slot, &ran_again(3, "terminal", "ls", "ok"));
    assert_eq!(w.activity_button("tools-"), "เรียกใช้ 3 คำสั่ง");
}

#[test]
fn a_script_that_repeats_one_call_many_times_stays_open() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    w.says(slot, &ran(2, "read", "read a.rs", "ok", Some(1)));
    for id in 3..=61 {
        w.says(slot, &ran_again(id, "read", "read a.rs", "ok"));
    }
    w.says(slot, &ended(1, "ok"));
    assert_eq!(w.activity_button("tools-"), "อ่าน 1 ไฟล์");
    w.unfold(1);
    assert!(
        w.has_button(&format!("อ่าน a.rs {} ×60", words::STEP_DONE)),
        "{:?}",
        w.texts()
    );
    assert!(!w.says_it("สคริปต์"));
}

#[test]
fn a_script_of_many_calls_counts_the_repeated_ones_too() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    for id in 2..=12 {
        w.says(slot, &ran(id, "read", &format!("read {id}.rs"), "ok", Some(1)));
    }
    w.says(slot, &ran_again(13, "read", "read 12.rs", "ok"));
    w.says(slot, &ran(14, "search_tools", "search_tools grep", "ok", Some(1)));
    w.says(slot, &ended(1, "ok"));
    w.unfold(1);
    let row = format!("สคริปต์ อ่าน 12 ครั้ง, ค้นหา 1 ครั้ง {}", words::STEP_DONE);
    assert!(w.has_button(&row), "{:?}", w.texts());
}

#[test]
fn what_a_script_looked_for_among_the_tools_stands_in_place_of_the_script() {
    let (mut w, slot) = Window::working();
    w.says(slot, &ran(1, "execute", "execute", "running", None));
    w.says(slot, &ran(2, "search_tools", "search_tools grep", "ok", Some(1)));
    w.says(slot, &ran(3, "load_tools", "load_tools linear", "running", Some(1)));
    // how the tools of the server are asked for is no work of its own
    w.says(slot, &ran(4, "mcp", "linear tools/list", "ok", Some(3)));
    w.says(slot, &ran(5, "mcp", "linear tools/list next", "ok", Some(3)));
    w.says(slot, &format!("{}\n{}", ended(3, "ok"), ended(1, "ok")));
    assert_eq!(w.activity_button("tools-"), "สำรวจ ค้นหา 2 ครั้ง");
    w.button("สำรวจ ค้นหา 2 ครั้ง");
    for row in ["ค้นหาเครื่องมือแล้ว grep", "โหลดเครื่องมือ linear แล้ว"]
    {
        assert!(
            w.has_button(&format!("{row} {}", words::STEP_DONE)),
            "{row}: {:?}",
            w.texts()
        );
    }
    assert!(!w.says_it("สคริปต์") && !w.says_it("tools/list"), "{:?}", w.texts());
    let english = waja_app::language::Language::English;
    w.act(Action::SetLanguage(english));
    for row in ["Searched tools grep", "Loaded linear tools"] {
        let row = format!("{row} {}", english.text(words::STEP_DONE));
        assert!(w.has_button(&row), "{row}: {:?}", w.texts());
    }
}

#[test]
fn a_saved_script_is_shown_as_it_was_when_it_ran() {
    use serde_json::json;
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    let read = json!({"tool":"read","text":"read a.rs","state":"ok","output":"1: a"});
    let question = json!({"tool":"ask_user","text":"Which?","state":"ok","output":r#"{"selected":["PDF"],"text":""}"#});
    let script = |calls| json!({"step":{"tool":"execute","text":"execute","state":"ok","output":"1","calls":calls}});
    let mut again = read.clone();
    again["again"] = true.into();
    let reads = script(vec![read, again]);
    let entries = json!([{"user":{"text":"go"}}, reads, script(vec![question]), {"assistant":{"text":"done"}}]);
    let history = json!({"chat":{"id":"a1","title":"One","cwd":FOLDER,"items":entries}});
    w.answer(call(&effects, "query chat a1"), Ok(&history.to_string()));
    w.settle();
    assert_eq!(w.activity_button("tools-"), "อ่าน 1 ไฟล์");
    w.unfold(1);
    assert!(
        w.has_button(&format!("อ่าน a.rs {} ×2", words::STEP_DONE)),
        "{:?}",
        w.texts()
    );
    assert!(w.says_it("Which?") && w.says_it("PDF") && w.says_it("done"));
}

#[test]
fn a_long_message_is_folded_until_somebody_wants_to_read_it() {
    let said = |text: &str| {
        let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
        w.saved("a1", &[&format!("user {text}"), "said yes"]);
        w
    };
    let long = |lines: usize| vec!["a line"; lines].join("\n");
    assert!(!said(&long(12)).has_button(words::READ_MORE), "that many are shown");
    let mut w = said(&long(13));
    let height = |w: &Window| {
        let said = w.all().into_iter().find(|e| e.text.as_deref() == Some(&long(13)));
        said.unwrap().visible[3]
    };
    let folded = height(&w);
    w.button(words::READ_MORE);
    assert!(height(&w) > 1.5 * folded, "{} and {folded}", height(&w));
    w.button(words::SHOW_LESS);
    assert_eq!(height(&w), folded);
    // one line can be as long
    assert!(said("word ".repeat(400).trim()).has_button(words::READ_MORE));
}

#[test]
fn one_shell_output_folds_without_affecting_another_command() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":2,"state":"running","tool":"terminal","text":"first"}}
        {"step":{"id":2,"state":"ok","output":"result one"}}
        {"step":{"id":3,"state":"running","tool":"terminal","text":"second"}}
        {"step":{"id":3,"state":"failed","output":"result two"}}"#,
    );
    w.unfold(2);
    let toggle = |w: &mut Window| {
        let name = w
            .all()
            .into_iter()
            .filter(|e| e.role == "button")
            .filter_map(|e| e.accessible_name)
            .find(|name| name.starts_with("เชลล์") && name.contains(words::STEP_DONE))
            .unwrap();
        w.button(&name);
    };
    assert!(!w.says_it("result one") && !w.says_it("result two"));
    w.reveal_command("second");
    assert!(w.says_it("first") && !w.says_it("result one") && w.says_it("result two"));
    w.unfold(2);
    w.unfold(2);
    assert!(!w.says_it("result one"));
    toggle(&mut w);
    assert!(w.says_it("result one") && w.says_it("result two"));
}

#[test]
fn working_in_the_background_keeps_the_draft_and_task() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"make all"}}"#,
    );
    w.types("ตรวจอีกครั้ง");
    w.button("ย้ายไปที่พื้นหลัง");
    assert_ne!(w.shown(), slot);
    assert_eq!(w.rt.state.shell.draft(Some(slot)), "ตรวจอีกครั้ง");
    assert!(w.rt.state.shell.chat(slot).unwrap().works());
    assert!(!brief(&w.did()).contains(&"command stop".to_owned()));
}

#[test]
fn a_time_is_told_in_seconds_or_minutes() {
    assert_eq!(words::took(0.114), "0.1 วินาที");
    assert_eq!(words::took(0.0), "0.0 วินาที");
    assert_eq!(words::took(12.4), "12 วินาที");
    assert_eq!(words::took(75.0), "1 นาที 15 วินาที");
    assert_eq!(words::took(7320.0), "2 ชม. 2 นาที");
}

/// What a program prints is not to be trusted, and can be long.
#[test]
fn the_output_of_a_step_is_honest_and_has_a_limit() {
    let (mut w, slot) = Window::working();
    let lines: Vec<String> = (1..=450).map(|n| format!("line {n}")).collect();
    let step = |id: u64, output: &str| {
        format!(
            "{{\"step\":{{\"id\":{id},\"state\":\"running\",\"tool\":\"terminal\",\"text\":\"cat \\u202e{id}\"}}}}
            {{\"step\":{{\"id\":{id},\"state\":\"ok\",\"took\":1,\"output\":{output:?}}}}}"
        )
    };
    w.says(slot, &step(1, &lines.join("\n")));
    w.says(slot, DONE);
    w.unfold(1);
    w.reveal_command("cat");
    assert!(w.says_it("line 200") && !w.says_it("line 201"));
    assert!(w.says_it(&words::first_lines(200, 450)), "{:?}", w.texts());
    assert!(w.says_it(r"cat \u{202e}1"));
    // one line can be as long
    let (mut w, slot) = Window::working();
    w.says(slot, &step(1, &"ab ".repeat(40_000)));
    w.says(slot, DONE);
    w.unfold(1);
    w.reveal_command("cat");
    let longest = w.texts().into_iter().map(|text| text.len()).max();
    assert!(longest.is_some_and(|long| long <= 20_000), "{longest:?}");
    assert!(w.says_it(words::ONLY_THE_BEGINNING));
}

#[test]
fn only_what_is_seen_of_a_long_conversation_is_drawn() {
    let mut w = Window::new(
        WIDE,
        vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)],
    );
    w.saved("b2", &["user short", "said short"]);
    let short = w.all().len();
    let lines: Vec<String> = (0..1000)
        .flat_map(|n| [format!("user question {n}"), format!("said answer {n}")])
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let slot = w.saved("a1", &lines);
    assert_eq!(w.chat().items.len(), 2000);
    assert!(w.says_it("answer 999"), "it begins at its end");
    assert!(!w.says_it("question 0"));
    let long = w.all().len();
    assert!(long < short + 600, "{short} elements of 2, {long} of 2000");
    // and what comes does not make more of it
    let text = "more".into();
    w.act(Action::Type { slot: Some(slot), text });
    w.act(Action::Send { from: From::Window });
    w.says(slot, &session("a1"));
    w.says(slot, TURN);
    for _ in 0..20 {
        w.says(slot, r#"{"delta":{"text":"a piece "}}"#);
    }
    assert!(w.all().len() < long + 100, "{}", w.all().len());
    // its beginning can be reached
    w.rt.update(move |_, tx| tx.scroll_to(chat::log(slot), 0.0, 0.0));
    w.settle();
    assert!(w.says_it("question 0"));
}

/// One answer can be as long as a conversation.
#[test]
fn only_what_is_seen_of_a_long_answer_is_drawn() {
    let (mut w, slot) = Window::working();
    let long: String = (0..2000).map(|n| format!("paragraph {n}\n\n")).collect();
    w.says(slot, &answer(&long));
    assert!(w.says_it("paragraph 1999") && !w.says_it("paragraph 3"));
    assert!(w.all().len() < 800, "{}", w.all().len());
    let (offset, max) = w.scrolled();
    assert!(max > 10_000.0 && (max - offset).abs() < 1.0, "{offset} of {max}");
}

fn long_answer() -> String {
    (0..60).map(|n| format!("line {n}\n\n")).collect()
}

type Lines = [(Option<String>, [f32; 4])];

/// Each line is where it was. The last ones may be gone: what is to be decided takes more room than the
/// field.
fn stays(now: &Lines, before: &Lines) {
    assert!(now.len() > 5, "{now:?}");
    assert_eq!(*now, before[..now.len()], "each line is where it was");
}

#[test]
fn it_follows_its_end_until_the_user_scrolls_up() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer(&long_answer()));
    let (offset, max) = w.scrolled();
    assert!(max > 100.0 && (max - offset).abs() < 1.0, "{offset} of {max}");
    assert!(!w.has_button(words::TO_END));
    w.says(slot, &answer(&long_answer()));
    let (offset, more) = w.scrolled();
    assert!(more > max && (more - offset).abs() < 1.0, "it has followed");
    // they read something further up: nothing moves it
    w.wheel(400.0);
    let before = w.scrolled().0;
    assert!(before < more - 100.0, "{before} of {more}");
    let seen = |w: &Window| -> Vec<(Option<String>, [f32; 4])> {
        let said = w
            .all()
            .into_iter()
            .filter(|e| e.text.as_ref().is_some_and(|text| text.starts_with("line")));
        said.filter(|e| e.visible[3] > 0.0).map(|e| (e.text, e.rect)).collect()
    };
    let reads = seen(&w);
    assert!(reads.len() > 5);
    w.says(slot, &answer(&long_answer()));
    w.says(slot, ASK);
    assert_eq!(w.scrolled().0, before);
    stays(&seen(&w), &reads);
    // and a button leads back
    w.button(words::TO_END);
    let (offset, max) = w.scrolled();
    assert!((max - offset).abs() < 1.0);
    assert!(!w.has_button(words::TO_END));
}

/// Who has only gone up a little sees the end, or nearly.
#[test]
fn the_button_to_the_end_comes_once_that_is_far() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer(&long_answer()));
    w.says(slot, DONE);
    let (_, max) = w.scrolled();
    let high = f64::from(WIDE.1);
    assert!(max > high + 200.0, "{max}");
    w.wheel(400.0);
    let (offset, _) = w.scrolled();
    assert!(max - offset > 100.0 && max - offset < high, "{offset} of {max}");
    assert!(!w.has_button(words::TO_END));
    w.wheel(800.0);
    let (offset, _) = w.scrolled();
    assert!(max - offset > high, "{offset} of {max}");
    assert!(w.has_button(words::TO_END));
}

/// Who marks something at the end of a conversation that goes on keeps it under the pointer.
#[test]
fn what_is_marked_does_not_move() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer(&long_answer()));
    let [x, y, _, h] = w.place("line 58");
    w.rt.pointer_move(x + 2.0, y + h / 2.0);
    w.rt.pointer_down(x + 2.0, y + h / 2.0);
    w.rt.pointer_move(x + 30.0, y + h / 2.0);
    w.frame();
    w.rt.pointer_up(x + 30.0, y + h / 2.0);
    w.settle();
    let marked = w.rt.selection().map(|marked| marked.text.clone());
    assert!(marked.as_ref().is_some_and(|text| !text.is_empty()), "{marked:?}");
    w.says(slot, r#"{"delta":{"text":"more and more"}}"#);
    w.says(slot, &answer(&long_answer()));
    assert_eq!(w.place("line 58"), [x, y, w.place("line 58")[2], h]);
    assert_eq!(w.rt.selection().map(|marked| marked.text.clone()), marked);
}

#[test]
fn another_chat_begins_at_its_end() {
    let mut w = Window::new(WIDE, vec![item("b2", "Two", FOLDER, false)]);
    let slot = w.begin("a1");
    w.says(slot, &answer(&long_answer()));
    w.says(slot, DONE);
    w.wheel(1200.0);
    assert!(w.has_button(words::TO_END));
    let chat = "b2".to_string();
    w.rt.update(move |s, tx| s.on(Event::User(Action::Pick { chat }), tx));
    let effects = w.did();
    w.answer(call(&effects, "query chat b2"), Ok(&kept("b2", &["user x"])));
    assert!(!w.has_button(words::TO_END), "not for a moment");
}

#[test]
fn a_message_of_the_user_brings_the_end_back() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer(&long_answer()));
    w.says(slot, DONE);
    w.wheel(400.0);
    w.types("again");
    w.key(Key::Enter);
    w.settle();
    let (offset, max) = w.scrolled();
    assert!((max - offset).abs() < 1.0, "{offset} of {max}");
}

// ---- what a model writes ----

#[test]
fn a_picture_of_the_web_is_not_fetched() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        &answer("before\n\n![a chart of sales](https://example.com/a.png)\n\nafter"),
    );
    assert!(w.says_it("a chart of sales"), "its words stand there: {:?}", w.texts());
    assert!(w.rt.web_images().is_empty());
    assert!(w.rt.take_url_requests().is_empty());
    assert!(!w.did().iter().any(|effect| matches!(effect, Effect::OpenLink(_))));
}

#[test]
fn a_link_opens_only_by_a_press() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        &answer("see [the site](https://example.com/a), [hosts](file:///etc/hosts) and [a trick](https://bank.example@evil.example)"),
    );
    w.settle();
    assert!(w.did().is_empty(), "not by itself");
    assert!(w.has("link", "the site"));
    for words in ["hosts", "a trick"] {
        assert!(!w.has("link", words), "{words} is only text");
        assert!(w.says_it(words));
    }
    // Rune has a menu of its own for links, which would open them without us
    let [x, y, wide, h] = w.rt.find_by_role("link", "the site").unwrap().rect;
    w.rt.secondary_down(x + wide / 2.0, y + h / 2.0);
    w.rt.secondary_up(x + wide / 2.0, y + h / 2.0);
    w.frame();
    let menu = w.rt.popup_menu().map(|menu| format!("{menu:?}")).unwrap_or_default();
    assert!(!menu.contains("Link"), "{menu}");
    w.settle();
    w.press("link", "the site");
    assert_eq!(brief(&w.did()), ["link https://example.com/a"]);
    assert!(
        w.rt.take_url_requests().is_empty(),
        "the program around it opens it, not Rune"
    );
}

#[test]
fn where_a_link_leads_is_seen_before() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer("see [https://bank.example](https://evil.example/a)"));
    w.says(slot, DONE);
    let tip = |w: &Window| w.rt.help_tooltip().map(|(text, _)| text.replace('\u{200b}', ""));
    let wanted = "evil.example\nhttps://evil.example/a";
    assert_eq!(tip(&w), None);
    let [x, y, wide, h] = w.rt.find_by_role("link", "https://bank.example").unwrap().rect;
    w.rt.pointer_move(x + wide / 2.0, y + h / 2.0);
    w.frame();
    w.frame();
    assert_eq!(tip(&w).as_deref(), Some(wanted), "at once");
    w.rt.pointer_move(1.0, 1.0);
    w.settle();
    assert_eq!(tip(&w), None);
    // with the keyboard
    for _ in 0..30 {
        if tip(&w).is_some_and(|tip| tip.contains("https")) {
            break;
        }
        w.key(Key::Tab);
    }
    assert_eq!(tip(&w).as_deref(), Some(wanted));
    w.key(Key::Enter);
    assert_eq!(
        brief(&w.did()).last().map(String::as_str),
        Some("link https://evil.example/a")
    );
    // a screen reader says the words of the link, so the first press tells the rest
    w.announced();
    w.told_to_press("link", "https://bank.example");
    assert!(w.did().is_empty());
    assert_eq!(w.announced(), [words::link_goes("https://evil.example/a")]);
    w.told_to_press("link", "https://bank.example");
    assert_eq!(brief(&w.did()), ["link https://evil.example/a"]);
}

/// A chat of the project with these files whose finished answer is `says`.
fn answered(files: &[&str], says: &str) -> (Window, Slot) {
    let (mut w, slot) = Window::working();
    *w.files.borrow_mut() = files.iter().map(|file| (*file).to_owned()).collect();
    w.says(slot, &answer(says));
    w.says(slot, DONE);
    w.replies.borrow_mut().clear();
    w.did();
    (w, slot)
}

#[test]
fn a_file_that_an_answer_names_is_a_link_once_the_answer_is_whole() {
    let (mut w, slot) = Window::working();
    *w.files.borrow_mut() = [
        "/home/me/Waja/src/chat.rs",
        "/home/me/Waja/src/talk.rs",
        "/home/me/Waja/tests/talk.rs",
        "/etc/hosts",
    ]
    .map(String::from)
    .to_vec();
    let says = "see `src/chat.rs`, `chat.rs:12`, `talk.rs`, `/etc/hosts`, `gone.rs`, `../hosts` and `cargo test`";
    let piece = serde_json::json!({"delta": {"text": says}});
    w.says(slot, &piece.to_string());
    assert!(
        w.says_it("src/chat.rs") && !w.has("link", "src/chat.rs"),
        "more may come"
    );
    w.says(slot, &answer(says));
    w.says(slot, DONE);
    for name in ["src/chat.rs", "chat.rs:12", "talk.rs", "/etc/hosts"] {
        assert!(w.has("link", name), "{name}");
    }
    for name in ["gone.rs", "../hosts", "cargo test"] {
        assert!(!w.has("link", name), "{name}");
    }
    // the host has looked through the project meanwhile
    w.files.borrow_mut().push("/home/me/Waja/gone.rs".into());
    w.rt.update(|s, _| s.files_known());
    w.settle();
    assert!(w.has("link", "gone.rs"));
}

#[test]
fn no_answer_can_write_a_link_to_a_file_itself() {
    let says = "[one](waja-file::/etc/hosts), [two](waja-files::hosts) and `gone.rs`";
    let (w, _) = answered(&["/etc/hosts"], says);
    for name in ["one", "two"] {
        assert!(!w.has("link", name), "{name}");
    }
}

#[test]
fn a_press_on_the_name_of_a_file_shows_it_beside_the_chat() {
    let path = "/home/me/Waja/src/chat.rs";
    let (mut w, _) = answered(&[path], "see `chat.rs:180`");
    w.press("link", "chat.rs:180");
    assert_eq!(*w.replies.borrow(), [format!("read {path}")]);
    assert!(w.did().is_empty(), "no program is opened for it");
    assert!(w.says_it("กำลังอ่านไฟล์…"));
    // what comes for another file changes nothing
    w.rt.update(|s, tx| s.file_read("/etc/hosts", Ok("other".into()), tx));
    assert!(w.says_it("กำลังอ่านไฟล์…"));
    let text: String = (1..=300).map(|n| format!("let line_{n} = {n};\n")).collect();
    w.rt.update(move |s, tx| s.file_read(path, Ok(text), tx));
    w.settle();
    assert!(
        w.says_it("line_180"),
        "the line that was named is seen: {:?}",
        w.texts()
    );
    assert!(!w.says_it("line_1 "), "and the first is far above");
    w.button("แสดงในโฟลเดอร์");
    assert_eq!(w.replies.borrow().last().unwrap(), &format!("reveal {path}"));
    w.button("กลับไปที่รายการไฟล์");
    assert!(!w.says_it("line_180"));
}

#[test]
fn a_file_that_cannot_be_shown_says_why() {
    use window::Unread;
    let path = "/home/me/Waja/a.bin";
    for (text, says) in [
        (Err(Unread::Gone), "ไม่พบไฟล์นี้แล้ว หรือเปิดอ่านไม่ได้"),
        (Err(Unread::TooLong), "ไฟล์นี้ใหญ่เกินกว่าจะแสดงที่นี่"),
        (Err(Unread::NotText), "ไฟล์นี้ไม่ใช่ข้อความ จึงแสดงที่นี่ไม่ได้"),
        (Ok(String::new()), "ไฟล์นี้ว่างเปล่า"),
    ] {
        let (mut w, _) = answered(&[path], "see `a.bin`");
        w.press("link", "a.bin");
        w.rt.update(move |s, tx| s.file_read(path, text, tx));
        w.settle();
        assert!(w.says_it(says), "{says}");
    }
}

#[test]
fn a_name_that_several_files_have_lets_the_user_choose() {
    let files = ["/home/me/Waja/src/talk.rs", "/home/me/Waja/tests/talk.rs"];
    let (mut w, _) = answered(&files, "see `talk.rs`");
    w.press("link", "talk.rs");
    assert!(w.replies.borrow().is_empty(), "nothing is read before");
    assert!(w.has_button("~/Waja/src/talk.rs"));
    w.button("~/Waja/tests/talk.rs");
    assert_eq!(*w.replies.borrow(), ["read /home/me/Waja/tests/talk.rs"]);
}

#[test]
fn a_file_that_is_gone_when_its_link_is_pressed_is_told() {
    let (mut w, _) = answered(&["/home/me/Waja/a.rs"], "see `a.rs`");
    w.files.borrow_mut().clear();
    w.press("link", "a.rs");
    assert!(w.replies.borrow().is_empty());
    assert!(w.says_it(words::LINK_NOT_OPENED));
}

/// However long the name of the place is, its end is seen. Rune breaks no line inside a word.
#[test]
fn the_tip_of_a_link_is_never_cut() {
    let host = format!(
        "accounts.google.com.{}evil.example",
        format!("{}.", "w".repeat(63)).repeat(3)
    );
    let long = format!("https://{host}/{}", "a".repeat(1500));
    for size in [(360.0, 480.0), (400.0, 780.0), (720.0, 480.0), WIDE] {
        for url in [long.as_str(), "https://evil.example/a"] {
            let (mut w, slot) = Window::working();
            w.rt.set_viewport(size, 2.0);
            w.says(slot, &answer(&format!("see [this]({url})")));
            w.says(slot, DONE);
            let [x, y, wide, h] = w.rt.find_by_role("link", "this").unwrap().rect;
            w.rt.pointer_move(x + wide / 2.0, y + h / 2.0);
            w.settle();
            let (text, [x, y, wide, h]) = w.rt.help_tooltip().expect("it is seen where it leads");
            assert!(x >= 4.0 && x + wide <= size.0 - 4.0, "{size:?}: {wide} at {x}");
            assert!(y >= 4.0 && y + h <= size.1 - 4.0, "{size:?}: {h} at {y}");
            let place = text.lines().next().unwrap().replace('\u{200b}', "");
            assert!(url.contains(&format!("//{place}/")), "{place}");
            // all its letters have their room: none is narrower than half of its height
            if url.len() > 1000 {
                assert!(wide * h > 230.0 * 5.0 * 16.0, "{size:?}: {wide} x {h}");
            }
        }
    }
}

/// The words of a tip that explains something else are not cut either.
#[test]
fn no_tip_is_wider_than_the_window() {
    let long = format!("/home/me/{}", "folder-with_a_long-name".repeat(12).replace('-', ""));
    let mut w = Window::new((360.0, 480.0), vec![item("a1", &"w".repeat(80), &long, false)]);
    w.saved("a1", &["user x"]);
    let mut tips = 0;
    for e in w.all() {
        let [x, y, wide, h] = e.visible;
        w.rt.pointer_move(x + wide / 2.0, y + h / 2.0);
        w.frame();
        w.frame();
        if let Some((text, [x, _, wide, _])) = w.rt.help_tooltip() {
            tips += 1;
            assert!(x >= 4.0 && x + wide <= 356.0, "{text}: {wide} at {x}");
        }
    }
    assert!(tips > 5, "{tips}");
}

/// A screen reader reads each change of a live region by itself, and a conversation changes with every
/// piece of an answer. Only what is announced is for it.
#[test]
fn nothing_of_a_conversation_is_read_by_itself() {
    let (mut w, slot) = Window::working();
    w.says(slot, r#"{"delta":{"text":"a piece"}}"#);
    w.says(slot, ASK);
    let json = w.rt.accessibility_json().to_string();
    assert!(json.contains("\"log\""), "a screen reader finds it: {json}");
    assert_eq!(json.matches("\"live-").count(), 1, "only what was announced: {json}");
}

/// Lists and quotes in one another, as many as an answer has room for. Each costs a step of the layout.
#[test]
fn an_answer_that_is_nested_for_ever_stops_nothing() {
    let by_lines = |marker: &str, by: usize| -> String {
        (0..300)
            .map(|n| format!("{}{marker} a\n", " ".repeat(n * by)))
            .collect()
    };
    for (name, text) in [
        ("bullets", "- ".repeat(400)),
        ("numbers", "1. ".repeat(400)),
        ("quotes", "> ".repeat(400)),
        ("tight quotes", ">".repeat(400)),
        ("all of them", "- > 1) * + ".repeat(80)),
        ("line by line", by_lines("-", 2)),
        ("numbers line by line", by_lines("1.", 3)),
        (
            "quotes line by line",
            (1..300).map(|n| format!("{}a\n", ">".repeat(n))).collect(),
        ),
        ("behind a fence", format!("> ```\n{}", "- ".repeat(400))),
        ("behind a fence in a list", format!("- ```\n{}", "- ".repeat(400))),
        ("behind a fence that ends", format!("```\na\n```\n{}", "- ".repeat(400))),
        (
            "with tabs",
            (0..300).map(|n| format!("{}- a\n", "\t".repeat(n))).collect(),
        ),
    ] {
        let (mut w, slot) = Window::working();
        let before = w.all().iter().map(|e| e.path.matches('/').count()).max().unwrap();
        w.says(slot, &answer(&(text + "the end")));
        // Rune keeps signs and words apart that could change places
        let mut texts = w
            .texts()
            .into_iter()
            .map(|text| text.replace(['\u{2066}', '\u{2069}'], ""));
        assert!(
            texts.any(|text| text.contains("the end")),
            "{name}: nothing is left out: {:?}",
            w.texts()
        );
        let deep = w.all().iter().map(|e| e.path.matches('/').count()).max().unwrap();
        assert!(deep < before + 110, "{name}: {deep} instead of {before}");
        // From here on a wider window takes no deeper ones, so the words stay as they are. Otherwise
        // this would measure how long one paragraph of 40 000 signs takes to read.
        w.rt.set_viewport((949.0, 700.0), 2.0);
        w.frame();
        let begins = std::time::Instant::now();
        for n in 0..10 {
            w.rt.set_viewport((950.0 + n as f32, 700.0), 2.0);
            w.frame();
        }
        let took = begins.elapsed().as_secs_f64();
        assert!(took < 3.0, "{name}: {took} s for ten layouts");
    }
}

/// What lies so deep that it would have no room keeps some.
#[test]
fn what_is_nested_keeps_a_width() {
    let text: String = (0..15).map(|n| format!("{}- entry {n}\n", " ".repeat(n * 2))).collect();
    for (width, least) in [(360.0, 100.0), (900.0, 200.0)] {
        let (mut w, slot) = Window::working();
        w.rt.set_viewport((width, 780.0), 2.0);
        w.says(slot, &answer(&text));
        for e in w
            .all()
            .into_iter()
            .filter(|e| e.text.as_ref().is_some_and(|text| text.contains("entry")))
        {
            assert!(
                e.rect[2] >= 60.0 && e.rect[0] + e.rect[2] <= width,
                "{width}: {:?} {:?}",
                e.text,
                e.rect
            );
            assert!(e.rect[0] < width - least, "{width}: {:?} {:?}", e.text, e.rect);
        }
        assert!(w.says_it("entry 14"));
    }
}

#[test]
fn html_is_text() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        &answer("a <b>bold</b> word\n\n<script>alert(1)</script>\n\n- [ ] a task"),
    );
    assert!(w.says_it("<b>"), "{:?}", w.texts());
    assert!(w.says_it("<script>alert(1)</script>"));
    let boxes = w.all().into_iter().filter(|e| e.role == "checkbox");
    assert!(
        boxes.into_iter().all(|e| !e.focusable),
        "nothing in an answer can be changed"
    );
}

// ---- the field ----

#[test]
fn enter_sends_and_shift_enter_does_not() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("one");
    w.key_with(Key::Enter, shift());
    w.types("two");
    assert!(w.did().is_empty());
    w.key(Key::Enter);
    let effects = brief(&w.did());
    assert!(effects.contains(&"message one\ntwo".to_string()), "{effects:?}");
    w.settle();
    assert!(w.says_it("one\ntwo"), "it stands in the conversation");
    assert_eq!(w.rt.state.shell.draft(w.rt.state.shell.shown()), "");
    // and nothing is sent of nothing
    w.key(Key::Enter);
    w.types(" ");
    w.key(Key::Enter);
    assert!(!brief(&w.did()).iter().any(|effect| effect.starts_with("message")));
    // the button does the same
    w.types("three");
    w.button(words::SEND);
    assert_eq!(w.chat().items.len(), 2);
}

#[test]
fn enter_while_composing_sends_nothing() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("ก");
    w.rt.ime(Ime::Preedit("ำ".into(), None, vec![]));
    w.frame();
    w.key(Key::Enter);
    assert!(w.did().is_empty(), "the Enter belongs to the word");
    w.rt.ime(Ime::Commit("ำ".into()));
    w.frame();
    w.frame();
    w.key(Key::Enter);
    assert!(brief(&w.did()).contains(&"message กำ".to_string()));
}

#[test]
fn each_chat_keeps_its_own_text() {
    let mut w = Window::new(
        WIDE,
        vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)],
    );
    w.saved("a1", &["user x"]);
    w.types("for one");
    w.saved("b2", &["user y"]);
    assert!(!w.says_it("for one"));
    w.types("for two");
    w.press("option", "One");
    assert!(w.says_it("for one") && !w.says_it("for two"), "{:?}", w.texts());
    w.types("!");
    assert_eq!(w.chat().draft, "for one!", "the caret is at its end");
    w.press("option", "Two");
    assert!(w.says_it("for two"));
    w.key(Key::Enter);
    assert!(
        brief(&w.did()).contains(&"message for two".to_string()),
        "they can go on at once"
    );
}

/// Who goes through the list with the keyboard stays there.
#[test]
fn a_chat_that_is_picked_with_the_pointer_can_be_typed_to_at_once() {
    let items = vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)];
    let mut w = Window::new(WIDE, items);
    w.press("option", "One");
    assert!(w.focused().contains("message"), "{}", w.focused());
    w.rt.focus_by_role("option", "Two");
    w.key(Key::Enter);
    w.settle();
    assert_eq!(w.chat().id.as_deref(), Some("b2"));
    assert!(w.focused().contains("chat-b2"), "{}", w.focused());
}

#[test]
fn the_composer_has_no_instruction_or_reserved_space_below_it() {
    let mut w = Window::new(WIDE, vec![]);
    let check = |w: &Window, send: &str, hint: &str| {
        assert!(!w.says_it(hint));
        let write = panel_rect(w, "write");
        let button = w.rt.find_by_role("button", send).unwrap().rect;
        assert!(write[1] + write[3] - button[1] - button[3] < 25.);
    };
    check(&w, words::SEND, "Enter ส่ง, Shift+Enter ขึ้นบรรทัดใหม่");
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.settle();
    check(&w, "Send", "Enter to send, Shift+Enter for a new line");
}

#[test]
fn a_waiting_message_looks_different_until_it_is_read() {
    let (mut w, slot) = Window::working();
    assert!(!w.says_it(words::QUEUED));
    w.types("and this");
    w.key(Key::Enter);
    w.settle();
    assert!(w.says_it(words::QUEUED));
    let looks = |w: &Window, text: &str| {
        let text = w.all().into_iter().find(|e| e.text.as_deref() == Some(text)).unwrap();
        text.text_color.map(|colour| colour.hex())
    };
    let waits = looks(&w, "and this");
    assert_ne!(waits, looks(&w, "begin"), "it is not read");
    let number = |w: &Window| {
        let found = w.chat().items.iter().find_map(|item| match item {
            waja_app::chat::Item::User { id, text, .. } if text == "and this" => Some(*id),
            _ => None,
        });
        found.unwrap()
    };
    let id = number(&w);
    w.says(slot, &format!(r#"{{"read":{{"id":{id}}}}}"#));
    assert!(!w.says_it(words::QUEUED));
    assert_eq!(looks(&w, "and this"), looks(&w, "begin"));
}

#[test]
fn a_lost_message_is_sent_again() {
    let (mut w, slot) = Window::working();
    w.types("and this");
    w.key(Key::Enter);
    w.gone(slot, None);
    let effects = w.did();
    w.answer(call(&effects, "query chat a1"), Ok(&kept("a1", &["user begin"])));
    w.settle();
    w.did();
    assert!(w.says_it(words::LOST), "{:?}", w.texts());
    w.button(words::SEND_AGAIN);
    assert!(brief(&w.did()).contains(&"message and this".to_string()));
    assert!(!w.says_it(words::LOST));
}

#[test]
fn a_closed_field_says_why() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, true)]);
    w.saved("a1", &["user x"]);
    assert!(w.says_it(words::OPEN_ELSEWHERE));
    assert!(w.rt.find("message").is_none(), "nothing can be typed");
    assert!(!w.has_button(words::SEND));
    // it may be free by now
    w.did();
    w.button(words::LOOK_AGAIN);
    let effects = w.did();
    w.answer(
        call(&effects, "query chats"),
        Ok(&chats(vec![item("a1", "One", FOLDER, false)])),
    );
    assert!(w.rt.find("message").is_some());
    // on its way to the terminal, and to nowhere
    let (mut w, slot) = Window::working();
    w.act(Action::ToTerminalNow { slot });
    w.settle();
    assert!(w.says_it(words::CLOSES_FOR_TERMINAL));
    let (mut w, _) = Window::working();
    w.act(Action::Delete { chat: "a1".into() });
    w.settle();
    assert!(w.says_it(words::IS_DELETED));
}

// ---- how a turn goes ----

#[test]
fn inline_project_edit_can_be_approved_for_this_task() {
    let (mut w, slot) = Window::working();
    w.says(slot,r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"python3"}}
        {"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"python3 - <<'PY'\nopen('notes.txt','w').write('ok')\nPY"},"cwd":"/home/me/Waja","reason":"project_script"}}"#);
    assert!(w.says_it(words::WHY_SCRIPT));
    w.allows_all();
    assert!(w.did().iter().any(|e| matches!(
        e,
        Effect::Send {
            message: ToWaja::Answer {
                id: 4,
                allow: waja_protocol::Allow::Turn
            },
            ..
        }
    )));
}

#[test]
fn stopping_hides_pending_approval_controls_but_keeps_the_command_visible() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    assert!(w.has_button(words::ALLOW_ONCE));
    w.key(Key::Escape);
    assert_eq!(brief(&w.did()), ["command stop"]);
    assert!(w.says_it("rm a") && w.says_it(words::STOPS));
    for label in [words::ALLOW_ONCE, words::ALLOW_OTHERS, words::REFUSE] {
        assert!(!w.has_button(label));
    }
}

#[test]
fn stopped_commands_keep_their_output_and_offer_to_continue() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"du -sh ."}}"#,
    );
    w.button(words::STOP);
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"stopped","output":"12 MiB measured","took":2.5}}
           {"error":{"text":"Interrupted"}}"#,
    );
    assert!(!w.says_it(words::FAILED));
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.settle();
    w.unfold(1);
    w.reveal_command("du -sh .");
    assert!(w.says_it("12 MiB measured") && w.says_it("Stopped") && !w.says_it("Failed"));
    assert!(w.has_button("Continue"));
}

#[test]
fn what_works_can_be_stopped() {
    let (mut w, slot) = Window::working();
    assert!(w.says_it(words::WORKS));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"make all"}}"#,
    );
    assert!(w.says_it("กำลังรอเชลล์") && !w.says_it("make all"));
    w.unfold(1);
    assert!(w.says_it("make all"));
    w.says(slot, r#"{"waiting":{"text":"ollama cannot be reached"}}"#);
    assert!(w.says_it("ollama cannot be reached"));
    w.button(words::STOP);
    assert_eq!(brief(&w.did()), ["command stop"]);
    assert!(w.says_it(words::STOPS));
    assert!(!w.has_button(words::STOP), "that is done");
    w.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
    assert!(!w.says_it(words::STOPS));
    assert!(w.says_it(words::STEP_STOPPED) && !w.says_it(words::STEP_UNKNOWN));
    assert!(w.says_it(words::INTERRUPTED));
    w.button(words::GO_ON);
    assert!(brief(&w.did()).contains(&"continue".to_string()));
}

#[test]
fn a_dead_program_offers_to_go_on_and_keeps_the_draft() {
    let (mut w, slot) = Window::working();
    w.says(slot, r#"{"delta":{"text":"half an answer"}}"#);
    w.types("a text that is not sent");
    w.gone(slot, None);
    assert!(w.says_it(words::DIED));
    assert!(w.says_it("half an answer"));
    assert!(!w.says_it(words::DONE));
    assert!(w.says_it("a text that is not sent"), "{:?}", w.texts());
    w.did();
    w.button(words::GO_ON);
    let effects = brief(&w.did());
    assert!(effects.contains(&"continue".to_string()), "{effects:?}");
    assert!(w.says_it("a text that is not sent"));
    assert!(!w.says_it(words::DIED));
}

#[test]
fn an_error_of_waja_can_be_tried_again() {
    let (mut w, slot) = Window::working();
    w.says(slot, r#"{"error":{"text":"The provider said 500"}}"#);
    assert!(w.says_it("The provider said 500"));
    w.did();
    w.button(words::AGAIN);
    assert!(brief(&w.did()).contains(&"continue".to_string()));
}

#[test]
fn what_was_not_done_is_told_in_its_chat() {
    let (mut w, slot) = Window::working();
    w.says(slot, r#"{"bad":{"text":"Unknown command"}}"#);
    assert!(w.says_it("Unknown command"));
    w.says(slot, DONE);
    assert!(w.says_it("Unknown command"), "until something else is done");
    w.types("x");
    w.key(Key::Enter);
    w.settle();
    assert!(!w.says_it("Unknown command"));
}

#[test]
fn a_chat_with_old_settings_can_begin_anew() {
    let (mut w, slot) = Window::working();
    let id = "gpt-6".to_string();
    w.runs.set(SERVER);
    w.act(Action::SetModel { id });
    let effects = w.did();
    w.answer(call(&effects, "model gpt-6"), Ok("Model changed"));
    w.settle();
    assert!(!w.has_button(words::RENEW), "it works, so nothing can be done yet");
    w.did();
    w.says(slot, DONE);
    let effects = w.did();
    assert!(!brief(&effects).contains(&"close".to_string()));
    assert!(w.says_it(words::OLD_SETTINGS) && w.says_it(words::RENEW_ENDS));
    w.button(words::RENEW);
    assert!(brief(&w.did()).contains(&"close".to_string()));
}

// ---- questions ----

#[test]
fn a_question_is_shown_as_on_the_island() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    for text in [words::MAY_IT_RUN, "rm a", "~/Waja", words::WHY_CHANGE] {
        assert!(w.says_it(text), "{text}: {:?}", w.texts());
    }
    assert!(w.says_it(words::WAITS_APPROVAL));
    for name in [words::ALLOW_ONCE, words::ALLOW_OTHERS, words::REFUSE] {
        assert!(w.has_button(name), "{name}");
    }
    assert!(!w.has("textbox", words::MESSAGE), "it has the place of the field");
    w.button(words::ALLOW_ONCE);
    assert_eq!(brief(&w.did()), ["answer 4 Once"]);
    w.button(words::REFUSE);
    assert!(w.did().is_empty(), "it has its answer");
    w.says(slot, r#"{"asked":{"id":4,"allow":"once"}}"#);
    assert!(!w.has_button(words::ALLOW_ONCE));
    // a secret has no button for the whole turn, and an unknown folder is told as such
    let secret = ASK.replace("change", "secret").replace("/home/me/Waja", "");
    w.says(slot, &secret);
    assert!(w.has_button(words::ALLOW_ONCE) && !w.has_button(words::ALLOW_OTHERS));
    assert!(w.says_it(words::FOLDER_UNKNOWN));
}

#[test]
fn the_name_of_the_tool_of_an_app_hides_nothing() {
    let (mut w, slot) = Window::working();
    let ask = r#"{"ask":{"id":4,"step":3,"tool":"mcp","args":{"server":"no\u200btion","method":"tools/call","name":"\u202eread"},"cwd":"/w","reason":"app"}}"#;
    w.says(slot, ask);
    assert!(w.says_it(r"แอป no\u{200b}tion ขอใช้ \u{202e}read"), "{:?}", w.texts());
}

/// Each button, by the mouse, a key and a screen reader; early and late.
#[test]
fn a_question_is_answered_on_purpose_or_not_at_all() {
    for (name, wanted) in [
        (words::ALLOW_ONCE, "answer 4 Once"),
        (words::ALLOW_TURN, "answer 4 Turn"),
        (words::REFUSE, "answer 4 No"),
    ] {
        for late in [false, true] {
            for way in ["mouse", "key", "reader"] {
                let (mut w, slot) = Window::working();
                // the keyboard stood just before the card
                w.types("a text");
                for line in ASK.lines() {
                    let what = Incoming::Message(decode_from(line.trim()).unwrap());
                    w.on(Event::Incoming { slot, what });
                }
                let role = if name == words::ALLOW_TURN {
                    w.wait(1.0);
                    w.click("button", words::ALLOW_OTHERS);
                    "menuitem"
                } else {
                    "button"
                };
                w.wait(if late { 1.0 } else { 0.2 });
                match way {
                    "mouse" => {
                        let [x, y, wide, h] = w.rt.find_by_role(role, name).unwrap().rect;
                        w.rt.pointer_move(x + wide / 2.0, y + h / 2.0);
                        w.rt.pointer_down(x + wide / 2.0, y + h / 2.0);
                        w.wait(if late { 0.1 } else { 1.0 }); // when it began is what counts
                        w.rt.pointer_up(x + wide / 2.0, y + h / 2.0);
                    }
                    "key" => {
                        w.rt.focus_by_role(role, name);
                        w.key(Key::Enter);
                    }
                    _ => {
                        let click = rune::a11y::Action::Click;
                        let _ = w.rt.accessibility_action_by_role(role, name, click, None);
                    }
                }
                w.frame();
                w.frame();
                let effects = brief(&w.did());
                let wanted: Vec<&str> = if late { vec![wanted] } else { vec![] };
                assert_eq!(effects, wanted, "{name}, {way}, late: {late}");
            }
        }
    }
}

#[test]
fn an_enter_for_the_field_never_answers() {
    let (mut w, slot) = Window::working();
    w.types("a text");
    w.says(slot, ASK);
    w.key(Key::Enter);
    let effects = brief(&w.did());
    assert!(
        effects.iter().all(|effect| effect.starts_with("message")),
        "{effects:?}"
    );
    for _ in 0..3 {
        w.key(Key::Enter);
        w.key(Key::Text(" ".into()));
    }
    assert!(w.did().is_empty(), "the field has the keyboard");
    // a click on the words brings no button near the keyboard
    w.click("text", words::MAY_IT_RUN);
    w.key(Key::Enter);
    w.key(Key::Text(" ".into()));
    assert!(w.did().is_empty());
    // only Tab does
    for _ in 0..40 {
        w.key(Key::Tab);
        if w.focused().contains("once") {
            break;
        }
    }
    w.wait(0.5); // the last Enter was for something else
    w.key(Key::Enter);
    assert_eq!(brief(&w.did()), ["answer 4 Once"]);
}

/// The button that a question leaves behind hands the keyboard to no other question.
#[test]
fn the_next_question_does_not_get_the_keyboard_of_the_last() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    w.rt.focus_by_role("button", words::ALLOW_ONCE);
    w.key(Key::Enter);
    assert_eq!(w.did().len(), 1);
    w.says(slot, r#"{"asked":{"id":4,"allow":"once"}}"#);
    w.says(slot, &ASK.replace("\"id\":4", "\"id\":5"));
    w.key(Key::Enter);
    w.key(Key::Text(" ".into()));
    assert!(!brief(&w.did()).iter().any(|effect| effect.starts_with("answer")));
}

/// Nor does one that went away by itself, with the ring still on it.
#[test]
fn a_question_that_goes_leaves_the_keyboard_to_nobody() {
    for button in [words::ALLOW_ONCE, words::ALLOW_OTHERS, words::REFUSE] {
        let (mut w, slot) = Window::working();
        w.says(slot, ASK);
        w.says(
            slot,
            &ASK.replace("\"id\":4", "\"id\":5").replace("\"id\":1,", "\"id\":2,"),
        );
        assert!(w.says_it(&words::one_of(2)), "one after the other");
        w.rt.focus_by_role("button", button);
        w.frame();
        w.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
        assert!(!w.says_it(&words::one_of(2)) && w.has_button(button));
        // on the card itself no key does anything
        assert!(w.focused().contains("permission-card"), "{button}: {}", w.focused());
        w.key(Key::Enter);
        w.key(Key::Text(" ".into()));
        assert!(w.did().is_empty(), "the other one is not answered");
        // and with the last one, the field is there again
        w.says(slot, r#"{"asked":{"id":5,"allow":"no"}}"#);
        assert!(field_has_keys(&w), "{button}: {}", w.focused());
    }
}

/// A click that came too early must not leave its button ready for the next key.
#[test]
fn an_early_click_leaves_no_button_with_the_keyboard() {
    let (mut w, slot) = Window::working();
    for line in ASK.lines() {
        let what = Incoming::Message(decode_from(line.trim()).unwrap());
        w.on(Event::Incoming { slot, what });
    }
    w.wait(0.2);
    w.click("button", words::ALLOW_ONCE);
    w.wait(1.0);
    w.key(Key::Enter);
    w.key(Key::Text(" ".into()));
    assert!(w.did().is_empty(), "{}", w.focused());
}

#[test]
fn a_question_that_has_moved_takes_no_press_at_once() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    w.wait(1.0);
    // there is less room above the field, so it comes to lie elsewhere
    w.rt.set_viewport((1140.0, 500.0), 2.0);
    w.frame();
    w.frame();
    w.click("button", words::ALLOW_ONCE);
    w.frame();
    assert!(w.did().is_empty());
    w.wait(0.5);
    w.button(words::ALLOW_ONCE);
    assert_eq!(brief(&w.did()), ["answer 4 Once"]);
}

// ---- the menu and the list ----

#[test]
fn the_list_has_the_newest_first() {
    let items = vec![
        item("a1", "Newest", FOLDER, false),
        item("b2", "", FOLDER, false),
        item("c3", "Oldest", FOLDER, false),
    ];
    let mut w = Window::new(WIDE, items);
    let names = |w: &Window| -> Vec<String> {
        let mut rows: Vec<ElementInfo> = w.all().into_iter().filter(|e| e.role == "option").collect();
        rows.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
        rows.into_iter()
            .map(|e| e.accessible_name.or(e.label).unwrap_or_default())
            .collect()
    };
    assert_eq!(names(&w), ["Newest", words::NEW_CHAT, "Oldest"]);
    // one that waja does not know yet stands above them
    w.types("a text");
    w.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    w.settle();
    assert_eq!(names(&w), [words::NEW_CHAT, "Newest", words::NEW_CHAT, "Oldest"]);
    w.press("option", "Oldest");
    assert_eq!(w.chat().id.as_deref(), Some("c3"));
}

#[test]
fn folded_recents_keep_the_busy_indicator_until_the_turn_ends() {
    let (mut w, slot) = Window::working();
    w.rt.click("group-chats");
    w.settle();
    assert!(w.has("progressbar", words::WORKS));
    w.button("แชทล่าสุด");
    w.settle();
    assert!(w.has("progressbar", words::WORKS));
    assert!(!w.has("option", "begin"));
    w.says(slot, DONE);
    w.settle();
    assert!(!w.has("progressbar", words::WORKS));
}

#[test]
fn the_list_says_what_a_chat_does() {
    let mut w = Window::new(WIDE, vec![item("b2", "Two", FOLDER, true)]);
    assert!(w.says_it(words::IN_TERMINAL));
    let slot = w.begin("a1");
    assert!(w.has("progressbar", words::WORKS));
    let needs = |w: &Window| {
        let all = w.all().into_iter();
        all.filter(|e| e.text.as_deref() == Some(words::NEEDS_YOU)).count()
    };
    let before = needs(&w);
    w.says(slot, ASK);
    assert_eq!(needs(&w), before + 1, "in the list");
    assert!(w.says_it(words::WAITS_APPROVAL), "and in the conversation");
    assert!(w.has("button", &words::needs(1)), "the menu has the number");
}

#[test]
fn a_list_that_cannot_be_had_is_told_above_the_old_one() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    let slot = w.begin("b2");
    w.says(slot, DONE);
    let effects = w.did();
    w.answer(call(&effects, "query chats"), Err("no such file"));
    w.settle();
    assert!(w.place("no such file")[1] < w.place("One")[1]);
}

#[test]
fn what_cannot_be_done_yet_has_no_button() {
    let mut w = Window::new(WIDE, vec![]);
    assert!(w.has_button("เอเจนต์"));
    for word in ["เสียง", "ทีม"] {
        assert!(!w.texts().iter().any(|text| text == word), "{word}");
    }
    w.button(words::NEEDS_YOU);
    assert!(w.says_it(words::NOTHING_WAITS));
    w.button(words::SET_UP);
    assert_eq!(w.rt.state.shell.page(), Page::Setup);
    assert!(w.says_it(words::WORK_FOLDER));
    w.button("กลับไปที่แอป");
    assert!(w.rt.find("message").is_some());
    let w = Window::with(WIDE, NO_MODEL, vec![]);
    assert!(w.says_it(words::MODEL_MEANS), "it opens by itself, at what is missing");
}

// ---- what can be done with a chat ----

/// With the pointer, the keyboard and a screen reader.
#[test]
fn the_menu_of_a_chat_is_reached_in_every_way() {
    let open = |w: &Window| w.has("menuitem", words::DELETE);
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user x"]);
    w.button(words::CHAT_MENU);
    assert!(open(&w));
    w.key(Key::Escape);
    w.settle();
    assert!(!open(&w));
    w.told_to_press("button", words::CHAT_MENU);
    assert!(open(&w));
    w.key(Key::Escape);
    w.settle();
    w.rt.focus_by_role("button", words::CHAT_MENU);
    w.key(Key::Enter);
    w.settle();
    assert!(open(&w));
    w.key(Key::Escape);
    w.settle();
    // on its row in the list
    let [x, y, wide, h] = w.rt.find_by_role("option", "One").unwrap().rect;
    w.rt.secondary_down(x + wide / 2.0, y + h / 2.0);
    w.rt.secondary_up(x + wide / 2.0, y + h / 2.0);
    w.settle();
    assert!(open(&w));
    // one that waja does not know has none
    let w = Window::new(WIDE, vec![]);
    assert!(!w.has_button(words::CHAT_MENU));
}

fn choose(w: &mut Window, what: &str) {
    w.button(words::CHAT_MENU);
    w.press("menuitem", what);
}

#[test]
fn a_chat_is_renamed_in_place() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user x"]);
    let title = w.chat().title.clone();
    choose(&mut w, words::RENAME);
    assert!(w.has("textbox", words::NAME));
    assert!(w.focused().contains("name"), "{}", w.focused());
    w.key(Key::Text("Sales".into()));
    w.key(Key::Enter);
    assert_eq!(brief(&w.did()), ["rename a1 Sales"], "the old name was marked");
    w.settle();
    assert!(!w.has("textbox", words::NAME));
    // nothing is named by Escape
    choose(&mut w, words::RENAME);
    w.key(Key::Text("No".into()));
    w.key(Key::Escape);
    w.settle();
    assert!(w.did().is_empty());
    assert!(!w.has("textbox", words::NAME));
    assert!(w.says_it(&title));
    // a name that is refused stays to be corrected
    choose(&mut w, words::RENAME);
    w.key(Key::Text("x".repeat(81)));
    w.key(Key::Enter);
    w.settle();
    assert!(w.says_it(words::TITLE_TOO_LONG));
    assert!(w.has("textbox", words::NAME));
}

#[test]
fn a_chat_is_renamed_in_the_list_too() {
    let mut w = Window::new(
        WIDE,
        vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)],
    );
    w.saved("a1", &["user x"]);
    let [x, y, wide, h] = w.rt.find_by_role("option", "Two").unwrap().rect;
    w.rt.secondary_down(x + wide / 2.0, y + h / 2.0);
    w.rt.secondary_up(x + wide / 2.0, y + h / 2.0);
    w.settle();
    w.press("menuitem", words::RENAME);
    let field = w.rt.find_by_role("textbox", words::NAME).unwrap().rect;
    assert!(
        field[1] >= y && field[1] + field[3] <= y + h,
        "it stands in its row at {y}: {field:?}"
    );
    w.key(Key::Text("Too".into()));
    w.key(Key::Enter);
    assert_eq!(brief(&w.did()), ["rename b2 Too"]);
    assert_eq!(w.chat().id.as_deref(), Some("a1"), "the window shows the same chat");
}

#[test]
fn deleting_asks_first() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user x"]);
    choose(&mut w, words::DELETE);
    assert!(w.did().is_empty());
    assert!(w.says_it(words::DELETE_MEANS), "it cannot be taken back");
    let focused = w.all().into_iter().find(|e| e.focused).and_then(|e| e.accessible_name);
    assert_eq!(focused.as_deref(), Some(words::CANCEL));
    w.key(Key::Enter);
    w.settle();
    assert!(w.did().is_empty(), "Enter does not delete");
    assert!(!w.says_it(words::DELETE_MEANS));
    choose(&mut w, words::DELETE);
    w.key(Key::Escape);
    w.settle();
    assert!(w.did().is_empty());
    choose(&mut w, words::DELETE);
    w.button(words::DELETE);
    assert_eq!(brief(&w.did()), ["delete a1"]);
    assert!(w.says_it(words::IS_DELETED));
    // work that runs is told of
    let (mut w, _) = Window::working();
    choose(&mut w, words::DELETE);
    assert!(w.says_it(words::DELETE_STOPS));
}

/// The second press of a double click must not go through the question.
#[test]
fn the_second_press_of_a_double_click_deletes_nothing() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user x"]);
    w.button(words::CHAT_MENU);
    w.click("menuitem", words::DELETE);
    w.wait(0.1);
    w.click("button", words::DELETE);
    w.settle();
    assert!(w.did().is_empty());
    assert!(w.says_it(words::DELETE_MEANS), "it still asks");
}

/// A question of the window before it does something.
struct AsksFirst {
    /// A window with a chat for it.
    window: fn() -> Window,
    opens: fn(&mut Window),
    /// The button that does it, and the one that does not.
    does_it: &'static str,
    does_not: &'static str,
}

fn dialogs() -> [AsksFirst; 4] {
    fn idle() -> Window {
        let (mut w, slot) = Window::working();
        w.says(slot, &answer("ok"));
        w.says(slot, DONE);
        w
    }
    fn working() -> Window {
        Window::working().0
    }
    fn from_menu(w: &mut Window, what: &str) {
        w.button(words::CHAT_MENU);
        w.click("menuitem", what);
    }
    let to_terminal = |w: &mut Window| from_menu(w, words::TO_TERMINAL);
    [
        AsksFirst {
            window: idle,
            opens: |w| from_menu(w, words::DELETE),
            does_it: words::DELETE,
            does_not: words::CANCEL,
        },
        AsksFirst {
            window: idle,
            opens: to_terminal,
            does_it: words::COPY_COMMAND,
            does_not: words::CANCEL,
        },
        AsksFirst {
            window: working,
            opens: to_terminal,
            does_it: words::STOP_AND_COPY,
            does_not: words::CANCEL,
        },
        AsksFirst {
            window: working,
            opens: |w| {
                w.rt.update(|s, _| s.ask_to_quit(1, false, 0));
                w.frame();
            },
            does_it: words::QUIT_NOW,
            does_not: words::QUIT_NOT,
        },
    ]
}

/// A server that a chat has started runs on behind its answer, and would end without a word.
#[test]
fn what_was_left_running_is_told_before_it_ends() {
    const LEFT: &str = r#"{"step":{"id":7,"state":"running","tool":"terminal","text":"npm start"}}
        {"step":{"id":7,"state":"open","took":5.0,"output":"listening"}}"#;
    let left = |runs: &'static str| {
        let (mut w, slot) = Window::working();
        w.says(slot, LEFT);
        w.says(slot, DONE);
        w.runs.set(runs);
        w.did();
        w
    };
    for (runs, told) in [(SERVER, true), (NOTHING, false)] {
        let mut w = left(runs);
        choose(&mut w, words::DELETE);
        assert!(w.says_it(words::DELETE_MEANS));
        assert_eq!(w.says_it(words::OPEN_STOPS), told, "{runs}");
        w.button(words::CANCEL);
        choose(&mut w, words::TO_TERMINAL);
        assert_eq!(w.says_it(words::OPEN_STOPS), told, "{runs}");
        assert!(!w.says_it(words::TERMINAL_STOPS), "nothing works");
        assert!(w.did().is_empty());
        w.button(if told {
            words::STOP_AND_COPY
        } else {
            words::COPY_COMMAND
        });
        assert_eq!(brief(&w.did()), ["close"], "{runs}");
        let mut w = left(runs);
        w.act(Action::AskQuit);
        let asked = brief(&w.did());
        assert_eq!(asked, [if told { "ask quit 0 and what is open" } else { "close" }]);
    }
    let mut w = left(SERVER);
    w.rt.update(|s, _| s.ask_to_quit(0, true, 0));
    w.settle();
    assert!(w.says_it(words::OPEN_STOPS));
    w.button(words::QUIT_NOW);
    assert_eq!(brief(&w.did()), ["close"]);
    let mut w = left(SERVER);
    w.rt.update(|s, _| s.ask_to_quit(2, true, 0));
    w.settle();
    assert!(w.says_it(&words::at_work(2)) && w.says_it(words::OPEN_STOPS));
}

/// A program that hangs is waited for no longer than a second, and then the dialog is drawn although
/// nobody has touched anything.
#[test]
fn a_program_that_does_not_answer_holds_up_no_question() {
    let (mut w, slot) = Window::working();
    w.says(slot, DONE);
    w.runs.set(""); // it says nothing
    choose(&mut w, words::DELETE);
    assert!(!w.says_it(words::DELETE_MEANS), "it is not known yet what runs there");
    let now = w.now.get();
    let late = w.rt.state.shell.until().expect("somebody waits");
    assert!(late <= now + 1.0);
    w.now.set(late);
    w.rt.update(move |s, _| {
        s.shell.on(Event::Tick, late); // as the desk does, past the window
        assert!(s.catches_up(), "there is something to draw");
        assert!(!s.catches_up());
    });
    w.settle();
    assert!(w.says_it(words::DELETE_MEANS));
}

/// It ends what runs there, so it is pressed on purpose or not at all.
#[test]
fn the_second_press_of_a_double_click_ends_no_program() {
    let (mut w, slot) = Window::working();
    w.says(slot, DONE);
    w.runs.set(SERVER);
    let effects = {
        w.act(Action::SetModel { id: "m2".into() });
        w.did()
    };
    w.answer(call(&effects, "model m2"), Ok("Model changed to m2"));
    w.frame();
    w.click("button", words::RENEW);
    assert!(!brief(&w.did()).contains(&"close".to_string()), "it has only just come");
    w.settle();
    w.button(words::RENEW);
    assert!(brief(&w.did()).contains(&"close".to_string()));
}

/// `waja` does not start: the window says why, and what to do.
#[test]
fn an_app_that_cannot_be_used_says_why() {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, _| s.unfit = Some(Unfit::Files));
    w.settle();
    assert!(w.says_it(words::WAJA_BROKEN) && !w.has_button(words::AGAIN));
    for key in [None, Some(Key::Enter)] {
        w.rt.update(|s, _| s.unfit = Some(Unfit::Start("too many open files".into())));
        w.settle();
        assert!(w.says_it(words::WAJA_DOES_NOT_START) && w.says_it("too many open files"));
        assert!(!w.says_it(words::WAJA_BROKEN), "nothing is wrong with its files");
        w.tried.set(0);
        match key {
            Some(key) => {
                tab_to(&mut w, words::AGAIN);
                w.key(key);
            }
            None => w.button(words::AGAIN),
        }
        w.settle();
        assert_eq!(w.tried.get(), 1);
        assert!(
            w.says_it(words::STARTS) && !w.has_button(words::AGAIN),
            "it is tried now"
        );
    }
}

/// Brings the ring to a button, as somebody does who has no mouse.
fn tab_to(w: &mut Window, name: &str) {
    for _ in 0..8 {
        let focused = w.all().into_iter().find(|e| e.focused && e.role == "button");
        if focused.and_then(|e| e.accessible_name).as_deref() == Some(name) {
            return;
        }
        w.key(Key::Tab);
    }
    panic!("no Tab leads to {name}");
}

fn space() -> Key {
    Key::Text(" ".into())
}

#[test]
fn a_dialog_is_answered_with_the_keyboard() {
    for key in [Key::Enter, space()] {
        for asks in dialogs() {
            let AsksFirst {
                opens,
                does_it,
                does_not,
                ..
            } = asks;
            let mut w = (asks.window)();
            // the button that does nothing has the keyboard first
            opens(&mut w);
            w.settle();
            w.did();
            w.key(key.clone());
            w.settle();
            assert!(w.did().is_empty() && !w.has_button(does_not), "{does_it}: {key:?}");
            opens(&mut w);
            tab_to(&mut w, does_it);
            w.wait(0.5);
            w.did();
            w.key(key.clone());
            let once = brief(&w.did());
            assert!(!once.is_empty(), "{does_it}: {key:?} does it");
            w.settle();
            assert!(!w.has_button(does_it), "{does_it}: it does not ask any more");
            w.did();
            w.key(key.clone());
            assert!(w.did().is_empty(), "{does_it}: {key:?} does it once");
        }
    }
}

/// A key is a press like any other, so what comes right behind it was not meant for the question.
#[test]
fn a_dialog_takes_no_press_right_after_another() {
    let press = |w: &mut Window, key: &Option<Key>, name: &str| match key {
        Some(key) => w.key(key.clone()),
        None => w.click("button", name),
    };
    let ways = [Some(Key::Enter), Some(space()), None];
    for asks in dialogs() {
        let AsksFirst { opens, does_it, .. } = asks;
        let mut refused = 0;
        for first in &ways {
            for then in &ways {
                let mut w = (asks.window)();
                // at some time the first one comes too early, and the second one by itself would not
                for frames in (2..40).step_by(3) {
                    opens(&mut w);
                    tab_to(&mut w, does_it);
                    for _ in 0..frames {
                        w.frame();
                    }
                    w.did();
                    press(&mut w, first, does_it);
                    if w.did().is_empty() {
                        w.wait(0.05);
                        press(&mut w, then, does_it);
                        let did = brief(&w.did());
                        assert!(did.is_empty(), "{does_it}: {first:?}, {then:?} after {frames}: {did:?}");
                        refused += 1;
                        w.key(Key::Escape);
                        w.settle();
                    } else {
                        break; // it was long enough, and later ones are too
                    }
                }
            }
        }
        assert!(refused >= 9, "{does_it}: {refused}");
    }
}

#[test]
fn the_way_to_the_terminal_says_first_that_nothing_is_asked_there() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer("ok"));
    w.says(slot, DONE);
    w.did();
    choose(&mut w, words::TO_TERMINAL);
    assert!(w.says_it(words::TERMINAL_MEANS));
    assert!(!w.says_it(words::TERMINAL_STOPS));
    assert!(w.did().is_empty());
    w.button(words::CANCEL);
    assert!(w.did().is_empty());
    choose(&mut w, words::TO_TERMINAL);
    w.button(words::COPY_COMMAND);
    assert_eq!(brief(&w.did()), ["close"]);
    w.gone(slot, None);
    let effects = brief(&w.did());
    assert!(effects.iter().any(|effect| effect.starts_with("copy ")), "{effects:?}");
    assert!(w.says_it(words::COPIED));
    // a chat that works is asked about
    let (mut w, slot) = Window::working();
    choose(&mut w, words::TO_TERMINAL);
    assert!(w.says_it(words::TERMINAL_STOPS));
    w.button(words::STOP_AND_COPY);
    assert_eq!(brief(&w.did()), ["close"]);
    assert_eq!(w.chat().work, Work::Stopping);
    // also one that began to work while the window asked; the second press of a double click is not for
    // the new question
    w.gone(slot, None);
    w.did();
    choose(&mut w, words::TO_TERMINAL);
    assert!(!w.says_it(words::TERMINAL_STOPS));
    w.rt.update(move |s, _| s.ask_to_terminal(slot));
    w.frame();
    w.frame();
    assert!(w.says_it(words::TERMINAL_STOPS));
    w.click("button", words::STOP_AND_COPY);
    assert!(w.did().is_empty());
    w.wait(0.6);
    w.button(words::STOP_AND_COPY);
    assert!(!w.did().is_empty());
}

// ---- the folder ----

#[test]
fn a_new_chat_chooses_its_folder_until_its_first_message() {
    let mut w = Window::new(WIDE, vec![]);
    let told = |w: &Window| w.chooser().unwrap().description.unwrap();
    assert_eq!(told(&w), "~/Waja");
    w.choose_folder();
    assert!(w.rt.file_dialog().is_some());
    w.rt.resolve_file_dialog(None).unwrap();
    w.settle();
    assert_eq!(told(&w), "~/Waja", "they thought better of it");
    w.choose_folder();
    w.rt.resolve_file_dialog(Some("/home/me/work".into())).unwrap();
    w.settle();
    assert_eq!(w.chat().cwd, "/home/me/work");
    assert_eq!(told(&w), "~/work");
    // and another one
    w.choose_folder();
    w.rt.resolve_file_dialog(Some("/home/me/other".into())).unwrap();
    w.settle();
    assert_eq!(w.chat().cwd, "/home/me/other");
    w.types("go");
    w.key(Key::Enter);
    w.settle();
    assert!(brief(&w.did()).contains(&"open new in /home/me/other".to_string()));
    assert!(w.chooser().is_none());
    assert!(w.texts().iter().any(|text| text == "other"), "it is still shown");
    assert!(w.has("group", "~/other"), "and the whole of it is told");
    // one that `waja` has kept has its folder, also when nothing was said there
    let mut w = Window::new(WIDE, vec![item("a1", "", FOLDER, false)]);
    w.saved("a1", &[]);
    assert!(w.chooser().is_none() && w.has("group", "~/Waja"));
}

#[test]
fn each_folder_is_trusted_by_itself() {
    let (mut w, slot) = Window::working();
    w.says(slot, DONE);
    w.did();
    w.act(Action::Show { slot });
    let effects = w.did();
    let folders = r#"{"folder":[{"path":"/home/me/Waja"},{"path":"/home/me","trust":true},{"path":"/home"}]}"#;
    w.answer(call(&effects, "query folder"), Ok(folders));
    w.settle();
    w.did();
    assert!(w.says_it(words::TRUST_MEANS));
    assert!(w.has_button(&words::trust("~/Waja")) && w.has_button(&words::trust("/home")));
    assert!(!w.has_button(&words::trust("~")), "that one is decided");
    w.button(&words::distrust("/home"));
    assert_eq!(brief(&w.did()), ["trust /home false"]);
    w.button(&words::trust("~/Waja"));
    let effects = w.did();
    assert_eq!(brief(&effects), ["trust /home/me/Waja true"]);
    w.answer(call(&effects, "trust /home/me/Waja true"), Ok(OK));
    let effects = w.did();
    let decided = folders
        .replace("Waja\"}", "Waja\",\"trust\":true}")
        .replace("home\"}", "home\",\"trust\":false}");
    w.answer(call(&effects, "query folder"), Ok(&decided));
    w.settle();
    assert!(!w.says_it(words::TRUST_MEANS));
}

/// What was refused can be tried again: the same buttons, at the same place.
#[test]
fn an_answer_that_did_not_work_can_be_given_again() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    w.button(words::ALLOW_ONCE);
    assert_eq!(brief(&w.did()), ["answer 4 Once"]);
    w.says(slot, r#"{"bad":{"id":4,"text":"No question 4 is open"}}"#);
    w.button(words::REFUSE);
    assert_eq!(brief(&w.did()), ["answer 4 No"]);
    let (mut w, slot) = Window::working();
    w.act(Action::Show { slot });
    let effects = w.did();
    let folders = r#"{"folder":[{"path":"/home/me/Waja"}]}"#;
    w.answer(call(&effects, "query folder"), Ok(folders));
    w.settle();
    for _ in 0..2 {
        w.button(&words::trust("~/Waja"));
        let effects = w.did();
        w.answer(call(&effects, "trust /home/me/Waja true"), Err("no"));
        w.settle();
    }
}

/// The bar comes when `waja` answers, which is when the user may be pressing something else.
#[test]
fn a_folder_is_not_trusted_by_an_early_press() {
    let (mut w, slot) = Window::working();
    w.act(Action::Show { slot });
    let effects = w.did();
    let folders = r#"{"folder":[{"path":"/home/me/Waja"}]}"#;
    w.answer(call(&effects, "query folder"), Ok(folders));
    w.wait(0.2);
    w.click("button", &words::trust("~/Waja"));
    w.frame();
    assert!(w.did().is_empty());
    w.wait(0.5);
    w.button(&words::trust("~/Waja"));
    assert_eq!(w.did().len(), 1);
}

// ---- for everybody ----

#[test]
fn everything_is_reached_with_the_keyboard() {
    reached_with_the_keyboard(false, words::MESSAGE, &[words::SEND, words::MESSAGE]);
    reached_with_the_keyboard(
        true,
        words::ALLOW_ONCE,
        &[words::REFUSE, words::ALLOW_ONCE, words::ALLOW_OTHERS],
    );
}

/// `asks` tells whether a request is open. `last` comes after the menu of the chat.
fn reached_with_the_keyboard(asks: bool, last: &str, more: &[&str]) {
    let items = vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)];
    let mut w = Window::new(WIDE, items);
    let slot = w.begin("c3");
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}
           {"step":{"id":1,"state":"ok","took":1,"output":"a"}}"#,
    );
    w.says(slot, &answer("see [the site](https://example.com)"));
    w.types("a text");
    if asks {
        w.says(slot, ASK);
    }
    w.settle();
    // what can be pressed or typed into, by its name
    let mut wanted = BTreeSet::new();
    for e in w.all() {
        let named = |e: &ElementInfo| e.accessible_name.clone().or(e.label.clone()).unwrap_or_default();
        if ["button", "link", "textbox"].contains(&e.role) && !e.disabled && !named(&e).is_empty() {
            wanted.insert(named(&e));
        }
    }
    for name in [words::CHAT, words::NEW_CHAT, words::CHAT_MENU].iter().chain(more) {
        assert!(wanted.contains(*name), "{name}: {wanted:?}");
    }
    w.rt.update(|_, tx| tx.blur());
    w.frame();
    let mut order = vec![];
    for _ in 0..60 {
        w.key(Key::Tab);
        let all = w.all();
        let Some(e) = all.iter().find(|e| e.focused) else {
            continue;
        };
        let name = e.accessible_name.clone().or(e.label.clone()).unwrap_or_default();
        if order.contains(&name) && order.first() == Some(&name) {
            break;
        }
        assert!(e.focus_visible, "{name} has no ring");
        order.push(name);
    }
    let reached: BTreeSet<String> = order.iter().cloned().collect();
    let missing: Vec<&String> = wanted.difference(&reached).collect();
    assert!(missing.is_empty(), "never reached: {missing:?} of {order:?}");
    let at = |name: &str| order.iter().position(|found| found == name).unwrap();
    assert!(
        at(words::CHAT) < at(words::CHAT_MENU),
        "the menu comes first: {order:?}"
    );
    assert!(at(words::CHAT_MENU) < at(last));
    // in the list the arrows go on
    w.rt.focus_by_role("option", "One");
    w.key(Key::Down);
    w.key(Key::Enter);
    w.settle();
    assert_eq!(w.chat().id.as_deref(), Some("b2"));
}

/// The texts without the marks that keep the letters of both directions apart, and the space around code.
fn bare(w: &Window) -> Vec<String> {
    let marks = ['\u{2066}', '\u{2069}', '\u{202f}'];
    w.texts().iter().map(|text| text.replace(marks, "")).collect()
}

#[test]
fn a_sum_that_the_user_wrote_keeps_its_signs() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved(
        "a1",
        &[
            "user **ด่วน** 12*7, 45+88, 19*21 และ a*b, (c)*(d) ใน `x*y` *จริง*",
            "said y",
        ],
    );
    let texts = bare(&w);
    let shown = "ด่วน 12*7, 45+88, 19*21 และ a*b, (c)*(d) ใน x*y จริง";
    assert!(texts.iter().any(|text| text == shown), "{texts:?}");
}

#[test]
fn what_is_new_is_told_once_and_whole() {
    let (mut w, slot) = Window::working();
    w.announced();
    for piece in ["one ", "two ", "three"] {
        w.says(slot, &format!(r#"{{"delta":{{"text":"{piece}"}}}}"#));
    }
    assert!(w.announced().is_empty(), "not piece by piece");
    w.says(slot, &answer("one **two** three"));
    assert_eq!(w.announced(), ["one two three"]);
    w.says(slot, ASK);
    let told = w.announced();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains(words::NEEDS_YOU) && told[0].contains(words::WHY_CHANGE));
    w.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    w.says(slot, r#"{"error":{"text":"The provider said 500"}}"#);
    assert_eq!(w.announced(), [format!("{} The provider said 500", words::FAILED)]);
    // what was said long ago is not news
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user x", "said y"]);
    assert!(w.announced().is_empty());
}

/// The island tells what belongs to it.
#[test]
fn what_the_island_tells_is_not_told_twice() {
    let mut w = Window::new(WIDE, vec![]);
    let text = "go".to_string();
    w.act(Action::TypeIsland { text });
    w.act(Action::Send { from: From::Island });
    let slot = opened(&w.did());
    w.says(slot, &session("a1"));
    w.says(slot, TURN);
    w.act(Action::Show { slot });
    w.says(slot, &answer("done"));
    w.says(slot, ASK);
    assert!(w.announced().is_empty());
}

#[test]
fn nothing_is_cut_at_360_points() {
    let scenes = SCENES.iter().filter(|(name, _)| name.starts_with("window"));
    let all: Vec<_> = scenes
        .flat_map(|scene| [360.0, 500.0, 819.0, 821.0].map(|width| (scene, width)))
        .collect();
    side_by_side(&all, |&((name, scene), width)| {
        let mut screen = Screen::default();
        scene(&mut screen);
        let mut rt = window::spec()
            .with_state(screen)
            .headless_runtime((width, 700.0), Env::new(false, 2.0));
        for _ in 0..90 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            rt.overflow_warnings().is_empty(),
            "{name}: {:?}",
            rt.overflow_warnings()
        );
        let all = rt.elements();
        for e in &all {
            let [x, _, w, _] = e.rect;
            // what scrolls sideways by itself can be reached
            let scrolls = all
                .iter()
                .any(|o| o.scroll_axes[0] && e.path.starts_with(&format!("{}/", o.path)));
            // the light comes from beside its words, and is cut to them
            let scrolls = scrolls || e.path.contains("/light/");
            assert!(
                x >= -0.5 && x + w <= width + 0.5 || scrolls || w == 0.0,
                "{name} at {width}: {} {:?} {:?}",
                e.path,
                e.text,
                e.rect
            );
            // a text that does not break its lines runs out of its box
            let wide = e.text_size.map_or(0.0, |size| size[0]);
            assert!(
                wide <= w + 0.5 || e.truncate || scrolls || e.role == "textbox",
                "{name} at {width}: {:?} is {wide} wide in {w}",
                e.text
            );
        }
    });
}

#[test]
fn a_narrow_window_has_its_menu_at_the_top() {
    let items = vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)];
    let mut w = Window::new((819.0, 700.0), items.clone());
    let menu = w.rt.find_by_role("button", words::SET_UP).unwrap().rect;
    assert!(menu[1] < 60.0, "{menu:?}");
    assert!(!w.has("option", "One"), "the list has a place of its own");
    w.button(words::ALL_CHATS);
    assert!(w.has("option", "One"));
    w.press("option", "Two");
    assert!(!w.has("option", "One"), "the chat is shown");
    assert_eq!(w.chat().id.as_deref(), Some("b2"));
    let w = Window::new((821.0, 700.0), items);
    assert!(w.has("option", "One"), "beside the chat");
}

#[test]
fn a_long_folder_keeps_its_end() {
    let folder = "/home/me/Projects/shop/packages/reports/2026/december/branches/north/sales/by-month/ลาดพร้าว";
    let mut w = Window::new((400.0, 700.0), vec![item("a1", "One", folder, false)]);
    w.act(Action::Pick { chat: "a1".into() });
    let line = w
        .all()
        .into_iter()
        .find(|e| e.text.as_deref().is_some_and(|text| text.ends_with("ลาดพร้าว")));
    let line = line.unwrap_or_else(|| panic!("{:?}", w.texts()));
    assert!(line.text_cut, "there is no room for all of it");
    assert!(line.help.is_none(), "the full folder path stays out of hover popups");
}

#[test]
fn rune_menus_default_to_english_and_have_thai_translations() {
    let _ = window::spec();
    for label in [
        rune::Label::Cut,
        rune::Label::Copy,
        rune::Label::Paste,
        rune::Label::SelectAll,
    ] {
        assert!(rune::labels::label(label).is_ascii());
        let thai = words::of_rune(label).expect("Thai menu label");
        assert!(!thai.is_ascii(), "{thai}");
    }
}

#[test]
fn a_new_chat_has_no_button_for_a_new_chat() {
    let mut w = Window::new(WIDE, vec![]);
    assert!(!w.has_button(words::NEW_CHAT), "it would do nothing");
    let slot = w.begin("a1");
    w.button(words::NEW_CHAT);
    assert_ne!(w.shown(), slot);
    assert!(
        w.focused().contains("message"),
        "they can type at once: {}",
        w.focused()
    );
    assert!(!w.has_button(words::NEW_CHAT));
}

/// A view keeps no state of a chat: what the shell says is what is shown.
#[test]
fn a_chat_that_goes_takes_what_was_open_for_it() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user x"]);
    choose(&mut w, words::DELETE);
    w.act(Action::Delete { chat: "a1".into() });
    let effects = w.did();
    w.answer(call(&effects, "delete a1"), Ok(OK));
    w.settle();
    assert!(!w.says_it(words::DELETE_MEANS), "there is nothing left to ask about");
    assert_eq!(w.rt.state.shell.shown(), None);
    assert!(w.rt.find("message").is_some());
}

#[test]
fn a_chat_that_failed_to_begin_is_there_with_its_message() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("go");
    w.key(Key::Enter);
    let slot = opened(&w.did());
    w.gone(slot, Some("cannot open the folder"));
    assert_eq!(w.chat().trouble, Some(Trouble::Said("cannot open the folder".into())));
    assert!(matches!(
        &w.chat().items[0],
        waja_app::chat::Item::User { state: Sent::Lost, .. }
    ));
    assert!(w.says_it("cannot open the folder") && w.says_it(words::LOST));
    w.button(words::AGAIN);
    assert!(brief(&w.did()).contains(&"message go".to_string()));
}

// ---- what stays where it is ----

/// So many chats that the list has more than can be seen, the first one the newest.
fn many(first: &[&str]) -> Vec<ChatItem> {
    let all = (0..60).map(|n| format!("c{n}"));
    let rest = all.filter(|id| !first.contains(&id.as_str()));
    let first = first.iter().map(|id| id.to_string());
    first
        .chain(rest)
        .map(|id| item(&id, &format!("Chat {id}"), FOLDER, false))
        .collect()
}

/// Whether the row of this chat can be seen whole.
fn in_sight(w: &Window, id: &str) -> bool {
    let key = format!("chat-{id}");
    let row = w.all().into_iter().find(|e| e.key.as_deref() == Some(key.as_str()));
    row.is_some_and(|e| e.visible[3] >= e.rect[3] - 1.)
}

/// A chat that has done a turn is the first one again. The list is told anew after each.
#[test]
fn the_chat_in_use_stays_in_the_list() {
    for size in [WIDE, (900.0, 480.0)] {
        for at in ["c3", "c40"] {
            let mut w = Window::new(size, many(&[]));
            let slot = w.saved(at, &["user x"]);
            assert!(in_sight(&w, at), "{at}");
            for turn in 0..3 {
                w.act(Action::Type {
                    slot: Some(slot),
                    text: "go".into(),
                });
                w.act(Action::Send { from: From::Window });
                if turn == 0 {
                    w.says(slot, &session(at));
                }
                w.says(slot, TURN);
                w.did();
                w.says(slot, DONE);
                let effects = w.did();
                w.answer(call(&effects, "query chats"), Ok(&chats(many(&[at]))));
                w.settle();
                assert!(in_sight(&w, at), "{size:?}, {at}, turn {turn}");
            }
        }
    }
}

/// At its top the list shows what is new, and further down what the user looks at stays.
#[test]
fn a_list_that_is_told_anew_stays_where_it_was() {
    let mut w = Window::new(WIDE, many(&[]));
    let slot = w.begin("other");
    let tells = |w: &mut Window, first: &[&str]| {
        w.says(slot, TURN);
        w.did();
        w.says(slot, DONE);
        let effects = w.did();
        w.answer(call(&effects, "query chats"), Ok(&chats(many(first))));
        w.settle();
    };
    tells(&mut w, &["c20"]);
    assert!(in_sight(&w, "c20"), "the newest is seen");
    // the user looks further down
    let [x, y, wide, h] = w.rt.presented("chats-view").unwrap().0;
    w.rt.pointer_move(x + wide / 2.0, y + h / 2.0);
    w.rt.wheel(x + wide / 2.0, y + h / 2.0, -600.0);
    w.settle();
    let offset = |w: &Window| w.rt.scroll_offset_f64("chats-view").unwrap().1;
    assert!(offset(&w) > 300.0);
    let seen = |w: &Window| -> Vec<(String, f32)> {
        let rows = w
            .all()
            .into_iter()
            .filter(|e| e.role == "option" && e.visible[3] >= e.rect[3] - 1.);
        rows.map(|e| (e.accessible_name.unwrap_or_default(), e.rect[1]))
            .collect()
    };
    let before = seen(&w);
    tells(&mut w, &["c50", "c20"]);
    let after = seen(&w);
    let stays = before.iter().filter(|row| after.contains(row)).count();
    assert!(stays + 2 >= before.len(), "{before:?}\n{after:?}");
}

// ---- a small window ----

const TWO: &str = r#"{"folder":[{"path":"/home/me/Waja"},{"path":"/home/me/work/a-project"}]}"#;

/// A chat with everything that takes room from the conversation.
fn crowded(size: (f32, f32), asks: bool) -> (Window, Slot) {
    let (mut w, slot) = Window::working();
    w.rt.set_viewport(size, 2.0);
    w.act(Action::Show { slot });
    let effects = w.did();
    w.answer(call(&effects, "query folder"), Ok(TWO));
    w.says(
        slot,
        &format!(r#"{{"bad":{{"text":"{}"}}}}"#, "Unknown command and more ".repeat(30)),
    );
    for _ in 0..12 {
        w.types("a line");
        w.key_with(Key::Enter, shift());
    }
    if asks {
        w.says(slot, ASK);
    }
    w.settle();
    (w, slot)
}

/// Whatever else there is to be told, a question can be read and answered, and a message sent.
#[test]
fn a_question_is_in_reach_in_the_smallest_window() {
    for size in [(360.0, 480.0), (720.0, 480.0), (900.0, 480.0), (900.0, 700.0)] {
        let inside = |[x, y, wide, h]: [f32; 4]| x >= 0.0 && y >= 0.0 && x + wide <= size.0 && y + h <= size.1;
        let in_reach = |w: &Window, name: &str| {
            let button = w.rt.find_by_role("button", name).unwrap();
            assert_eq!(button.visible, button.rect, "{size:?}: {name}");
            assert!(inside(button.rect), "{size:?}: {name} at {:?}", button.rect);
        };
        let left = |w: &Window, slot| {
            let [_, _, _, high] = w.rt.presented(&chat::log(slot)).unwrap().0;
            assert!(high >= 120.0, "{size:?}: {high} points are left for the conversation");
        };
        let (w, slot) = crowded(size, false);
        in_reach(&w, words::SEND);
        left(&w, slot);
        let (mut w, slot) = crowded(size, true);
        left(&w, slot);
        for name in [words::ALLOW_ONCE, words::ALLOW_OTHERS, words::REFUSE] {
            in_reach(&w, name);
        }
        w.click("button", words::REFUSE);
        w.frame();
        let effects = brief(&w.did());
        assert!(effects.contains(&"answer 4 No".to_string()), "{size:?}: {effects:?}");
    }
}

/// The question about the files of a project comes when `waja` knows them, which may be when somebody
/// reads.
#[test]
fn the_question_for_trust_moves_nothing_that_is_read() {
    let (mut w, slot) = Window::working();
    w.says(slot, &answer(&long_answer()));
    w.act(Action::Show { slot });
    let effects = w.did();
    w.wheel(1200.0);
    let seen = |w: &Window| -> Vec<(Option<String>, [f32; 4])> {
        let lines = w
            .all()
            .into_iter()
            .filter(|e| e.text.as_ref().is_some_and(|text| text.starts_with("line")));
        lines.filter(|e| e.visible[3] > 0.0).map(|e| (e.text, e.rect)).collect()
    };
    let reads = seen(&w);
    assert!(reads.len() > 5);
    w.answer(call(&effects, "query folder"), Ok(TWO));
    w.frame();
    stays(&seen(&w), &reads);
    w.settle();
    stays(&seen(&w), &reads);
    w.button(words::TO_END);
    assert!(w.says_it(words::TRUST_ASKS));
}

/// Before the first message too, where there is no conversation yet.
#[test]
fn a_folder_is_trusted_before_the_first_message() {
    for size in [WIDE, (360.0, 480.0)] {
        let mut w = Window::new(size, vec![]);
        w.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        let effects = w.did();
        w.answer(call(&effects, "query folder"), Ok(TWO));
        w.settle();
        assert!(w.says_it(words::EMPTY_ASKS) && w.says_it(words::TRUST_ASKS));
        w.button(&words::distrust("~/Waja"));
        assert_eq!(brief(&w.did()), ["trust /home/me/Waja false"], "{size:?}");
    }
}

/// Neither answer is the one that the window would give.
#[test]
fn the_two_answers_for_trust_look_alike() {
    let (mut w, slot) = Window::working();
    w.act(Action::Show { slot });
    let effects = w.did();
    w.answer(call(&effects, "query folder"), Ok(TWO));
    w.settle();
    let looks = |name: &str| {
        let button = w.rt.find_by_role("button", name).unwrap();
        let word = w
            .all()
            .into_iter()
            .find(|e| e.path.starts_with(&format!("{}/", button.path)) && e.text.is_some());
        let word = word.expect("a word stands on it");
        (
            button.fill.hex(),
            button.border_color.map(|c| c.hex()),
            word.text_color.map(|c| c.hex()),
            button.rect[3],
        )
    };
    assert_eq!(looks(&words::trust("~/Waja")), looks(&words::distrust("~/Waja")));
}

// ---- the small things ----

/// Where the next key goes.
fn field_has_keys(w: &Window) -> bool {
    w.focused().contains("message")
}

#[test]
fn the_keyboard_goes_back_to_the_field() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    let slot = w.saved("a1", &["user x"]);
    let begins = |w: &mut Window| {
        w.rt.update(|_, tx| tx.blur());
        choose(w, words::RENAME);
        assert!(w.focused().contains("name"), "{}", w.focused());
    };
    begins(&mut w);
    w.key(Key::Escape);
    w.settle();
    assert!(field_has_keys(&w), "left with a key: {}", w.focused());
    begins(&mut w);
    w.button(words::CANCEL);
    assert!(field_has_keys(&w), "left with the mouse: {}", w.focused());
    begins(&mut w);
    w.types_anywhere("!");
    w.key(Key::Enter);
    w.settle();
    assert!(field_has_keys(&w), "saved with a key: {}", w.focused());
    begins(&mut w);
    w.types_anywhere("?");
    w.button(words::SAVE);
    assert!(field_has_keys(&w), "saved with the mouse: {}", w.focused());
    // a name that is refused is still to be written
    begins(&mut w);
    w.key(Key::Backspace);
    w.key(Key::Enter);
    w.settle();
    assert!(w.focused().contains("name"), "{}", w.focused());
    w.key(Key::Escape);
    w.settle();

    w.types("a message");
    w.button(words::SEND);
    assert!(field_has_keys(&w), "sent with the mouse: {}", w.focused());

    w.act(Action::Show { slot });
    let effects = w.did();
    w.answer(call(&effects, "query folder"), Ok(TWO));
    w.settle();
    w.rt.focus_by_role("button", &words::trust("~/Waja"));
    w.key(Key::Enter);
    assert!(brief(&w.did()).contains(&"trust /home/me/Waja true".to_string()));
    w.settle();
    assert!(field_has_keys(&w), "after a decision: {}", w.focused());
}

#[test]
fn a_step_that_waits_for_permission_does_not_run() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    let head = |w: &Window| w.activity_button("tools-");
    assert_eq!(head(&w), words::UPDATES, "nothing has run");
    w.unfold(1);
    // only the last line of the conversation says it, and the step to whoever cannot see that
    let says = |w: &Window, word: &str| w.texts().iter().any(|text| text == word);
    assert!(says(&w, words::WAITS_APPROVAL), "{:?}", w.texts());
    assert!(!says(&w, words::STEP_WAITS) && !says(&w, words::STEP_RUNS));
    let told = |w: &Window, word: &str| w.rt.find_by_role("button", &format!("เชลล์ rm a {word}")).is_ok();
    assert!(told(&w, words::STEP_WAITS));
    w.button(words::ALLOW_ONCE);
    assert!(told(&w, words::STEP_RUNS), "now it does: {:?}", w.texts());
    assert_eq!(head(&w), "เรียกใช้ 1 คำสั่ง");
}

#[test]
fn a_card_says_which_answer_was_given() {
    for (name, wire) in [
        (words::ALLOW_ONCE, "Once"),
        (words::ALLOW_TURN, "Turn"),
        (words::REFUSE, "No"),
    ] {
        let (mut w, slot) = Window::working();
        w.says(slot, ASK);
        if name == words::ALLOW_TURN {
            w.allows_all();
        } else {
            w.button(name);
        }
        assert_eq!(brief(&w.did()), [format!("answer 4 {wire}")]);
        let card = |w: &Window| {
            let mut all = w.all().into_iter();
            let card = all.find(|e| e.key.as_deref() == Some("permission-card"));
            card.and_then(|e| e.description).expect("it is there")
        };
        assert_eq!(card(&w), words::answered(name));
        let button = w.rt.find_by_role("button", words::REFUSE).unwrap();
        assert!(button.disabled, "it takes no second answer");
        // it did not arrive, so it is asked again
        w.says(slot, r#"{"bad":{"id":4,"text":"No question 4 is open"}}"#);
        assert_eq!(card(&w), words::WHY_CHANGE);
    }
}

/// From the list, a chat is only shown once the user has said yes.
#[test]
fn the_question_for_the_terminal_leaves_the_shown_chat() {
    let items = vec![item("a1", "One", FOLDER, false), item("b2", "Two", FOLDER, false)];
    let mut w = Window::new(WIDE, items);
    let slot = w.saved("a1", &["user x"]);
    let asks = |w: &mut Window| {
        let [x, y, wide, h] = w.rt.find_by_role("option", "Two").unwrap().rect;
        w.rt.secondary_down(x + wide / 2.0, y + h / 2.0);
        w.rt.secondary_up(x + wide / 2.0, y + h / 2.0);
        w.settle();
        w.press("menuitem", words::TO_TERMINAL);
        assert!(w.says_it(words::TERMINAL_MEANS));
    };
    w.did();
    asks(&mut w);
    assert_eq!(w.shown(), slot);
    w.button(words::CANCEL);
    assert_eq!(w.shown(), slot);
    assert!(w.did().is_empty());
    asks(&mut w);
    w.button(words::COPY_COMMAND);
    let effects = brief(&w.did());
    assert!(
        effects
            .iter()
            .any(|effect| effect.starts_with("copy ") && effect.ends_with("resume b2")),
        "{effects:?}"
    );
    assert_eq!(w.chat().id.as_deref(), Some("b2"));
}

/// What is kept for a chat goes with it.
#[test]
fn nothing_is_kept_of_what_is_gone() {
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    w.unfold(1);
    assert_eq!(
        w.rt.state.remembers(),
        (1, 2),
        "the unfolded steps, and the buttons of the question"
    );
    w.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    assert_eq!(w.rt.state.remembers().1, 0);
    w.act(Action::Delete { chat: "a1".into() });
    w.gone(slot, None);
    let effects = w.did();
    w.answer(call(&effects, "delete a1"), Ok(OK));
    w.settle();
    assert!(w.rt.state.shell.chat(slot).is_none());
    assert_eq!(w.rt.state.remembers(), (0, 0));
}

/// The dialog of the system can stay open while the first message goes out.
#[test]
fn a_folder_that_is_chosen_too_late_changes_nothing() {
    // a chat that is there, and one that comes with its message
    for there in [true, false] {
        let mut w = Window::new(WIDE, vec![]);
        if there {
            w.act(Action::NewChat {
                from: From::Window,
                cwd: None,
            });
            w.settle();
        }
        w.choose_folder();
        w.types("go");
        w.key(Key::Enter);
        w.settle();
        let slot = w.shown();
        w.did();
        w.rt.resolve_file_dialog(Some("/home/me/other".into())).unwrap();
        w.settle();
        assert_eq!(w.shown(), slot);
        assert_eq!(w.chat().cwd, FOLDER);
        assert!(w.did().is_empty());
        assert!(w.says_it(words::FOLDER_TOO_LATE), "{there}: {:?}", w.texts());
    }
}

const THOUGHT: &str = r#"{"thinking":{"text":"**Look at the files**\n\nThere may be *two*."}}"#;

#[test]
fn a_thought_has_a_line_that_opens_it() {
    let (mut w, slot) = Window::working();
    w.says(slot, THOUGHT);
    assert!(w.has_button("กำลังคิด Look at the files"), "{:?}", w.texts());
    assert!(!w.says_it("There may be"), "it is folded");
    assert!(!w.says_it(words::THINKS), "one line says that it thinks");
    w.button("กำลังคิด Look at the files");
    w.settle();
    assert!(w.says_it("There may be"), "it can be read while it comes");
    w.button("กำลังคิด");
    w.settle();
    w.says(slot, &answer("Two files."));
    assert!(w.has_button("ความคิด Look at the files"), "{:?}", w.texts());
    assert!(!w.says_it("กำลังคิด"));
    w.says(slot, DONE);
    w.button("ความคิด Look at the files");
    w.settle();
    assert!(w.says_it("There may be") && w.says_it("Two files."));
}

/// Not of a short one, as that says nothing. Once it is open there is room for that too.
#[test]
fn a_thought_tells_how_long_it_took() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    let thought = |text: &str, took| protocol::Item::Thought {
        text: text.into(),
        took,
    };
    let said = |text: &str| protocol::Item::Assistant {
        text: text.into(),
        samples: vec![],
        worked_ms: None,
    };
    let chat = encode_query(&Query::Chat(Transcript {
        limit: None,
        id: "a1".into(),
        title: "One".into(),
        cwd: FOLDER.into(),
        items: vec![
            thought("no heading", Some(12.4)),
            said("first"),
            thought("**Look at it**\n\nclosely", Some(61.0)),
            said("second"),
            thought("**A short one**\n\nwords", Some(3.2)),
            said("third"),
            thought("nobody knows", None),
            said("fourth"),
        ],
        undone: Default::default(),
        context: vec![],
    }));
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    w.answer(call(&effects, "query chat a1"), Ok(&chat));
    w.settle();
    let times = |w: &Window| -> Vec<String> {
        let texts = w.texts().into_iter();
        texts.filter(|text| text.ends_with("วินาที")).collect()
    };
    assert_eq!(times(&w), ["12 วินาที", "· 1 นาที 1 วินาที"]);
    assert!(w.has_button("ความคิด Look at it 1 นาที 1 วินาที"), "{:?}", w.texts());
    w.button("ความคิด 12 วินาที");
    w.button("ความคิด Look at it 1 นาที 1 วินาที");
    w.button("ความคิด A short one");
    w.settle();
    assert_eq!(times(&w), ["12 วินาที", "1 นาที 1 วินาที", "3 วินาที"]);
}

/// A thought between two steps is part of what was done, and never of what the group says of itself.
#[test]
fn a_thought_between_steps_goes_into_their_group() {
    let (mut w, slot) = Window::working();
    let step = |id: u64| {
        format!(
            "{{\"step\":{{\"id\":{id},\"state\":\"running\",\"tool\":\"terminal\",\"text\":\"./go {id}\"}}}}\n\
             {{\"step\":{{\"id\":{id},\"state\":\"ok\",\"output\":\"\"}}}}"
        )
    };
    w.says(slot, &step(1));
    w.says(slot, THOUGHT);
    assert!(w.has_button("กำลังคิด Look at the files"), "the latest one stands alone");
    w.says(slot, &step(2));
    assert!(!w.has_button("ความคิด Look at the files"), "{:?}", w.texts());
    w.unfold(2);
    w.settle();
    assert!(w.has_button("ความคิด Look at the files"), "{:?}", w.texts());
    w.button("ความคิด Look at the files");
    w.settle();
    assert!(w.says_it("There may be"));
}

/// The light goes over the words only while something is done, and never where less motion is wanted.
#[test]
fn words_are_in_the_light_while_it_works() {
    let lights = |w: &Window| w.all().iter().filter(|e| e.key.as_deref() == Some("light")).count();
    let (mut w, slot) = Window::working();
    w.settle();
    assert_eq!(lights(&w), 1, "the line at the end");
    w.says(slot, THOUGHT);
    assert_eq!(lights(&w), 1, "the thought in its place");
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"./go"}}"#,
    );
    assert_eq!(lights(&w), 1, "the line at the end");
    w.unfold(1);
    assert_eq!(lights(&w), 2, "and the step");
    w.rt.set_system_reduced_motion(true);
    w.settle();
    assert_eq!(lights(&w), 0);
    w.rt.set_system_reduced_motion(false);
    w.settle();
    assert_eq!(lights(&w), 2);
    w.says(slot, r#"{"step":{"id":1,"state":"ok","output":""}}"#);
    w.says(slot, &answer("Done."));
    w.says(slot, DONE);
    assert_eq!(lights(&w), 0);
    assert!(w.rt.rests(), "nothing moves once it is done");
}

/// Whatever is shown: when nobody does anything the window asks for no frame and no wake, so it costs
/// nothing. The caret blinks by itself.
#[test]
fn nothing_is_drawn_while_nothing_happens() {
    let rests = |w: &mut Window, what: &str| {
        w.settle();
        assert!(w.rt.rests() && w.rt.wake_deadline().is_none(), "{what}");
    };
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    rests(&mut w, "a new chat");
    w.rt.click("message");
    rests(&mut w, "the keyboard in the field");
    let (mut w, slot) = Window::working();
    w.settle();
    assert!(w.rt.wake_deadline().is_some(), "the busy indicator needs frames");
    w.rt.set_system_reduced_motion(true);
    w.settle();
    let next = w.rt.wake_deadline().expect("the time of the turn goes on");
    assert!(
        w.rt.rests() && next > w.rt.clock() && next <= w.rt.clock() + 1.0,
        "once a second"
    );
    w.says(slot, ASK);
    rests(&mut w, "a question with reduced motion");
    let (mut w, slot) = Window::working();
    w.says(slot, &answer(&long_answer()));
    w.says(slot, DONE);
    w.wheel(400.0);
    rests(&mut w, "a long conversation");
    for page in [Page::Setup, Page::Needs, Page::Chat] {
        w.act(Action::Page(page));
        rests(&mut w, &format!("{page:?}"));
    }
    choose(&mut w, words::DELETE);
    rests(&mut w, "a dialog");
}

#[test]
fn voice_sends_once_on_final_transcript_and_preserves_the_composer() {
    for size in [WIDE, (720.0, 480.0)] {
        let mut w = Window::new(size, vec![]);
        w.types("พิมพ์ค้าง");
        w.rt.update(|s, _| {
            s.voice.available = true;
            s.voice.ready = true;
            s.voice.settings.words = "ชีต = Google Sheets\nอื่น = Other".into();
        });
        w.settle();
        let [x, y, width, height] = w.rt.find_by_role("textbox", words::MESSAGE).unwrap().rect;
        w.rt.drop_files(vec!["/tmp/draft.txt".into()], Some((x + width / 2., y + height / 2.)));
        w.settle();
        assert!(!w.says_it("เสียงพูด"));
        assert!(!w.texts().iter().any(|line| line == "พูด"));
        w.button("พูด");
        assert!(!w.rt.state.voice.open);
        w.rt.update(|s, _| {
            let meter = s.voice.meter.as_mut().unwrap();
            meter.live = true;
            meter.push(0.6, 0.);
            meter.partial = "เปิด Sheet".into();
        });
        w.settle();
        assert!(w.says_it("เปิด Sheet"));
        assert!(w.did().is_empty());
        w.rt.update(|s, _| s.voice.meter.as_mut().unwrap().partial = "เปิด Google Sheets".into());
        w.settle();
        assert!(w.says_it("เปิด Google Sheets") && !w.says_it("เปิด Sheet"));
        w.button("ยกเลิก");
        assert!(!w.says_it("เปิด Google Sheets"));
        assert!(w.rt.find_by_role("textbox", words::MESSAGE).is_ok());
        assert!(!w.rt.state.voice.active());
        w.button("พูด");
        assert!(w.rt.state.voice.active());
        assert!(w.did().is_empty());
        w.rt.update(|s, tx| {
            let generation = s.voice.generation;
            assert!(s.voice.receive(generation, "เปิดชีต".into()));
            s.finish_voice(tx);
            assert!(!s.voice.receive(generation, "ซ้ำ".into()));
        });
        w.settle();
        let effects = w.did();
        let messages: Vec<_> = effects
            .iter()
            .filter_map(|e| match e {
                Effect::Send {
                    message: ToWaja::Message { text, hints, .. },
                    ..
                } => Some((text, hints)),
                _ => None,
            })
            .collect();
        assert_eq!(messages.len(), 1);
        let (text, hints) = messages[0];
        assert_eq!(text, "เปิดชีต");
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].means, "Google Sheets");
        assert_eq!(w.rt.state.shell.draft(Some(w.shown())), "พิมพ์ค้าง");
        assert_eq!(w.rt.state.shell.composer().files, ["/tmp/draft.txt"]);
        assert_eq!(w.rt.state.voice.settings.trials, 1);
        assert_eq!(w.rt.state.voice.settings.corrected, 0);
        assert!(!w.rt.state.voice.review() && !w.rt.state.voice.open);
    }
}

#[test]
fn while_macos_asks_for_the_microphone_the_user_is_told_to_speak_afterwards() {
    use waja_app::language::Language;
    use waja_app::views::voice::Control;
    for (language, asks, listens) in [
        (
            Language::English,
            "If macOS asks, allow the microphone. Speak after that",
            "Listening",
        ),
        (Language::Thai, "ถ้า macOS ถาม ให้กดอนุญาตไมค์ก่อน แล้วค่อยพูด", "กำลังฟัง"),
    ] {
        let mut w = Window::new(WIDE, vec![]);
        w.act(Action::SetLanguage(language));
        w.rt.update(|s, _| {
            s.voice.available = true;
            s.voice.ready = true;
            s.control(Control::Listen);
            s.voice.meter.as_mut().unwrap().asking = true;
        });
        w.settle();
        assert!(w.says_it(asks), "{language:?}: {:?}", w.texts());
        w.rt.update(|s, _| s.voice.meter.as_mut().unwrap().live = true);
        w.settle();
        assert!(w.says_it(listens) && !w.says_it(asks), "{language:?}: {:?}", w.texts());
    }
}

#[test]
fn a_silent_microphone_is_named_and_the_settings_of_the_input_are_offered() {
    use waja_app::language::Language;
    use waja_app::views::voice::Control;
    for (language, page, name, other) in [
        (
            Language::English,
            "Choose microphone",
            "Microphone: ST9",
            "No sound from ST9. Listening with MacBook Microphone",
        ),
        (
            Language::Thai,
            "เลือกไมโครโฟน",
            "ไมค์ที่ใช้: ST9",
            "ST9 ไม่มีเสียงเข้า กำลังฟังจาก MacBook Microphone",
        ),
    ] {
        let mut w = Window::new(WIDE, vec![]);
        w.act(Action::SetLanguage(language));
        w.rt.update(|s, _| {
            s.voice.available = true;
            s.voice.ready = true;
            s.control(Control::Listen);
            let meter = s.voice.meter.as_mut().unwrap();
            meter.live = true;
            meter.silent = "ST9".into();
            meter.instead = "MacBook Microphone".into();
        });
        w.settle();
        assert!(w.says_it(other), "{language:?}: {:?}", w.texts());
        w.rt.update(|s, _| {
            s.voice.meter = None;
            s.voice.microphone = "ST9".into();
            s.voice.error = Some("ไม่ได้ยินเสียงพูด ลองพูดใกล้ไมค์ขึ้นหรือเลือกไมค์ตัวอื่น".into());
            s.voice.input_error = true;
        });
        w.settle();
        assert!(w.says_it(name) && w.says_it(page), "{language:?}: {:?}", w.texts());
        w.rt.update(|s, _| s.control(Control::Listen));
        assert!(!w.rt.state.voice.input_error, "a new try starts clean");
    }
}

#[test]
fn a_cancelled_or_late_voice_result_cannot_send_or_answer_a_permission_request() {
    use waja_app::views::voice::Control;
    let (mut w, slot) = Window::working();
    w.says(slot, ASK);
    w.did();
    w.rt.update(|s, tx| {
        s.voice.available = true;
        s.voice.ready = true;
        s.control(Control::Listen);
        let old = s.voice.generation;
        s.control(Control::Cancel);
        s.control(Control::Listen);
        assert!(!s.voice.receive(old, "ส่งเลย".into()));
        assert!(s.voice.receive(s.voice.generation, "อนุญาต".into()));
        s.finish_voice(tx);
        assert!(!s.shell.can_send_voice(Some(slot)));
    });
    w.settle();
    w.button("ส่ง");
    assert!(w.rt.state.voice.review());
    w.button("ทิ้งข้อความ");
    assert!(!w.rt.state.voice.review());
    assert!(w.chat().asks[0].answered.is_none());
    assert!(w.did().is_empty());
}

#[test]
fn voice_reads_a_finished_reply_once_and_skips_the_next_typed_turn() {
    let mut w = Window::new(WIDE, vec![]);
    assert!(!w.rt.state.voice.settings.reply);
    w.rt.state.voice.settings.reply = true;
    w.act(Action::SendVoice {
        slot: None,
        text: "พูด".into(),
        hints: vec![],
    });
    let slot = opened(&w.did());
    w.says(slot, &session("a1"));
    w.says(slot, TURN);
    w.says(slot, r#"{"assistant":{"text":"คำตอบแรก"}}"#);
    assert!(w.replies.borrow().is_empty());
    w.says(slot, DONE);
    assert_eq!(*w.replies.borrow(), ["คำตอบแรก"]);
    w.act(Action::Type {
        slot: Some(slot),
        text: "พิมพ์".into(),
    });
    w.act(Action::Send { from: From::Window });
    w.says(slot, TURN);
    w.says(slot, r#"{"assistant":{"text":"พิมพ์ตอบ"}}"#);
    w.says(slot, DONE);
    assert_eq!(*w.replies.borrow(), ["คำตอบแรก"]);
}

#[test]
fn voice_settings_offer_one_download_and_only_show_speed_when_enabled() {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, _| {
        s.voice.available = true;
        s.voice.open = true;
    });
    w.settle();
    assert!(w.says_it("Lomasub-open"));
    assert!(w.has_button("ดาวน์โหลด · 299 MB"));
    assert!(!w.has_button("เร็วขึ้น"));
    w.press("switch", "อ่านคำตอบ");
    assert!(w.has_button("เร็วขึ้น"));
    w.button("เพิ่ม");
    assert_eq!(w.rt.state.voice.settings.pause, 1500);
}
#[test]
fn voice_controls_fit_the_window_even_with_the_longest_shortcut() {
    for size in [WIDE, (720.0, 480.0)] {
        let mut w = Window::new(size, vec![]);
        w.rt.update(|s, _| {
            s.voice.available = true;
            s.voice.open = true;
            s.voice.ready = true;
            s.voice.settings.key = 2;
            s.voice.settings.reply = true;
            s.voice.settings.rate = 1.25;
        });
        w.settle();
        for name in ["เพิ่ม", "⌃ ⌥ Space", "เร็วขึ้น", "บันทึกคำใบ้", "เริ่มพูด"]
        {
            let [x, _, width, _] = w.rt.find_by_role("button", name).unwrap().rect;
            assert!(
                width > 0.0 && x >= 0.0 && x + width <= size.0,
                "{name} at {x} + {width} in {size:?}"
            );
        }
    }
}

/// Waja keeps the team with the chat, so it is there for what is asked next.
#[test]
fn the_members_of_a_chat_stay_above_it_for_what_is_asked_next() {
    let (mut w, slot) = Window::working();
    w.says(slot, DONE);
    let send = |w: &mut Window, text: &str| {
        let text = text.to_string();
        w.act(Action::Type { slot: Some(slot), text });
        w.act(Action::Send { from: From::Window });
        w.says(slot, TURN);
        w.says(slot, DONE);
    };
    // not the message itself, which names them too
    let members = |w: &Window| -> Vec<String> {
        let all = ["นักวิจัย", "นักออกแบบ", "นักพัฒนา"];
        w.texts()
            .into_iter()
            .filter(|text| all.contains(&text.as_str()))
            .collect()
    };
    assert!(members(&w).is_empty());
    send(
        &mut w,
        "@ทีม พร้อมกัน นักวิจัย นักออกแบบ agents=2 depth=3 budget=8 worktree=shared\nตรวจ",
    );
    assert_eq!(members(&w), ["นักวิจัย", "นักออกแบบ"]);
    send(&mut w, "ให้ทีมเขียนไฟล์");
    assert_eq!(members(&w), ["นักวิจัย", "นักออกแบบ"]);
    w.types("แล้วต่อ");
    assert_eq!(members(&w), ["นักวิจัย", "นักออกแบบ"], "also while the next one is written");
    send(&mut w, "@ทีม อัตโนมัติ นักพัฒนา\nแก้");
    assert_eq!(members(&w), ["นักพัฒนา"], "the last team counts");
}

#[test]
fn studio_team_is_an_editable_draft_and_never_submits_itself() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("ทำเว็บ");
    w.button("เอเจนต์");
    w.button("ทีมพัฒนา");
    w.button("นักวิจัย");
    w.button("ใช้ทีมนี้");
    let draft = w.rt.state.shell.draft(None);
    assert!(
        draft == "@ทีม อัตโนมัติ lead developer reviewer agents=4 depth=3 budget=32 worktree=auto\nทำเว็บ",
        "{draft}"
    );
    assert!(w.focused().contains("message"));
    assert_eq!(brief(&w.did()), ["query agents"], "for the page, and nothing is sent");
    w.button("เอเจนต์");
    w.button("ทีมวางแผน");
    w.button("32 ตัว");
    w.button("ลดจำนวนเอเจนต์");
    w.button("5 ชั้น");
    w.button("128 งาน");
    w.button("บังคับแยก");
    w.button("ใช้ทีมนี้");
    assert!(
        w.rt.state
            .shell
            .draft(None)
            .ends_with("agents=31 depth=5 budget=128 worktree=required\nทำเว็บ")
    );
    assert_eq!(brief(&w.did()), ["query agents"], "for the page, and nothing is sent");
    w.button("เอเจนต์");
    w.button("ทีมวางแผน");
    w.button("ทีละคน");
    w.button("ใช้ทีมนี้");
    assert!(w.rt.state.shell.draft(None).starts_with("@ทีม ทีละคน lead researcher"));
    assert!(
        w.rt.state
            .shell
            .draft(None)
            .contains("agents=1 depth=5 budget=128 worktree=required")
    );
    assert_eq!(w.rt.state.shell.draft(None).matches("@ทีม").count(), 1);
    w.types("วันนี้");
    assert!(w.rt.state.shell.draft(None).contains("วันนี้"));
}

#[test]
fn what_was_typed_stays_when_panes_are_toggled() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("วางแผนทดสอบ");
    w.button("ซ่อนแถบซ้าย");
    w.button("แสดงแถบซ้าย");
    w.button("ไฟล์และเบราว์เซอร์");
    w.button("เบราว์เซอร์");
    w.rt.click("address");
    w.types_anywhere("file:///private");
    w.key(Key::Enter);
    assert!(w.did().is_empty());
    w.button("ปิดแผง");
    assert!(w.rt.state.shell.draft(None).contains("กรณีทดสอบ"));
}

#[test]
fn studio_browser_opens_a_web_link_only_on_request() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("ไฟล์และเบราว์เซอร์");
    w.button("เบราว์เซอร์");
    w.rt.click("address");
    w.types_anywhere("https://example.com/");
    w.settle();
    assert!(w.did().is_empty());
    w.button("เปิดในเบราว์เซอร์");
    assert!(matches!(w.did().as_slice(),[Effect::OpenLink(url)] if url=="https://example.com/"));
}

#[test]
fn clipboard_on_new_and_existing_chats_and_rename() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    let lines = "ทดสอบ Waja\nบรรทัดที่สอง";
    w.types("เดิม");
    crate::clipboard::round_trip(&mut w.rt, lines);
    assert_eq!(w.rt.state.shell.draft(None), lines);
    assert!(w.did().is_empty());
    w.saved("a1", &["user x"]);
    w.types("แก้ไข");
    crate::clipboard::round_trip(&mut w.rt, lines);
    assert_eq!(w.chat().draft, lines);
    choose(&mut w, words::RENAME);
    crate::clipboard::round_trip(&mut w.rt, "ชื่อใหม่");
    w.key(Key::Escape);
    w.settle();
    assert_eq!(w.chat().draft, lines);
    assert!(w.did().is_empty());
}

#[test]
fn clipboard_copies_selected_messages_from_both_sides() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user question ถาม", "said answer ตอบ"]);
    for line in ["question ถาม", "answer ตอบ"] {
        let [x, y, width, h] = w.place(line);
        let y = y + h / 2.;
        w.rt.pointer_move(x + 1., y);
        w.rt.pointer_down(x + 1., y);
        w.rt.pointer_move(x + width.min(46.), y);
        w.frame();
        w.rt.pointer_up(x + width.min(46.), y);
        w.settle();
        let selected = w.rt.selection().unwrap().text.clone();
        assert!(!selected.is_empty() && line.contains(&selected));
        crate::clipboard::chord(&mut w.rt, 'c');
        assert_eq!(w.rt.take_copy_request().as_deref(), Some(selected.as_str()));
    }
}

#[test]
fn clipboard_in_the_market_and_browser_keeps_the_chat_draft() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("เก็บไว้");
    w.button("Marketplace");
    w.did();
    w.button("เพิ่มเอง");
    w.rt.click("app-name");
    w.frame();
    crate::clipboard::round_trip(&mut w.rt, "ทดสอบ");
    assert!(w.did().is_empty());
    w.act(Action::Page(Page::Chat));
    w.settle();
    w.did(); // Drain ShowWindow from returning to Chat before testing paste.
    w.button("ไฟล์และเบราว์เซอร์");
    w.button("เบราว์เซอร์");
    w.rt.click("address");
    w.frame();
    crate::clipboard::round_trip(&mut w.rt, "https://example.com/");
    assert_eq!(w.rt.state.shell.draft(None), "เก็บไว้");
    assert!(w.did().is_empty());
}

#[test]
fn clipboard_reviewing_a_transcript_never_sends_it() {
    use waja_app::views::voice::Control;
    let mut w = Window::new(WIDE, vec![]);
    w.types("เดิม");
    w.rt.update(|s, _| {
        s.voice.available = true;
        s.voice.ready = true;
        s.control(Control::Listen);
        s.control(Control::Release);
    });
    w.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    w.did();
    w.rt.update(|s, tx| {
        assert!(s.voice.receive(s.voice.generation, "ถอดเสียง".into()));
        s.finish_voice(tx);
        assert!(s.voice.review() && s.voice.open);
    });
    w.settle();
    w.rt.click("transcript");
    w.frame();
    crate::clipboard::round_trip(&mut w.rt, "แก้ไขเสียง");
    assert_eq!(w.rt.state.shell.draft(Some(w.shown())), "เดิม");
    assert!(w.did().is_empty());
}

#[test]
fn clipboard_in_voice_dictionary() {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, _| {
        s.voice.available = true;
        s.voice.open = true;
        s.voice.ready = true;
    });
    w.settle();
    w.press("textbox", "คำใบ้");
    crate::clipboard::round_trip(&mut w.rt, "วาจา = Waja");
    assert!(w.did().is_empty());
}

#[test]
fn dashboard_live_filter_keeps_only_the_matching_branch_and_its_delegators() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"running","tool":"delegate","text":"long prompt [...]"}}
        {"agent":{"id":3,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"ต้นทาง"}}
        {"agent":{"id":3,"depth":1,"limit":32,"phase":"children"}}
        {"agent":{"id":4,"parent":3,"depth":2,"limit":32,"phase":"start","role":"นักวิจัย","task":"ลูก"}}
        {"agent":{"id":5,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"แยก"}}
        {"agent":{"id":5,"depth":1,"limit":32,"phase":"approval"}}"#,
    );
    assert!(w.says_it("กำลังทำงาน 1 ตัว"));
    w.button("ดู workflow");
    w.button("ทำอยู่ 1");
    assert!(w.has_button("#3  นักวิจัย · จาก Waja · L1"));
    assert!(w.has_button("#4  นักวิจัย · จาก #3 · L2"));
    assert!(!w.has_button("#5  นักวิจัย · จาก Waja · L1"));
    w.says(
        slot,
        r#"{"agent":{"id":4,"parent":3,"depth":2,"limit":32,"phase":"children"}}"#,
    );
    assert!(w.says_it("ไม่มีงานในสถานะนี้"));
}

#[test]
fn dashboard_filters_only_workers_reporting_partial_results() {
    let (mut w, slot) = Window::working();
    w.button("Swarm Dashboard");
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"running","tool":"delegate","text":"inspect"}}
        {"agent":{"id":3,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"รายงานพื้นที่"}}
        {"step":{"id":4,"state":"running","tool":"terminal","text":"du -sh ."}}
        {"step":{"id":4,"state":"partial","output":"readable subset"}}"#,
    );
    assert!(w.has_button("ทำอยู่ 1") && !w.has_button("บางส่วน 1"));
    w.says(slot, r#"{"step":{"id":3,"state":"partial","output":"worker report"}}"#);
    w.button("บางส่วน 1");
    assert!(w.says_it("worker report") && w.says_it("สำเร็จบางส่วน"));
    assert!(!w.has_button("เสร็จ 0") && !w.has_button("ไม่สำเร็จ 0"));
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.settle();
    assert!(w.has_button("Partial 1") && w.says_it("Partial"));
    w.rt.set_viewport((360., 780.), 2.);
    w.settle();
    let last = w.rt.find_by_role("button", "Partial 1").unwrap();
    assert!(last.rect[0] + last.rect[2] <= 360., "{:?}", last.rect);
    w.says(
        slot,
        r#"{"step":{"id":5,"state":"running","tool":"delegate","text":"scan"}}
        {"agent":{"id":5,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"scan"}}
        {"step":{"id":5,"state":"stopped","output":"unfinished"}}"#,
    );
    let stopped = w.rt.find_by_role("button", "Stopped 1").unwrap();
    assert!(stopped.rect[0] + stopped.rect[2] <= 360., "{:?}", stopped.rect);
    assert!(w.has_button("Partial 1"));
    w.button("Stopped 1");
    w.rt.set_viewport(WIDE, 2.);
    w.settle();
    assert!(w.says_it("unfinished") && !w.says_it("worker report"));
}

#[test]
fn dashboard_updates_the_selected_worker_by_step_across_nested_calls() {
    let (mut w, slot) = Window::working();
    w.button("Swarm Dashboard");
    assert!(w.says_it("รอหัวหน้าทีม"));
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"running","tool":"delegate","text":"one"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"ต้นทาง"}}
    {"step":{"id":8,"state":"running","tool":"delegate","text":"two"}}
    {"agent":{"id":8,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"อีกสาขา"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"children"}}
    {"step":{"id":12,"state":"running","tool":"delegate","text":"three"}}
    {"agent":{"id":12,"parent":3,"depth":2,"limit":32,"phase":"start","role":"นักวิจัย","task":"งานลูก"}}
    {"agent":{"id":12,"parent":3,"depth":2,"limit":32,"phase":"checkout","worktree":"/tmp/worktrees/example"}}
    {"agent":{"id":12,"parent":3,"depth":2,"limit":32,"phase":"approval","tool":"terminal"}}"#,
    );
    w.button("สายงาน");
    w.button("#12  นักวิจัย · จาก #3 · L2");
    assert!(w.says_it("รอคุณอนุมัติ") && w.says_it("terminal"));
    assert!(w.has_button("L1   #3  นักวิจัย") && !w.has_button("L1   #8  นักวิจัย"));
    w.says(
        slot,
        r#"{"step":{"id":8,"state":"ok","output":"other-output"}}
    {"agent":{"id":12,"parent":3,"depth":2,"limit":32,"phase":"writing"}}"#,
    );
    assert!(w.says_it("กำลังตอบ") && !w.says_it("other-output"));
    w.says(
        slot,
        r#"{"step":{"id":12,"state":"failed","output":"child-error","took":1.2}}
    {"agent":{"id":3,"depth":1,"limit":31,"phase":"model"}}"#,
    );
    assert!(w.says_it("child-error") && w.says_it("1/31"));
    w.button("L1   #3  นักวิจัย");
    assert!(w.has_button("L2   #12  นักวิจัย") && !w.says_it("child-error"));
    w.says(slot, DONE);
    assert!(w.says_it("หยุดแล้ว") && w.says_it("ทีมทำงานจบแล้ว 3 ตัว"));
    assert!(w.has_button("หยุด 1"));
    w.button("ไม่สำเร็จ 1");
    assert!(!w.says_it("อีกสาขา"));
    w.says(slot, TURN);
    assert!(!w.says_it("ต้นทาง") && w.says_it("รอหัวหน้าทีม"));
    w.button("กลับแชท");
    assert!(w.has_button("Swarm Dashboard"));
}

#[test]
fn dashboard_supports_32_workers_and_five_levels_without_sending_anything() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("เก็บข้อความนี้ไว้");
    w.button("Swarm Dashboard");
    w.button("ดูตัวอย่าง 32 ตัว");
    assert!(w.says_it("ไม่มีการเรียก API"));
    w.button("สายงาน");
    let nodes = w
        .all()
        .into_iter()
        .filter(|e| {
            e.role == "button"
                && e.accessible_name
                    .as_deref()
                    .is_some_and(|n| n.starts_with('#') && n.contains(" · จาก "))
        })
        .collect::<Vec<_>>();
    assert_eq!(nodes.len(), 32);
    assert!(nodes.iter().all(|node| node.visible[2] > 0. && node.visible[3] > 0.));
    for (index, role) in ["หัวหน้าทีม", "นักวิจัย", "นักพัฒนา", "ผู้ตรวจสอบ", "นักวิเคราะห์"]
        .iter()
        .enumerate()
    {
        let id = index + 1;
        assert!(w.has_button(&format!("L{id}   #{id}  {role}")));
    }
    w.button("#32  ผู้ตรวจสอบ · จาก Waja · L1");
    assert!(w.says_it("#32 · 32/32"));
    w.button("ไม่สำเร็จ 1");
    assert!(w.says_it("ไม่พบข้อมูลสาขา"));
    w.button("กลับแชท");
    assert_eq!(w.rt.state.shell.draft(None), "เก็บข้อความนี้ไว้");
    assert!(w.did().is_empty());
}

#[test]
fn dashboard_narrow_opens_details_then_returns_to_the_graph() {
    let mut w = Window::new((360., 600.), vec![]);
    w.button("ดูการทำงานของทีม");
    w.button("ดูตัวอย่าง 32 ตัว");
    assert!(w.says_it("สายการมอบงาน"));
    w.button("กลับไปดูทุกงาน");
    w.button("สายงาน");
    w.button("#1  หัวหน้าทีม · จาก Waja · L1");
    assert!(w.says_it("งานที่ได้รับ"));
    w.button("กลับแชท");
    assert!(w.did().is_empty());
}

#[test]
fn dashboard_zoom_pan_and_fit_keep_nodes_clickable() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("Swarm Dashboard");
    w.button("ดูตัวอย่าง 32 ตัว");
    w.button("สายงาน");
    let name = "#1  หัวหน้าทีม · จาก Waja · L1";
    let bounds = |w: &Window| w.rt.find_by_role("button", name).unwrap().rect;
    let initial = bounds(&w);
    let (ax, ay) = (initial[0] + initial[2] / 2., initial[1] + initial[3] / 2.);
    w.rt.pointer_move(ax, ay);
    w.rt.magnify_event(rune::MagnifyEvent::new(0.25).at(ax, ay));
    w.settle();
    let zoomed = bounds(&w);
    assert!((zoomed[2] - initial[2] * 1.25).abs() < 1.5);
    assert!((zoomed[0] + zoomed[2] / 2. - ax).abs() < 1.5);
    assert!((zoomed[1] + zoomed[3] / 2. - ay).abs() < 1.5);
    w.button("แสดงทั้งกราฟ");
    w.rt.wheel_event(rune::WheelEvent::new(0., 40.).at(ax, ay));
    w.settle();
    assert!(bounds(&w)[2] > initial[2]);
    w.button("แสดงทั้งกราฟ");
    w.button("ซูมเข้า");
    assert!(bounds(&w)[2] > initial[2]);
    w.button("ซูมออก");
    assert!(same(initial, bounds(&w)));
    w.button("โฟกัสงานที่เลือก");
    let focus =
        w.rt.find_by_role("button", "#5  นักวิเคราะห์ · จาก #4 · L5")
            .unwrap()
            .visible;
    assert!(focus[2] >= 140.);
    w.button("แสดงทั้งกราฟ");
    assert!(same(initial, bounds(&w)));
    // between two workers that are above each other
    let (x, y) = (initial[0] + initial[2] / 2., initial[1] + initial[3] + 12.);
    w.rt.pointer_move(x, y);
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + 44., y + 23.);
    w.frame();
    w.rt.pointer_up(x + 44., y + 23.);
    w.settle();
    assert!(same(
        [initial[0] + 44., initial[1] + 23., initial[2], initial[3]],
        bounds(&w)
    ));
    w.button(name);
    assert!(w.says_it("#1 · 1/32"));
    assert!(w.did().is_empty());
}

#[test]
fn dashboard_opens_in_the_view_of_the_chat_and_leaves_it_as_it_is() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.button("รายละเอียด");
    assert!(w.has("group", "สำนักงานของทีม") && w.has("group", "ทีมเอเจนต์"));
    w.button("Agent Monitor");
    assert!(!w.has("group", "สำนักงานของทีม"));
    assert!(w.has_button("หาต้นทาง คิดอยู่") && w.has_button("เขียนตัวกรอง คิดอยู่"));
    assert!(
        w.replies.borrow().is_empty(),
        "nothing is kept: {:?}",
        w.replies.borrow()
    );
    w.button("กลับแชท");
    assert!(w.has("group", "สำนักงานของทีม"), "the card is as it was");
    // and the other way round
    w.button("Agent Monitor");
    w.button("รายละเอียด");
    assert!(w.has_button("หาต้นทาง คิดอยู่") && !w.has("group", "สำนักงานของทีม"));
}

#[test]
fn a_worker_walks_in_the_office_of_the_dashboard_too() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.button("Swarm Dashboard");
    assert!(near(stands(&w, "นักพัฒนา · คิดอยู่"), [1500., 352.]));
    w.on(Event::Incoming {
        slot,
        what: Incoming::Message(decode_from(&phase(4, "checking")).unwrap()),
    });
    w.wait(1.2);
    let there = stands(&w, "นักพัฒนา · ตรวจคำตอบ");
    assert!(
        !near(there, [1500., 352.]) && !near(there, [734., 778.]),
        "it is on its way: {there:?}"
    );
    w.wait(2.5);
    assert!(near(stands(&w, "นักพัฒนา · ตรวจคำตอบ"), [734., 778.]));
    // a press tells of it here, and not in the card of the chat
    w.button("นักพัฒนา · ตรวจคำตอบ");
    assert!(w.says_it("#4 · 2/2"), "{:?}", w.texts());
    w.button("นักวิจัย · คิดอยู่");
    assert!(w.says_it("#3 · 1/2"), "{:?}", w.texts());
}

#[test]
fn the_sample_has_an_office_and_a_scale_of_time_too() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("Swarm Dashboard");
    w.button("ดูตัวอย่าง 32 ตัว");
    assert!(w.has("group", "สำนักงานของทีม"));
    assert!(near(stands(&w, "นักพัฒนา · รอคุณอนุมัติ"), [1050., 512.]));
    w.button("Agent Monitor");
    // seven seconds, whatever the clock on the wall says
    assert!(w.says_it("0 วินาที") && w.says_it("0.4 วินาที"), "{:?}", w.texts());
    let marks = w
        .texts()
        .iter()
        .filter(|text| ["4", "6"].contains(&text.as_str()))
        .count();
    assert_eq!(marks, 2, "{:?}", w.texts());
    assert!(w.did().is_empty());
}

#[test]
fn the_dashboard_speaks_english_too() {
    use waja_app::language::Language;
    let mut w = Window::new(WIDE, vec![]);
    w.act(Action::SetLanguage(Language::English));
    w.button("Swarm Dashboard");
    w.button("Preview 32 agents");
    for view in ["Workflow", "Agent Monitor", "Agent Office"] {
        w.button(view);
        for e in w.all().iter().filter(|e| e.path.contains("/team")) {
            let told = [&e.text, &e.accessible_name].into_iter().flatten();
            for words in told {
                let thai = words.chars().any(|c| ('\u{e00}'..='\u{e7f}').contains(&c));
                assert!(!thai, "{view}: {words}");
            }
        }
    }
}

#[test]
fn a_second_press_on_a_count_shows_everyone_again() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.says(slot, r#"{"step":{"id":4,"state":"ok","output":"เขียนเสร็จ","took":1.5}}"#);
    w.button("Swarm Dashboard");
    w.button("เสร็จ 1");
    assert!(w.has_button("เขียนตัวกรอง เสร็จแล้ว") && !w.has_button("หาต้นทาง คิดอยู่"));
    assert!(w.has_button("นักวิจัย · คิดอยู่"), "everyone stays in the office");
    w.button("เสร็จ 1");
    assert!(w.has_button("เขียนตัวกรอง เสร็จแล้ว") && w.has_button("หาต้นทาง คิดอยู่"));
}

#[test]
fn the_way_back_from_the_dashboard_tells_how_much_waits_in_the_chat() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.button("Swarm Dashboard");
    assert!(w.has_button("กลับแชท"));
    w.says(slot, &phase(4, "approval"));
    w.says(
        slot,
        r#"{"ask":{"id":4,"step":4,"tool":"terminal","args":{"command":"ls"},"cwd":"/tmp","reason":"change"}}"#,
    );
    assert!(!w.has_button("กลับแชท"));
    w.button("ไปตอบในแชท 1 เรื่อง");
    assert!(!w.has("heading", "Swarm Dashboard"));
}

#[test]
fn of_a_long_story_the_last_things_are_told_first() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    for n in 0..6 {
        let tool = format!(r#"{{"agent":{{"id":4,"depth":1,"limit":32,"phase":"tool","tool":"tool-{n}"}}}}"#);
        w.says(slot, &tool);
        w.says(slot, &phase(4, "model"));
    }
    w.button("นักพัฒนา · คิดอยู่");
    w.button("รายละเอียด");
    assert!(w.says_it("tool-5") && !w.says_it("tool-0"), "{:?}", w.texts());
    w.button("ดูก่อนหน้านี้อีก 6 อย่าง");
    assert!(w.says_it("tool-5") && w.says_it("tool-0"), "{:?}", w.texts());
    // whoever comes from the card again finds it as at first
    w.button("กลับแชท");
    w.button("รายละเอียด");
    assert!(w.says_it("tool-5") && !w.says_it("tool-0"), "{:?}", w.texts());
}

#[test]
fn the_whole_story_of_one_worker_does_not_unfold_that_of_the_next() {
    let (mut w, slot) = Window::working();
    for (id, role) in [(3, "นักวิจัย"), (4, "นักพัฒนา")] {
        w.says(slot, &hires(id, role, "งาน"));
        for n in 0..6 {
            let tool =
                format!(r#"{{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"tool","tool":"tool-{id}-{n}"}}}}"#);
            w.says(slot, &tool);
            w.says(slot, &phase(id, "model"));
        }
    }
    w.says(slot, r#"{"step":{"id":4,"state":"ok","output":"เสร็จ","took":1.5}}"#);
    w.button("Swarm Dashboard");
    // nobody was pressed: the one that matters most is told of
    assert!(w.says_it("#3 · 1/2") && !w.says_it("tool-3-0"), "{:?}", w.texts());
    w.button("ดูก่อนหน้านี้อีก 6 อย่าง");
    assert!(w.says_it("tool-3-0"), "{:?}", w.texts());
    w.button("เสร็จ 1");
    assert!(w.says_it("#4 · 2/2") && w.says_it("tool-4-5"), "{:?}", w.texts());
    assert!(!w.says_it("tool-4-0"), "{:?}", w.texts());
}

#[test]
fn a_whole_team_fits_into_the_dashboard_of_any_window() {
    use waja_app::language::Language;
    for (language, workflow) in [(Language::Thai, "สายงาน"), (Language::English, "Workflow")] {
        let mut w = Window::new(WIDE, vec![]);
        w.rt.set_system_reduced_motion(true);
        w.act(Action::SetLanguage(language));
        let slot = w.begin("a1");
        let roles = ["นักวิจัย", "นักพัฒนา", "ผู้ตรวจสอบ", "นักวิเคราะห์"];
        let hired = (10..42).map(|id| hires(id, roles[id as usize % 4], "งานที่มีชื่อยาวกว่าที่ว่างมาก"));
        let ended = [(10, "ok"), (11, "failed"), (12, "partial"), (13, "stopped")]
            .map(|(id, state)| format!(r#"{{"step":{{"id":{id},"state":"{state}","output":""}}}}"#));
        let all: Vec<String> = hired.chain(ended).chain([phase(20, "approval")]).collect();
        w.says(slot, &all.join("\n"));
        w.button(language.text("ดู workflow"));
        for view in [workflow, "Agent Monitor", "Agent Office"] {
            w.button(view);
            for (wide, high) in [(360., 600.), (700., 500.), (900., 720.), (1700., 1000.)] {
                w.rt.set_viewport((wide, high), 2.);
                w.settle();
                let team = w.rt.find_by_role("group", language.text("ทีมเอเจนต์"));
                let team = team.unwrap_or_else(|_| panic!("{view}, {wide}: {:?}", w.texts())).rect;
                assert!(
                    team[0] + team[2] <= wide && team[1] + team[3] <= high,
                    "{view}, {wide}: {team:?}"
                );
                // the counts and the views are never cut off
                let head = w.all().into_iter().filter(|e| {
                    let name = e.accessible_name.as_deref().unwrap_or_default();
                    e.key.as_deref().is_some_and(|key| key.starts_with("swarm-filter-"))
                        || ["Agent Office", "Agent Monitor", workflow].contains(&name)
                });
                let head: Vec<_> = head.collect();
                assert_eq!(head.len(), 9, "six counts and three views");
                for e in head {
                    let whole = e.visible[2] >= e.rect[2] - 0.5 && e.visible[3] >= e.rect[3] - 0.5;
                    assert!(whole && e.rect[0] + e.rect[2] <= wide, "{view}, {wide}: {e:?}");
                }
            }
            w.rt.set_viewport(WIDE, 2.);
            w.settle();
        }
    }
}

#[test]
fn dashboard_keeps_corrections_with_the_worker_through_cleanup() {
    let (mut w, slot) = Window::working();
    w.button("Swarm Dashboard");
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"running","tool":"delegate","text":"one"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"start","role":"นักวิจัย","task":"งานคำนวณ"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"checking_local"}}"#,
    );
    assert!(w.says_it("กำลังตรวจผลคำนวณ") && w.has_button("ทำอยู่ 1"));
    w.says(slot, r#"{"agent":{"id":3,"depth":1,"limit":32,"phase":"correcting"}}"#);
    assert!(w.says_it("แก้คำตอบ") && w.says_it("ครั้งที่ 1") && w.has_button("ทำอยู่ 1"));
    w.says(
        slot,
        r#"{"agent":{"id":3,"depth":1,"limit":32,"phase":"checking_local"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"verified"}}
    {"agent":{"id":3,"depth":1,"limit":32,"phase":"cleanup"}}
    {"step":{"id":3,"state":"ok","output":"103","took":2.5}}"#,
    );
    assert!(w.says_it("แก้แล้ว") && w.says_it("แก้ไข 1 ครั้ง") && w.has_button("เสร็จ 1"));
}

#[test]
fn composer_drop_is_reviewed_before_send_and_mode_is_local_to_chat() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("วิเคราะห์");
    w.button("Build mode · ทีมเอเจนต์");
    assert!(w.has("menuitemcheckbox", "Goal mode") && w.has("menuitem", "เอเจนต์"));
    assert!(!w.has("menuitem", "ทีมเอเจนต์"), "the page that it leads to is called so");
    w.press("menuitemcheckbox", "Plan mode");
    let [x, y, width, height] = w.rt.find_by_role("textbox", words::MESSAGE).unwrap().rect;
    w.rt.drop_files(
        vec!["/tmp/ภาพ.png".into(), "/tmp/note.txt".into(), "/tmp/ภาพ.png".into()],
        Some((x + width / 2., y + height / 2.)),
    );
    w.settle();
    assert_eq!(w.rt.state.shell.composer().files, ["/tmp/ภาพ.png", "/tmp/note.txt"]);
    assert!(w.did().is_empty());
    w.button("เอา note.txt ออก");
    w.button(words::SEND);
    let effects = w.did();
    assert!(effects.iter().any(
        |effect| matches!(effect,Effect::Send{message:ToWaja::Message{text,compose,..},..}
        if text.contains("วิเคราะห์") && compose.files==["/tmp/ภาพ.png"] && compose.mode==waja_protocol::Mode::Plan)
    ));
    assert!(w.rt.state.shell.composer().files.is_empty());
    let slot = w.shown();
    w.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    assert_eq!(w.rt.state.shell.composer().mode, waja_protocol::Mode::Build);
    w.act(Action::Show { slot });
    assert_eq!(w.rt.state.shell.composer().mode, waja_protocol::Mode::Plan);
}

#[test]
fn preview_moves_only_between_images_and_escape_preserves_the_draft() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("stay");
    let [x, y, width, height] = w.rt.find_by_role("textbox", words::MESSAGE).unwrap().rect;
    w.rt.drop_files(
        vec![
            "/tmp/preview.png".into(),
            "/tmp/report.pdf".into(),
            "/tmp/second.jpg".into(),
        ],
        Some((x + width / 2., y + height / 2.)),
    );
    w.settle();
    w.button("ดูรูป preview.png");
    assert!(!w.has_button("รูปก่อนหน้า"));
    w.button("รูปถัดไป");
    assert!(w.has("dialog", "second.jpg"));
    assert!(!w.has_button("รูปถัดไป"));
    w.key(Key::Left);
    w.settle();
    assert!(w.has("dialog", "preview.png"));
    w.key(Key::Escape);
    w.settle();
    assert!(!w.has("dialog", "preview.png"));
    assert_eq!(w.rt.state.shell.composer().files.len(), 3);
    assert_eq!(w.rt.state.shell.draft(w.rt.state.shell.shown()), "stay");
}

#[test]
fn composer_previews_images_inside_the_window_and_removes_only_the_chosen_file() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("keep this draft");
    let [x, y, width, height] = w.rt.find_by_role("textbox", words::MESSAGE).unwrap().rect;
    w.rt.drop_files(
        vec![
            "/tmp/preview.png".into(),
            "/tmp/report.pdf".into(),
            "/tmp/sheet.xlsx".into(),
        ],
        Some((x + width / 2., y + height / 2.)),
    );
    w.settle();
    let [x, y, width, _] = w.rt.find_by_role("button", "ดูรูป preview.png").unwrap().rect;
    let [left, top, w_close, h_close] = w.rt.find_by_role("button", "เอา preview.png ออก").unwrap().rect;
    assert!(left < x + width && left + w_close > x + width);
    assert!(top < y && top + h_close > y);
    w.button("ดูรูป preview.png");
    assert!(w.has("dialog", "preview.png"));
    assert!(w.has_button("ขยายรูป"));
    let [_, _, width, height] = panel_rect(&w, "preview-image");
    assert!(width > 200. && height > 200., "preview is too small");
    assert!(!w.has_button("รูปถัดไป"));
    w.button("ขยายรูป");
    assert!(panel_rect(&w, "preview-image")[2] > width);
    w.button("พอดีหน้าต่าง");
    assert!((panel_rect(&w, "preview-image")[2] - width).abs() < 1.);
    w.button("บันทึกรูปภาพ");
    w.rt.resolve_file_dialog(Some("/tmp/copied.png".into())).unwrap();
    w.settle();
    assert!(
        w.replies
            .borrow()
            .iter()
            .any(|line| line == "copy /tmp/preview.png to /tmp/copied.png")
    );
    w.button("ปิดตัวอย่างรูปภาพ");
    assert!(!w.has("dialog", "preview.png"));
    w.button("เอา report.pdf ออก");
    assert_eq!(
        w.rt.state.shell.composer().files,
        ["/tmp/preview.png", "/tmp/sheet.xlsx"]
    );
    w.button("เอา preview.png ออก");
    assert!(!w.has("dialog", "preview.png"));
    assert_eq!(w.rt.state.shell.composer().files, ["/tmp/sheet.xlsx"]);
    assert_eq!(w.rt.state.shell.draft(w.rt.state.shell.shown()), "keep this draft");
    assert!(
        w.did()
            .iter()
            .all(|effect| !matches!(effect, Effect::Send { .. } | Effect::OpenLink(_)))
    );
}

#[test]
fn a_new_chat_is_named_once_by_its_first_message() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("หาเพลง EDM 2027");
    w.key(Key::Enter);
    let slot = w.shown();
    assert!(w.titles.borrow().is_empty(), "it has no id yet");
    w.says(slot, &session("a1"));
    w.says(slot, TURN);
    assert_eq!(*w.titles.borrow(), ["หาเพลง EDM 2027"]);
    w.did();
    w.rt.update(move |s, tx| s.title_received(slot, "เพลง EDM ปี 2027".into(), tx));
    w.settle();
    assert_eq!(brief(&w.did()), ["command chat rename a1 เพลง EDM ปี 2027"]);
    w.says(slot, DONE);
    w.types("อีกเพลง");
    w.key(Key::Enter);
    w.says(slot, TURN);
    assert_eq!(w.titles.borrow().len(), 1, "only once");
}

#[test]
fn a_command_does_not_name_a_chat() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("/help");
    w.key(Key::Enter);
    let slot = w.shown();
    w.says(slot, &session("a1"));
    w.says(slot, TURN);
    assert!(w.titles.borrow().is_empty());
}

#[test]
fn follow_up_is_contextual_and_tab_accepts_it_without_sending() {
    let mut w = Window::new(WIDE, vec![]);
    w.predict.set(true);
    w.types("หาเพลง EDM 2027");
    w.key(Key::Enter);
    let slot = w.shown();
    w.says(slot, &session("follow-up-chat"));
    w.says(slot, TURN);
    w.says(slot, r#"{"assistant":{"text":"เจอคลิป EDM สามคลิป"}} "#);
    assert!(w.replies.borrow().is_empty());
    w.says(slot, DONE);
    assert_eq!(*w.replies.borrow(), ["follow-up หาเพลง EDM 2027 | เจอคลิป EDM สามคลิป"]);
    let number = w.chat().items.number(w.chat().items.len() - 1);
    w.types("draft entered while waiting");
    w.rt.update(|s, _| s.follow_up_received(window::Talk::Chat(slot), number, Some("เปิดคลิป EDM ลำดับแรก".into())));
    w.settle();
    assert_eq!(w.rt.state.shell.draft(Some(slot)), "draft entered while waiting");
    assert!(!w.rt.accessibility_json().to_string().contains("เปิดคลิป EDM ลำดับแรก"));
    w.act(Action::Type {
        slot: Some(slot),
        text: String::new(),
    });
    w.settle();
    let tree = w.rt.accessibility_json().to_string();
    assert!(tree.contains(r#""placeholder":"เปิดคลิป EDM ลำดับแรก""#));
    assert!(!w.has_button("ใช้คำถามต่อเนื่องที่แนะนำ") && !w.has_button("ซ่อนคำแนะนำ"));
    assert!(!w.says_it("Tab"));
    assert!(w.rt.state.shell.draft(Some(slot)).is_empty());
    w.did();
    w.rt.click("message");
    w.key(Key::Enter);
    assert!(w.rt.state.shell.draft(Some(slot)).is_empty());
    w.key(Key::Tab);
    assert_eq!(w.rt.state.shell.draft(Some(slot)), "เปิดคลิป EDM ลำดับแรก");
    assert!(w.did().iter().all(|effect| !matches!(effect, Effect::Send { .. })));
    assert!(
        !w.rt
            .accessibility_json()
            .to_string()
            .contains(r#""placeholder":"เปิดคลิป EDM ลำดับแรก""#)
    );
    w.key(Key::Enter);
    assert!(w.did().iter().any(|effect| matches!(
        effect, Effect::Send { message: ToWaja::Message { text, .. }, .. } if text == "เปิดคลิป EDM ลำดับแรก"
    )));
}

#[test]
fn long_follow_up_wraps_in_the_empty_editor_and_escape_restores_the_prompt() {
    let mut w = Window::new((420., 780.), vec![]);
    w.predict.set(true);
    w.types("ยอดขายสาขา");
    w.key(Key::Enter);
    let slot = w.shown();
    w.says(slot, &session("wrap-follow-up"));
    w.says(slot, TURN);
    w.says(slot, r#"{"assistant":{"text":"ยอดขายเพิ่มขึ้นสามสาขา"}}"#);
    w.says(slot, DONE);
    w.settle();
    let height = |w: &Window| w.rt.find_by_role("textbox", words::MESSAGE).unwrap().rect[3];
    let single_line = height(&w);
    let number = w.chat().items.number(w.chat().items.len() - 1);
    let suggestion = "ช่วยเปรียบเทียบยอดขายของทั้งสามสาขาในเดือนนี้กับเดือนที่แล้ว แล้วทำตารางสรุปเป็นเปอร์เซ็นต์ให้หน่อย";
    w.rt.update(|s, _| s.follow_up_received(window::Talk::Chat(slot), number, Some(suggestion.into())));
    w.settle();
    assert!(height(&w) > single_line);
    w.rt.click("message");
    w.key(Key::Escape);
    w.settle();
    assert!(!w.rt.accessibility_json().to_string().contains(suggestion));
    assert!(w.rt.state.shell.draft(Some(slot)).is_empty());
    assert_eq!(height(&w), single_line);
}

#[test]
fn composer_actions_and_escape_preserve_draft() {
    for size in [WIDE, (360., 480.)] {
        let mut w = Window::new(size, vec![]);
        w.types("เก็บไว้");
        w.button("เพิ่มเครื่องมือ");
        assert!(w.has("menuitem", "แนบรูปภาพ") && w.has("menuitem", "แนบไฟล์"));
        w.key(Key::Escape);
        assert!(!w.has("menuitem", "แนบไฟล์"));
        w.button("Build mode · ทีมเอเจนต์");
        w.press("menuitemcheckbox", "Goal mode");
        assert!(w.has_button("Goal mode · ทีมเอเจนต์"));
        assert_eq!(w.rt.state.shell.draft(None), "เก็บไว้");
        assert!(w.did().is_empty());
    }
}

#[test]
fn picker_selects_model_effort_and_fast_for_this_chat_only() {
    let mut w = Window::new(WIDE, vec![]);
    w.types("เก็บฉบับร่าง");
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.models(Ok(
        r#"{"models":["gpt-5","agilis-1","claude-opus-5-5","claude-sonnet-5-5","m5"]}"#,
    ));
    w.press("menuitemcheckbox", "Opus 5.5");
    w.button("Opus 5.5 · เปลี่ยนโมเดล");
    w.press("menuitem", "Effort");
    w.press("menuitemcheckbox", "High");
    w.button("Opus 5.5 · เปลี่ยนโมเดล");
    w.press("switch", "Enable fast mode");
    assert_eq!(w.rt.state.shell.draft(None), "เก็บฉบับร่าง");
    let did = w.did();
    assert!(
        matches!(&did[..], [Effect::Keep(settings)] if settings.efforts.values().eq(["high"])),
        "only the effort is kept, for the next chat with this model"
    );
    w.button(words::SEND);
    assert!(w.did().iter().any(|e| matches!(e,Effect::Send{message:ToWaja::Message{compose,..},..}
        if compose.inference.model.as_deref()==Some("claude-opus-5-5") && compose.inference.effort.as_deref()==Some("high") && compose.inference.fast)));
    w.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    assert_eq!(w.rt.state.shell.composer().inference, Default::default());
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.press("menuitem", "More models");
    w.press("menuitemcheckbox", "m5");
    assert!(w.has_button("m5 · เปลี่ยนโมเดล"));
}

#[test]
fn a_new_chat_thinks_as_hard_as_was_last_chosen_for_its_model() {
    let mut w = Window::new(WIDE, vec![]);
    let kept = |w: &Window| w.rt.state.shell.settings().efforts.clone();
    let fresh = |w: &mut Window| {
        w.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        w.settle();
    };
    let sent = |w: &mut Window| {
        w.types("งานใหม่");
        w.button(words::SEND);
        let mut efforts = w.did().into_iter().filter_map(|effect| match effect {
            Effect::Send {
                message: ToWaja::Message { compose, .. },
                ..
            } => Some(compose.inference.effort),
            _ => None,
        });
        efforts.next_back().expect("a message")
    };
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.models(Ok(r#"{"models":["gpt-5","agilis-1"]}"#));
    w.press("menuitem", "Effort");
    w.press("menuitemcheckbox", "High");
    assert_eq!(kept(&w).values().collect::<Vec<_>>(), ["high"]);
    assert!(kept(&w).keys().all(|name| name.ends_with("/gpt-5")), "{:?}", kept(&w));
    assert_eq!(sent(&mut w).as_deref(), Some("high"));

    fresh(&mut w);
    assert!(w.has_button("Effort · High"), "{:?}", w.texts());
    assert_eq!(sent(&mut w).as_deref(), Some("high"));

    fresh(&mut w);
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.press("menuitemcheckbox", "Agilis 1");
    assert!(!w.has_button("Effort · High"), "that is for the other model");
    assert_eq!(sent(&mut w), None);

    fresh(&mut w);
    w.button("Effort · High");
    w.press("menuitemcheckbox", "Auto");
    assert!(kept(&w).is_empty());
    assert!(!w.has_button("Effort · High"));
    fresh(&mut w);
    assert_eq!(sent(&mut w), None);
}

#[test]
fn picker_works_in_small_chat_and_escape_never_sends() {
    let mut w = Window::new((360., 480.), vec![]);
    w.types("ยังไม่ส่ง");
    w.button("gpt-5 · เปลี่ยนโมเดล");
    w.models(Ok(r#"{"models":["agilis-1"]}"#));
    assert!(w.has("menuitemcheckbox", "Agilis 1"));
    w.key(Key::Escape);
    assert!(!w.has("menuitemcheckbox", "Agilis 1"));
    assert!(w.did().is_empty());
    assert_eq!(w.rt.state.shell.draft(None), "ยังไม่ส่ง");
}

#[test]
fn changing_language_updates_existing_views_and_keeps_the_draft() {
    use waja_app::language::Language;
    for size in [WIDE, (720., 480.)] {
        let mut w = Window::new(size, vec![]);
        w.types("แชทใหม่");
        w.act(Action::Page(Page::Setup));
        w.rt.click("settings-language");
        w.settle();
        assert!(w.has("menuitemradio", "ไทย"));
        w.press("menuitemradio", "English");
        w.settle();
        assert_eq!(w.rt.state.shell.settings().language, Language::English);
        assert!(
            w.did()
                .iter()
                .any(|e| matches!(e,Effect::Keep(settings) if settings.language==Language::English))
        );
        assert!(w.says_it("English"));
        w.act(Action::Page(Page::Chat));
        assert_eq!(w.rt.state.shell.draft(None), "แชทใหม่");
        assert!(w.rt.find_by_role("textbox", "Message").is_ok());
        assert!(w.has_button("Build mode · Agents"));
        w.act(Action::Page(Page::Setup));
        w.rt.click("settings-language");
        w.settle();
        w.press("menuitemradio", "ไทย");
        w.settle();
        assert_eq!(w.rt.state.shell.settings().language, Language::Thai);
        w.act(Action::Page(Page::Chat));
        assert!(w.rt.find_by_role("textbox", words::MESSAGE).is_ok());
        assert_eq!(w.rt.state.shell.draft(None), "แชทใหม่");
    }
}

#[test]
fn required_approvals_remain_visible_when_the_underlying_mode_changes() {
    let mut w = Window::new(WIDE, vec![]);
    let mut settings = w.rt.state.shell.settings().clone();
    settings.permissions.always_ask = true;
    w.rt.update(|s, _| s.shell = Shell::new(settings, WAJA.into()));
    w.on(Event::Started);
    let effects = w.did();
    w.answer(call(&effects, "query setup"), Ok(SETUP));
    w.answer(call(&effects, "query chats"), Ok(&chats(vec![])));
    w.settle();
    w.button(words::ASKS_EVERY);
    assert!(w.says_it(words::ASKS_REQUIRED));
    w.button("Manual");
    assert!(w.rt.state.shell.settings().permissions.always_ask);
    assert!(w.has_button(words::ASKS_EVERY));
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.button("สิทธิ์การทำงาน");
    assert!(w.says_it(words::ASKS_REQUIRED));
}

#[test]
fn full_access_keeps_the_active_task_visible_in_compact_chat() {
    use waja_protocol::PermissionMode;
    for size in [(360., 780.), (760., 390.), (900., 800.)] {
        let mut w = Window::new(size, vec![]);
        w.rt.update(|s, _| s.voice.available = true);
        let slot = w.begin("a1");
        w.act(Action::SetPermission(PermissionMode::Bypass));
        w.settle();
        assert!(w.has_button("Auto") && !w.chat().unrestricted());
        assert!(w.says_it("งานนี้ใช้ Auto · ข้อความใหม่ใช้ Full access"));
        w.says(slot, DONE);
        w.begin("b2");
        w.types("draft");
        w.settle();
        assert!(w.chat().unrestricted() && w.has_button("Full access"));
        let fits = |w: &Window| {
            let warnings = w.rt.overflow_warnings();
            assert!(warnings.is_empty(), "{size:?}: {warnings:?}");
        };
        fits(&w);
        w.button("Full access");
        assert!(w.has_button("Auto"));
        fits(&w);
    }
}

#[test]
fn the_chat_offers_four_modes_and_goes_back_from_full_access_at_once() {
    use waja_protocol::PermissionMode;
    let mut w = Window::new(WIDE, vec![]);
    w.types("draft");
    w.button("Auto");
    for mode in ["Manual", "Accept edits", "Auto", "Full access"] {
        assert!(w.has_button(mode), "{mode}");
    }
    for gone in ["Plan", "Don’t ask"] {
        assert!(!w.has_button(gone), "{gone}");
    }
    w.button("Full access");
    assert!(!w.rt.state.shell.settings().all_for(PermissionMode::Bypass));
    w.wait(0.5);
    w.button("ยืนยัน");
    assert!(w.rt.state.shell.settings().all_for(PermissionMode::Bypass));
    w.button("Full access");
    w.button("Auto");
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
    assert!(!w.has_button("ยืนยัน"));
    assert_eq!(w.rt.state.shell.draft(None), "draft");
}

#[test]
fn permission_picker_changes_policy_and_requires_bypass_confirmation() {
    use waja_protocol::PermissionMode;
    let mut w = Window::new(WIDE, vec![]);
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
    w.button("Auto");
    assert!(!w.has_button("Learn more") && !w.has_button("อ่านเพิ่มเติม"));
    w.button("Accept edits");
    assert_eq!(
        w.rt.state.shell.settings().permissions.mode,
        PermissionMode::AcceptEdits
    );
    w.button("Accept edits");
    w.button("Full access");
    assert_eq!(
        w.rt.state.shell.settings().permissions.mode,
        PermissionMode::AcceptEdits
    );
    w.button("ยกเลิก");
    w.button("Accept edits");
    w.button("Manual");
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Manual);
}

#[test]
fn permission_picker_is_available_while_running_and_full_access_is_deliberate() {
    use waja_protocol::PermissionMode;
    let (mut w, slot) = Window::working();
    w.types("draft");
    w.button("Auto");
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"pwd"}}"#,
    );
    w.button("Full access");
    assert!(w.says_it("ไฟล์และโฟลเดอร์"));
    assert!(w.says_it("คำสั่งเทอร์มินัล"));
    assert!(w.says_it("อินเทอร์เน็ตและแอปที่เชื่อมต่อ"));
    assert!(w.has_button("ยืนยัน"));
    w.key(Key::Escape);
    w.settle();
    assert!(!w.has_button("ยืนยัน"));
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
    w.button("Auto");
    w.button("Full access");
    w.key(Key::Enter);
    w.settle();
    assert!(!w.has_button("ยืนยัน"));
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
    w.button("Auto");
    w.button("Full access");
    w.wait(0.5);
    w.did();
    w.button("ยืนยัน");
    assert!(w.has_button("Auto"));
    assert!(w.chat().works());
    assert!(w.says_it("งานนี้ใช้ Auto · ข้อความใหม่ใช้ Full access"));
    assert_eq!(w.chat().active_permission(), Some((PermissionMode::Auto, false)));
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Bypass);
    assert!(w.did().iter().all(|e| matches!(e, Effect::Keep(_))));
}

#[test]
fn live_access_dialog_follows_only_the_task_that_opened_it() {
    use waja_protocol::PermissionMode;
    for finished in [false, true] {
        let mut w = Window::new(WIDE, vec![]);
        w.types("verify");
        w.button(words::SEND);
        let slot = w.shown();
        w.says(
            slot,
            r#"{"session":{"id":"a1","protocol":2,"features":["approve","queue","turn_access"]}}"#,
        );
        w.says(slot, TURN);
        w.button("Auto");
        w.button("Full access");
        w.wait(0.5);
        assert!(w.says_it(words::ASKS_LIVE));
        w.did();
        if finished {
            w.says(slot, DONE);
            assert!(!w.has_button("ยืนยัน"));
            assert!(!w.did().iter().any(|e| matches!(
                e,
                Effect::Send {
                    message: ToWaja::TurnAccess { .. },
                    ..
                }
            )));
            assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
            continue;
        }
        w.button("ยืนยัน");
        assert!(w.says_it(words::ASKS_UPDATING));
        assert!(w.has_button("Auto"));
        assert!(!w.has_button("Full access"));
        assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
        let sent = w.did();
        let [
            Effect::Send {
                message:
                    ToWaja::TurnAccess {
                        id,
                        generation: 1,
                        enabled: true,
                    },
                ..
            },
        ] = sent.as_slice()
        else {
            panic!("expected a single live permission request");
        };
        w.says(slot, &format!(r#"{{"reply":{{"id":{id},"code":0,"output":""}}}}"#));
        assert_eq!(w.chat().active_permission(), Some((PermissionMode::Bypass, false)));
        assert!(w.has_button("Full access"));
        assert!(!w.has_button("ยืนยัน"));
        w.button("Full access");
        assert!(w.says_it("งานนี้และข้อความใหม่ใช้ Full access"));
        assert!(w.says_it(words::ASKS_REVOKE));
    }
}

#[test]
fn permission_picker_keeps_the_pending_card_in_its_original_mode() {
    use waja_protocol::PermissionMode;
    let mut w = Window::new(WIDE, vec![]);
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.act(Action::SetPermission(PermissionMode::Manual));
    let slot = w.begin("a1");
    w.types("draft");
    w.button("Manual");
    w.button("Full access");
    assert!(w.says_it("Turn on Full Access?"));
    assert!(w.says_it("Files and folders"));
    assert!(w.says_it("Terminal commands"));
    assert!(w.says_it("Internet and connected apps"));
    w.button("Cancel");
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Manual);
    w.button("Manual");
    w.button("Auto");
    assert!(w.has_button("Manual"));
    assert!(w.says_it("This task uses Manual · New messages use Auto"));
    assert!(w.says_it("Manual"));
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
    w.says(slot, ASK);
    assert_eq!(w.chat().asks[0].answered, None);
    assert_eq!(w.chat().active_permission(), Some((PermissionMode::Manual, false)));
    assert_eq!(w.rt.state.shell.draft(Some(slot)), "draft");
}

#[test]
fn permission_picker_separates_a_pending_full_access_task_from_the_new_auto_default() {
    use waja_protocol::PermissionMode;
    let mut w = Window::new(WIDE, vec![]);
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.act(Action::SetPermission(PermissionMode::Bypass));
    let slot = w.begin("a1");
    w.did();
    w.button("Full access");
    w.button("Auto");
    assert!(w.has_button("Full access"));
    assert!(!w.has_button("Auto"));
    assert!(w.says_it("This task uses Full access · New messages use Auto"));
    assert_eq!(w.chat().active_permission(), Some((PermissionMode::Bypass, false)));
    assert_eq!(w.rt.state.shell.settings().permissions.mode, PermissionMode::Auto);
    w.button("Full access");
    assert!(w.says_it("Full access · This task"));
    assert!(w.says_it("Auto · New messages"));
    assert!(matches!(&w.did()[..], [Effect::Keep(settings)] if settings.permissions.mode == PermissionMode::Auto));
    w.key(Key::Escape);
    w.says(slot, ASK);
    assert_eq!(w.chat().asks[0].answered, None);
    w.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    w.says(slot, DONE);
    assert!(w.has_button("Auto"));
    assert!(!w.has_button("Full access"));
    assert!(!w.says_it("This task uses Full access"));
}

#[test]
fn active_permission_picker_fits_compact_and_low_composers() {
    for size in [(360., 780.), (760., 390.), (1280., 800.)] {
        let mut w = Window::new(size, vec![]);
        w.rt.update(|s, _| s.voice.available = true);
        w.act(Action::SetLanguage(waja_app::language::Language::English));
        w.begin("a1");
        w.types("draft");
        w.settle();
        assert!(w.has_button("Auto"), "{size:?}");
        w.button("Auto");
        assert!(w.has_button("Manual"));
        w.button("Manual");
        assert!(w.has_button("Auto"));
        assert!(w.says_it("This task uses Auto · New messages use Manual"));
        assert!(w.chat().works());
        w.button("Auto");
        assert!(w.says_it("Auto · This task"));
        assert!(w.says_it("Manual · New messages"));
        assert!(
            w.rt.overflow_warnings().is_empty(),
            "{size:?}: {:?}",
            w.rt.overflow_warnings()
        );
    }
}

#[test]
fn usage_context_counts_children_checks_and_lead_once_and_copies_only_the_answer() {
    let (mut w, slot) = Window::working();
    w.says(slot,r#"{"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"chat","worker":2,"depth":2,"role":"นักพัฒนา","parent":1,"input":100,"output":15,"ms":410,"decode_ms":300,"tools":["terminal"]}}}
        {"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"review","worker":2,"depth":2,"role":"นักพัฒนา","parent":1,"input":50,"output":5,"ms":220,"decode_ms":100}}}"#);
    assert!(w.has_button("—"));
    w.says(slot,r#"{"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"chat","input":1000,"output":200,"ms":3200,"decode_ms":2000,"effort":"high","cached":700,"parts":{"catalog":200,"messages":800}}}}
        {"assistant":{"text":"Ready"}}
        {"done":{}}"#);
    assert!(w.says_it("100.0 tok/s"), "{:?}", w.texts());
    w.button("คัดลอกคำตอบ");
    assert!(w.did().iter().any(|e| matches!(e,Effect::Copy(v) if v=="Ready")));
    w.button("1.0k");
    w.models(Ok(r#"{"models":["agilis-1"],"windows":{"agilis-1":10000}}"#));
    for text in [
        "ทีม · รอบล่าสุด",
        "#1 → #2",
        "1,370 tok",
        "170 tok",
        "terminal ×1",
        "50.0 tok/s",
        "10%",
        "70.00%",
    ] {
        assert!(w.says_it(text), "missing {text} {:?}", w.texts());
    }
    assert!(!w.says_it("ตรวจคำตอบ"));
    let agent = w.activity_button("usage-agent-Some(2)");
    w.button(&agent);
    assert!(w.says_it("ตรวจคำตอบ"));
    assert!(w.says_it("ขอใช้เครื่องมือ"));
    w.button("ปิดแผง");
    assert!(!w.has_button("Raw"));
    let name = w.activity_button("usage-1");
    w.button(&name);
    assert!(w.says_it("ทีม · รอบนี้"));
}

#[test]
fn usage_context_replays_separate_answers_without_extrapolating_missing_counters() {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    w.answer(call(&effects,"query chat a1"),Ok(r#"{"chat":{"id":"a1","title":"One","cwd":"/home/me","items":[
      {"user":{"text":"one"}},{"assistant":{"text":"first","worked_ms":2100,"samples":[{"provider":"p","model":"model1","ms":1000,"decode_ms":500,"kind":"chat","input":120,"output":20}]}},
      {"user":{"text":"two"}},{"assistant":{"text":"second","worked_ms":1800,"samples":[{"provider":"p","model":"model2","ms":1100,"decode_ms":700,"kind":"chat"}]}}]}}"#));
    w.settle();
    // in whole seconds, and without a speed that is not known
    for txt in ["model1", "40.0 tok/s", "model2", "2 วินาที"] {
        assert!(w.says_it(txt), "{:?}", w.texts());
    }
    for txt in ["2.1 วินาที", "1.8 วินาที", "— tok/s"] {
        assert!(!w.says_it(txt), "{:?}", w.texts());
    }
    let first = w.activity_button("usage-1");
    w.button(&first);
    assert!(w.says_it("140 tok"));
    w.button("ทั้งแชท");
    assert!(w.says_it("≥140 tok"));
}

const LAST_REQUEST: &str = r#"{"usage":{
    "waja":{"provider":"litellm","model":"agilis-1","kind":"chat","input":20000,"output":10,"ms":900,"decode_ms":500,"cached":15000,
        "parts":{"shell":12000,"system":4000,"messages":2000}},
    "context":[
        {"kind":"shell","tokens":12000,"count":14,"items":[
            {"label":"cargo test","tokens":3000,"at":4},
            {"label":"ls -la","tokens":2000,"at":6},
            {"label":"c3","tokens":900,"at":7},
            {"label":"c4","tokens":800,"at":8},
            {"label":"c5","tokens":700,"at":9},
            {"label":"c6","tokens":600,"at":10},
            {"label":"c7","tokens":500,"at":11},
            {"label":"c8","tokens":400,"at":12},
            {"label":"c9","tokens":300,"at":13},
            {"label":"c10","tokens":200,"at":14}]},
        {"kind":"system","tokens":4000,"count":1,"items":[{"label":"Base prompt","tokens":4000,"at":0}]},
        {"kind":"messages","tokens":2000,"count":2,"items":[{"label":"hello","tokens":1500,"at":3}]}]}}"#;

/// A chat whose last request held a few things, with the page about it open.
fn with_context() -> (Window, Slot) {
    let (mut w, slot) = Window::working();
    w.act(Action::SetLanguage(waja_app::language::Language::English));
    w.says(slot, r#"{"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"chat","input":5000,"output":10,"ms":900,"decode_ms":500,"cached":0,"parts":{"system":4000,"messages":1000}}}}"#);
    let last: String = LAST_REQUEST.lines().map(str::trim).collect();
    w.says(slot, &last);
    w.says(slot, r#"{"assistant":{"text":"Ready"}}"#);
    w.says(slot, DONE);
    w.settle();
    w.button("20k");
    w.models(Ok(r#"{"models":["agilis-1"],"windows":{"agilis-1":100000}}"#));
    (w, slot)
}

#[test]
fn the_page_of_the_context_tells_what_fills_it() {
    let (mut w, _) = with_context();
    for text in [
        "20%",
        "20k / 100k",
        "Cache hit 60.00%",
        "Context used",
        "Added over time",
        "#1 · 5.0k",
        "peak +15k",
        "#2 · 20k",
        "Session",
        "Setup & rules",
        "Unattributed",
    ] {
        assert!(w.says_it(text), "missing {text}: {:?}", w.texts());
    }
    assert!(!w.says_it("cargo test"));
    w.button("Cache");
    assert!(w.says_it("Cache hit rate") && w.says_it("last 75%"));
    w.button("Total");
    assert!(w.says_it("Cumulative growth"));

    let shell = w.activity_button("share-row-shell");
    assert_eq!(shell, "Shell 12k 60%");
    w.rt.click("share-row-shell");
    w.settle();
    assert!(
        w.says_it("cargo test") && w.says_it("c8") && !w.says_it("c9"),
        "{:?}",
        w.texts()
    );
    w.button("Show 2 more");
    assert!(w.says_it("c10") && !w.has_button("Show 2 more"));
    assert!(w.has_button("Largest 10 of 14 · View all in Raw"));
    // its tile picks it out as well, and lets it go again
    w.rt.click("share-tile-shell");
    w.settle();
    assert!(!w.says_it("cargo test"));
    w.rt.click("share-row-rest");
    w.settle();
    assert!(w.says_it("The model counts tokens in its own way"));
}

#[test]
fn a_part_of_the_context_opens_the_request_at_its_piece() {
    let (mut w, slot) = with_context();
    w.did();
    w.rt.click("share-row-shell");
    w.settle();
    w.button("cargo test 3.0k");
    let asked = w.did();
    let index = r#"{"context":{"id":"a1","pieces":[
        {"slot":"system","wire":"system","role":"system","kind":"system","title":"Base prompt","tokens":4000,"size":16000},
        {"slot":"tools","wire":"tools[0]","role":"tools","kind":"catalog","title":"terminal","tokens":300,"size":1050},
        {"slot":"tools","wire":"tools[1]","role":"tools","kind":"catalog","title":"read","tokens":200,"size":700},
        {"slot":"messages","wire":"messages[1]","role":"user","kind":"messages","title":"hello","tokens":1500,"size":6000},
        {"slot":"messages","wire":"messages[2].call","role":"assistant","kind":"shell","title":"cargo test","tokens":3000,"size":10500}]}}"#;
    w.answer(call(&asked, "query context a1"), Ok(index));
    w.settle();
    assert!(w.says_it("Raw context") && w.says_it("Loading…"));
    assert!(
        w.says_it("5 parts · ~9.0k") && w.says_it("messages[2].call · ~3,000 tok"),
        "{:?}",
        w.texts()
    );
    let text = r#"{"piece":{"at":4,"text":"{\"command\":\"cargo test\"}","output":"ok. 12 passed"}}"#;
    w.answer(call(&asked, "query context a1 4"), Ok(text));
    w.settle();
    assert!(w.says_it("\"command\": \"cargo test\"") && w.says_it("ok. 12 passed"));
    w.button("Output");
    assert!(!w.says_it("\"command\""));
    w.button("Copy this part");
    assert!(
        w.did()
            .iter()
            .any(|e| matches!(e, Effect::Copy(v) if v == "ok. 12 passed"))
    );

    // a piece that was not read yet is asked for, and one that was is not
    w.button("Previous part");
    let asked = w.did();
    assert!(w.says_it("messages[1] · ~1,500 tok"));
    w.answer(call(&asked, "query context a1 3"), Err("It is gone."));
    w.settle();
    assert!(w.says_it("It is gone."));
    w.button("Next part");
    assert!(w.did().is_empty() && w.says_it("ok. 12 passed"));
    w.button("Tools");
    assert!(w.says_it("Tools  2") && !w.says_it("Messages  2"));

    // after another request everything is asked for again
    w.key(Key::Escape);
    w.settle();
    assert!(!w.says_it("Raw context") && w.has_button("Raw"));
    w.says(slot, r#"{"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"chat","input":21000,"output":1,"ms":9,"decode_ms":5},"context":[]}}"#);
    w.settle();
    w.did();
    w.button("Raw");
    let asked = w.did();
    call(&asked, "query context a1");
    call(&asked, "query context a1 0");
}

const DECISION: &str = r#"{"choice":{"id":8,"question":"ส่งออกแบบไหน","multiple":true,"options":[{"label":"PDF","recommended":true,"description":"พร้อมพิมพ์"},{"label":"CSV"},{"label":"JSON"}]}}"#;

fn chosen(w: &mut Window) -> Vec<waja_protocol::Selection> {
    w.did()
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Send {
                message: ToWaja::Choose { id: 8, reply, .. },
                ..
            } => Some(reply),
            _ => None,
        })
        .collect()
}

#[test]
fn choices_are_separate_from_the_composer_and_approval() {
    let (mut w, slot) = Window::working();
    w.types("draft");
    w.says(slot, DECISION);
    assert!(w.says_it(words::WAITS_ANSWER));
    assert!(!w.has("textbox", words::MESSAGE), "it has the place of the field");
    assert!(w.says_it("พร้อมพิมพ์"));
    assert!(!w.has_button(words::ALLOW_ONCE));
    w.key(Key::Text("1".into()));
    w.rt.click("choice-option-3");
    w.settle();
    assert!(chosen(&mut w).is_empty());
    w.rt.click("choice-input");
    w.types_anywhere("2");
    w.types_anywhere(" copies");
    w.key(Key::Enter);
    assert_eq!(
        chosen(&mut w),
        vec![waja_protocol::Selection {
            selected: vec![1, 3],
            text: "2 copies".into(),
            skip: false
        }]
    );
    w.says(slot, r#"{"chosen":{"id":8}}"#);
    assert_eq!(w.chat().draft, "draft");
    assert!(!w.says_it(words::WAITS_ANSWER) && field_has_keys(&w));
}

/// The call of a question, and what came of it.
fn asked(id: u64, state: &str, output: &str) -> String {
    let name = |of: &str| format!(r#"{{"step":{{"id":{id},"state":"{of}""#);
    let begins = format!(r#"{},"tool":"ask_user","text":"ส่งออกแบบไหน"}}}}"#, name("running"));
    if state == "running" {
        return begins;
    }
    let output = output.replace('"', "\\\"");
    format!(r#"{begins}{}{},"output":"{output}"}}}}"#, '\n', name(state))
}

#[test]
fn an_answered_question_stands_by_itself_above_its_answer() {
    let (mut w, slot) = Window::working();
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}"#,
    );
    w.says(slot, r#"{"step":{"id":1,"state":"ok","output":"a.csv"}}"#);
    w.says(slot, &asked(2, "running", ""));
    w.says(slot, DECISION);
    let head = |w: &Window| w.activity_button("tools-");
    assert_eq!(head(&w), "เรียกใช้ 1 คำสั่ง", "the question is not among what was done");
    let question = format!("{} {}", words::QUESTIONS, words::answered_questions(1));
    assert!(!w.has_button(&question), "the panel asks it");
    w.says(slot, r#"{"chosen":{"id":8}}"#);
    w.says(slot, &asked(2, "ok", r#"{"selected":["PDF","CSV"],"text":"2 ชุด"}"#));
    assert_eq!(head(&w), "เรียกใช้ 1 คำสั่ง");
    let answer = "PDF, CSV, 2 ชุด";
    assert!(w.has_button(&question) && w.says_it("ส่งออกแบบไหน"));
    assert!(w.place("ส่งออกแบบไหน")[1] < w.place(answer)[1]);
    w.button(&question);
    assert!(!w.says_it(answer) && !w.says_it("ส่งออกแบบไหน"), "folded");
    w.button(&question);
    assert!(w.says_it(answer));
}

#[test]
fn a_question_without_an_answer_says_what_became_of_it() {
    let (mut w, slot) = Window::working();
    w.says(slot, &asked(1, "ok", r#"{"selected":[],"text":""}"#));
    assert!(w.says_it(words::NO_ANSWER));
    let skipped = waja_protocol::Reply::Skipped.output();
    w.says(slot, &asked(2, "ok", &skipped));
    assert!(w.says_it(words::QUESTION_SKIPPED) && !w.says_it(&skipped));
    // one that went wrong is told as any other step
    w.says(slot, &asked(3, "stopped", ""));
    let told = format!("{} ส่งออกแบบไหน {}", words::QUESTIONS, words::STEP_STOPPED);
    assert!(w.has_button(&told), "{:?}", w.texts());
}

#[test]
fn choices_use_the_number_row_on_a_thai_keyboard_except_while_typing() {
    let (mut w, slot) = Window::working();
    w.says(slot, DECISION);
    let thai_three = || KeyEvent {
        key: Key::Text("_".into()),
        mods: Mods::default(),
    };
    w.rt.key_with(thai_three(), rune::PhysicalKeyCode::Digit3, Some('_'));
    w.settle();
    w.rt.click("choice-input");
    w.settle();
    w.rt.key_with(thai_three(), rune::PhysicalKeyCode::Digit3, Some('_'));
    w.settle();
    w.key(Key::Enter);
    assert_eq!(
        chosen(&mut w),
        vec![waja_protocol::Selection {
            selected: vec![3],
            text: "_".into(),
            skip: false,
        }]
    );
}

#[test]
fn choices_support_one_option_free_text_and_skipping_without_a_default() {
    let (mut w, slot) = Window::working();
    for step in 0..3 {
        w.says(slot, &DECISION.replace("\"multiple\":true", "\"multiple\":false"));
        let mut expected = waja_protocol::Selection::default();
        match step {
            // a press on the only answer sends it
            0 => {
                w.rt.click("choice-option-2");
                expected.selected = vec![2];
            }
            1 => {
                w.rt.click("choice-input");
                w.types_anywhere("ตัวเลือกอื่น");
                expected.text = "ตัวเลือกอื่น".into();
            }
            _ => expected.skip = true,
        }
        w.settle();
        if expected.selected.is_empty() {
            assert!(chosen(&mut w).is_empty());
            w.rt.click(if expected.skip { "choice-skip" } else { "choice-send" });
            w.settle();
        }
        assert_eq!(chosen(&mut w), vec![expected]);
        w.says(slot, r#"{"chosen":{"id":8}}"#);
    }
}

#[test]
fn project_plus_opens_a_clean_composer_in_the_exact_folder() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "First", "/work/Alpha", false),
            item("b", "Second", "/other/Alpha", false),
        ],
    );
    w.types("keep this draft");
    w.rt.click("new-project-chat-/work/Alpha");
    w.settle();
    assert_eq!(w.chat().cwd, "/work/Alpha");
    assert!(field_has_keys(&w) && w.chat().draft.is_empty());
    assert!(w.rt.file_dialog().is_none());
    assert!(
        w.rt.state
            .shell
            .unlisted()
            .iter()
            .any(|c| c.cwd == FOLDER && c.draft == "keep this draft")
    );
    w.types("first project");
    let first = w.shown();
    w.rt.click("new-project-chat-/other/Alpha");
    w.settle();
    assert_ne!(w.shown(), first);
    assert_eq!(w.rt.state.shell.draft(Some(first)), "first project");
    assert_eq!(w.chat().cwd, "/other/Alpha");
    assert!(w.chat().draft.is_empty());
    w.types("hello");
    w.key(Key::Enter);
    w.settle();
    assert!(brief(&w.did()).contains(&"open new in /other/Alpha".to_string()));
}

#[test]
fn a_folded_project_can_start_a_chat_in_either_sidebar_layout() {
    for size in [WIDE, (360., 720.)] {
        let mut w = Window::new(size, vec![item("a", "First", "/work/Alpha", false)]);
        if size != WIDE {
            w.button(words::ALL_CHATS);
        }
        w.button("Alpha");
        assert!(!w.says_it("First"));
        w.button("แชทใหม่ในโปรเจกต์ · Alpha");
        assert_eq!(w.chat().cwd, "/work/Alpha");
        assert!(field_has_keys(&w));
        if size != WIDE {
            w.button(words::ALL_CHATS);
        }
        assert!(w.says_it("First"));
    }
}

#[test]
fn projects_group_by_folder_and_restore_recency_order() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "First", "/work/Alpha", false),
            item("b", "Second", FOLDER, false),
            item("c", "Third", "/work/Alpha", false),
        ],
    );
    assert!(w.place("Third")[1] < w.place("Second")[1]);
    w.button("Alpha");
    assert!(!w.says_it("First") && !w.says_it("Third") && w.says_it("Second"));
    w.button("Alpha");
    assert!(w.says_it("First"));
    w.rt.click("group-chats");
    w.settle();
    assert!(!w.says_it("Alpha") && w.place("Second")[1] < w.place("Third")[1]);
    w.press("option", "Second");
    assert_eq!(w.chat().id.as_deref(), Some("b"));
}

#[test]
fn choices_follow_the_chat_and_disappear_when_the_turn_stops() {
    let (mut w, slot) = Window::working();
    w.says(slot, DECISION);
    w.rt.click("choice-option-2");
    w.settle();
    w.rt.click("choice-input");
    w.types_anywhere("keep this");
    w.button(&words::needs(1));
    assert!(w.says_it("ส่งออกแบบไหน"));
    w.act(Action::Show { slot });
    w.settle();
    w.rt.click("choice-send");
    w.settle();
    assert_eq!(
        chosen(&mut w),
        vec![waja_protocol::Selection {
            selected: vec![2],
            text: "keep this".into(),
            skip: false
        }]
    );
    w.says(slot, r#"{"chosen":{"id":8}}"#);
    w.says(slot, DECISION);
    w.act(Action::Stop { slot });
    w.says(slot, DONE);
    assert!(!w.says_it("ส่งออกแบบไหน") && !w.says_it(words::WAITS_ANSWER));
    assert!(chosen(&mut w).is_empty());
}

fn one() -> String {
    DECISION.replace("\"multiple\":true", "\"multiple\":false")
}

fn picks(selected: &[u64], text: &str) -> Vec<waja_protocol::Selection> {
    vec![waja_protocol::Selection {
        selected: selected.to_vec(),
        text: text.into(),
        skip: false,
    }]
}

/// The arrows, Enter and the letters answer a question without a pointer.
#[test]
fn choices_are_answered_with_the_keyboard() {
    // down to the second answer, and Enter sends it
    let (mut w, slot) = Window::working();
    w.types("draft");
    w.says(slot, &one());
    assert!(w.focused().contains("choices-"), "{}", w.focused());
    w.key(Key::Down);
    w.key(Key::Enter);
    w.settle();
    assert_eq!(chosen(&mut w), picks(&[2], ""));
    // a letter goes to the field, and below the last answer is the field too
    let (mut w, slot) = Window::working();
    w.says(slot, &one());
    w.types_anywhere("x");
    w.types_anywhere("y");
    assert!(w.focused().contains("choice-input"), "{}", w.focused());
    w.key(Key::Up);
    assert!(w.focused().contains("choices-"), "{}", w.focused());
    w.key(Key::Down);
    w.key(Key::Enter);
    w.settle();
    assert_eq!(chosen(&mut w), picks(&[], "xy"));
    // with many, Space picks and Enter sends
    let (mut w, slot) = Window::working();
    w.says(slot, DECISION);
    w.key(Key::Text(" ".into()));
    w.key(Key::End);
    w.key(Key::Text(" ".into()));
    assert!(chosen(&mut w).is_empty());
    w.key(Key::Enter);
    assert_eq!(chosen(&mut w), picks(&[1, 3], ""));
    // Escape skips it, and does not stop the work
    let (mut w, slot) = Window::working();
    w.says(slot, &one());
    w.key(Key::Escape);
    let skipped = waja_protocol::Selection {
        skip: true,
        ..Default::default()
    };
    assert_eq!(chosen(&mut w), vec![skipped]);
}

/// What was typed for the chat may still be under way when a question comes.
#[test]
fn a_choice_that_has_just_come_takes_no_key() {
    let (mut w, slot) = Window::working();
    w.types("draft");
    let what = Incoming::Message(decode_from(&one()).unwrap());
    w.on(Event::Incoming { slot, what });
    w.wait(0.1);
    w.key(Key::Enter);
    w.key(Key::Text("1".into()));
    w.wait(0.4);
    assert!(chosen(&mut w).is_empty());
    w.wait(0.5);
    w.key(Key::Text("1".into()));
    w.settle();
    assert_eq!(chosen(&mut w), picks(&[1], ""));
}

/// A single answer is seen before it goes out, and typing takes it back.
#[test]
fn a_single_choice_can_be_taken_back_at_once() {
    let (mut w, slot) = Window::working();
    w.says(slot, &one());
    w.rt.click("choice-option-1");
    w.frame();
    assert!(chosen(&mut w).is_empty());
    w.rt.click("choice-input");
    w.settle();
    assert!(chosen(&mut w).is_empty());
    w.types_anywhere("else");
    w.key(Key::Enter);
    assert_eq!(chosen(&mut w), picks(&[], "else"));
}

#[test]
fn a_question_can_be_folded_and_says_what_is_missing() {
    let (mut w, slot) = Window::working();
    w.says(slot, DECISION);
    w.rt.click("choice-send");
    w.settle();
    assert!(w.has("alert", words::ANSWER_FIRST) || w.says_it(words::ANSWER_FIRST));
    assert!(chosen(&mut w).is_empty());
    // the button that folds comes with the pointer
    let [x, y, _, h] = w.place("ส่งออกแบบไหน");
    w.rt.pointer_move(x + 4.0, y + h / 2.0);
    w.settle();
    w.button(words::FOLD_QUESTION);
    assert!(w.says_it("ส่งออกแบบไหน") && !w.says_it("CSV"));
    w.button(words::UNFOLD_QUESTION);
    assert!(w.says_it("CSV") && !w.has_button(words::UNFOLD_QUESTION));
    w.rt.click("choice-option-2");
    w.settle();
    assert!(!w.says_it(words::ANSWER_FIRST));
    w.rt.click("choice-send");
    w.settle();
    assert_eq!(chosen(&mut w), picks(&[2], ""));
}

// ---- several questions at once ----

const SEVERAL: &str = r#"{"choice":{"id":9,"question":"ไฟล์แบบไหน","multiple":false,"options":[{"label":"Markdown"},{"label":"PDF"}],"more":[
    {"question":"ใส่อะไรบ้าง","multiple":true,"options":[{"label":"กราฟ"},{"label":"ตาราง"},{"label":"สรุป"}]},
    {"question":"ส่งให้ใคร","multiple":false,"options":[{"label":"ทีม"},{"label":"หัวหน้า"}]}]}}"#;

fn several() -> (Window, Slot) {
    let (mut w, slot) = Window::working();
    w.says(slot, &SEVERAL.replace('\n', ""));
    (w, slot)
}

/// What went out for the questions with this number, the answers in the order of the questions.
fn all_chosen(w: &mut Window, question: u64) -> Vec<Vec<waja_protocol::Selection>> {
    let sent = w.did().into_iter().filter_map(|effect| match effect {
        Effect::Send {
            message: ToWaja::Choose { id, reply, more },
            ..
        } if id == question => Some([reply].into_iter().chain(more).collect()),
        _ => None,
    });
    sent.collect()
}

fn unanswered() -> waja_protocol::Selection {
    waja_protocol::Selection {
        skip: true,
        ..Default::default()
    }
}

#[test]
fn several_questions_are_answered_one_after_the_other_and_sent_at_once() {
    let (mut w, _) = several();
    let next = words::NEXT;
    assert!(w.says_it("ไฟล์แบบไหน") && !w.says_it("ใส่อะไรบ้าง"));
    assert!(w.has_button(next) && !w.has_button(words::SEND));
    // the only answer is seen for a moment, and then the next question comes
    w.rt.click("choice-option-2");
    w.settle();
    assert!(w.says_it("ใส่อะไรบ้าง") && !w.says_it("ไฟล์แบบไหน"), "{:?}", w.texts());
    assert!(w.focused().contains("choices-"), "{}", w.focused());
    w.rt.click("choice-option-1");
    w.rt.click("choice-option-3");
    w.rt.click("choice-input");
    w.types_anywhere("แผนที่");
    w.button(next);
    assert!(w.says_it("ส่งให้ใคร") && !w.says_it("แผนที่"));
    assert!(w.has_button(words::SEND) && !w.has_button(next));
    assert!(all_chosen(&mut w, 9).is_empty());
    // one of several may stay without an answer
    w.button(words::SEND);
    let sent = [picks(&[2], ""), picks(&[1, 3], "แผนที่"), vec![unanswered()]].concat();
    assert_eq!(all_chosen(&mut w, 9), [sent]);
}

#[test]
fn a_mark_for_each_question_leads_back_to_it_with_its_answer() {
    let (mut w, _) = several();
    let mark = words::question_number;
    for n in 1..=3 {
        assert!(w.has_button(&mark(n)), "{n}");
    }
    w.rt.click("choice-option-1");
    w.settle();
    w.button(&mark(3));
    assert!(w.says_it("ส่งให้ใคร"));
    w.rt.click("choice-input");
    w.types_anywhere("ลูกค้า");
    // back with the keys, from the field and from the list
    crate::clipboard::chord(&mut w.rt, '[');
    w.settle();
    assert!(w.says_it("ใส่อะไรบ้าง") && w.focused().contains("choices-"));
    crate::clipboard::chord(&mut w.rt, '[');
    w.settle();
    assert!(w.says_it("ไฟล์แบบไหน"));
    let picked = w.rt.find_all_by_role("option", "Markdown");
    assert_eq!(picked.len(), 1);
    crate::clipboard::chord(&mut w.rt, '[');
    w.settle();
    assert!(w.says_it("ไฟล์แบบไหน"), "there is none before the first");
    // what was typed is there again, and the keyboard is with it
    w.button(&mark(3));
    assert!(w.focused().contains("choice-input"), "{}", w.focused());
    w.key(Key::Enter);
    let sent = [picks(&[1], ""), vec![unanswered()], picks(&[], "ลูกค้า")].concat();
    assert_eq!(all_chosen(&mut w, 9), [sent]);
}

#[test]
fn several_questions_are_skipped_together_and_fold_with_the_keyboard() {
    let (mut w, slot) = several();
    w.rt.click("choice-option-1");
    w.settle();
    // a press beside the question folds it: the marks stand where the button is
    let [x, y, _, h] = w.place("ใส่อะไรบ้าง");
    w.rt.pointer_down(x - 5.0, y + h / 2.0);
    w.rt.pointer_up(x - 5.0, y + h / 2.0);
    w.settle();
    assert!(w.says_it("ใส่อะไรบ้าง") && !w.says_it("ตาราง"));
    w.button(&words::question_number(3));
    assert!(w.says_it("ส่งให้ใคร") && !w.says_it("หัวหน้า"), "it stays folded");
    w.button(words::UNFOLD_QUESTION);
    assert!(w.says_it("หัวหน้า"));
    // the keyboard reaches the button behind the marks
    let back = Mods {
        shift: true,
        ..Mods::default()
    };
    for place in [
        "choice-skip",
        "choice-mark-3",
        "choice-mark-2",
        "choice-mark-1",
        "choice-fold",
    ] {
        w.key_with(Key::Tab, back);
        assert!(w.focused().contains(place), "{place}: {}", w.focused());
    }
    w.key(Key::Enter);
    w.settle();
    assert!(!w.says_it("หัวหน้า"));
    w.key(Key::Escape);
    assert_eq!(all_chosen(&mut w, 9), [vec![unanswered()]]);
    w.says(slot, r#"{"chosen":{"id":9}}"#);
    assert!(field_has_keys(&w));
}

/// More questions than marks have room for.
#[test]
fn many_questions_have_a_counter_instead_of_marks() {
    let question = |n| format!(r#"{{"question":"ข้อที่ {n}","options":[{{"label":"A"}},{{"label":"B"}}]}}"#);
    let more: Vec<String> = (2..=9).map(question).collect();
    let first = question(1).replacen('{', r#"{"id":9,"#, 1);
    let first = first.strip_suffix('}').unwrap();
    let (mut w, slot) = Window::working();
    w.says(slot, &format!(r#"{{"choice":{first},"more":[{}]}}}}"#, more.join(",")));
    assert!(w.says_it("1 / 9") && !w.has_button(&words::question_number(1)));
    w.button(words::QUESTION_AFTER);
    assert!(w.says_it("ข้อที่ 2") && w.says_it("2 / 9"));
    w.button(words::QUESTION_BEFORE);
    assert!(w.says_it("ข้อที่ 1") && w.says_it("1 / 9"));
}

#[test]
fn several_answers_stand_below_each_other_each_under_its_question() {
    let (mut w, slot) = Window::working();
    let output = r#"[{"question":"ส่งออกแบบไหน","selected":["PDF"],"text":""},{"question":"ใส่อะไรบ้าง","selected":["กราฟ","ตาราง"],"text":"แผนที่"},{"question":"ส่งให้ใคร","selected":[],"text":""}]"#;
    w.says(slot, &asked(2, "ok", output));
    assert!(w.has_button(&format!("{} {}", words::QUESTIONS, words::answered_questions(3))));
    let order = [
        "ส่งออกแบบไหน",
        "PDF",
        "ใส่อะไรบ้าง",
        "กราฟ, ตาราง, แผนที่",
        "ส่งให้ใคร",
        words::NO_ANSWER,
    ];
    let tops: Vec<f32> = order.iter().map(|text| w.place(text)[1]).collect();
    assert!(tops.is_sorted_by(|a, b| a < b), "{tops:?}");
}

#[test]
fn the_page_of_what_waits_shows_all_that_is_asked_at_once() {
    let (mut w, _) = several();
    w.button(&words::needs(1));
    for question in ["ไฟล์แบบไหน", "ใส่อะไรบ้าง", "ส่งให้ใคร"]
    {
        assert!(w.says_it(question), "{question}");
    }
}

#[test]
fn context_threshold_is_set_in_the_settings_and_applies_to_the_next_request() {
    let (mut w, slot) = Window::working();
    w.says(slot,r#"{"usage":{"waja":{"provider":"litellm","model":"agilis-1","kind":"chat","input":1000,"output":200,"ms":3200,"decode_ms":2000}}}
        {"assistant":{"text":"Ready"}}
        {"done":{}}"#);
    w.button("1.0k");
    w.models(Ok(r#"{"models":["agilis-1"],"windows":{"agilis-1":10000}}"#));
    assert!(w.says_it("1.0k / 10k"), "{:?}", w.texts());
    assert!(!w.says_it("ย่ออัตโนมัติเมื่อถึง"));
    assert!(!w.has_button("เพิ่มเกณฑ์การย่อบริบท"));
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.button("เพิ่มเกณฑ์การย่อบริบท");
    assert_eq!(w.rt.state.shell.settings().compact_at, Some(86));
    w.act(Action::Show { slot });
    w.settle();
    w.types("ทดสอบ");
    w.button(words::SEND);
    assert!(
        w.did()
            .iter()
            .any(|e| matches!(e,Effect::Send{message:ToWaja::Message{compose,..},..} if compose.compact_at==Some(86)))
    );
}

#[test]
fn manual_compaction_preserves_the_draft() {
    let (mut w, slot) = Window::working();
    assert!(!w.rt.state.shell.can_compact(slot));
    w.says(
        slot,
        r#"{"assistant":{"text":"ตอบได้แล้ว"}}
        {"done":{}}"#,
    );
    w.did();
    w.types("เก็บร่าง");
    w.button("เพิ่มเครื่องมือ");
    assert!(!w.has_button("เพิ่มเกณฑ์การย่อบริบท"));
    w.press("menuitem", "ย่อบริบท");
    assert!(w.did().iter().any(|e| matches!(
        e,
        Effect::Send {
            message: ToWaja::Compact { .. },
            ..
        }
    )));
    w.says(
        slot,
        r#"{"turn":{"why":"compact"}}
        {"compaction":{"state":"running"}}"#,
    );
    assert!(w.says_it("กำลังย่อบริบท"));
    assert!(!w.rt.state.shell.can_compact(slot));
    w.says(
        slot,
        r#"{"compaction":{"state":"completed"}}
        {"done":{}}"#,
    );
    assert!(w.says_it("ย่อบริบทแล้ว") && !w.says_it("ย่อบริบทอัตโนมัติแล้ว"));
    assert!(w.says_it("ตอบได้แล้ว"));
    assert!(!w.rt.state.shell.can_compact(slot));
    assert_eq!(w.rt.state.shell.draft(Some(slot)), "เก็บร่าง");
    w.button(words::SEND);
    assert!(w.did().iter().any(|e| matches!(e,Effect::Send{message:ToWaja::Message{text,compose,..},..} if text=="เก็บร่าง" && compose.compact_at.is_none())));
}

#[test]
fn compaction_status_is_replaced_and_stays_in_the_chat() {
    let (mut w, slot) = Window::working();
    w.says(slot, r#"{"compaction":{"state":"running"}}"#);
    assert!(w.says_it("กำลังย่อบริบท"));
    assert!(!w.says_it("ย่อบริบทอัตโนมัติแล้ว"));
    w.says(
        slot,
        r#"{"compaction":{"state":"completed"}}
        {"step":{"id":1,"state":"running","tool":"terminal","text":"pwd"}}
        {"step":{"id":1,"state":"ok","output":"/home"}}
        {"assistant":{"text":"ตอบได้แล้ว"}}
        {"done":{}}"#,
    );
    assert!(!w.says_it("กำลังย่อบริบท"));
    assert!(w.says_it("ย่อบริบทอัตโนมัติแล้ว"));
    assert!(w.says_it("ตอบได้แล้ว"));
}

#[test]
fn failed_or_stopped_compaction_does_not_claim_success() {
    for end in [
        r#"{"compaction":{"state":"failed"}}"#,
        r#"{"error":{"text":"interrupted"}}"#,
    ] {
        let (mut w, slot) = Window::working();
        w.says(slot, r#"{"compaction":{"state":"running"}}"#);
        w.says(slot, end);
        assert!(!w.says_it("กำลังย่อบริบท"));
        assert!(!w.says_it("ย่อบริบทอัตโนมัติแล้ว"));
    }
}

#[path = "window_live.rs"]
mod live;

fn hover_without_popup(w: &mut Window, (x, y): (f32, f32)) {
    w.rt.pointer_move(x, y);
    w.settle();
    assert!(w.rt.help_tooltip().is_none());
    assert!(w.rt.find("chat-preview").is_none());
}

#[test]
fn sidebar_hover_and_mixed_pins_leave_the_current_draft_alone() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "First", "/work/Alpha", false),
            item("b", "Second", "/other/Alpha", false),
        ],
    );
    w.types("keep this draft");
    let hover = |w: &mut Window| {
        let [x, y, _, _] = w.place("Second");
        hover_without_popup(w, (x + 5., y + 6.));
    };
    hover(&mut w);
    assert!(!w.says_it("/other/Alpha"));
    let [x, y, _, _] = w.rt.find_by_role("button", "ปักหมุดแชท · Second").unwrap().rect;
    hover_without_popup(&mut w, (x + 16., y + 16.));
    w.rt.click("pin-chat-b");
    w.settle();
    assert!(w.place("Second")[1] < w.place("โปรเจกต์")[1]);
    w.rt.click("pin-project-/work/Alpha");
    w.settle();
    assert!(w.place("ปักหมุดไว้")[1] < w.place("Alpha")[1]);
    assert!(w.place("Alpha")[1] < w.place("Second")[1]);
    assert_eq!(w.rt.state.shell.draft(None), "keep this draft");
    hover(&mut w);
    w.rt.click("pin-chat-b");
    w.settle();
    w.rt.click("pin-project-/work/Alpha");
    w.settle();
    assert!(!w.says_it("ปักหมุดไว้"));
    assert!(w.place("First")[1] < w.place("Second")[1]);
}

#[test]
fn sidebar_project_rows_and_actions_have_no_hover_popups() {
    let mut w = Window::new(WIDE, vec![item("a", "One", "/work/Alpha", false)]);
    let [x, y, _, _] = w.place("Alpha");
    hover_without_popup(&mut w, (x + 4., y + 6.));
    for key in ["new-project-chat-/work/Alpha", "pin-project-/work/Alpha"] {
        let button = w.rt.find(key).unwrap();
        hover_without_popup(&mut w, button);
    }
    w.rt.click("pin-project-/work/Alpha");
    w.settle();
    let [x, y, _, _] = w.place("Alpha");
    assert!(y < w.place("โปรเจกต์")[1]);
    hover_without_popup(&mut w, (x + 4., y + 6.));
    let unpin = w.rt.find("pin-project-/work/Alpha").unwrap();
    hover_without_popup(&mut w, unpin);
}

#[test]
fn sidebar_project_options_sort_filter_and_collapse() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "Zebra", "/work/Alpha", false),
            item("b", "Apple", "/work/Alpha", true),
        ],
    );
    w.button("ตัวเลือกโปรเจกต์");
    w.press("menuitem", "เรียงแชทตาม");
    w.press("menuitemradio", words::NAME);
    assert!(w.place("Apple")[1] < w.place("Zebra")[1]);
    w.button("ตัวเลือกโปรเจกต์");
    w.press("menuitem", "กรองตาม");
    w.press("menuitemradio", words::IN_TERMINAL);
    assert!(w.says_it("Apple") && !w.says_it("Zebra"));
    w.button("ตัวเลือกโปรเจกต์");
    w.press("menuitem", "พับทุกโปรเจกต์");
    assert!(!w.says_it("Apple"));
    w.button("ตัวเลือกโปรเจกต์");
    w.press("menuitem", "ขยายทุกโปรเจกต์");
    assert!(w.says_it("Apple"));
}

#[test]
fn sidebar_close_requires_confirmation_and_chat_menu_can_pin() {
    let mut w = Window::new(WIDE, vec![item("a", "One", FOLDER, false)]);
    w.saved("a", &["user x"]);
    let [x, y, _, _] = w.rt.find_by_role("option", "One").unwrap().rect;
    w.rt.pointer_move(x + 32., y + 13.);
    w.settle();
    let delete = w.rt.find("delete-chat-a").unwrap();
    hover_without_popup(&mut w, delete);
    w.rt.click("delete-chat-a");
    w.settle();
    assert!(w.says_it(words::DELETE_MEANS));
    w.key(Key::Escape);
    w.settle();
    assert!(w.did().is_empty());
    choose(&mut w, "ปักหมุดแชท");
    assert!(w.says_it("ปักหมุดไว้"));
    choose(&mut w, "เลิกปักหมุดแชท");
    assert!(!w.says_it("ปักหมุดไว้"));
}

pub fn sidebar_drag(w: &mut Window, name: &str, target: &str, after: bool, cancel: bool) {
    let [x, y, _, h] = w.place(name);
    let [_, end, _, height] = w.place(target);
    let start = y + h * 0.5;
    let finish = end + height * if after { 0.9 } else { 0.1 };
    let x = x + 6.;
    w.rt.pointer_move(x, start);
    w.settle();
    w.rt.pointer_down(x, start);
    w.rt.pointer_move(x, finish);
    w.settle();
    if cancel {
        w.key(Key::Escape);
    }
    w.rt.pointer_up(x, finish);
    w.settle();
    w.rt.pointer_move(280., 120.);
    w.settle();
}

#[test]
fn sidebar_drag_reorders_projects_and_chats_without_opening_or_moving_them() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "Apple", "/work/Alpha", false),
            item("b", "Blue", "/other/Beta", false),
            item("c", "Cat", "/work/Alpha", false),
        ],
    );
    w.types("still here");
    sidebar_drag(&mut w, "Apple", "Cat", true, false);
    assert!(w.place("Cat")[1] < w.place("Apple")[1]);
    sidebar_drag(&mut w, "Beta", "Alpha", false, false);
    assert!(w.place("Blue")[1] < w.place("Alpha")[1]);
    sidebar_drag(&mut w, "Cat", "Blue", false, false);
    let moved = call(&w.did(), "move c");
    w.answer(moved, Err("Destination unavailable"));
    w.settle();
    assert!(w.place("Cat")[1] > w.place("Alpha")[1]);
    sidebar_drag(&mut w, "Apple", "Cat", false, true);
    assert!(w.place("Cat")[1] < w.place("Apple")[1]);
    assert_eq!(w.rt.state.shell.draft(None), "still here");
    w.button("ตัวเลือกโปรเจกต์");
    w.press("menuitem", "เรียงแชทตาม");
    w.press("menuitemradio", "ล่าสุดก่อน");
    assert!(w.place("Apple")[1] < w.place("Cat")[1]);
    w.button("ตัวเลือกโปรเจกต์");
    w.press("menuitem", "เรียงแชทตาม");
    w.press("menuitemradio", "เรียงเอง");
    assert!(w.place("Cat")[1] < w.place("Apple")[1]);
}

#[test]
fn sidebar_drag_mixes_pinned_folders_and_chats() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "Apple", "/work/Alpha", false),
            item("b", "Blue", "/work/Beta", false),
        ],
    );
    let [x, y, _, _] = w.place("Apple");
    w.rt.pointer_move(x + 4., y + 6.);
    w.settle();
    w.rt.click("pin-chat-a");
    w.settle();
    w.rt.click("pin-project-/work/Beta");
    w.settle();
    assert!(w.place("Beta")[1] < w.place("Apple")[1]);
    sidebar_drag(&mut w, "Apple", "Beta", false, false);
    assert!(w.place("Apple")[1] < w.place("Beta")[1]);
    sidebar_drag(&mut w, "Beta", "Apple", false, false);
    assert!(w.place("Beta")[1] < w.place("Apple")[1]);
    assert!(w.place("Alpha")[1] < w.place("Blue")[1]);
}

#[test]
fn sidebar_drag_onto_a_child_moves_the_entire_project_below_that_group() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "One", "/work/Alpha", false),
            item("b", "Two", "/work/Beta", false),
            item("c", "Three", "/work/Beta", false),
        ],
    );
    let [x, y, _, _] = w.place("Alpha");
    let [_, dest, _, _] = w.place("Two");
    w.rt.pointer_down(x + 8., y + 6.);
    w.rt.pointer_move(x + 8., dest + 8.);
    w.settle();
    w.rt.pointer_move(x + 8., dest + 10.);
    w.settle();
    let line = w
        .all()
        .into_iter()
        .find(|node| node.key.as_deref() == Some("sidebar-insertion"))
        .expect("drop marker");
    assert!(line.rect[1] > w.place("Three")[1]);
    w.rt.pointer_up(x + 8., dest + 10.);
    w.settle();
    assert!(w.place("Three")[1] < w.place("Alpha")[1]);
    assert!(w.place("Alpha")[1] < w.place("One")[1]);
}

#[test]
fn sidebar_drag_between_projects_waits_for_save_and_preserves_empty_destinations() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "Apple", "/work/Alpha", false),
            item("b", "Blue", "/other/Beta", false),
        ],
    );
    w.types("keep this draft");
    sidebar_drag(&mut w, "Apple", "Blue", true, false);
    let effects = w.did();
    let number = call(&effects, "move a");
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Call {what: Call::Move {..},cwd,..} if cwd == "/other/Beta"))
    );
    assert!(w.place("Apple")[1] < w.place("Blue")[1]);
    w.answer(number, Ok(OK));
    w.settle();
    assert!(w.place("Apple")[1] > w.place("Blue")[1]);
    assert_eq!(w.rt.state.shell.list()[0].cwd, "/other/Beta");
    w.button("Alpha");
    sidebar_drag(&mut w, "Apple", "Alpha", false, false);
    let number = call(&w.did(), "move a");
    w.answer(number, Ok(OK));
    w.settle();
    assert!(w.place("Apple")[1] < w.place("Beta")[1]);
    assert_eq!(w.rt.state.shell.list()[0].cwd, "/work/Alpha");
    assert_eq!(w.rt.state.shell.draft(None), "keep this draft");
}

#[test]
fn sidebar_drag_to_first_pin_then_unpin_both_kinds_without_moving_chats() {
    let mut w = Window::new(
        WIDE,
        vec![
            item("a", "Apple", "/work/Alpha", false),
            item("b", "Blue", "/other/Beta", false),
        ],
    );
    sidebar_drag(&mut w, "Apple", "โปรเจกต์", false, true);
    assert!(!w.says_it("ปักหมุดไว้"));
    sidebar_drag(&mut w, "Apple", "โปรเจกต์", false, false);
    assert!(w.place("Apple")[1] < w.place("โปรเจกต์")[1]);
    sidebar_drag(&mut w, "Beta", "Apple", false, false);
    assert!(w.place("Beta")[1] < w.place("Apple")[1]);
    sidebar_drag(&mut w, "Apple", "โปรเจกต์", true, false);
    assert!(w.place("Apple")[1] > w.place("Alpha")[1]);
    sidebar_drag(&mut w, "Beta", "Apple", true, false);
    assert!(!w.says_it("ปักหมุดไว้"));
    assert!(w.place("Beta")[1] > w.place("Apple")[1]);
    assert!(!w.did().iter().any(|e| matches!(
        e,
        Effect::Call {
            what: Call::Move { .. },
            ..
        }
    )));
}

fn browser_chat(task: &str) -> (Window, Slot) {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, _| *s = std::mem::take(s).with_browser(true));
    w.types(task);
    w.key(Key::Enter);
    let slot = w.shown();
    w.says(slot, &session("a1"));
    w.says(slot, TURN);
    (w, slot)
}

#[test]
fn browser_control_correlates_responses_and_refuses_hidden_pages() {
    let (mut w, slot) = browser_chat("เปิดเว็บ https://example.org/");
    let read = r#"{"browser":{"id":8,"action":"read","target":0,"text":""}}"#;
    w.says(slot, read);
    assert_eq!(*w.replies.borrow(), ["web https://example.org/", "browser 1"]);
    w.rt.update(|s, tx| {
        s.browser_reply(99, true, "stale".into(), tx);
        s.browser_reply(1, true, "visible".into(), tx);
        s.browser_reply(1, true, "duplicate".into(), tx);
    });
    let results = |w: &mut Window| {
        w.did()
            .into_iter()
            .filter_map(|e| match e {
                Effect::Send {
                    message: ToWaja::BrowserResult { id, ok, text },
                    ..
                } => Some((id, ok, text)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(results(&mut w), [(8, true, "visible".into())]);
    w.button("ปิดแผง");
    w.says(slot, read);
    assert!(matches!(results(&mut w).as_slice(), [(8, false, _)]));
}

#[test]
fn browser_opens_requested_site_and_clicked_links_in_place() {
    let (mut w, slot) = browser_chat("ช่วยเปิดเว็บ https://example.org/Case?q=Big ให้หน่อย");
    assert_eq!(*w.replies.borrow(), ["web https://example.org/Case?q=Big"]);
    w.says(slot, &answer("[next](https://example.org/b)"));
    w.says(slot, DONE);
    w.press("link", "next");
    assert_eq!(
        *w.replies.borrow(),
        ["web https://example.org/Case?q=Big", "web https://example.org/b"]
    );
    assert!(!w.did().iter().any(|e| matches!(e, Effect::OpenLink(_))));
}

#[test]
fn browser_previews_only_requested_local_servers_once_after_completion() {
    let (mut w, slot) = browser_chat("รันเว็บโปรเจกต์นี้ให้ดู");
    w.says(slot, &answer("Ready [site](http://localhost:5173/MyApp)"));
    assert!(w.replies.borrow().is_empty());
    w.says(slot, DONE);
    assert_eq!(*w.replies.borrow(), ["web http://localhost:5173/MyApp"]);
    w.button("ปิดแผง");
    for task in [
        "do not open http://localhost:8080",
        "explain this URL",
        "open https://bad@example.org/",
    ] {
        let (mut w, slot) = browser_chat(task);
        w.says(slot, &answer("http://localhost:8080"));
        w.says(slot, DONE);
        assert!(w.replies.borrow().is_empty(), "{task}");
    }
    let (mut w, slot) = browser_chat("start the dev server");
    w.says(slot, &answer("http://localhost.attacker.example:3000/"));
    w.says(slot, DONE);
    assert!(w.replies.borrow().is_empty());
}

fn panel_rect(w: &Window, key: &str) -> [f32; 4] {
    w.all()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .rect
}

fn drag_panel(w: &mut Window, key: &str, dx: f32) {
    let [x, y, width, height] = panel_rect(w, key);
    let (x, y) = (x + width / 2., y + height / 2.);
    w.rt.pointer_move(x, y);
    w.rt.pointer_down(x, y);
    w.rt.pointer_move(x + dx, y);
    w.frame();
    w.rt.pointer_up(x + dx, y);
    w.settle();
}

#[test]
fn browser_dividers_clamp_collapse_and_restore_without_touching_the_draft() {
    let mut w = Window::new((1400., 800.), vec![]);
    w.types("draft");
    assert_eq!(panel_rect(&w, "side")[2], 240.);
    drag_panel(&mut w, "resize-sidebar", 60.);
    assert_eq!(panel_rect(&w, "side")[2], 300.);
    drag_panel(&mut w, "resize-sidebar", -100.);
    assert_eq!(panel_rect(&w, "side")[2], 216.);
    w.button("ไฟล์และเบราว์เซอร์");
    w.button("เบราว์เซอร์");
    let width = panel_rect(&w, "right-pane")[2];
    drag_panel(&mut w, "resize-panel", -100.);
    let wide = panel_rect(&w, "right-pane")[2];
    assert!((wide - width - 100.).abs() < 1.);
    w.button("ขยายเต็มหน้าต่าง");
    assert_eq!(panel_rect(&w, "right-pane")[2], 1400.);
    w.key(Key::Escape);
    w.settle();
    assert_eq!(panel_rect(&w, "right-pane")[2], wide);
    w.button("ขยายเต็มหน้าต่าง");
    w.button("กลับไปมุมมองแยก");
    assert_eq!(panel_rect(&w, "right-pane")[2], wide);
    drag_panel(&mut w, "resize-panel", wide - 300.);
    assert_eq!(panel_rect(&w, "right-pane")[2], 360.);
    drag_panel(&mut w, "resize-panel", 260.);
    assert!(!w.has_button("ปิดแผง"));
    drag_panel(&mut w, "resize-sidebar", -170.);
    w.button("แสดงแถบซ้าย");
    assert_eq!(panel_rect(&w, "side")[2], 216.);
    assert_eq!(w.rt.state.shell.draft(None), "draft");
}

#[test]
fn folding_sidebar_with_native_browser_keeps_composer_above_window_bottom() {
    let (width, height) = (1470., 923.);
    let mut w = Window::new((width, height), vec![]);
    w.rt.update(|s, _| *s = std::mem::take(s).desktop(true).with_browser(true));
    w.types("เปิดเว็บ https://example.org/");
    w.key(Key::Enter);
    let slot = w.shown();
    w.says(slot, &session("split-chat"));
    w.says(slot, TURN);
    w.says(slot, r#"{"assistant":{"text":"เปิดเว็บแล้ว"}} "#);
    w.says(slot, DONE);
    let bottom = |w: &Window| {
        let [_, y, _, h] = panel_rect(w, "write");
        y + h
    };
    let before = bottom(&w);
    w.button("ซ่อนแถบซ้าย");
    let after = bottom(&w);
    assert!(
        after <= height && (before - after).abs() <= 1.,
        "{before} -> {after}, height {height}"
    );
    let send = w.rt.find_by_role("button", words::SEND).unwrap();
    assert!(send.visible[3] >= send.rect[3] - 1.);
    w.button("แสดงแถบซ้าย");
    assert!((bottom(&w) - before).abs() <= 1.);
}

#[test]
fn google_search_can_start_before_the_answer_and_shows_what_it_did() {
    let (mut w, slot) = browser_chat("เปิด Google ค้นหา NASA Mars Facts");
    assert_eq!(*w.replies.borrow(), ["web https://www.google.com/"]);
    w.says(
        slot,
        r#"{"browser":{"id":1,"action":"open","target":0,"text":"https://www.google.com.evil.org/"}}"#,
    );
    assert_eq!(w.replies.borrow().len(), 1);
    w.says(
        slot,
        r#"{"browser":{"id":2,"action":"open","target":0,"text":"https://www.google.com"}}"#,
    );
    assert_eq!(w.replies.borrow().last().unwrap(), "browser 1");
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"browser","text":"อ่านผลค้นหา"}}
    {"step":{"id":1,"state":"ok","output":"NASA"}}"#,
    );
    w.says(slot, &answer("จบการค้นหา"));
    w.button("ใช้ เบราว์เซอร์");
    assert!(w.says_it("อ่านผลค้นหา"), "{:?}", w.texts());
}

#[test]
fn browser_recognizes_named_sites_and_preserves_loopback_paths() {
    let (mut w, slot) = browser_chat("เปิดเว็บ Google");
    w.says(
        slot,
        &answer("https://google.com.other.org/ [Google](https://www.google.com/)"),
    );
    w.says(slot, DONE);
    assert_eq!(*w.replies.borrow(), ["web https://www.google.com/"]);
    let (w, _) = browser_chat("open localhost:9000/Test");
    assert_eq!(*w.replies.borrow(), ["web http://localhost:9000/Test"]);
    let (w, _) = browser_chat("เปิดเว็บhttps://example.org/Upper");
    assert_eq!(*w.replies.borrow(), ["web https://example.org/Upper"]);
}

#[test]
fn browser_fits_small_windows_and_reopens_the_folded_tab() {
    for width in [720., 900., 1024., 1400.] {
        let mut w = Window::new((width, 620.), vec![]);
        w.button("ไฟล์และเบราว์เซอร์");
        w.button("เบราว์เซอร์");
        let rect = panel_rect(&w, "right-pane");
        // a sheet beside the chat, or the whole narrow window
        let edge = if width >= 900. { 8. } else { 0. };
        assert!(rect[2] >= 360. && (rect[0] + rect[2] - (width - edge)).abs() < 1.);
        if width >= 900. {
            drag_panel(&mut w, "resize-panel", rect[2] - 110.);
            w.button("ไฟล์และเบราว์เซอร์");
            assert_eq!(panel_rect(&w, "right-pane")[2], rect[2]);
            assert!(w.has_button("เปิดในเบราว์เซอร์"));
        }
        w.button("ขยายเต็มหน้าต่าง");
        assert_eq!(panel_rect(&w, "right-pane")[2], width);
        w.button("ปิดแผง");
        assert!(w.has_button("ไฟล์และเบราว์เซอร์"));
    }
}

fn new_release() -> Option<waja_app::views::updates::Release> {
    waja_app::views::updates::Release::new(
        "v99.10.0",
        "### Improvements\n- Faster tabs",
        Some(&format!("sha256:{}", "a".repeat(64))),
    )
}

#[test]
fn updates_install_only_on_press_and_retry_after_failure() {
    use waja_app::views::updates::{Release, VERSION};
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, tx| {
        s.enable_updates(tx);
        s.enable_updates(tx);
    });
    w.settle();
    assert_eq!(w.replies.borrow().as_slice(), ["check-release"]);
    assert!(!w.has_button("อัปเดต"));
    w.button("เกี่ยวกับ Waja");
    assert!(w.says_it(&format!("เวอร์ชัน {VERSION}")));
    w.rt.update(|s, _| s.release_checked(Release::new(VERSION, "Changes", None)));
    w.settle();
    assert!(w.says_it("Waja เป็นเวอร์ชันล่าสุดแล้ว"));
    assert!(!w.has_button("อัปเดต"));
    w.button("ตรวจสอบอัปเดต");
    assert_eq!(w.replies.borrow().len(), 2);
    w.rt.update(|s, _| s.release_checked(None));
    w.settle();
    assert!(w.says_it("ตรวจสอบ GitHub ไม่สำเร็จ ลองอีกครั้ง"));
    w.button("ตรวจสอบอัปเดต");
    w.rt.update(|s, _| s.release_checked(new_release()));
    w.settle();
    w.button("มีอะไรใหม่");
    assert!(w.says_it("Faster tabs"));
    w.button("กลับ");
    w.key(Key::Escape);
    w.settle();
    w.button("อัปเดต");
    assert!(!w.did().iter().any(|e| matches!(e, Effect::OpenLink(_))));
    assert_eq!(w.replies.borrow().last().unwrap(), "install v99.10.0");
    assert!(w.says_it("กำลังดาวน์โหลดจาก GitHub…"));
    assert!(!w.has_button("อัปเดตเป็น 99.10.0"));
    w.rt.update(|s, _| s.verifying_update());
    w.settle();
    assert!(w.says_it("กำลังตรวจสอบไฟล์อัปเดต…"));
    w.rt.update(|s, _| s.update_failed(false));
    w.settle();
    w.button("อัปเดตเป็น 99.10.0");
    assert_eq!(
        w.replies.borrow().iter().filter(|e| e.starts_with("install ")).count(),
        2
    );
    let committed = Rc::new(Cell::new(false));
    let called = committed.clone();
    w.rt.update(move |s, tx| s.update_ready(Box::new(move || called.set(true)), tx));
    assert!(!committed.get());
    w.rt.update(|s, _| s.commit_update());
    assert!(committed.get());
}

#[test]
fn updates_open_from_narrow_settings_but_never_offer_an_unverified_package() {
    use waja_app::views::updates::{Release, VERSION};
    let mut w = Window::new((360., 640.), vec![]);
    w.rt.update(|s, tx| {
        s.enable_updates(tx);
        s.release_checked(Release::new("v99.2.0", "", None));
    });
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.button(&format!("Waja {VERSION}"));
    assert!(!w.has_button("อัปเดตเป็น 99.2.0"));
    assert!(w.says_it("ยังไม่มีไฟล์อัปเดตสำหรับ Mac ที่ตรวจสอบได้"));
    assert_eq!(w.replies.borrow().as_slice(), ["check-release"]);
}

#[test]
fn updates_keep_unsent_input_even_if_typed_during_download() {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, tx| {
        s.enable_updates(tx);
        s.release_checked(new_release());
    });
    w.settle();
    w.button("อัปเดต");
    w.key(Key::Escape);
    w.settle();
    w.types("pending");
    w.rt.update(|s, tx| s.update_ready(Box::new(|| panic!("draft lost")), tx));
    w.settle();
    assert!(w.says_it("รอให้งานจบ ปิดเทอร์มินัล และส่งหรือล้างข้อความร่างก่อนอัปเดต"));
    w.rt.update(|s, _| assert!(!s.shell.ends()));
}

#[test]
fn updates_recheck_terminals_and_cancel_the_handoff_if_a_process_is_running() {
    let (mut w, slot) = Window::working();
    w.says(slot, DONE);
    w.runs.set(SERVER);
    w.did();
    w.rt.update(|s, tx| {
        s.enable_updates(tx);
        s.release_checked(new_release());
    });
    w.settle();
    w.button("อัปเดต");
    w.rt.update(|s, tx| s.update_ready(Box::new(|| panic!("unexpected install")), tx));
    assert_eq!(brief(&w.did()), ["ask quit 0 and what is open"]);
    w.rt.update(|s, _| s.ask_to_quit(0, true, 0));
    w.settle();
    assert!(!w.rt.state.shell.ends());
    assert!(w.has_button("อัปเดตเป็น 99.10.0"));
    w.act(Action::Quit);
    w.rt.update(|s, _| s.commit_update());
}

#[test]
fn desktop_starts_in_system_mode_and_opens_only_bookmark_links() {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, _| *s = std::mem::take(s).desktop(true).with_browser(true));
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.rt.click("settings-appearance");
    w.settle();
    assert!(w.says_it("ตามระบบ"));
    w.rt.click("settings-pairing");
    w.settle();
    w.rt.click("pair-device");
    w.settle();
    w.rt.update(|s, _| s.pairing = window::Pairing::Confirm("1234".into()));
    w.settle();
    w.rt.click("pair-allow");
    w.rt.update(|s, _| s.pairing = window::Pairing::Connected);
    w.settle();
    w.rt.click("pair-device");
    w.settle();
    assert_eq!(*w.replies.borrow(), ["start 1", "accept 1", "stop 2"]);
    w.rt.click("settings-browser");
    w.settle();
    w.rt.click("bookmarks-chrome");
    w.settle();
    assert_eq!(w.replies.borrow().last().unwrap(), "bookmarks chrome");
    w.rt.update(|s, tx| s.browser_reply(0, true, "bookmark file:///tmp/test".into(), tx));
    w.settle();
    assert_eq!(w.rt.state.shell.page(), Page::Setup);
    w.rt.update(|s, tx| s.browser_reply(0, true, "bookmark https://example.org/".into(), tx));
    w.settle();
    assert_eq!(w.rt.state.shell.page(), Page::Chat);
    assert_eq!(w.replies.borrow().last().unwrap(), "web https://example.org/");
}

#[test]
fn pairing_invite_can_be_copied_refreshed_and_revoked_with_escape() {
    for size in [WIDE, (360., 480.)] {
        let mut w = Window::new(size, vec![]);
        w.rt.update(|s, _| *s = std::mem::take(s).desktop(true));
        w.act(Action::Page(Page::Setup));
        w.settle();
        let invite = |s: &mut Screen| {
            s.pairing = window::Pairing::Invite {
                link: "http://192.0.2.10:52460/#0123456789abcdef0123456789abcdef".into(),
                remaining: 287,
            }
        };
        w.rt.update(|s, _| invite(s));
        w.settle();
        w.rt.click("pair-copy");
        w.settle();
        assert!(w.has_button("คัดลอกแล้ว"));
        w.rt.click("pair-refresh");
        w.settle();
        assert!(matches!(w.rt.state.pairing, window::Pairing::Starting));
        w.rt.update(|s, _| invite(s));
        w.settle();
        assert!(w.has_button("คัดลอกลิงก์"));
        w.key(Key::Escape);
        w.settle();
        assert!(matches!(w.rt.state.pairing, window::Pairing::Off));
        assert_eq!(*w.replies.borrow(), ["start 1", "stop 2"]);
        assert_eq!(w.rt.state.shell.page(), Page::Setup);
    }
}

// ---- the places that things have in opencode's desktop app ----

const LARGE: (f32, f32) = (1320.0, 900.0);

impl Window {
    /// Where the thing with this key is.
    fn at(&self, key: &str) -> [f32; 4] {
        let found = self.all().into_iter().find(|e| e.key.as_deref() == Some(key));
        found.unwrap_or_else(|| panic!("no {key}")).rect
    }

    /// The box in which the user writes, without the room around it.
    fn field(&self) -> [f32; 4] {
        let [x, y, w, h] = self.at("write");
        [x + 12.0, y + 8.0, w - 24.0, h - 20.0]
    }
}

fn below([_, y, _, h]: [f32; 4]) -> f32 {
    y + h
}

/// A chat that is higher than the window, so that its end stands above the field.
fn high_chat(last: &str) -> Window {
    let mut w = Window::new(LARGE, vec![item("a1", "One", FOLDER, false)]);
    let mut lines: Vec<String> = (0..40).map(|n| format!("user q{n}\nsaid a{n}")).collect();
    lines.push(format!("user last\nsaid {last}"));
    let lines: Vec<&str> = lines.iter().flat_map(|both| both.split('\n')).collect();
    w.saved("a1", &lines);
    w
}

#[track_caller]
fn about(is: f32, wanted: f32) {
    assert!((is - wanted).abs() < 0.6, "{is} and not {wanted}");
}

/// What a bubble has above and below its words, and the room above the ink of a line.
const IN_BUBBLE: f32 = 8.0;
const IN_WORDS: f32 = 2.7;

#[test]
fn what_was_said_has_the_rhythm_of_opencode() {
    let mut w = Window::new(LARGE, vec![item("a1", "One", FOLDER, false)]);
    w.saved(
        "a1",
        &["user first question", "said first answer", "user second", "said last"],
    );
    let (question, answer) = (w.place("first question"), w.place("first answer"));
    about(answer[1] + IN_WORDS - (below(question) + IN_BUBBLE), 32.0);
    let copy = w.at("copy-answer-1");
    about(copy[1] - below(answer), 8.0);
    about(answer[0] - copy[0], 2.0);
    about(w.place("second")[1] - IN_BUBBLE - below(copy), 32.0);
}

#[test]
fn the_end_of_a_conversation_stands_clear_of_the_field() {
    let w = high_chat("done");
    let copy = w
        .all()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|key| key.starts_with("copy-answer")));
    let copy = copy.map(|e| e.rect).max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
    about(w.field()[1] - below(copy), 76.0);
}

#[test]
fn what_goes_on_stands_a_little_nearer_to_the_field() {
    let mut w = high_chat("done");
    w.types("more");
    w.key(Key::Enter);
    w.settle();
    about(w.field()[1] - below(w.place(words::STARTS)), 71.0);
}

/// Its button would look as if it were for the code alone.
#[test]
fn an_answer_that_ends_with_code_has_its_button_further_down() {
    let mut w = Window::new(LARGE, vec![item("a1", "One", FOLDER, false)]);
    w.saved("a1", &["user q", "said see\n```rust\nlet x = 1;\n```"]);
    let said = w
        .all()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("said"))
        .unwrap()
        .rect;
    about(w.at("copy-answer-1")[1] - below(said), 24.0);
}

#[test]
fn a_wide_table_fits_into_the_conversation() {
    let mut w = Window::new(LARGE, vec![item("a1", "One", FOLDER, false)]);
    let long = "beans that were roasted on the day before they were sold ".repeat(4);
    let table = format!("said | What | Why |\n|---|---|\n| {long} | {long}end |");
    w.saved("a1", &["user first question", &table]);
    let [x, _, wide, _] = w.at("said");
    let cells = w
        .all()
        .into_iter()
        .filter(|e| e.text.as_ref().is_some_and(|text| text.contains("beans")));
    let cells: Vec<[f32; 4]> = cells.map(|e| e.rect).collect();
    assert_eq!(cells.len(), 2);
    for [left, _, w, _] in cells {
        assert!(left >= x && left + w <= x + wide, "{left} {w} in {x} {wide}");
    }
}

#[test]
fn a_new_chat_has_its_field_where_opencode_has_it() {
    let w = Window::new(LARGE, vec![]);
    let [x, y, wide, high] = w.field();
    about(wide, 880.0);
    let name = w.chooser().unwrap();
    about(name.rect[1] - (y + high), 10.0);
    // the folder stands at the end of the same line, and nothing says its name a second time
    let folder = w.place(FOLDER);
    about(folder[1] + folder[3] / 2.0, name.rect[1] + name.rect[3] / 2.0);
    about(folder[0] + folder[2], x + wide - 12.0);
    assert!(
        !w.has("heading", words::NEW_CHAT),
        "the page is empty but for the field"
    );
}

#[test]
fn the_menu_begins_where_that_of_opencode_does() {
    let w = Window::new(LARGE, vec![]);
    about(w.at("new-chat")[1], 58.0);
    let hide = w.rt.find_by_role("button", "ซ่อนแถบซ้าย").unwrap().rect;
    about(hide[1] + hide[3] / 2.0, 32.0);
}

#[test]
fn the_model_stands_out_from_its_provider() {
    let w = Window::new(LARGE, vec![]);
    let ink = |text: &str| {
        let found = w.all().into_iter().find(|e| e.text.as_deref() == Some(text));
        found.and_then(|e| e.text_color).unwrap_or_else(|| panic!("no {text}"))
    };
    let on = waja_app::look::Looks::default();
    let on = &on.of(false).window;
    assert_eq!((ink("litellm"), ink("gpt-5")), (on.faint, on.ink));
}

/// The arrow on the pale button is as solid as on the other.
#[test]
fn the_arrow_can_be_seen_while_there_is_nothing_to_send() {
    let w = Window::new(LARGE, vec![]);
    let send = w.rt.find_by_role("button", words::SEND).unwrap().rect;
    let within = |[x, y, ..]: [f32; 4]| x > send[0] && x < send[0] + send[2] && y > send[1] && y < below(send);
    let arrow = w
        .all()
        .into_iter()
        .find(|e| e.role == "icon" && within(e.rect))
        .unwrap();
    assert_eq!(arrow.text_color.unwrap().a, 1.0);
}

/// While something else goes on there is nothing to be moved.
#[test]
fn only_what_can_take_long_can_go_on_in_the_background() {
    let (mut w, slot) = Window::working();
    assert!(w.says_it(words::WORKS) && !w.says_it(words::THINKS));
    assert!(!w.has_button("ย้ายไปที่พื้นหลัง"));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"read","text":"a.txt"}}"#,
    );
    assert!(!w.has_button("ย้ายไปที่พื้นหลัง"));
    w.says(
        slot,
        r#"{"step":{"id":1,"state":"ok"}}
        {"step":{"id":2,"state":"running","tool":"terminal","text":"make"}}"#,
    );
    assert!(w.says_it("กำลังรอเชลล์") && w.has_button("ย้ายไปที่พื้นหลัง"));
    w.says(
        slot,
        r#"{"step":{"id":2,"state":"ok"}}
        {"step":{"id":3,"state":"running","tool":"delegate","text":"look"}}"#,
    );
    assert!(w.says_it("กำลังรอเอเจนต์ย่อย") && w.has_button("ย้ายไปที่พื้นหลัง"));
}

// ---- the team in the chat ----

/// What `waja` tells of a step that gives work to a worker, and of its beginning.
fn hires(id: u64, role: &str, task: &str) -> String {
    format!(
        r#"{{"step":{{"id":{id},"state":"running","tool":"delegate","text":"L1 · {role}"}}}}
        {{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"start","role":"{role}","task":"{task}"}}}}
        {{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"model"}}}}"#
    )
}

fn phase(id: u64, phase: &str) -> String {
    format!(r#"{{"agent":{{"id":{id},"depth":1,"limit":32,"phase":"{phase}"}}}}"#)
}

/// What is written on the board, from above.
fn on_the_board(w: &Window) -> Vec<String> {
    let all = w.all().into_iter().filter(|e| e.role == "group");
    let names = all.filter_map(|e| e.accessible_name);
    names.filter(|name| name.contains('@')).collect()
}

#[test]
fn a_plain_team_shows_what_was_handed_out_and_brought_back() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"ok","output":"พบ **3** แหล่ง","took":2.5}}
        {"step":{"id":4,"state":"failed","output":"ไม่มีสิทธิ์อ่าน","took":3.5}}"#,
    );
    w.button("Swarm Dashboard");
    w.button("กระดาน");
    let said = [
        "Waja มอบงานให้ @นักวิจัย",
        "Waja มอบงานให้ @นักพัฒนา",
        "นักวิจัย ส่งผลให้ @Waja",
        "นักพัฒนา ส่งผลให้ @Waja",
    ];
    assert_eq!(on_the_board(&w), said);
    assert!(w.says_it("พบ 3 แหล่ง") && w.says_it("ไม่มีสิทธิ์อ่าน") && w.says_it("งาน") && w.says_it("1 / 2"));
    // they do not talk with each other
    assert!(!w.says_it("ถาม ปลุกคนรับให้ตอบ") && !w.says_it("ถามคนเดิมได้ 3 ครั้งต่องาน"));
    // all of a task is behind it
    w.button("หาต้นทาง เสร็จแล้ว");
    assert!(w.says_it("งานที่ได้รับ") && w.says_it("#3 · 1/2"), "{:?}", w.texts());
    w.button("กลับไปดูทุกงาน");
    assert_eq!(on_the_board(&w), said);
}

#[test]
fn a_worker_that_still_works_has_no_answer_there() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, r#"{"step":{"id":3,"state":"running","output":"อ่านไปแล้ว 2 หน้า"}}"#);
    w.button("Swarm Dashboard");
    w.button("กระดาน");
    assert_eq!(on_the_board(&w), ["Waja มอบงานให้ @นักวิจัย"]);
    w.says(slot, r#"{"step":{"id":3,"state":"ok","output":"พบแล้ว","took":2.5}}"#);
    assert_eq!(on_the_board(&w).len(), 2);
}

#[test]
fn the_fourth_view_is_reached_with_the_keyboard() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.button("Swarm Dashboard");
    let at = |w: &Window| {
        let found = w.all().into_iter().find(|e| e.focused);
        found.and_then(|e| e.accessible_name).unwrap_or_default()
    };
    let mut passed = vec![];
    while at(&w) != "กระดาน" && passed.len() < 80 {
        w.key(Key::Tab);
        passed.push(at(&w));
    }
    assert!(passed.ends_with(&["สายงาน".into(), "กระดาน".into()]), "{passed:?}");
    assert!(on_the_board(&w).is_empty(), "a look at it changes nothing");
    w.key(Key::Enter);
    assert_eq!(on_the_board(&w), ["Waja มอบงานให้ @นักวิจัย"], "{:?}", w.texts());
}

#[test]
fn the_sample_has_a_board_too() {
    let mut w = Window::new(WIDE, vec![]);
    w.button("Swarm Dashboard");
    w.button("ดูตัวอย่าง 32 ตัว");
    w.button("กระดาน");
    assert!(!on_the_board(&w).is_empty());
    w.button("Swarm Dashboard");
    w.button("ดูตัวอย่าง 32 ตัว");
    assert!(!on_the_board(&w).is_empty(), "no details cover it: {:?}", w.texts());
    assert!(w.did().is_empty());
}

/// The middle of the feet of a worker, in points of the drawn picture.
pub fn stands(w: &Window, name: &str) -> [f32; 2] {
    let office = w.rt.find_by_role("group", "สำนักงานของทีม").unwrap().rect;
    let [x, y, wide, high] = w.rt.find_by_role("button", name).unwrap().rect;
    let one = office[2] / 2000.;
    [
        (x + wide / 2. - office[0]) / one,
        (y + high * 245. / 262. - office[1] - 12.) / one,
    ]
}

pub fn near(at: [f32; 2], place: [f32; 2]) -> bool {
    (at[0] - place[0]).hypot(at[1] - place[1]) < 6.
}

#[test]
fn a_team_of_two_stands_in_its_office_in_place_of_its_steps() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    assert!(!w.has("group", "สำนักงานของทีม"), "one worker is a line");
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    assert!(w.has("group", "สำนักงานของทีม"));
    assert!(w.says_it("ทีมกำลังทำงาน 2 ตัว"));
    assert!(!w.texts().iter().any(|text| text.contains("L1 · ")), "{:?}", w.texts());
    assert!(near(stands(&w, "นักวิจัย · คิดอยู่"), [312., 768.]));
    assert!(near(stands(&w, "นักพัฒนา · คิดอยู่"), [1500., 352.]));
}

/// The pictures are decoded beside the window, in time of the clock on the wall.
#[test]
fn the_room_is_shown_in_the_end_also_where_no_graphics_card_draws_it() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    let shown = |w: &Window| w.all().iter().any(|e| e.key.as_deref() == Some("front-0"));
    assert!(!shown(&w), "nothing is decoded yet");
    let begun = std::time::Instant::now();
    while !shown(&w) {
        assert!(begun.elapsed().as_secs() < 20, "the room never came");
        std::thread::sleep(std::time::Duration::from_millis(20));
        w.wait(0.1);
    }
}

#[test]
fn a_worker_walks_to_the_room_of_what_it_does() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    let line = decode_from(&phase(4, "checking")).unwrap();
    w.on(Event::Incoming {
        slot,
        what: Incoming::Message(line),
    });
    w.wait(1.2);
    let there = stands(&w, "นักพัฒนา · ตรวจคำตอบ");
    assert!(
        !near(there, [1500., 352.]) && !near(there, [734., 778.]),
        "it is on its way: {there:?}"
    );
    w.wait(2.5);
    assert!(near(stands(&w, "นักพัฒนา · ตรวจคำตอบ"), [734., 778.]));
    assert!(w.says_it("ห้องตรวจ"));
}

#[test]
fn nobody_walks_with_reduced_motion() {
    let (mut w, slot) = Window::working();
    w.rt.set_system_reduced_motion(true);
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    let line = decode_from(&phase(4, "approval")).unwrap();
    w.on(Event::Incoming {
        slot,
        what: Incoming::Message(line),
    });
    w.frame();
    assert!(near(stands(&w, "นักพัฒนา · รอคุณอนุมัติ"), [1050., 512.]));
}

#[test]
fn a_press_on_a_worker_tells_its_work_and_leads_to_all_of_it() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.button("นักวิจัย · คิดอยู่");
    assert!(w.says_it("หาต้นทาง") && !w.says_it("เขียนตัวกรอง"));
    w.button("นักพัฒนา · คิดอยู่");
    assert!(w.says_it("เขียนตัวกรอง") && !w.says_it("หาต้นทาง"));
    w.button("รายละเอียด");
    assert!(w.says_it("#4 · 2/2") && w.says_it("งานที่ได้รับ"), "{:?}", w.texts());
    assert!(w.did().is_empty());
}

#[test]
fn the_office_stays_where_its_team_worked_when_the_next_turn_begins() {
    let (mut w, slot) = Window::working();
    w.rt.set_system_reduced_motion(true);
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.says(
        slot,
        r#"{"step":{"id":3,"state":"ok","output":"พบสองไฟล์","took":2.5}}
        {"step":{"id":4,"state":"failed","output":"ไม่มีสิทธิ์อ่าน","took":1.5}}
        {"assistant":{"text":"สรุปแล้ว"}}"#,
    );
    w.says(slot, DONE);
    assert!(w.says_it("ทีมทำงานจบแล้ว 2 ตัว"));
    assert!(near(stands(&w, "นักวิจัย · เสร็จแล้ว"), [1151., 767.]));
    // who failed is not among those that are done
    assert!(w.says_it("1/1") && w.says_it("0/1"), "{:?}", w.texts());
    w.button("นักพัฒนา · ล้มเหลว");
    assert!(w.says_it("ไม่มีสิทธิ์อ่าน"));
    w.says(slot, TURN);
    w.says(slot, r#"{"assistant":{"text":"ตอบเองได้"}}"#);
    w.says(slot, DONE);
    assert!(w.has("group", "สำนักงานของทีม") && w.says_it("ทีมทำงานจบแล้ว 2 ตัว"));
    assert!(near(stands(&w, "นักวิจัย · เสร็จแล้ว"), [1151., 767.]));
    assert!(!w.texts().iter().any(|text| text.contains("L1 · ")), "{:?}", w.texts());
    let [_, card, ..] = w.place("ทีมทำงานจบแล้ว 2 ตัว");
    let [_, before, ..] = w.place("สรุปแล้ว");
    assert!(card < before, "it stays ahead of the answer of its turn");
}

/// How many offices are seen.
fn offices(w: &Window) -> usize {
    w.rt.find_all_by_role("group", "สำนักงานของทีม").len()
}

#[test]
fn each_team_keeps_its_card_and_only_the_last_one_is_open() {
    let (mut w, slot) = Window::working();
    w.rt.set_system_reduced_motion(true);
    let ended = r#"{"step":{"id":3,"state":"ok","output":"พบสองไฟล์","took":2.5}}
        {"step":{"id":4,"state":"ok","output":"เขียนเสร็จ","took":1.5}}"#;
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.says(slot, ended);
    w.says(slot, DONE);
    w.says(slot, TURN);
    assert_eq!(offices(&w), 1);
    // another program counts its steps from the start, so the numbers are there twice
    w.says(slot, &hires(3, "ผู้ตรวจสอบ", "ตรวจตัวกรอง"));
    assert!(!w.says_it("ทีมกำลังทำงาน"), "one worker is a line: {:?}", w.texts());
    w.says(slot, &hires(4, "นักออกแบบ", "วางหน้าใหม่"));
    w.says(slot, &hires(5, "นักวิเคราะห์", "เลือกสี"));
    assert_eq!(offices(&w), 1);
    assert!(w.says_it("ทีมกำลังทำงาน 3 ตัว") && w.says_it("ทีมทำงานจบแล้ว 2 ตัว"));
    assert!(w.has_button("ผู้ตรวจสอบ · คิดอยู่") && !w.has_button("นักวิจัย · เสร็จแล้ว"));

    w.wheel(400.);
    w.button("ทีมทำงานจบแล้ว 2 ตัว");
    assert_eq!(offices(&w), 2);
    w.button("นักพัฒนา · เสร็จแล้ว");
    assert!(w.says_it("เขียนเสร็จ"), "{:?}", w.texts());
    w.wheel(-400.);
    w.button("นักออกแบบ · คิดอยู่");
    assert!(w.says_it("วางหน้าใหม่"), "{:?}", w.texts());
    // what the user opened or shut stays so
    w.button("ทีมกำลังทำงาน 3 ตัว");
    assert_eq!(offices(&w), 1);
    assert!(w.has_button("นักวิจัย · เสร็จแล้ว"));
}

/// The leader may begin a task with a heading, and the role is on the card already.
#[test]
fn a_card_shows_what_a_worker_is_to_do_and_not_the_heading_of_its_task() {
    let (mut w, slot) = Window::working();
    w.rt.set_system_reduced_motion(true);
    let heading = r"งานของนักพัฒนา (รอบที่ 2 ของทีม Waja Swarm, ระดับ 1, ทำงานใน /tmp/demo)";
    w.says(
        slot,
        &hires(
            3,
            "นักพัฒนา",
            &format!(r"{heading}\n\nคำนวณ 45*12\n\nข้อจำกัด:\n- ห้ามแก้ไฟล์"),
        ),
    );
    w.says(slot, &hires(4, "นักวิจัย", r"## นักวิจัย\nหาเมืองหลวง"));
    w.says(slot, &hires(5, "นักวิเคราะห์", r"นักวิเคราะห์: หาค่าเฉลี่ย\n\nตอบเลขเท่านั้น"));
    w.says(slot, &hires(6, "ผู้ตรวจสอบ", "งานของผู้ตรวจสอบ"));
    let shown = |w: &Window, text: &str| w.texts().iter().any(|t| t.trim() == text);
    assert!(shown(&w, "คำนวณ 45*12") && !w.says_it("รอบที่ 2"), "{:?}", w.texts());
    w.button("Agent Monitor");
    for task in ["คำนวณ 45*12", "หาเมืองหลวง", "นักวิเคราะห์: หาค่าเฉลี่ย", "งานของผู้ตรวจสอบ"]
    {
        assert!(w.has_button(&format!("{task} คิดอยู่")), "{task}: {:?}", w.texts());
    }
    // all of it is in the details
    w.button("รายละเอียด");
    assert!(w.says_it("รอบที่ 2") && w.says_it("ห้ามแก้ไฟล์"), "{:?}", w.texts());
}

#[test]
fn the_details_of_an_earlier_team_are_its_own() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.says(slot, DONE);
    w.says(slot, TURN);
    w.says(slot, &hires(3, "ผู้ตรวจสอบ", "ตรวจตัวกรอง"));
    w.says(slot, &hires(4, "นักออกแบบ", "วางหน้าใหม่"));
    w.button("ทีมกำลังทำงาน 2 ตัว");
    w.button("ทีมทำงานจบแล้ว 2 ตัว");
    w.button("นักพัฒนา · หยุดแล้ว");
    w.button("รายละเอียด");
    assert!(w.says_it("#4 · 2/2") && w.says_it("เขียนตัวกรอง"), "{:?}", w.texts());
    assert!(w.says_it("ทีมทำงานจบแล้ว 2 ตัว"), "{:?}", w.texts());
}

/// Opens a chat of which these items were kept.
pub fn opens(items: serde_json::Value) -> Window {
    let mut w = Window::new(WIDE, vec![item("a1", "One", FOLDER, false)]);
    w.rt.set_system_reduced_motion(true);
    w.act(Action::Pick { chat: "a1".into() });
    let effects = w.did();
    let history = serde_json::json!({"chat":{"id":"a1","title":"One","cwd":FOLDER,"items":items}});
    w.answer(call(&effects, "query chat a1"), Ok(&history.to_string()));
    w.settle();
    w
}

#[test]
fn the_teams_of_a_kept_chat_are_there_again() {
    use serde_json::json;
    let member = |id: u64, role: &str, task: &str, began: f64| {
        json!({"id":id,"depth":1,"role":role,"task":task,"state":"ok","output":format!("ผลของ {task}"),"began":began,"took":6.0,
            "did":[{"phase":"model","at":0.5},{"phase":"checking","at":4.0},{"phase":"verified","at":5.5}]})
    };
    let mut w = opens(json!([
        {"user":{"text":"@ทีม พร้อมกัน นักวิจัย นักพัฒนา\nเริ่มงาน"}},
        {"team":{"limit":8,"members":[member(1, "นักวิจัย", "หาต้นทาง", 0.), member(2, "นักพัฒนา", "เขียนตัวกรอง", 0.)]}},
        {"assistant":{"text":"รอบแรกเสร็จ"}},
        {"user":{"text":"ให้ทีมทำต่อ"}},
        {"step":{"tool":"delegate_many","text":"แบ่งงานให้ทีม · 2 งาน","output":"{}","state":"ok"}},
        {"team":{"limit":2,"members":[member(2, "ผู้ตรวจสอบ", "ตรวจตัวกรอง", 1.), member(3, "นักออกแบบ", "วางหน้าใหม่", 5.)]}},
        {"assistant":{"text":"รอบสองเสร็จ"}},
        {"user":{"text":"ขอบคุณ"}},
        {"assistant":{"text":"ยินดี"}},
    ]));
    assert_eq!(offices(&w), 1);
    assert!(
        near(stands(&w, "ผู้ตรวจสอบ · เสร็จแล้ว"), [1151., 767.]),
        "in its place at once"
    );
    assert!(!w.says_it("แบ่งงานให้ทีม") && !w.says_it("L1 · "), "{:?}", w.texts());
    // from the first that began to the last that ended
    assert!(w.says_it("10 วินาที") && w.says_it("6 วินาที"), "{:?}", w.texts());
    w.button("นักออกแบบ · เสร็จแล้ว");
    assert!(w.says_it("ผลของ วางหน้าใหม่") && w.says_it("ผ่าน"));
    assert!(w.says_it("คิดอยู่ 3 วินาที"), "{:?}", w.texts());
    let titles: Vec<f32> = w
        .all()
        .iter()
        .filter(|e| e.text.as_deref() == Some("ทีมทำงานจบแล้ว 2 ตัว"))
        .map(|e| e.rect[1])
        .collect();
    let at = |w: &Window, text: &str| w.place(text)[1];
    assert_eq!(titles.len(), 2);
    assert!(titles[0] < at(&w, "รอบแรกเสร็จ") && at(&w, "รอบแรกเสร็จ") < titles[1]);
    assert!(titles[1] < at(&w, "รอบสองเสร็จ"));
}

/// Workers of different turns can have the same number.
#[test]
fn what_a_worker_of_a_kept_team_took_is_that_of_its_own_turn() {
    use serde_json::json;
    let team = |role: &str| {
        let member = |id: u64| json!({"id":id,"depth":1,"role":role,"task":"งาน","state":"ok","output":"ผล"});
        json!({"team":{"members":[member(2), member(3)]}})
    };
    let answer = |text: &str, model: &str| {
        json!({"assistant":{"text":text,"worked_ms":2000,"samples":[
            {"provider":"p","model":model,"ms":900,"decode_ms":500,"kind":"chat","worker":2,"depth":1,"role":"r","input":10,"output":2}]}})
    };
    let mut w = opens(json!([
        {"user":{"text":"หนึ่ง"}}, team("นักวิจัย"), answer("รอบแรก", "first-model"),
        {"user":{"text":"สอง"}}, team("นักพัฒนา"), answer("รอบสอง", "second-model"),
        {"user":{"text":"สาม"}}, {"assistant":{"text":"รอบสาม","worked_ms":1000,"samples":[]}},
    ]));
    let told = |w: &Window, model: &str| w.texts().iter().any(|text| text.starts_with(&format!("{model} · ")));
    w.wheel(-400.);
    w.button("รายละเอียด");
    assert!(told(&w, "second-model") && !told(&w, "first-model"), "{:?}", w.texts());
    w.button("กลับแชท");
    w.wheel(4000.);
    w.first_button("ทีมทำงานจบแล้ว 2 ตัว");
    assert_eq!(offices(&w), 2, "{:?}", w.texts());
    w.first_button("รายละเอียด");
    assert!(told(&w, "first-model") && !told(&w, "second-model"), "{:?}", w.texts());
}

#[test]
fn a_team_that_was_stopped_does_not_tell_what_an_earlier_one_took() {
    use serde_json::json;
    let team = |state: &str| {
        let member = |id: u64| json!({"id":id,"depth":1,"role":"นักวิจัย","task":"งาน","state":state,"output":"ผล"});
        json!({"team":{"members":[member(2), member(3)]}})
    };
    let mut w = opens(json!([
        {"user":{"text":"หนึ่ง"}}, team("ok"),
        {"assistant":{"text":"รอบแรก","worked_ms":2000,"samples":[
            {"provider":"p","model":"first-model","ms":900,"decode_ms":500,"kind":"chat","worker":2,"depth":1,"role":"r","input":10,"output":2}]}},
        {"user":{"text":"สอง"}}, team("stopped"),
    ]));
    w.wheel(-400.);
    w.button("รายละเอียด");
    assert!(w.says_it("#2 · 1/2") && !w.says_it("first-model"), "{:?}", w.texts());
}

#[test]
fn a_kept_team_can_be_seen_as_steps_too() {
    use serde_json::json;
    let mut w = opens(json!([
        {"user":{"text":"เริ่มงาน"}},
        {"step":{"tool":"delegate_many","text":"แบ่งงานให้ทีม · 2 งาน","output":"{}","state":"ok"}},
        {"team":{"members":[
            {"id":2,"depth":1,"role":"นักวิจัย","task":"หาต้นทาง\nทุกไฟล์","state":"ok","output":"พบสองไฟล์"},
            {"id":3,"depth":1,"role":"นักพัฒนา","task":"เขียนตัวกรอง","state":"failed","output":"ไม่มีสิทธิ์"}]}},
        {"assistant":{"text":"เสร็จ"}},
    ]));
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.button("รูปลักษณ์");
    w.press("radio", "รายการ");
    w.act(Action::Page(Page::Chat));
    w.settle();
    assert_eq!(offices(&w), 0);
    for line in [
        "แบ่งงานให้ทีม · 2 งาน",
        "L1 · นักวิจัย · หาต้นทาง ทุกไฟล์",
        "L1 · นักพัฒนา · เขียนตัวกรอง",
    ] {
        assert!(w.says_it(line), "{line}: {:?}", w.texts());
    }
}

#[test]
fn a_team_of_which_no_times_were_kept_tells_none() {
    use serde_json::json;
    let member = |id: u64, task: &str| json!({"id":id,"depth":1,"role":"นักวิจัย","task":task,"state":"ok","output":"2","did":[{"phase":"correcting"},{"phase":"verified"}]});
    let mut w = opens(json!([
        {"user":{"text":"เริ่มงาน"}},
        {"team":{"members":[member(2, "หนึ่ง"), member(3, "สอง")]}},
        {"assistant":{"text":"เสร็จ"}},
    ]));
    assert!(w.says_it("ทีมทำงานจบแล้ว 2 ตัว") && w.says_it("แก้แล้ว"), "{:?}", w.texts());
    assert!(!w.says_it("วินาที"), "{:?}", w.texts());
    w.wheel(400.);
    w.button("Agent Monitor");
    assert!(w.has_button("หนึ่ง เสร็จแล้ว") && !w.says_it("0/"), "{:?}", w.texts());
    w.button("รายละเอียด");
    assert!(w.says_it("ผลลัพธ์") && !w.says_it("วินาที"), "{:?}", w.texts());
    assert!(!w.says_it("ทำพร้อมกัน"), "how many at once was not kept: {:?}", w.texts());
}

#[test]
fn a_kept_chat_whose_team_was_stopped_can_go_on() {
    use serde_json::json;
    let w = opens(json!([
        {"user":{"text":"เริ่มงาน"}},
        {"team":{"limit":2,"members":[
            {"id":1,"depth":1,"role":"นักวิจัย","task":"หนึ่ง","state":"stopped","output":"","began":0.0,"took":3.0},
            {"id":2,"depth":1,"role":"นักวิจัย","task":"สอง","state":"stopped","output":"","began":0.0,"took":3.0}]}},
    ]));
    assert!(w.says_it("หยุด 2"), "{:?}", w.texts());
    assert!(w.has_button(words::GO_ON), "{:?}", w.texts());
}

#[test]
fn a_worker_stays_in_the_room_once_its_answer_is_reviewed_and_each_thing_it_did_is_told_once() {
    let (mut w, slot) = Window::working();
    w.rt.set_system_reduced_motion(true);
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(
        slot,
        r#"{"step":{"id":4,"state":"running","tool":"delegate","text":"L1 · นักพัฒนา"}}
        {"agent":{"id":4,"depth":1,"limit":32,"phase":"start","role":"นักพัฒนา","task":"เขียนตัวกรอง"}}"#,
    );
    for each in ["checkout", "model", "checking", "verified", "cleanup"] {
        w.says(slot, &phase(4, each));
    }
    let name = "นักพัฒนา · ตรวจคำตอบ";
    assert!(near(stands(&w, name), [734., 778.]), "it has only to go to the café");
    w.button(name);
    assert!(w.says_it("เตรียมงาน  ›  คิดอยู่  ›  ตรวจคำตอบ"), "{:?}", w.texts());
}

#[test]
fn what_a_worker_found_is_shown_without_the_marks_of_markdown() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.says(
        slot,
        r###"{"step":{"id":4,"state":"ok","output":"## ผล\n**ฐาน:** กำไร `118,800` บาท","took":1.5}}"###,
    );
    w.button("นักพัฒนา · เสร็จแล้ว");
    let marks = |w: &Window| w.texts().iter().any(|text| text.contains("**") || text.contains('`'));
    let says = |w: &Window| bare(w).iter().any(|text| text.contains("ฐาน: กำไร 118,800 บาท"));
    assert!(says(&w) && !marks(&w), "{:?}", w.texts());
    w.button("รายละเอียด");
    assert!(w.says_it("ผลลัพธ์") && says(&w) && !marks(&w), "{:?}", w.texts());
}

#[test]
fn the_card_of_a_team_folds() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    let head = w.all().into_iter().find(|e| {
        e.role == "button"
            && e.accessible_name
                .as_deref()
                .is_some_and(|name| name.starts_with("ทีมกำลังทำงาน"))
    });
    let name = head.unwrap().accessible_name.unwrap().to_string();
    w.button(&name);
    assert!(!w.has("group", "สำนักงานของทีม") && w.says_it("ทีมกำลังทำงาน 2 ตัว"));
    w.button(&name);
    assert!(w.has("group", "สำนักงานของทีม"));
}

#[test]
fn the_team_is_seen_as_one_likes_and_that_is_kept() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    w.button("Agent Monitor");
    assert!(!w.has("group", "สำนักงานของทีม"));
    assert!(w.has_button("หาต้นทาง คิดอยู่") && w.has_button("เขียนตัวกรอง คิดอยู่"));
    assert_eq!(w.replies.borrow_mut().drain(..).collect::<Vec<_>>(), ["team monitor"]);
    // the settings show the same choice, and have one more
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.button("รูปลักษณ์");
    assert!(w.has("radio", "Agent Office") && w.has("radio", "Agent Monitor"));
    w.press("radio", "รายการ");
    assert_eq!(w.replies.borrow_mut().drain(..).collect::<Vec<_>>(), ["team rows"]);
    w.act(Action::Page(Page::Chat));
    w.settle();
    assert!(!w.says_it("ทีมกำลังทำงาน 2 ตัว") && !w.has("group", "สำนักงานของทีม"));
    assert!(w.texts().iter().any(|text| text.contains("นักวิจัย")), "{:?}", w.texts());
}

#[test]
fn a_step_that_hired_nobody_keeps_its_line() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    let before = w.all().len();
    w.says(
        slot,
        r#"{"step":{"id":5,"state":"running","tool":"delegate_many","text":"jobs"}}
        {"step":{"id":5,"state":"failed","output":"jobs must not be empty"}}"#,
    );
    assert!(w.all().len() > before);
}

#[test]
fn a_whole_team_fits_into_a_narrow_window() {
    for wide in [360., 720., 1140.] {
        let mut w = Window::new((wide, 780.), vec![]);
        let slot = w.begin("a1");
        let roles = ["นักวิจัย", "นักพัฒนา", "ผู้ตรวจสอบ", "นักวิเคราะห์"];
        let hired: Vec<String> = (0..32)
            .map(|id| hires(10 + id, roles[id as usize % 4], "งาน"))
            .collect();
        w.says(slot, &hired.join("\n"));
        let office = w.rt.find_by_role("group", "สำนักงานของทีม").unwrap();
        assert!(office.rect[2] >= 560. && office.visible[2] <= wide, "{:?}", office.rect);
        assert_eq!(w.rt.find_all_by_role("button", "นักวิจัย · คิดอยู่").len(), 8);
        if wide < 1000. {
            w.wheel(400.0);
        }
        w.button("Agent Monitor");
        assert!(w.says_it("ทีมกำลังทำงาน 32 ตัว"));
        // all lanes and the way back to the office are seen at once in a window of the usual size
        let [.., high] = w.rt.find_by_role("button", "Agent Office").unwrap().visible;
        assert!(wide < 1000. || high > 20., "{high}");
    }
}

#[test]
fn many_that_need_the_user_have_one_plate() {
    let (mut w, slot) = Window::working();
    for (id, role) in [(3, "นักวิจัย"), (4, "นักพัฒนา"), (5, "ผู้ตรวจสอบ")]
    {
        w.says(slot, &hires(id, role, "งาน"));
    }
    let plates = |w: &Window| w.texts().iter().filter(|text| text.starts_with("รอคุณอนุมัติ")).count();
    w.rt.set_system_reduced_motion(true);
    w.says(slot, &phase(4, "approval"));
    assert_eq!(plates(&w), 2, "over its head and below: {:?}", w.texts());
    w.says(slot, &phase(5, "approval"));
    assert!(w.says_it("ให้คุณอนุมัติ 2 ตัว"), "{:?}", w.texts());
    assert_eq!(plates(&w), 1, "{:?}", w.texts());
}

#[test]
fn the_time_of_a_team_goes_on_while_nothing_is_told() {
    let (mut w, slot) = Window::working();
    w.says(slot, &hires(3, "นักวิจัย", "หาต้นทาง"));
    w.says(slot, &hires(4, "นักพัฒนา", "เขียนตัวกรอง"));
    assert!(w.says_it("0 วินาที"), "{:?}", w.texts());
    w.now.set(w.now.get() + 5.0);
    w.wait(1.2);
    assert!(w.says_it("5 วินาที") && !w.says_it("0 วินาที"), "{:?}", w.texts());
}
