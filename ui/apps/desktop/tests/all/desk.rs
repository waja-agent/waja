//! What happens goes into the desk, and what is to be done comes out of it: here without a screen,
//! with a `waja` that a test speaks for, and with the island in a window that nobody sees.

use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{AppSpec, Env, Key, KeyEvent, Mods, PresentedOutcome, Runtime};
use waja_app::card::Card;
use waja_app::chat::{From, Sent, Slot, Trouble};
use waja_app::island::{ACT, FRESH, Island, LEAVE, SAY, Touch};
use waja_app::look;
use waja_app::port::{
    Call, ConnectApp, Done, Incoming, Link, Open, Port, RoomNews, RoomsIn, ScheduleOrder, Sink, Tie, Tied,
};
use waja_app::shell::{Action, Background, Event, Page, Settings, Shell, Step, Whose};
use waja_app::views::island::{self, FOLD, IslandScreen, Told};
use waja_app::words;
use waja_desktop::desk::{Desk, Do};
use waja_desktop::folder;
use waja_protocol::keeper::{Held, KeeperSettings, Rights, ToKeeper, encode_to_keeper};
use waja_protocol::{Allow, PermissionMode, Query, RoomItem, RoomRules, ToWaja, decode_from, encode_query, encode_to};

use crate::{Folder, until};

const TURN: &str = r#"{"turn":{"why":"message"}}"#;
const DONE: &str = r#"{"done":{}}"#;
const ASK: &str =
    r#"{"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm a"},"cwd":"/w","reason":"change"}}"#;
const ASKED: &str = r#"{"asked":{"id":4,"allow":"once"}}"#;
const READY: &str = r#"{"setup":{"provider":"ollama","model":"m","url":"","key":"not_needed","ready":true}}"#;
const NOT_READY: &str = r#"{"setup":{"provider":"","model":"","url":"","key":"missing","ready":false}}"#;

/// What the desk asked of `waja`, in words.
#[derive(Default)]
struct Asked {
    said: Vec<String>,
    sinks: Vec<Sink>,
    calls: Vec<(String, Option<Done>)>,
    /// Why nothing can be opened.
    broken: Option<String>,
    /// Takes what the keeper holds.
    tell: Option<Tell>,
    /// Takes what happens in the rooms.
    tell_rooms: Option<TellRooms>,
    /// How the keeper was set, each time.
    set: Vec<KeeperSettings>,
    /// What a chat may do, each time.
    rights: Vec<Rights>,
    /// The ways to tell the page to sign in to an app, and what came of it.
    connects: Vec<(Option<Visit>, Option<Done>)>,
}

type Visit = Box<dyn FnOnce(String) + Send>;

type Tell = Arc<dyn Fn(Tied) + Send + Sync>;
type TellRooms = Arc<dyn Fn(RoomNews) + Send + Sync>;

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Asked>>);

struct FakeLink(Arc<Mutex<Asked>>, usize);

/// Holds the connection of an app.
struct Holds(Arc<Mutex<Asked>>);

impl Drop for Holds {
    fn drop(&mut self) {
        self.0.lock().unwrap().said.push("the app is let go".into());
    }
}

impl Port for Fake {
    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String> {
        let mut asked = self.0.lock().unwrap();
        asked.said.push(format!("open in {}", open.cwd));
        if let Some(why) = &asked.broken {
            return Err(why.clone());
        }
        asked.sinks.push(sink);
        Ok(Box::new(FakeLink(self.0.clone(), asked.sinks.len() - 1)))
    }

    fn call(&self, call: Call, cwd: &str, done: Done) {
        let what = match call {
            Call::Query { what } => what,
            Call::Rules { .. } => "permissions".into(),
            Call::Schedule { chat, .. } => format!("schedule of {chat}"),
            _ => panic!("{call:?}"),
        };
        let mut asked = self.0.lock().unwrap();
        asked.said.push(format!("query {what} in {cwd}"));
        asked.calls.push((what, Some(done)));
    }

    fn connect_app(
        &self,
        order: ConnectApp,
        cwd: &str,
        visit: Box<dyn FnOnce(String) + Send>,
        done: Done,
    ) -> Option<Box<dyn Send>> {
        let mut asked = self.0.lock().unwrap();
        if asked.broken.is_some() {
            return None;
        }
        asked.said.push(format!("connect {:?} in {cwd}", order.id));
        asked.connects.push((Some(visit), Some(done)));
        Some(Box::new(Holds(self.0.clone())))
    }

    fn watch(&self, tell: Tell) {
        self.0.lock().unwrap().tell = Some(tell);
    }

    fn watch_rooms(&self, tell: TellRooms) {
        self.0.lock().unwrap().tell_rooms = Some(tell);
    }

    fn room(&self, order: &ToKeeper) -> Result<(), String> {
        let mut asked = self.0.lock().unwrap();
        if let Some(why) = &asked.broken {
            return Err(why.clone());
        }
        asked.said.push(format!("room <- {}", encode_to_keeper(order)));
        Ok(())
    }

    fn attach(&self, key: u64, at: Option<u64>, sink: Sink) -> Result<Box<dyn Link>, String> {
        let mut asked = self.0.lock().unwrap();
        asked.said.push(format!("attach {key} at {at:?}"));
        if let Some(why) = &asked.broken {
            return Err(why.clone());
        }
        asked.sinks.push(sink);
        Ok(Box::new(FakeLink(self.0.clone(), asked.sinks.len() - 1)))
    }

    fn keep(&self, settings: &KeeperSettings) {
        self.0.lock().unwrap().set.push(settings.clone());
    }

    fn allows(&self, now: &Rights) {
        self.0.lock().unwrap().rights.push(now.clone());
    }

    fn hang_up(&self) {
        self.0.lock().unwrap().said.push("hang up".into());
    }

    fn schedules_changed(&self) {
        self.0.lock().unwrap().said.push("schedules changed".into());
    }

    fn stop_all(&self) {
        self.0.lock().unwrap().said.push("stop all".into());
    }

    fn end(&self) {
        self.0.lock().unwrap().said.push("end".into());
    }
}

impl Link for FakeLink {
    fn send(&self, message: &ToWaja) {
        let line = encode_to(message);
        self.0.lock().unwrap().said.push(format!("{} <- {line}", self.1));
    }

    fn close(&self) {
        self.0.lock().unwrap().said.push(format!("{} closes", self.1));
    }
}

impl Drop for FakeLink {
    fn drop(&mut self) {
        self.0.lock().unwrap().said.push(format!("{} is let go", self.1));
    }
}

struct Bench {
    shell: Shell,
    desk: Desk,
    now: f64,
    waja: Fake,
    posted: Arc<Mutex<Vec<Event>>>,
    /// What was to be done, in words.
    did: Vec<String>,
    island: Runtime<IslandScreen>,
    told: Rc<RefCell<Vec<Told>>>,
    /// The display sleeps: nothing is drawn.
    dark: bool,
    /// Whether the island has the keyboard.
    keyboard: bool,
    /// The system has not given the keyboard yet that the island asked for.
    late: bool,
    /// Whether it is told what the mouse does anywhere on the screen.
    watched: bool,
    /// The keys that went to the program in front.
    elsewhere: Vec<Key>,
}

