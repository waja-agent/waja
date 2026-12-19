//! What happens goes into the desk, and what is to be done comes out of it: here without a screen,
//! with a `waja` that a test speaks for, and with the island in a window that nobody sees.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{AppSpec, Env, Key, KeyEvent, Mods, Runtime};
use waja_app::card::Card;
use waja_app::chat::{From, Sent, Slot};
use waja_app::island::{ACT, FRESH, Island, LEAVE, SAY, Touch};
use waja_app::look;
use waja_app::port::{Call, Done, Incoming, Link, Open, Port, Sink};
use waja_app::shell::{Action, Event, Page, Settings, Shell};
use waja_app::views::island::{self, FOLD, IslandScreen, Told};
use waja_app::words;
use waja_desktop::desk::{Desk, Do};
use waja_protocol::{Allow, ToWaja, decode_from, encode_to};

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
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Asked>>);

struct FakeLink(Arc<Mutex<Asked>>, usize);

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
        let Call::Query { what } = call else { panic!("{call:?}") };
        let mut asked = self.0.lock().unwrap();
        asked.said.push(format!("query {what} in {cwd}"));
        asked.calls.push((what, Some(done)));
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
}

impl Bench {
    /// The app before it knows where the programs of the user are.
    fn new() -> Bench {
        let posted = Arc::new(Mutex::new(Vec::new()));
        let post = posted.clone();
        let settings = Settings {
            folder: "/home/me/Waja".into(),
            every: false,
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
                // who loses the keyboard is told, and who gets it
                Do::TakeKeys => self.keys(true),
                Do::GiveKeys => self.keys(false),
                _ => {}
            }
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
                Some(Told::Keys(has)) => self.keys(has),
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

    fn keys(&mut self, has: bool) {
        let done = self.desk.keys(&mut self.shell, has, self.now);
        self.does(done);
    }

    /// Lets time go by as the host does: it wakes up when the desk asks for it, or a moment later, and
    /// gives those times.
    fn wait(&mut self, seconds: f64) -> Vec<f64> {
        let start = self.now;
        let end = start + seconds;
        let mut woken = vec![];
        while let Some(at) = self.desk.until().filter(|at| *at <= end) {
            assert!(woken.len() < 10_000, "it wakes up all the time");
            self.now = at.max(self.now) + 0.002;
            woken.push(self.now - start);
            let done = self.desk.due(&mut self.shell, self.now);
            self.does(done);
        }
        self.now = end.max(self.now);
        for _ in 0..30 {
            self.island.frame(1.0 / 30.0);
        }
        self.run();
        woken
    }

    /// `waja` says this in the chat that was opened as the `n`th.
    fn says(&mut self, n: usize, line: &str) {
        let sink = self.waja.0.lock().unwrap().sinks[n].clone();
        sink(Incoming::Message(decode_from(line).expect(line)));
        self.run();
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

    fn key(&mut self, key: Key) {
        self.island.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        self.island.frame(1.0 / 60.0);
        self.run();
    }

    /// A click on a button, as fast as a hand can be.
    fn click(&mut self, name: &str) {
        let [x, y, w, h] = self.island.find_by_role("button", name).expect(name).rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        self.island.pointer_move(x, y);
        self.island.pointer_down(x, y);
        self.island.frame(0.001);
        self.run();
        self.island.pointer_up(x, y);
        self.island.frame(0.001);
        self.run();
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
        Do::Window => "window".into(),
        Do::Quit => "quit".into(),
    }
}

// ---- waja ----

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
    b.wait(0.2);
    b.click(words::ALLOW_ONCE);
    assert_eq!(b.answers(), [r#"0 <- {"answer":{"id":4,"allow":"once"}}"#]);
    // the next one comes up in the same place, under the same finger
    b.says(0, ASKED);
    b.says(0, ASK);
    b.click(words::ALLOW_ONCE);
    b.wait(FRESH - 0.05);
    b.click(words::ALLOW_ONCE);
    assert!(b.answers().is_empty(), "it is another question");
    b.wait(0.1);
    b.click(words::REFUSE);
    assert_eq!(b.answers(), [r#"0 <- {"answer":{"id":4,"allow":"no"}}"#]);
}

#[test]
fn enter_answers_only_after_a_click_on_this_question() {
    let mut b = Bench::started();
    b.works();
    b.says(0, ASK);
    b.wait(1.0);
    for key in [Key::Enter, Key::Tab, Key::Text(" ".into()), Key::Enter] {
        b.key(key);
    }
    assert!(b.answers().is_empty());
    // on the words beside the buttons
    let [x, y, _, _] = b.island.presented("island").unwrap().0;
    b.island.pointer_move(x + 40.0, y + 45.0);
    b.island.pointer_down(x + 40.0, y + 45.0);
    b.island.pointer_up(x + 40.0, y + 45.0);
    b.island.frame(0.001);
    b.run();
    b.key(Key::Enter);
    assert_eq!(b.answers().len(), 1);
    b.says(0, ASKED);
    b.says(0, ASK);
    b.wait(1.0);
    b.key(Key::Enter);
    assert!(b.answers().is_empty(), "the click was on the one before");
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
    let asks = |b: &mut Bench| {
        b.says(0, ASK);
        b.wait(1.0);
        b.keys(true); // a click on it gives it the keyboard
        b.touch(Touch::Press);
        b.did();
    };
    let gives = |b: &mut Bench| b.did().contains(&"give keys".to_string());

    let mut b = Bench::started();
    b.works();
    asks(&mut b);
    b.click(words::ALLOW_ONCE);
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