impl Bench {
    /// The app before it knows where the programs of the user are.
    fn new() -> Bench {
        let posted = Arc::new(Mutex::new(Vec::new()));
        let post = posted.clone();
        let settings = Settings {
            language: waja_app::language::Language::Thai,
            folder: "/home/me/Waja".into(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made: true,
        };
        let told = Rc::new(RefCell::new(Vec::new()));
        let tell = told.clone();
        let notch = (200.0, 30.0);
        let screen = IslandScreen::new(notch, true, Box::new(move |what| tell.borrow_mut().push(what)));
        let spec = AppSpec {
            fonts: look::FONTS,
            families: look::FAMILIES,
            on_key: Some(island::on_key),
            ..AppSpec::without_init("island", (800.0, 800.0), island::view)
        };
        let mut island = spec
            .with_state(screen)
            .headless_runtime(island::canvas(notch), Env::new(false, 2.0));
        island.frame(0.0);
        Bench {
            shell: Shell::new(settings, "/waja".into()),
            desk: Desk::new(
                Arc::new(move |event| post.lock().unwrap().push(event)),
                "/home/me".into(),
            ),
            now: 1000.0,
            waja: Fake::default(),
            posted,
            did: vec![],
            island,
            told,
            dark: false,
            keyboard: false,
            late: false,
            watched: false,
            elsewhere: vec![],
        }
    }

    /// The app as it is when everything is there.
    fn started() -> Bench {
        let mut b = Bench::new();
        b.begin();
        b.answer("setup", Ok(READY));
        b.answer("chats", Ok(r#"{"chats":[]}"#));
        b.did.clear();
        b.said();
        b
    }

    fn begin(&mut self) {
        let port = Arc::new(self.waja.clone());
        let done = self.desk.begin(port, &mut self.shell, self.now);
        self.does(done);
    }

    /// Does what can be done here, and then what came of it.
    fn does(&mut self, all: Vec<Do>) {
        for what in all {
            self.did.push(brief(&what));
            match what {
                Do::Show(shown) => self.island.update(move |s, tx| s.show(*shown, tx)),
                Do::Took(text) => self.island.update(move |s, _| s.took(&text)),
                Do::Look => self.island.update(|s, tx| s.look(tx)),
                Do::Watch(on) => self.watched = on,
                // who loses the keyboard is told, and who gets it
                Do::TakeKeys if self.late => {}
                Do::TakeKeys => self.keys(true),
                Do::GiveKeys => self.keys(false),
                _ => {}
            }
        }
        self.run();
    }

    /// Draws a frame and brings it to the screen, as the overlay does.
    fn frame(&mut self, seconds: f64) {
        self.now += seconds;
        if !self.dark {
            self.island.frame(seconds);
            let screen = self.island.core_mut();
            for id in screen.take_after_presented() {
                screen.answer_after_presented(id, PresentedOutcome::Presented(None));
            }
            self.island.frame(0.0);
        }
        self.run();
    }

    /// Handles what was posted and what the island told, until nothing is left.
    fn run(&mut self) {
        loop {
            let event = {
                let mut posted = self.posted.lock().unwrap();
                (!posted.is_empty()).then(|| posted.remove(0))
            };
            if let Some(event) = event {
                let done = self.desk.on(&mut self.shell, event, self.now);
                self.does(done);
                continue;
            }
            let told = {
                let mut told = self.told.borrow_mut();
                (!told.is_empty()).then(|| told.remove(0))
            };
            match told {
                Some(Told::Action(action)) => {
                    let done = self.desk.on(&mut self.shell, Event::User(action), self.now);
                    self.does(done);
                }
                Some(Told::Touch(touch, current)) => {
                    let done = self.desk.touch(&mut self.shell, touch, &current, self.now);
                    self.does(done);
                }
                Some(Told::Keys(has)) => {
                    let done = self.desk.keys(&mut self.shell, has, self.now);
                    self.does(done);
                }
                Some(Told::Drawn(ask)) => {
                    let done = self.desk.drawn(&self.shell, ask, self.now);
                    self.does(done);
                }
                Some(what @ (Told::Grown | Told::Covered | Told::Settled)) => panic!("{what:?} is for the screen"),
                None => return,
            }
        }
    }

    fn act(&mut self, action: Action) {
        self.posted.lock().unwrap().push(Event::User(action));
        self.run();
    }

    fn touch(&mut self, touch: Touch) {
        self.island.state.touch(touch);
        self.run();
    }

    /// The system gives the keyboard to the island, or takes it.
    fn keys(&mut self, has: bool) {
        if std::mem::replace(&mut self.keyboard, has) != has {
            self.island.update(move |s, tx| s.keys(has, tx));
            self.run();
        }
    }

    /// Lets time go by as the host does: it wakes up when the desk asks for it, or a moment later, and
    /// gives those times.
    fn wait(&mut self, seconds: f64) -> Vec<f64> {
        let start = self.now;
        let end = start + seconds;
        let mut woken = vec![];
        while let Some(at) = self.desk.until().filter(|at| *at <= end) {
            assert!(woken.len() < 10_000, "it wakes up all the time");
            self.pass(at.max(self.now) + 0.002 - self.now);
            woken.push(self.now - start);
            let done = self.desk.due(&mut self.shell, self.now);
            self.does(done);
        }
        self.pass((end - self.now).max(0.0));
        self.frame(0.001);
        woken
    }

    /// Draws as long as something moves, and then nothing until the time is over.
    fn pass(&mut self, seconds: f64) {
        let end = self.now + seconds;
        for _ in 0..60 {
            if self.dark || self.now + 0.05 >= end || !self.island.animating() {
                break;
            }
            self.frame(0.05);
        }
        self.frame((end - self.now).max(0.0));
    }

    /// `waja` says this in the chat that was opened as the `n`th.
    fn says(&mut self, n: usize, line: &str) {
        let sink = self.waja.0.lock().unwrap().sinks[n].clone();
        sink(Incoming::Message(decode_from(line).expect(line)));
        self.run();
        self.frame(0.001);
    }

    fn gone(&mut self, n: usize, said: Option<&str>) {
        let sink = self.waja.0.lock().unwrap().sinks[n].clone();
        sink(Incoming::Gone {
            said: said.map(str::to_string),
        });
        self.run();
    }

    /// The answer to the last question of this kind.
    fn answer(&mut self, what: &str, result: Result<&str, &str>) {
        let done = {
            let mut asked = self.waja.0.lock().unwrap();
            let mut calls = asked.calls.iter_mut().rev();
            let call = calls.find(|(call, done)| call == what && done.is_some());
            call.unwrap_or_else(|| panic!("nobody asked for {what}")).1.take()
        };
        done.unwrap()(result.map(str::to_string).map_err(str::to_string));
        self.run();
    }

    /// What was asked of `waja` since the last time.
    fn said(&self) -> Vec<String> {
        std::mem::take(&mut self.waja.0.lock().unwrap().said)
    }

    /// What was done since the last time.
    fn did(&mut self) -> Vec<String> {
        std::mem::take(&mut self.did)
    }

    fn sends(&mut self, text: &str) {
        self.act(Action::TypeIsland { text: text.into() });
        self.act(Action::Send { from: From::Island });
    }

    /// Work from the island in the first chat, a minute old.
    fn works(&mut self) -> Slot {
        self.sends("make a graph");
        let slot = self.shell.chats()[0].slot;
        self.says(0, r#"{"session":{"id":"a1","protocol":2,"features":[]}}"#);
        self.says(0, TURN);
        self.wait(60.0);
        self.did();
        self.said();
        slot
    }

    fn shows(&self) -> Island {
        self.island.state.now
    }

    /// The name of the button that has the focus.
    fn focus(&self) -> Option<String> {
        let all = self.island.elements().into_iter();
        let mut focused = all.filter(|e| e.focused && e.role == "button");
        focused
            .next()
            .map(|e| e.accessible_name.or(e.label).unwrap_or_default())
    }

    /// Presses Tab until the button has the focus. When nothing moves it gives up.
    fn tab_to(&mut self, name: &str) {
        for _ in 0..8 {
            self.key(Key::Tab);
            if self.focus().as_deref() == Some(name) {
                return;
            }
        }
    }

    /// Somebody types: the key goes where the keyboard is.
    fn types(&mut self, key: Key) {
        if self.keyboard {
            self.key(key);
        } else {
            self.elsewhere.push(key);
        }
    }

    fn key(&mut self, key: Key) {
        self.island.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        self.frame(1.0 / 60.0);
    }

    /// The mouse goes down there. A click gives the island the keyboard before anything else.
    fn down(&mut self, (x, y): (f32, f32)) {
        self.island.pointer_move(x, y);
        self.keys(true);
        self.island.pointer_down(x, y);
        self.frame(0.001);
    }

    /// The mouse is let go there. Who watches the screen may be told before the press has been handled.
    fn up(&mut self, (x, y): (f32, f32)) {
        self.island.pointer_up(x, y);
        if self.watched {
            self.island.update(|s, tx| s.let_go(tx));
            self.run();
        }
        self.frame(0.001);
    }

    /// The middle of a button.
    fn button(&self, name: &str) -> (f32, f32) {
        let [x, y, w, h] = self.island.find_by_role("button", name).expect(name).rect;
        (x + w / 2.0, y + h / 2.0)
    }

    /// A place on the words of a question, beside its buttons.
    fn words(&self) -> (f32, f32) {
        let [x, y, _, _] = self.island.presented("island").unwrap().0;
        (x + 40.0, y + 45.0)
    }

    fn click_at(&mut self, at: (f32, f32)) {
        self.down(at);
        self.up(at);
    }

    /// A click on a button, as fast as a hand can be.
    fn click(&mut self, name: &str) {
        self.click_at(self.button(name));
    }

    /// Presses a button as a screen reader does.
    fn reader(&mut self, name: &str) {
        let click = rune::a11y::Action::Click;
        let pressed = self.island.accessibility_action_by_role("button", name, click, None);
        pressed.expect("it is there");
        self.frame(1.0 / 60.0);
    }

    fn answers(&self) -> Vec<String> {
        let said = self.said().into_iter();
        said.filter(|said| said.contains("answer")).collect()
    }
}

fn brief(what: &Do) -> String {
    match what {
        Do::Show(shown) => format!("show {}", format!("{:?}", shown.now).split(' ').next().unwrap()),
        Do::Room(room) => format!("room {room}"),
        Do::TakeKeys => "take keys".into(),
        Do::GiveKeys => "give keys".into(),
        Do::Took(text) => format!("took {text}"),
        Do::Look => "look".into(),
        Do::Watch(on) => format!("watch {on}"),
        Do::Copy(text) => format!("copy {text}"),
        Do::OpenLink(url) => format!("link {url}"),
        Do::AskToTerminal(slot) => format!("ask to terminal {slot}"),
        Do::AskToQuit {
            working,
            open,
            schedules,
        } => format!("ask to quit {working} {open} {schedules}"),
        Do::KeepPlaces(places) => format!("keep {places:?}"),
        Do::Window => "window".into(),
        Do::Keep(settings) => format!("keep {} {}", settings.folder, settings.every),
        Do::Leave => "leave".into(),
        Do::Quit => "quit".into(),
    }
}

// ---- waja ----

/// The keeper holds one chat, which the app has asked for.
fn with_a_kept_chat(broken: Option<&str>) -> Bench {
    let mut b = Bench::started();
    b.waja.0.lock().unwrap().broken = broken.map(str::to_string);
    let tell = b.waja.0.lock().unwrap().tell.clone().expect("the port is watched");
    let held = Held {
        key: 7,
        number: None,
        chat: Some("a1".into()),
        agent: None,
        cwd: "/home/me/Waja".into(),
        every: false,
        permissions: Default::default(),
        working: true,
        waiting: 0,
        at: Some(0),
        last_id: 5,
        generation: 0,
        limit: None,
        parent: None,
        room: None,
        thread: false,
    };
    let (tie, held) = (Tie::Kept, vec![held]);
    tell(Tied { tie, held });
    b.run();
    b.answer(
        "chat a1 until=0",
        Ok(r#"{"chat":{"id":"a1","title":"One","cwd":"/w","items":[]}}"#),
    );
    let said = b.said();
    assert!(said.contains(&"attach 7 at Some(0)".to_string()), "{said:?}");
    b
}

#[test]
fn a_kept_chat_is_taken_over_and_left_alone() {
    let mut b = with_a_kept_chat(None);
    b.says(0, r#"{"session":{"id":"a1","protocol":2,"features":[]}}"#);
    b.says(0, r#"{"turn":{"why":"schedule","at":0}}"#);
    let sink = b.waja.0.lock().unwrap().sinks[0].clone();
    sink(Incoming::Caught { worked: Some(3.0) });
    b.run();
    let slot = b.shell.chats()[0].slot;
    b.act(Action::Stop { slot });
    let said = b.said();
    let stops = |said: &String| said.starts_with("0 <- ") && said.contains("stop");
    assert!(said.iter().any(stops), "{said:?}");
    b.did();
    b.act(Action::QuitKeeping);
    assert_eq!(b.said(), ["hang up", "0 is let go"], "no chat is closed");
    assert!(b.did().contains(&"quit".to_string()));

    let mut b = with_a_kept_chat(None);
    b.act(Action::Quit);
    assert_eq!(b.said(), ["stop all"]);
    b.gone(0, None);
    assert!(b.did().contains(&"quit".to_string()));

    // the computer is turned off: nothing is to go on there
    let b = with_a_kept_chat(None);
    b.desk.end();
    assert_eq!(b.said(), ["end"]);
}

#[test]
fn a_chat_that_cannot_be_taken_over_says_why() {
    let b = with_a_kept_chat(Some("the link is gone"));
    let said = b.shell.chats()[0].trouble.clone();
    assert_eq!(said, Some(Trouble::Said("the link is gone".into())));
}

#[test]
fn a_message_goes_the_whole_way_and_its_answer_comes_back() {
    let mut b = Bench::started();
    b.touch(Touch::Press);
    b.island.frame(0.0);
    b.key(Key::Text("ทำกราฟ".into()));
    b.key(Key::Enter);
    let said = b.said();
    assert_eq!(said[0], "open in /home/me/Waja");
    assert!(said[1].starts_with("0 <- ") && said[1].contains("ทำกราฟ"), "{said:?}");
    assert_eq!(b.island.state.draft.text, "", "the field is free again");
    assert_eq!(b.shell.island_draft(), "");
    b.says(0, r#"{"session":{"id":"a1","protocol":2,"features":[]}}"#);
    b.says(0, TURN);
    assert!(matches!(b.shows(), Island::Act { .. }));
    b.says(0, r#"{"assistant":{"text":"เสร็จแล้ว มีสามแท่ง"}}"#);
    b.says(0, DONE);
    let Card::Say(said) = &b.island.state.card else {
        panic!("{:?}", b.island.state.card)
    };
    assert_eq!(said.text, "เสร็จแล้ว มีสามแท่ง");
    b.wait(SAY + 1.0);
    assert_eq!(b.shows(), Island::Rest);
}

#[test]
fn what_comes_before_the_port_is_there_waits_for_it() {
    let mut b = Bench::new();
    b.touch(Touch::Shortcut);
    assert_eq!(b.shows(), Island::Panel, "the island is there at once");
    b.sends("hello");
    assert!(b.said().is_empty());
    b.begin();
    let said = b.said();
    assert_eq!(said[0], "open in /home/me/Waja");
    assert!(said[1].contains("hello"), "{said:?}");
    assert_eq!(
        said[2..4],
        ["query setup in /home/me/Waja", "query chats in /home/me/Waja"]
    );
}

fn connects(id: &str) -> Action {
    Action::ConnectApp(ConnectApp {
        id: Some(id.into()),
        ..Default::default()
    })
}

#[test]
fn an_app_is_held_until_its_connection_has_come_to_its_end() {
    let mut b = Bench::started();
    b.act(connects("linear"));
    assert_eq!(b.said(), ["connect Some(\"linear\") in /home/me/Waja"]);
    let (visit, done) = std::mem::take(&mut b.waja.0.lock().unwrap().connects[0]);
    visit.unwrap()("https://mcp.example.com/authorize".into());
    b.run();
    assert_eq!(b.did(), ["link https://mcp.example.com/authorize"]);
    assert!(b.said().is_empty(), "it goes on");
    done.unwrap()(Err("no".into()));
    b.run();
    assert_eq!(b.said(), ["the app is let go", "query apps in /home/me/Waja"]);
    b.act(connects("linear"));
    b.said();
    let app = Some("linear".into());
    b.act(Action::StopConnect { app });
    assert_eq!(b.said(), ["the app is let go"]);
}

#[test]
fn an_app_waits_for_the_port_and_is_told_where_none_can_be_connected() {
    let mut b = Bench::new();
    b.act(connects("linear"));
    b.begin();
    assert_eq!(b.said()[0], "connect Some(\"linear\") in /home/me/Waja");
    let mut b = Bench::started();
    b.waja.0.lock().unwrap().broken = Some("no".into());
    b.act(connects("linear"));
    assert!(b.shell.connecting(Some("linear")).is_none());
    assert!(b.shell.app_refusal(Some("linear")).is_some());
}

#[test]
fn a_program_that_does_not_start_is_told_on_the_island() {
    let mut b = Bench::started();
    b.waja.0.lock().unwrap().broken = Some(words::FOLDER_NOT_THERE.into());
    b.sends("hello");
    let Card::Say(said) = &b.island.state.card else {
        panic!("{:?}", b.island.state.card)
    };
    assert_eq!((said.good, said.text.as_str()), (false, words::FOLDER_NOT_THERE));
    assert_eq!(b.said().len(), 1, "nothing is sent to nobody");
    // the way on is there
    b.waja.0.lock().unwrap().broken = None;
    b.wait(1.0);
    b.click(words::AGAIN);
    let said = b.said();
    assert!(said[1].contains("hello"), "{said:?}");
}

#[test]
fn a_chat_that_is_gone_can_be_opened_again_at_once() {
    let mut b = Bench::started();
    let slot = b.works();
    b.gone(0, None);
    assert_eq!(b.said()[0], "0 is let go", "nothing of it is kept");
    assert!(matches!(b.shows(), Island::Say { .. }));
    b.wait(1.0);
    b.click(words::GO_ON);
    b.answer(
        "chat a1",
        Ok(r#"{"chat":{"id":"a1","title":"","cwd":"/w","items":[]}}"#),
    );
    let said = b.said();
    assert!(said.contains(&r#"1 <- {"continue":{}}"#.to_string()), "{said:?}");
    b.act(Action::Stop { slot });
    b.says(1, TURN);
    b.act(Action::Stop { slot });
    assert!(b.said().last().unwrap().starts_with("1 <- "), "to the new one");
}

#[test]
fn a_text_for_an_app_that_is_not_ready_stays_and_the_setup_opens() {
    let mut b = Bench::new();
    b.begin();
    b.answer("setup", Ok(NOT_READY));
    b.did();
    b.touch(Touch::Shortcut);
    b.island.frame(0.0);
    b.key(Key::Text("hello".into()));
    b.key(Key::Enter);
    b.answer("setup", Ok(NOT_READY));
    let did = b.did();
    assert!(did.contains(&"window".to_string()), "{did:?}");
    assert_eq!(b.shell.page(), Page::Setup);
    assert_eq!(b.shell.island_draft(), "hello");
    assert_eq!(b.island.state.draft.text, "hello");
    assert!(!did.iter().any(|did| did.starts_with("took")), "{did:?}");
    // it goes out by itself later, and then the field is free
    b.touch(Touch::Shortcut);
    b.act(Action::Send { from: From::Island });
    b.answer("setup", Ok(READY));
    assert_eq!(b.island.state.draft.text, "");
}

#[test]
fn the_folder_is_made_when_the_user_confirms_it() {
    let folder = Folder::new();
    let path = |name: &str| folder.file(name).display().to_string();
    let mut b = Bench::started();
    let confirms = |b: &mut Bench, path: String| {
        b.act(Action::SetFolder { path });
        until("the folder is there or not", || {
            b.run();
            b.shell.changing().is_none() || !b.said().is_empty()
        });
        if b.shell.changing().is_some() {
            b.answer("setup", Ok(READY));
        }
    };
    let new = path("a/Waja");
    confirms(&mut b, new.clone());
    assert!(folder.file("a/Waja").is_dir(), "with the one above it");
    assert_eq!(b.shell.settings().folder, new);
    // what is in there stays
    std::fs::write(folder.file("a/Waja/notes"), "mine").unwrap();
    confirms(&mut b, new.clone());
    assert_eq!(folder.read("a/Waja/notes"), "mine");
    // something else is in its place
    confirms(&mut b, path("a/Waja/notes"));
    let why = b.shell.wrong(Step::Folder).expect("it is told");
    assert!(why.starts_with(words::FOLDER_NOT_MADE), "{why}");
    assert_eq!(b.shell.settings().folder, new, "the old one is kept");
}

/// It is tried before anybody says that it is fine.
#[test]
fn a_folder_in_which_nothing_can_be_written_is_refused() {
    let folder = Folder::new();
    let place = folder.file("locked");
    std::fs::create_dir(&place).unwrap();
    let rights = |mode| std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
    let makes = || folder::make(&place.display().to_string());
    for mode in [0o000, 0o500, 0o300] {
        rights(mode);
        let made = makes();
        rights(0o700);
        let why = made.expect_err("it cannot be used");
        assert!(why.starts_with(words::FOLDER_NOT_WRITTEN), "{mode:o}: {why}");
    }
    std::fs::write(place.join("notes"), "mine").unwrap();
    assert_eq!(makes(), Ok(()));
    let left = std::fs::read_dir(&place).unwrap().map(|file| file.unwrap().file_name());
    assert_eq!(left.collect::<Vec<_>>(), ["notes"], "nothing of ours stays");
}

#[test]
fn what_is_typed_is_never_lost_by_what_arrives() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.island.frame(0.0);
    for part in ["half ", "a ", "tho"] {
        b.key(Key::Text(part.into()));
        b.says(0, r#"{"delta":{"text":"more"}}"#);
        b.says(0, ASK);
        b.wait(2.0);
        assert_eq!(b.shows(), Island::Panel, "no question covers it");
    }
    assert_eq!(b.island.state.draft.text, "half a tho");
    assert_eq!(b.shell.island_draft(), "half a tho");
}

// ---- the effects ----

#[test]
fn each_effect_is_carried_out() {
    let mut b = Bench::started();
    b.works();
    b.says(0, DONE);
    b.did();
    let slot = b.shell.chats()[0].slot;
    b.act(Action::ToTerminal { slot });
    assert_eq!(b.said().last().map(String::as_str), Some("0 closes"));
    b.gone(0, None);
    let copied: Vec<String> = b.did().into_iter().filter(|did| did.starts_with("copy")).collect();
    assert_eq!(copied, ["copy cd '/home/me/Waja' && '/waja' resume a1"]);
    b.act(Action::Page(Page::Chat));
    assert!(b.did().contains(&"window".to_string()));
    b.act(Action::Quit);
    assert!(b.did().contains(&"quit".to_string()));
}

#[test]
fn other_settings_are_kept() {
    let mut b = Bench::started();
    let manual = || Action::SetPermission(waja_protocol::PermissionMode::Manual);
    b.act(manual());
    assert_eq!(b.did(), ["keep /home/me/Waja false"]);
    b.act(manual());
    assert!(b.did().is_empty(), "they are the same");
}

#[test]
fn quitting_asks_in_the_window_while_something_works() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.did();
    b.act(Action::AskQuit);
    let did = b.did();
    assert!(did.contains(&"ask to quit 1 false 0".to_string()), "{did:?}");
    assert!(did.contains(&"window".to_string()) && !did.contains(&"quit".to_string()));
    assert_ne!(b.shows(), Island::Panel, "the window has the keyboard");
    assert!(!b.said().contains(&"0 closes".to_string()), "nobody has said yes");
    b.act(Action::Quit);
    assert_eq!(b.said(), ["0 closes"]);
    let did = b.did();
    assert!(did.contains(&"leave".to_string()) && !did.contains(&"quit".to_string()));
    b.gone(0, None);
    assert_eq!(b.did(), ["quit"]);
}

/// One that does not end at all must not hold the app.
#[test]
fn the_app_ends_after_four_seconds_whatever_its_programs_do() {
    let mut b = Bench::started();
    b.works();
    b.act(Action::Quit);
    b.did();
    b.wait(3.9);
    assert!(!b.did().contains(&"quit".to_string()), "they have their time");
    b.wait(0.2);
    assert_eq!(b.did(), ["quit"]);
    assert_eq!(b.wait(60.0), Vec::<f64>::new(), "it was said once");
}

/// Nothing runs yet, though a text waits for its chat.
#[test]
fn an_app_that_has_started_nothing_ends_at_once() {
    let mut b = Bench::new();
    b.sends("make a graph");
    b.act(Action::Quit);
    b.wait(0.01);
    assert_eq!(b.did().iter().filter(|did| *did == "quit").count(), 1);
}

/// The Dock, the menu bar and a second start of the app open it too.
#[test]
fn the_window_is_opened_from_elsewhere() {
    let mut b = Bench::started();
    b.touch(Touch::Shortcut);
    b.did();
    let done = b.desk.window(&b.shell, b.now);
    b.does(done);
    let did = b.did();
    assert_eq!(b.shows(), Island::Rest, "the panel closes");
    assert_eq!(did.last().map(String::as_str), Some("window"), "{did:?}");
    b.act(Action::Quit);
    b.did();
    assert!(b.desk.window(&b.shell, b.now).is_empty(), "it is about to end");
}

#[test]
fn a_chat_that_works_is_asked_about_in_the_window() {
    let mut b = Bench::started();
    b.works();
    b.did();
    let slot = b.shell.chats()[0].slot;
    b.act(Action::ToTerminal { slot });
    assert_eq!(b.did(), [format!("ask to terminal {slot}")]);
    assert!(!b.said().contains(&"0 closes".to_string()), "nobody has said yes");
}

#[test]
fn an_address_is_opened_only_if_it_may_be() {
    let mut b = Bench::started();
    b.did();
    for url in ["file:///etc/hosts", "https://example.com/a"] {
        b.act(Action::OpenLink { url: url.into() });
    }
    assert_eq!(b.did(), ["link https://example.com/a"]);
}

#[test]
fn opening_the_window_closes_the_panel() {
    let mut b = Bench::started();
    b.touch(Touch::Shortcut);
    b.wait(1.0);
    b.click(words::OPEN_APP);
    assert_eq!(b.shows(), Island::Rest);
    let did = b.did();
    let at = |what: &str| {
        did.iter()
            .position(|did| did == what)
            .unwrap_or_else(|| panic!("{what}: {did:?}"))
    };
    assert!(
        at("give keys") < at("window"),
        "the window is what gets the keyboard: {did:?}"
    );
}

// ---- a question ----

#[test]
fn a_fresh_question_takes_no_press() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(0.3);
    b.click(words::ALLOW_ONCE);
    assert!(b.answers().is_empty(), "0.3 seconds");
    b.wait(1.0);
    b.click(words::ALLOW_ONCE);
    assert_eq!(b.answers(), [r#"0 <- {"answer":{"id":4,"allow":"once"}}"#]);
    // the next one comes up in the same place, under the same finger
    b.says(0, ASKED);
    b.says(0, ASK);
    b.click(words::ALLOW_ONCE);
    b.wait(FRESH - 0.05);
    b.click(words::ALLOW_ONCE);
    assert!(b.answers().is_empty(), "it is another question");
    b.wait(0.5);
    b.click(words::REFUSE);
    assert_eq!(b.answers(), [r#"0 <- {"answer":{"id":4,"allow":"no"}}"#]);
}

/// The island grows while a question comes up, and its buttons go down with it. Somebody presses one
/// where it is seen, at any time.
#[test]
fn a_button_that_is_on_its_way_takes_no_press() {
    let mut answered = vec![];
    for frames in (0..80).step_by(4).chain([79]) {
        let mut b = Bench::started();
        b.works();
        b.says(0, ASK);
        let mut stood = (0.0, b.button(words::ALLOW_ONCE));
        for _ in 0..frames {
            b.frame(1.0 / 60.0);
            b.wait(0.0);
            let there = b.button(words::ALLOW_ONCE);
            let moved = (there.1 - stood.1.1).abs() > 1.5 || (there.0 - stood.1.0).abs() > 1.5;
            stood = if moved {
                (0.0, there)
            } else {
                (stood.0 + 1.0 / 60.0, stood.1)
            };
        }
        b.click(words::ALLOW_ONCE);
        if !b.answers().is_empty() {
            assert!(
                stood.0 > FRESH - 0.04,
                "{frames} frames: it stood there for {}",
                stood.0
            );
            answered.push(frames);
        }
    }
    assert!(answered.last() == Some(&79) && answered.len() > 5, "{answered:?}");
}

/// The first press was for the words, or for another button.
#[test]
fn the_second_press_of_a_double_click_answers_nothing() {
    for pause in [0.05, 0.3, 0.5] {
        let mut b = Bench::started();
        b.works();
        b.says(0, ASK);
        b.wait(2.0);
        b.click_at(b.words());
        b.wait(pause);
        b.click(words::ALLOW_TURN);
        assert_eq!(b.answers().len(), usize::from(pause > FRESH), "{pause}");
    }
}

/// While the display sleeps nothing is drawn, and nobody has seen the question.
#[test]
fn a_question_is_fresh_until_it_has_been_seen() {
    let mut b = Bench::started();
    b.works();
    b.dark = true;
    b.says(0, ASK);
    b.wait(3600.0);
    assert_eq!(b.desk.until(), None, "there is nothing to wait for");
    b.touch(Touch::PressOutside);
    b.touch(Touch::Escape);
    b.dark = false;
    b.frame(0.0);
    b.click(words::ALLOW_ONCE);
    b.wait(FRESH - 0.05);
    b.click(words::ALLOW_ONCE);
    assert!(b.answers().is_empty());
    b.wait(1.0);
    b.click(words::ALLOW_ONCE);
    assert_eq!(b.answers().len(), 1);
}

/// The overlay may be hidden in the moment in which it would have been drawn.
#[test]
fn a_frame_that_never_came_to_the_screen_does_not_count() {
    let mut b = Bench::started();
    b.works();
    b.dark = true;
    b.says(0, ASK);
    b.island.frame(0.0);
    let screen = b.island.core_mut();
    for id in screen.take_after_presented() {
        screen.answer_after_presented(id, PresentedOutcome::Discarded);
    }
    b.island.frame(0.0);
    b.run();
    b.wait(1.0);
    let Island::Ask { .. } = b.shows() else {
        panic!("{:?}", b.shows())
    };
    assert!(!b.island.state.ready);
    b.dark = false;
    b.wait(1.0);
    b.wait(1.0);
    assert!(b.island.state.ready);
}

#[test]
fn a_screen_reader_presses_also_after_an_early_click() {
    for place in [None, Some(words::ALLOW_ONCE), Some(words::REFUSE)] {
        let mut b = Bench::started();
        b.works();
        b.says(0, ASK);
        b.wait(0.1);
        let place = place.map_or_else(|| b.words(), |name| b.button(name));
        b.click_at(place);
        b.wait(1.0);
        b.reader(words::ALLOW_ONCE);
        assert_eq!(b.answers(), [r#"0 <- {"answer":{"id":4,"allow":"once"}}"#]);
    }
}

/// What somebody does before they type.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Begin {
    Nothing,
    /// With the mouse on the words of the question.
    Words,
    /// With the mouse on this button.
    Mouse(&'static str),
    Reader(&'static str),
    /// They call the question with the shortcut.
    Shortcut,
}

const BUTTONS: [(&str, &str); 3] = [
    (words::ALLOW_ONCE, "once"),
    (words::ALLOW_TURN, "turn"),
    (words::REFUSE, "no"),
];

/// The keys that somebody types then. `Tab` stands for as many as it takes to the button.
const KEYS: [(&str, &[&str]); 13] = [
    ("nothing", &[]),
    ("Space", &[" "]),
    ("Enter", &["Enter"]),
    ("ok then, Enter", &["o", "k", " ", "t", "h", "e", "n", "Enter"]),
    ("Space, Enter", &[" ", "Enter"]),
    ("Escape, Enter, Space", &["Escape", "Enter", " "]),
    ("Tab", &["Tab"]),
    ("Tab, k, Space", &["Tab", "k", " "]),
    ("Tab, k, Enter", &["Tab", "k", "Enter"]),
    ("Tab, Escape, Space", &["Tab", "Escape", " "]),
    ("Tab, Space", &["Tab", " "]),
    ("Tab, Enter", &["Tab", "Enter"]),
    ("Tab, Space, Space, Enter", &["Tab", " ", " ", "Enter"]),
];

/// One row of the table.
#[derive(Clone, Copy, Debug)]
struct Row {
    begin: Begin,
    /// Whether the panel was open when the question came.
    over_panel: bool,
    /// How long the question has been there then, and how much later the keys come.
    at: f64,
    pause: f64,
    keys: (&'static str, &'static [&'static str]),
    /// Where Tab goes.
    button: &'static str,
    /// The keys were on their way: they reach the island though it has no keyboard any more.
    on_the_way: bool,
}

impl Row {
    fn all() -> Vec<Row> {
        let mut begins = vec![Begin::Nothing, Begin::Words, Begin::Shortcut];
        begins.extend(BUTTONS.map(|(name, _)| Begin::Mouse(name)));
        begins.extend(BUTTONS.map(|(name, _)| Begin::Reader(name)));
        let mut all = vec![];
        for begin in begins {
            for over_panel in [false, true] {
                for (at, pause) in [(0.1, 0.0), (0.1, 0.9), (1.0, 0.0)] {
                    for keys in KEYS {
                        for (button, _) in BUTTONS {
                            for on_the_way in [false, true] {
                                all.push(Row {
                                    begin,
                                    over_panel,
                                    at,
                                    pause,
                                    keys,
                                    button,
                                    on_the_way,
                                });
                            }
                        }
                    }
                }
            }
        }
        // the button matters only to Tab, and what is on its way only where the keyboard is gone
        all.retain(|row| row.keys.0.starts_with("Tab") || row.button == words::ALLOW_ONCE);
        all.retain(|row| !row.on_the_way || !row.has_keys());
        all
    }

    /// Whether the keyboard is with the island when the keys come: only because the panel was open, or
    /// because they called.
    fn has_keys(&self) -> bool {
        self.over_panel || self.begin == Begin::Shortcut
    }

    /// The only ways to an answer: a button that is pressed when the question has stood there for 400
    /// ms, or Tab to a button when the island has the keyboard, and then Space or Enter, and no click
    /// just before.
    fn answer(&self) -> Option<&'static str> {
        let pressed = match self.begin {
            Begin::Mouse(name) | Begin::Reader(name) if self.at >= FRESH => Some(name),
            _ => None,
        };
        // the shortcut over a question that covers the panel brings the panel back
        let there = self.has_keys() && !(self.over_panel && self.begin == Begin::Shortcut);
        let by_keys = self.keys.0.starts_with("Tab, Space") || self.keys.0 == "Tab, Enter";
        let clicked = matches!(self.begin, Begin::Words | Begin::Mouse(_)) && self.pause < FRESH;
        let keyed = there && by_keys && !clicked && self.at + self.pause >= FRESH;
        pressed.or(keyed.then_some(self.button))
    }

    /// What goes wrong.
    fn fails(&self) -> Option<String> {
        let mut b = Bench::started();
        b.island.set_system_reduced_motion(true); // there are many to try
        b.works();
        if self.over_panel {
            b.touch(Touch::Shortcut);
            b.frame(0.0);
        }
        b.says(0, ASK);
        assert!(matches!(b.shows(), Island::Ask { .. }));
        b.wait(self.at);
        match self.begin {
            Begin::Nothing => {}
            Begin::Words => b.click_at(b.words()),
            Begin::Mouse(name) => b.click(name),
            Begin::Reader(name) => b.reader(name),
            Begin::Shortcut => b.touch(Touch::Shortcut),
        }
        // an answer is read at once, so a click on a button may still be on its way
        b.wait(self.pause.max(0.11));
        b.elsewhere.clear();
        for key in self.keys.1 {
            let key = match *key {
                "Enter" => Key::Enter,
                "Escape" => Key::Escape,
                "Tab" if self.has_keys() || self.on_the_way => {
                    b.tab_to(self.button);
                    continue;
                }
                "Tab" => Key::Tab,
                text => Key::Text(text.into()),
            };
            if self.on_the_way {
                b.key(key);
            } else {
                b.types(key);
            }
        }
        let elsewhere = b.elsewhere.len();
        b.wait(1.0);
        let answer = self.answer();
        let wanted = answer.map(|name| BUTTONS.iter().find(|(button, _)| *button == name).unwrap().1);
        let wanted = wanted.map(|allow| format!(r#"0 <- {{"answer":{{"id":4,"allow":"{allow}"}}}}"#));
        let found = b.answers();
        if found != Vec::from_iter(wanted) {
            return Some(format!("{self:?}: {found:?}"));
        }
        // nobody's letter gets lost
        let all = self.keys.1.len();
        let lost = !self.has_keys() && !self.on_the_way && elsewhere != all;
        lost.then(|| format!("{self:?}: {elsewhere} of {all} keys reached the other program"))
    }
}

/// Every beginning, followed by all sorts of keys, early and late, over nothing and over an open panel.
#[test]
fn a_question_is_answered_on_purpose_or_not_at_all() {
    let all = Row::all();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let part = all.len().div_ceil(threads);
        let parts = all
            .chunks(part)
            .map(|rows| scope.spawn(|| rows.iter().filter_map(Row::fails).collect()));
        let parts: Vec<std::thread::ScopedJoinHandle<Vec<String>>> = parts.collect();
        parts.into_iter().flat_map(|part| part.join().unwrap()).collect()
    });
    assert!(wrong.is_empty(), "{} of {}: {wrong:#?}", wrong.len(), all.len());
}

/// A question never finds the focus of somebody else on one of its buttons.
#[test]
fn a_question_unfolds_without_the_focus() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.frame(0.0);
    for _ in 0..6 {
        b.key(Key::Tab); // through the buttons of the panel
        b.says(0, ASK);
        b.wait(1.0);
        assert_eq!(b.focus(), None, "{:?}", b.shows());
        // and the next one, when this one was answered with the keyboard
        b.tab_to(words::ALLOW_ONCE);
        b.key(Key::Enter);
        b.says(0, ASKED);
        b.says(0, ASK);
        b.wait(1.0);
        assert_eq!(b.focus(), None, "{:?}", b.shows());
        b.says(0, ASKED);
        b.frame(0.0);
    }
}

#[test]
fn an_early_tab_goes_nowhere() {
    for over_panel in [false, true] {
        let mut b = Bench::started();
        b.works();
        if over_panel {
            b.touch(Touch::Shortcut);
            b.frame(0.0);
        }
        b.says(0, ASK);
        b.wait(0.1);
        // a question that covers the panel has the keyboard, and another one is called
        if !over_panel {
            b.touch(Touch::Shortcut);
        }
        let ring = |b: &Bench| b.island.elements().iter().any(|e| e.focused || e.focus_visible);
        b.key(Key::Tab);
        assert!(!ring(&b));
        b.wait(1.0);
        b.key(Key::Tab);
        assert!(ring(&b), "now it does");
    }
}

#[test]
fn a_press_with_the_mouse_leaves_no_focus_behind() {
    for at in [0.1, 1.0] {
        for place in [
            None,
            Some(words::ALLOW_ONCE),
            Some(words::ALLOW_TURN),
            Some(words::REFUSE),
        ] {
            let mut b = Bench::started();
            b.works();
            b.says(0, ASK);
            b.wait(at);
            let place = place.map_or_else(|| b.words(), |name| b.button(name));
            b.down(place);
            assert_eq!(b.focus(), None, "{at}");
            b.up(place);
            assert_eq!(b.focus(), None, "{at}");
        }
    }
}

/// The mouse goes down on one thing and up on another, or on the same one once it has changed.
#[test]
fn a_press_counts_only_where_and_when_it_began() {
    // on the work that stood there, up on the button that came up
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    let once = b.button(words::ALLOW_ONCE);
    let refuse = b.button(words::REFUSE);
    b.says(0, ASKED);
    b.touch(Touch::Enter);
    b.wait(1.0);
    b.down(once);
    b.says(0, ASK);
    b.wait(1.0);
    b.up(once);
    assert!(b.answers().is_empty());
    // from one button to another, and from the words to a button
    for from in [refuse, b.words()] {
        b.down(from);
        b.island.pointer_move(once.0, once.1);
        b.frame(0.001);
        b.up(once);
        assert!(b.answers().is_empty());
    }
    // on this question, up on the next
    b.down(once);
    b.says(0, ASKED);
    b.says(0, ASK);
    b.wait(1.0);
    b.up(once);
    assert!(b.answers().is_empty());
    // early, and up when it takes a press
    b.says(0, ASKED);
    b.says(0, ASK);
    b.down(once);
    b.wait(1.0);
    b.up(once);
    assert!(b.answers().is_empty());
    b.click(words::ALLOW_ONCE);
    assert_eq!(b.answers().len(), 1);
}

#[test]
fn a_second_enter_answers_no_question() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.island.frame(0.0);
    b.key(Key::Text("and this".into()));
    b.says(0, ASK);
    assert_eq!(b.shows(), Island::Panel);
    b.did();
    b.key(Key::Enter);
    assert!(matches!(b.shows(), Island::Ask { .. }), "it unfolds as they send");
    assert!(
        b.did().contains(&"give keys".to_string()),
        "and the keyboard is not its own"
    );
    b.key(Key::Enter); // it may still be on its way
    b.wait(1.0);
    b.key(Key::Enter);
    assert!(b.answers().is_empty());
}

// ---- the keyboard ----

#[test]
fn a_question_that_unfolds_by_itself_does_not_take_the_keyboard() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(5.0);
    let did = b.did();
    assert!(!did.contains(&"take keys".to_string()), "{did:?}");
}

#[test]
fn the_keyboard_goes_back_when_the_island_needs_it_no_more() {
    let gives = |b: &mut Bench| b.did().contains(&"give keys".to_string());
    // somebody goes to the buttons of a question
    let asks = |b: &mut Bench| {
        b.says(0, ASK);
        b.wait(1.0);
        b.touch(Touch::Shortcut);
        b.tab_to(words::ALLOW_ONCE);
        assert!(b.keyboard && !gives(b));
    };

    let mut b = Bench::started();
    b.works();
    asks(&mut b);
    b.click(words::ALLOW_ONCE);
    assert!(gives(&mut b), "it has its answer");
    b.says(0, ASKED);

    asks(&mut b);
    b.key(Key::Text(" ".into()));
    assert_eq!(b.answers().len(), 2);
    assert!(gives(&mut b), "it has its answer");
    b.says(0, ASKED);

    asks(&mut b);
    b.says(0, ASKED);
    assert!(gives(&mut b), "somebody answered it elsewhere");

    asks(&mut b);
    b.touch(Touch::Escape);
    assert!(gives(&mut b), "it is folded");

    for how in [Touch::Shortcut, Touch::Escape] {
        b.touch(Touch::Shortcut);
        assert!(b.did().contains(&"take keys".to_string()));
        b.touch(how);
        assert!(gives(&mut b), "the panel is closed by {how:?}");
    }
    // a click on a button of the work
    b.touch(Touch::Enter);
    b.keys(true);
    assert!(!gives(&mut b), "the button is still down");
    let slot = b.shell.chats()[0].slot;
    b.act(Action::Stop { slot });
    assert!(gives(&mut b));
    assert!(!gives(&mut b), "once");
}

/// A click gives the island the keyboard, but nobody has called it.
#[test]
fn a_click_on_a_question_leaves_the_keyboard_where_it_was() {
    let places = [
        None,
        Some(words::ALLOW_ONCE),
        Some(words::ALLOW_TURN),
        Some(words::REFUSE),
    ];
    for at in [0.1, 1.0] {
        for place in places {
            let mut b = Bench::started();
            b.works();
            b.says(0, ASK);
            b.wait(at);
            let place = place.map_or_else(|| b.words(), |name| b.button(name));
            b.down(place);
            assert!(b.keyboard, "a press must not be cut off");
            b.up(place);
            if place == b.words() || at < FRESH {
                assert!(!b.keyboard, "at once");
            }
            b.wait(0.11);
            assert!(!b.keyboard, "{at}");
            let answered = at > FRESH && place != b.words();
            assert_eq!(b.answers().len(), usize::from(answered));
            assert!(matches!(b.shows(), Island::Ask { .. }), "and the question stays");
            b.types(Key::Text("o".into()));
            assert_eq!(b.elsewhere.len(), 1);
        }
    }
    // the system may tell of the keyboard after the click is over
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    b.touch(Touch::LetGo { on_button: false });
    b.keys(true);
    assert!(!b.keyboard);
    // but a click that was over long before has nothing to do with the next one
    b.touch(Touch::LetGo { on_button: false });
    b.wait(1.0);
    b.keys(true);
    b.wait(1.0);
    assert!(b.keyboard, "the mouse is still down");
    b.touch(Touch::LetGo { on_button: false });
    assert!(!b.keyboard);
}

/// They mark a part of the command, or pull its bar.
#[test]
fn the_keyboard_stays_until_the_mouse_is_let_go() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    let (x, y) = b.words();
    b.down((x, y));
    for n in 0..5_u8 {
        b.island.pointer_move(x + 20.0 * f32::from(n), y + 20.0);
        b.wait(10.0);
        assert!(b.keyboard);
    }
    b.up((x + 80.0, y + 20.0));
    assert!(!b.keyboard);
    assert!(b.answers().is_empty());
    // On a button it stays a little longer: the overlay would go in the middle of the press.
    let once = b.button(words::ALLOW_ONCE);
    b.down(once);
    b.island.update(|s, tx| s.let_go(tx));
    b.run();
    assert!(b.keyboard, "the press may still be on its way");
    b.up(once);
    assert_eq!(b.answers().len(), 1);
}

/// The way by keyboard.
#[test]
fn the_shortcut_calls_the_keyboard_to_a_question() {
    let called = || {
        let mut b = Bench::started();
        b.works();
        b.says(0, ASK);
        b.wait(1.0);
        b.did();
        b.touch(Touch::Shortcut);
        assert_eq!(b.did().iter().filter(|did| *did == "take keys").count(), 1);
        assert!(b.keyboard);
        assert!(matches!(b.shows(), Island::Ask { .. }), "nothing is folded");
        b.frame(0.0);
        assert_eq!(b.focus(), None);
        b
    };
    let text = |text: &str| Key::Text(text.into());
    // what nothing there is for does nothing, and the keyboard stays
    let mut b = called();
    for key in [text("o"), text(" "), Key::Enter] {
        b.types(key);
        b.wait(60.0);
        assert!(b.keyboard && matches!(b.shows(), Island::Ask { .. }));
    }
    assert!(b.answers().is_empty());
    assert_eq!(b.island.state.draft.text, "");
    // the first button that Tab comes to, behind the command, is the first one
    b.types(Key::Tab);
    b.types(Key::Tab);
    assert_eq!(b.focus().as_deref(), Some(words::ALLOW_ONCE));
    b.types(text(" "));
    assert_eq!(b.answers(), [r#"0 <- {"answer":{"id":4,"allow":"once"}}"#]);
    assert!(!b.keyboard, "it has its answer");
    // Escape folds it
    let mut b = called();
    b.types(Key::Escape);
    assert_eq!(b.shows(), Island::Compact);
    assert!(!b.keyboard);
    // it is gone
    let mut b = called();
    b.says(0, ASKED);
    assert!(!b.keyboard);
    // the next one was not called
    let mut b = called();
    b.says(0, ASKED);
    b.says(0, ASK);
    b.wait(1.0);
    assert!(!b.keyboard);
    // somebody answers it with the mouse
    let mut b = called();
    b.click(words::REFUSE);
    b.wait(0.11);
    assert_eq!(b.answers().len(), 1);
    assert!(!b.keyboard);
    // a click on its words ends the call
    let mut b = called();
    b.click_at(b.words());
    assert!(!b.keyboard);
    assert!(b.answers().is_empty());
    // it has its answer, and waja has not said so yet: there is nothing to call
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    b.click(words::REFUSE);
    assert!(matches!(b.shows(), Island::Ask { .. }));
    b.touch(Touch::Shortcut);
    assert_eq!(b.shows(), Island::Panel);
    // pressed again it folds the question and opens the panel
    let mut b = called();
    b.touch(Touch::Shortcut);
    assert_eq!(b.shows(), Island::Panel);
    assert!(b.keyboard);
    let Card::Panel(panel) = &b.island.state.card else {
        panic!("{:?}", b.island.state.card)
    };
    assert_eq!(panel.waits.len(), 1, "the question is a row");
    // they go elsewhere, and it has to be called again
    let mut b = called();
    b.tab_to(words::REFUSE);
    b.keys(false);
    b.frame(0.0);
    assert!(matches!(b.shows(), Island::Ask { .. }), "the question stays");
    assert_eq!(b.focus(), None);
    b.click_at(b.words());
    assert!(!b.keyboard);
    b.touch(Touch::Shortcut);
    assert!(b.keyboard && matches!(b.shows(), Island::Ask { .. }));
}

/// Nobody can tell when the mouse is let go: the next key gives the keyboard back.
#[test]
fn a_keyboard_that_is_left_behind_goes_with_the_next_key() {
    for key in [Key::Text("o".into()), Key::Enter, Key::Tab] {
        let mut b = Bench::started();
        b.works();
        b.says(0, ASK);
        b.wait(1.0);
        b.keys(true);
        b.key(key.clone());
        assert!(!b.keyboard, "{key:?}");
        assert!(b.answers().is_empty() && b.focus().is_none());
    }
}

/// Where a question covers the panel the island has the keyboard already, so there is nothing to call.
#[test]
fn the_shortcut_brings_back_a_panel_that_a_question_covers() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.frame(0.0);
    b.says(0, ASK);
    b.wait(1.0);
    b.touch(Touch::Shortcut);
    assert_eq!(b.shows(), Island::Panel);
    assert!(b.keyboard);
}

/// The keyboard comes a moment after it was asked for, and the panel may be closed again by then.
#[test]
fn a_keyboard_that_comes_too_late_is_given_back() {
    let mut b = Bench::started();
    b.late = true;
    b.touch(Touch::Shortcut);
    b.touch(Touch::Shortcut);
    assert_eq!(b.shows(), Island::Rest);
    b.did();
    b.keys(true);
    assert_eq!(b.did(), ["give keys"]);
    // and a third press opens it, while the keyboard goes back and forth
    b.touch(Touch::Shortcut);
    b.keys(true);
    b.touch(Touch::Shortcut);
    b.touch(Touch::Shortcut);
    assert_eq!(b.shows(), Island::Panel);
    let done = b.desk.keys(&mut b.shell, false, b.now);
    assert!(done.is_empty(), "it is the one that was given back: {done:?}");
}

/// A press may have nothing to follow it: the mouse went down on a button and up beside it.
#[test]
fn a_keyboard_that_a_click_brought_for_nothing_is_given_back() {
    let mut b = Bench::started();
    b.sends("hello");
    b.says(0, TURN);
    b.wait(0.5);
    let stop = b.button(words::STOP);
    b.down(stop);
    assert!(b.keyboard, "the button is still down");
    b.island.pointer_move(stop.0, 700.0);
    b.up((stop.0, 700.0));
    b.wait(0.11);
    assert!(matches!(b.shows(), Island::Act { .. }), "nothing else has happened");
    assert!(!b.keyboard);
}

/// To give the keyboard back the overlay goes and comes again. Should it come with the keyboard,
/// nobody has done anything, and it must not go on like that.
#[test]
fn the_keyboard_is_not_given_back_for_ever() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.click_at(b.words());
    assert!(b.did().contains(&"give keys".to_string()));
    b.keys(true);
    b.wait(60.0);
    let did = b.did();
    assert!(!did.contains(&"give keys".to_string()), "{did:?}");
    b.key(Key::Text("o".into()));
    assert!(b.did().contains(&"give keys".to_string()), "now they type");
}

/// They were in the panel, a question covered it, and they went on in another program.
#[test]
fn the_keyboard_is_taken_only_for_something_that_the_user_does() {
    let ends: [fn(&mut Bench); 4] = [
        |b| b.says(0, ASKED),
        |b| {
            b.click(words::ALLOW_ONCE);
            b.says(0, ASKED);
        },
        |b| b.gone(0, None),
        |b| b.says(0, DONE),
    ];
    for end in ends {
        let mut b = Bench::started();
        b.works();
        b.touch(Touch::Shortcut);
        b.frame(0.0);
        b.says(0, ASK);
        b.wait(1.0);
        assert!(b.keyboard);
        b.keys(false);
        assert!(matches!(b.shows(), Island::Ask { .. }), "the question stays");
        b.did();
        end(&mut b);
        b.wait(0.1);
        let did = b.did();
        assert!(!did.contains(&"take keys".to_string()), "{did:?}");
        assert!(!b.keyboard);
        assert_ne!(b.shows(), Island::Panel);
        assert!(!matches!(b.shows(), Island::Ask { .. }));
        b.touch(Touch::Shortcut);
        assert!(b.did().contains(&"take keys".to_string()));
    }
    // nor when the keyboard did not come the first time
    let mut b = Bench::started();
    b.works();
    b.late = true;
    b.touch(Touch::Shortcut);
    b.says(0, ASK);
    b.says(0, ASKED);
    assert_eq!(b.shows(), Island::Panel);
    b.act(Action::Type {
        slot: b.shell.shown(),
        text: "in the window".into(),
    });
    let did = b.did();
    assert_eq!(did.iter().filter(|did| *did == "take keys").count(), 1, "{did:?}");
    // the text in the field stays too
    let mut b = Bench::started();
    b.touch(Touch::Shortcut);
    b.frame(0.0);
    b.key(Key::Text("half a tho".into()));
    b.keys(false);
    assert_eq!(b.shows(), Island::Rest);
    b.touch(Touch::Shortcut);
    b.frame(0.0);
    b.key(Key::Text("ught".into()));
    assert_eq!(b.island.state.draft.text, "half a thought");
    assert_eq!(b.shell.island_draft(), "half a thought");
}

/// A click on the words ends the call: who uses the mouse does not wait for Tab.
#[test]
fn a_click_on_the_words_ends_a_call() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    b.touch(Touch::Shortcut);
    assert!(b.keyboard && b.island.state.called);
    b.did();
    b.click_at(b.words());
    assert!(!b.keyboard, "{:?}", b.did());
    assert!(!b.island.state.called);
    assert!(matches!(b.shows(), Island::Ask { .. }), "the question stays");
    // and it can be called again
    b.touch(Touch::Shortcut);
    assert!(b.keyboard && b.island.state.called);
}

/// No button has its ring before Tab, so the island says what to press.
#[test]
fn a_question_that_was_called_says_how_it_is_answered() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    let says = |b: &mut Bench| {
        b.frame(0.5);
        let all = b.island.elements();
        all.iter().any(|e| e.text.as_deref() == Some(words::TAB_CHOOSES))
    };
    assert!(!says(&mut b));
    b.touch(Touch::Shortcut);
    assert!(says(&mut b));
    b.click_at(b.words());
    assert!(!says(&mut b));
}

/// A press with Ctrl is an order, and nothing on the island knows it.
#[test]
fn a_letter_with_ctrl_is_no_text() {
    for covered in [false, true] {
        let mut b = Bench::started();
        b.works();
        b.touch(Touch::Shortcut);
        b.frame(0.0);
        if covered {
            b.says(0, ASK);
            b.wait(1.0);
        } else {
            b.island.update(|_, tx| tx.blur());
        }
        let shown = b.shows();
        let mods = Mods {
            ctrl: true,
            ..Mods::default()
        };
        let key = Key::Text("a".into());
        b.island.update(move |s, tx| {
            assert!(
                !island::on_key(s, &KeyEvent { key, mods }, tx),
                "somebody else may know it"
            );
        });
        b.run();
        assert_eq!(b.island.state.draft.text, "");
        assert_eq!(b.shell.island_draft(), "");
        assert_eq!(b.shows(), shown);
    }
}

/// The panel is open and empty, and a question covers it in the moment in which they begin to type.
#[test]
fn letters_go_into_the_field_that_a_question_has_covered() {
    for after in [0.0, 0.1, 1.0] {
        let mut b = Bench::started();
        b.works();
        b.touch(Touch::Shortcut);
        b.frame(0.0);
        b.says(0, ASK);
        b.wait(after);
        assert!(matches!(b.shows(), Island::Ask { .. }));
        // faster than the island draws
        for text in ["o", "k"] {
            let key = Key::Text(text.into());
            let mods = Mods::default();
            b.island.key(KeyEvent { key, mods });
        }
        b.run();
        let key = Key::Text(" ".into());
        let mods = Mods::default();
        b.island.key(KeyEvent { key, mods });
        b.frame(0.0);
        for text in ["t", "h", "e", "n"] {
            b.key(Key::Text(text.into()));
        }
        assert_eq!(b.shows(), Island::Panel);
        assert_eq!(b.island.state.draft.text, "ok then");
        assert_eq!(b.shell.island_draft(), "ok then");
        assert!(b.keyboard);
        let Card::Panel(panel) = &b.island.state.card else {
            panic!("{:?}", b.island.state.card)
        };
        assert_eq!(panel.waits.len(), 1, "the question is a row");
        assert!(b.answers().is_empty());
        b.key(Key::Enter);
        assert!(b.said().last().unwrap().contains("ok then"));
    }
}

/// Keys that they type meanwhile would go to a program that they do not look at.
#[test]
fn a_question_over_the_panel_leaves_the_keyboard_where_it_is() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.did();
    b.says(0, ASK);
    assert!(matches!(b.shows(), Island::Ask { .. }));
    b.wait(1.0);
    b.click(words::ALLOW_ONCE);
    b.says(0, ASKED);
    assert_eq!(b.shows(), Island::Panel);
    let did = b.did();
    assert!(!did.contains(&"give keys".to_string()), "{did:?}");
}

#[test]
fn who_turns_to_another_program_closes_the_panel_and_folds_no_question() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Shortcut);
    b.keys(false);
    assert_eq!(b.shows(), Island::Compact);
    b.says(0, ASK);
    b.wait(1.0);
    b.keys(true);
    b.keys(false);
    assert!(matches!(b.shows(), Island::Ask { .. }));
    // nor what the pointer holds
    b.says(0, ASKED);
    b.touch(Touch::Enter);
    b.keys(true);
    b.keys(false);
    assert!(matches!(b.shows(), Island::Act { .. }));
}

#[test]
fn clicks_on_the_screen_are_watched_only_while_one_can_fold_something() {
    let mut b = Bench::started();
    b.works();
    let watch = |b: &mut Bench| -> Vec<String> { b.did().into_iter().filter(|did| did.starts_with("watch")).collect() };
    assert!(watch(&mut b).is_empty());
    b.touch(Touch::Shortcut);
    assert_eq!(watch(&mut b), ["watch true"]);
    b.touch(Touch::PressOutside);
    assert_eq!(watch(&mut b), ["watch false"]);
    b.says(0, ASK);
    b.wait(1.0);
    assert_eq!(watch(&mut b), ["watch true"]);
    b.touch(Touch::PressOutside);
    assert_eq!(watch(&mut b), ["watch false"]);
    assert_eq!(b.shows(), Island::Compact);
}

// ---- the pointer ----

#[test]
fn the_pointer_is_looked_for_a_moment_after_it_left() {
    let mut b = Bench::started();
    b.works();
    let [x, y, w, _] = b.island.presented("island").unwrap().0;
    let on = (x + w / 2.0, y + 10.0);
    b.island.pointer_move(on.0, on.1);
    b.island.frame(0.001);
    b.run();
    assert!(matches!(b.shows(), Island::Act { .. }));
    b.wait(1.0);
    b.did();
    // out and in again at once
    b.island.pointer_move(on.0, 700.0);
    b.island.frame(0.001);
    b.run();
    b.wait(LEAVE / 2.0);
    b.island.pointer_move(on.0, on.1);
    b.island.frame(0.001);
    b.run();
    b.wait(5.0);
    assert!(!b.did().contains(&"look".to_string()), "it is there again");
    assert!(matches!(b.shows(), Island::Act { .. }));
    // and out
    b.island.pointer_move(on.0, 700.0);
    b.island.frame(0.001);
    b.run();
    assert!(matches!(b.shows(), Island::Act { .. }));
    b.wait(LEAVE + 0.01);
    assert_eq!(b.did().iter().filter(|did| *did == "look").count(), 1);
    assert_eq!(b.shows(), Island::Compact);
}

/// The overlay goes and comes to give the keyboard back, and the pointer with it.
#[test]
fn a_pointer_that_never_left_does_not_come_again() {
    let mut b = Bench::started();
    b.works();
    b.touch(Touch::Enter);
    b.touch(Touch::Press);
    b.sends("more");
    b.touch(Touch::Sent);
    assert_eq!(b.shows(), Island::Compact);
    b.touch(Touch::Leave { really: false });
    b.touch(Touch::Enter);
    assert_eq!(b.shows(), Island::Compact, "long work would stay unfolded");
    b.touch(Touch::Leave { really: true });
    b.touch(Touch::Enter);
    assert!(matches!(b.shows(), Island::Act { .. }));
}

// ---- room and time ----

#[test]
fn the_overlay_grows_when_something_is_shown_and_shrinks_when_that_has_folded() {
    let mut b = Bench::started();
    let rooms = |b: &mut Bench| -> Vec<String> {
        let did = b.did().into_iter();
        did.filter(|did| did.starts_with("room") || did.starts_with("show"))
            .collect()
    };
    b.touch(Touch::Enter);
    assert_eq!(rooms(&mut b), ["room true", "show Peek"], "first the room");
    b.touch(Touch::Leave { really: true });
    assert_eq!(rooms(&mut b), ["show Rest"]);
    assert_eq!(b.wait(FOLD - 0.01), Vec::<f64>::new());
    // it unfolds again before the fold has ended
    b.touch(Touch::Enter);
    assert_eq!(rooms(&mut b), ["show Peek"]);
    b.wait(5.0);
    b.touch(Touch::Leave { really: true });
    b.did();
    b.wait(FOLD + 0.01);
    assert_eq!(rooms(&mut b), ["room false"]);
    // small work needs no more room than it has, once it stands there
    b.act(Action::Page(Page::Chat));
    b.did();
    b.act(Action::NewChat {
        from: From::Window,
        cwd: None,
    });
    b.act(Action::Type {
        slot: b.shell.shown(),
        text: "x".into(),
    });
    b.act(Action::Send { from: From::Window });
    assert_eq!(rooms(&mut b), ["room true", "show Compact"]);
    b.wait(FOLD + 0.01);
    let did = rooms(&mut b);
    assert!(did.contains(&"room false".to_string()), "{did:?}");
}

/// A timer is never exact. The time that was told counts, not what there would be to wait for now.
#[test]
fn a_wake_that_comes_late_does_what_was_due_and_an_early_one_nothing() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.did();
    let due = b.desk.until().expect("its buttons take a press soon");
    b.now = due - 0.001;
    assert!(b.desk.due(&mut b.shell, b.now).is_empty());
    assert_eq!(b.desk.until(), Some(due), "it is still waited for");
    b.now = due + 0.5;
    let done = b.desk.due(&mut b.shell, b.now);
    let [Do::Show(shown)] = &done[..] else {
        panic!("{done:?}")
    };
    assert!(shown.ready);
    assert_eq!(b.desk.until(), None);
}

#[test]
fn at_rest_nothing_wakes_up() {
    let mut b = Bench::started();
    assert_eq!(b.desk.until(), None);
    b.works();
    b.says(0, DONE);
    b.wait(30.0);
    assert_eq!(b.shows(), Island::Rest);
    // its program is let go when nobody used it for ten minutes, and that is all
    let woken = b.wait(3600.0);
    assert!(woken.len() < 65, "{woken:?}");
    assert!(woken[0] > 500.0, "{woken:?}");
    b.said();
    b.gone(0, None);
    assert_eq!(b.desk.until(), None);
    assert!(b.wait(100_000.0).is_empty());
    // nor while the window is open
    b.act(Action::Page(Page::Chat));
    b.wait(1.0);
    assert!(b.wait(100_000.0).is_empty());
}

#[test]
fn work_is_counted_once_a_second_and_only_where_it_is_seen() {
    let mut b = Bench::started();
    b.works();
    assert_eq!(b.shows(), Island::Compact);
    let woken = b.wait(10.0);
    assert_eq!(woken.len(), 10, "{woken:?}");
    let Card::Compact { says, .. } = &b.island.state.card else {
        panic!("{:?}", b.island.state.card)
    };
    assert_eq!(says, "1:10");
    b.says(0, ASK);
    b.wait(1.0);
    b.touch(Touch::Escape);
    b.wait(FOLD + 0.1);
    assert!(b.wait(60.0).is_empty(), "\"1 waits\" stays the same");
}

#[test]
fn what_is_shown_for_a_while_goes_by_itself() {
    let mut b = Bench::started();
    b.sends("hello");
    b.says(0, TURN);
    assert!(matches!(b.shows(), Island::Act { .. }));
    b.wait(ACT + 0.01);
    assert_eq!(b.shows(), Island::Compact);
    b.says(0, DONE);
    assert!(matches!(b.shows(), Island::Say { .. }));
    b.wait(SAY - 0.1);
    assert!(matches!(b.shows(), Island::Say { .. }));
    b.wait(0.2);
    assert_eq!(b.shows(), Island::Rest);
}

#[test]
fn nothing_is_drawn_again_when_nothing_is_new() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    b.did();
    for _ in 0..50 {
        b.says(0, r#"{"delta":{"text":"more"}}"#);
    }
    assert!(b.did().is_empty(), "a question stands there");
    assert_eq!(
        b.shell.chats()[0]
            .items
            .iter()
            .filter(|item| matches!(item, waja_app::chat::Item::User { state: Sent::Read, .. }))
            .count(),
        1
    );
    let allow = Allow::No;
    b.act(Action::Answer {
        slot: b.shell.chats()[0].slot,
        ask: b.shell.chats()[0].asks[0].id,
        allow,
    });
    assert_eq!(b.did(), ["show Ask"], "its buttons are off");
}

/// Before it begins, as it may start the keeper, and again at once when the user sets it.
#[test]
fn the_keeper_hears_of_a_schedule_that_was_set() {
    let mut b = Bench::started();
    let set = |b: &mut Bench| {
        b.act(Action::Schedule {
            whose: Whose::Chat("a1".into()),
            order: ScheduleOrder::Add {
                when: "daily 09:00".into(),
                text: "look".into(),
            },
        });
        b.said();
    };
    set(&mut b);
    b.answer("schedule of a1", Err("No space left"));
    assert!(!b.said().contains(&"schedules changed".to_string()));
    set(&mut b);
    b.answer("schedule of a1", Ok(r#"{"ok":{}}"#));
    assert!(b.said().contains(&"schedules changed".to_string()));
}

#[test]
fn the_keeper_hears_how_it_is_set() {
    let mut b = Bench::started();
    let set = |b: &Bench| b.waja.0.lock().unwrap().set.clone();
    assert_eq!(set(&b), [KeeperSettings::default()]);
    let keeper = KeeperSettings {
        minutes: None,
        tokens: Some(500),
        awake: false,
    };
    let background = Background {
        keeper: keeper.clone(),
        ..b.shell.settings().background.clone()
    };
    b.act(Action::SetBackground(background));
    assert_eq!(set(&b).last(), Some(&keeper));
}

/// A round goes out without the app. It has to know by then that the user has chosen a mode that asks.
#[test]
fn the_keeper_hears_what_a_chat_may_do_as_soon_as_it_is_chosen() {
    let mut b = Bench::started();
    let last = |b: &Bench| b.waja.0.lock().unwrap().rights.last().cloned().unwrap();
    assert_eq!(last(&b).permissions.mode, PermissionMode::Auto);
    b.act(Action::SetPermission(PermissionMode::Bypass));
    let rights = last(&b);
    assert!(!rights.every && rights.permissions.unrestricted());
    b.act(Action::SetPermission(PermissionMode::Manual));
    let rights = last(&b);
    assert_eq!((rights.every, rights.permissions.mode), (false, PermissionMode::Manual));
    assert!(!rights.permissions.allow_all_commands);
}

/// Whoever runs the rooms is heard, and what the user does there goes to them or comes back with why not.
#[test]
fn the_rooms_go_through_the_desk() {
    let item = RoomItem {
        id: "r1".into(),
        name: "Shop".into(),
        folder: "/w".into(),
        agents: vec!["ann".into()],
        lead: Some("ann".into()),
        updated: 1_800_000_000,
        last: 0,
        since: 0,
        rests: false,
        threads: vec![],
        broken: None,
        rules: RoomRules::default(),
    };
    let mut b = Bench::started();
    let tell = b
        .waja
        .0
        .lock()
        .unwrap()
        .tell_rooms
        .clone()
        .expect("the rooms are watched");
    tell(RoomNews::In(RoomsIn::Keeper));
    b.run();
    b.answer("rooms", Ok(&encode_query(&Query::Rooms(vec![item]))));
    let room = || "r1".to_string();
    b.act(Action::OpenRoom { room: room() });
    let says = |b: &mut Bench| {
        let text = "look".to_string();
        b.act(Action::TypeInRoom { room: room(), text });
        b.said();
        b.act(Action::SayInRoom { room: room() });
    };
    b.waja.0.lock().unwrap().broken = Some("The keeper is gone".into());
    says(&mut b);
    let view = b.shell.room("r1").unwrap();
    assert_eq!((view.draft, view.note), ("look", Some("The keeper is gone")));
    b.waja.0.lock().unwrap().broken = None;
    says(&mut b);
    let said = b.said();
    let order = said
        .iter()
        .find(|said| said.starts_with("room <- "))
        .expect("it is ordered");
    assert!(order.contains("room_say") && order.contains("look"), "{order}");
}
