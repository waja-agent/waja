//! The island as it is drawn, and what it sends when it is touched.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{AppSpec, ElementInfo, Env, Key, KeyEvent, Mods, Runtime};
use waja_app::card::{Again, Card, Mark, Panel};
use waja_app::island::{Island, Touch};
use waja_app::look;
use waja_app::shell::{Action, Page};
use waja_app::views::island::{self, IslandScreen, Shown, Told};
use waja_app::views::island_scenes as scenes;
use waja_app::words;

/// The notch of the Mac this is made on. The code never knows it.
const NOTCH: (f32, f32) = (179.0, 32.0);

type Heard = Rc<RefCell<Vec<Told>>>;

/// The island in its overlay, and what it tells the app.
struct Glass {
    rt: Runtime<IslandScreen>,
    heard: Heard,
}

impl Glass {
    fn new(notch: (f32, f32), real: bool) -> Glass {
        let heard = Heard::default();
        let told = heard.clone();
        let screen = IslandScreen::new(notch, real, Box::new(move |what| told.borrow_mut().push(what)));
        let spec = AppSpec {
            fonts: look::FONTS,
            families: look::FAMILIES,
            on_key: Some(island::on_key),
            ..AppSpec::without_init("island", (800.0, 800.0), island::view)
        };
        let mut rt = spec
            .with_state(screen)
            .headless_runtime(island::canvas(notch), Env::new(false, 2.0));
        rt.frame(0.0);
        Glass { rt, heard }
    }

    fn shows(&mut self, shown: Shown) {
        self.rt.update(move |s, tx| s.show(shown, tx));
        self.settle();
    }

    fn settle(&mut self) {
        for _ in 0..90 {
            self.rt.frame(1.0 / 60.0);
        }
        assert!(!self.rt.animating(), "nothing moves for ever");
    }

    /// What it told since it was last asked.
    fn told(&self) -> Vec<String> {
        self.heard.borrow_mut().drain(..).map(|told| brief(&told)).collect()
    }

    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        self.rt.frame(1.0 / 60.0);
    }

    fn enter(&mut self) {
        self.key(Key::Enter);
    }

    /// Everything that is drawn, but for the island itself and what only holds other things.
    fn drawn(&self) -> Vec<ElementInfo> {
        let all = self.rt.elements().into_iter();
        all.filter(|e| e.key.as_deref() != Some("island"))
            .filter(|e| e.text.is_some() || e.fill.a > 0.0 || e.border_color.is_some() || e.role != "group")
            .filter(|e| e.rect[2] > 0.0 && e.rect[3] > 0.0)
            .collect()
    }

    fn rect(&self, key: &str) -> [f32; 4] {
        self.rt.presented(key).unwrap_or_else(|| panic!("no {key}")).0
    }

    fn name(&self) -> String {
        let island = self
            .rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("island"));
        island.expect("the island").label.unwrap_or_default()
    }
}

fn brief(told: &Told) -> String {
    match told {
        Told::Touch(touch, _) => format!("{touch:?}"),
        Told::Action(Action::Answer { allow, .. }) => format!("answer {allow:?}"),
        Told::Action(Action::TypeIsland { text }) => format!("type {text}"),
        Told::Action(Action::Send { .. }) => "send".into(),
        Told::Action(Action::NewChat { .. }) => "new".into(),
        Told::Action(Action::Stop { slot }) => format!("stop {slot}"),
        Told::Action(Action::GoOn { .. }) => "go on".into(),
        Told::Action(Action::SendAgain { id, .. }) => format!("again {id}"),
        Told::Action(Action::Show { slot }) => format!("show {slot}"),
        Told::Action(Action::Page(page)) => format!("page {page:?}"),
        Told::Action(action) => format!("{action:?}"),
        Told::Keys(has) => format!("keys {has}"),
    }
}

/// A question that takes presses, and whose keys count when the user has clicked it.
fn ask(clicked: bool, ready: bool) -> Shown {
    Shown {
        clicked,
        ready,
        ..scenes::ask_short()
    }
}

#[test]
fn every_state_has_its_width() {
    let mut g = Glass::new(NOTCH, true);
    for (shown, more) in [
        (scenes::rest(), 0.0),
        (scenes::compact(), 104.0),
        (scenes::peek(), 230.0),
        (scenes::act(), 310.0),
        (scenes::ask_short(), 330.0),
        (scenes::say(), 330.0),
        (scenes::panel(), 370.0),
    ] {
        let state = shown.now;
        g.shows(shown);
        let [x, y, w, h] = g.rect("island");
        assert_eq!(w, NOTCH.0 + more, "{state:?}");
        assert_eq!(y, 0.0);
        let middle = island::canvas(NOTCH).0 / 2.0;
        assert!((x + w / 2.0 - middle).abs() < 0.01, "{state:?} is in the middle");
        if more <= 104.0 {
            assert_eq!(h, NOTCH.1, "{state:?}");
            assert_eq!(island::size(&state, NOTCH), Some((w, h)), "{state:?}");
        } else {
            assert!(h > 2.0 * NOTCH.1, "{state:?}: {h}");
            assert!(
                h + 60.0 <= island::canvas(NOTCH).1,
                "{state:?}: room for its shadow below {h}"
            );
            assert_eq!(
                island::size(&state, NOTCH),
                None,
                "{state:?} is as high as what it says"
            );
        }
    }
}

#[test]
fn it_is_never_wider_than_the_screen() {
    let mut g = Glass::new(NOTCH, true);
    g.rt.set_viewport((400.0, 720.0), 2.0);
    for (name, shown) in scenes::ALL {
        g.shows(shown());
        let [x, _, w, _] = g.rect("island");
        assert!(w <= 384.0 && x >= 8.0, "{name}: {w} at {x}");
        assert!(
            g.rt.overflow_warnings().is_empty(),
            "{name}: {:?}",
            g.rt.overflow_warnings()
        );
    }
}

/// What lies there is never seen.
#[test]
fn nothing_lies_behind_the_notch() {
    for notch in [NOTCH, (200.0, 38.0)] {
        let mut g = Glass::new(notch, true);
        let left = (island::canvas(notch).0 - notch.0) / 2.0;
        for (name, shown) in scenes::ALL {
            g.shows(shown());
            for e in g.drawn() {
                let [x, y, w, h] = e.rect;
                let beside = x + w <= left + 0.01 || x >= left + notch.0 - 0.01;
                let below = y + 0.01 >= notch.1;
                assert!(
                    beside || below || h == 0.0,
                    "{name}: {} {:?} lies behind it: {:?}",
                    e.path,
                    e.text,
                    e.rect
                );
            }
        }
    }
}

#[test]
fn a_screen_without_a_notch_has_nothing_at_rest() {
    let mut g = Glass::new((180.0, 32.0), false);
    g.shows(scenes::rest());
    assert!(g.rt.presented("island").is_none(), "it would cover the menus");
    g.shows(scenes::compact());
    assert_eq!(g.rect("island")[2], 284.0);
}

#[test]
fn every_state_names_itself_to_a_screen_reader() {
    let mut g = Glass::new(NOTCH, true);
    let mut names = Vec::new();
    for (name, shown) in scenes::ALL {
        g.shows(shown());
        let says = g.name();
        let role =
            g.rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("island"))
                .unwrap()
                .role;
        let folded = island::size(&g.rt.state.now, NOTCH).is_some();
        assert_eq!(role == "button", folded, "{name}: the buttons in it have to be found");
        assert!(says.contains(words::TITLE), "{name}: {says}");
        names.push(says);
    }
    names.sort();
    names.dedup();
    assert_eq!(names.len(), scenes::ALL.len(), "each one is another: {names:#?}");
}

// ---- a question ----

#[test]
fn a_question_shows_all_that_a_person_decides_by() {
    let mut g = Glass::new(NOTCH, true);
    let shown = scenes::ask_long();
    let Card::Ask(question) = shown.card.clone() else {
        panic!("a question")
    };
    g.shows(shown);
    let said: String = g.rt.accessibility_json().to_string();
    let whole: Vec<String> = g.rt.elements().into_iter().filter_map(|e| e.text).collect();
    let command = question.texts[0].1.replace('\u{202e}', r"\u{202e}");
    assert!(whole.contains(&command), "the whole command: {whole:?}");
    assert!(whole.contains(&question.folder), "{whole:?}");
    assert!(whole.iter().any(|text| text == question.reason), "{whole:?}");
    let title = question.title.expect("it belongs to another chat");
    assert!(whole.contains(&title), "{whole:?}");
    assert!(said.contains(words::NEEDS_YOU));
    // nobody knows the folder
    let mut shown = scenes::ask_short();
    if let Card::Ask(question) = &mut shown.card {
        question.folder = String::new();
    }
    g.shows(shown);
    let whole: Vec<String> = g.rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(whole.iter().any(|text| text == words::FOLDER_UNKNOWN), "{whole:?}");
}

#[test]
fn a_folder_cannot_hide_characters() {
    let mut g = Glass::new(NOTCH, true);
    let mut shown = scenes::ask_short();
    if let Card::Ask(question) = &mut shown.card {
        question.folder = "/w/\u{202e}a".into();
    }
    g.shows(shown);
    let whole: Vec<String> = g.rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(whole.contains(&r"/w/\u{202e}a".to_string()), "{whole:?}");
    // and a very long one is there whole, and leaves room for the buttons
    let long = format!("/w{}", "/a-folder".repeat(110));
    let mut shown = scenes::ask_long();
    if let Card::Ask(question) = &mut shown.card {
        question.folder = long.clone();
    }
    g.shows(shown);
    assert!(g.rt.elements().into_iter().any(|e| e.text.as_deref() == Some(&*long)));
    let [_, y, _, h] = g.rt.find_by_role("button", words::REFUSE).unwrap().rect;
    assert!(y + h + 60.0 <= island::canvas(NOTCH).1, "{y}");
}

#[test]
fn each_button_gives_its_answer() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(ask(false, true));
    for (name, answer) in [
        (words::ALLOW_ONCE, "answer Once"),
        (words::ALLOW_TURN, "answer Turn"),
        (words::REFUSE, "answer No"),
    ] {
        g.rt.click_by_role("button", name);
        let told = g.told();
        assert_eq!(told.last().map(String::as_str), Some(answer), "{told:?}");
        assert!(
            told.contains(&"Press".to_string()),
            "a click on it is told too: {told:?}"
        );
        assert_eq!(told.iter().filter(|told| told.starts_with("answer")).count(), 1);
    }
}

#[test]
fn a_secret_has_no_button_for_the_whole_turn() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(Shown {
        ready: true,
        clicked: true,
        ..scenes::ask_secret()
    });
    assert!(g.rt.find_all_by_role("button", words::ALLOW_TURN).is_empty());
    assert_eq!(g.rt.find_all_by_role("button", words::ALLOW_ONCE).len(), 1);
    assert_eq!(g.rt.find_all_by_role("button", words::REFUSE).len(), 1);
}

#[test]
fn a_question_that_is_not_ready_takes_no_press() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(ask(true, false));
    g.told();
    let button = g.rt.find_by_role("button", words::ALLOW_ONCE).unwrap().rect;
    let (x, y) = (button[0] + button[2] / 2.0, button[1] + button[3] / 2.0);
    g.rt.pointer_move(x, y);
    g.rt.pointer_down(x, y);
    g.rt.pointer_up(x, y);
    g.rt.frame(1.0 / 60.0);
    g.enter();
    g.key(Key::Text(" ".into()));
    // a press that begins too early does not count when it ends in time
    g.rt.pointer_down(x, y);
    g.rt.frame(1.0 / 60.0);
    g.shows(ask(true, true));
    g.rt.pointer_up(x, y);
    g.rt.frame(1.0 / 60.0);
    let told = g.told();
    assert!(!told.iter().any(|told| told.starts_with("answer")), "{told:?}");
    // the next one does
    g.rt.pointer_down(x, y);
    g.rt.pointer_up(x, y);
    g.rt.frame(1.0 / 60.0);
    assert!(g.told().contains(&"answer Once".to_string()));
}

#[test]
fn a_question_that_has_its_answer_takes_no_other() {
    let mut g = Glass::new(NOTCH, true);
    let mut shown = ask(true, true);
    if let Card::Ask(question) = &mut shown.card {
        question.open = false;
    }
    g.shows(shown);
    let _ = g.rt.try_click_by_role("button", words::ALLOW_ONCE);
    g.enter();
    let told = g.told();
    assert!(!told.iter().any(|told| told.starts_with("answer")), "{told:?}");
}

#[test]
fn enter_answers_only_an_island_that_was_clicked() {
    let space = || Key::Text(" ".into());
    let mut g = Glass::new(NOTCH, true);
    g.shows(ask(false, true));
    g.told();
    g.enter();
    g.key(space());
    // also with the keyboard on a button, as after Tab
    g.rt.focus_by_role("button", words::ALLOW_ONCE);
    g.rt.frame(1.0 / 60.0);
    g.enter();
    g.key(space());
    let answers = |g: &Glass| -> Vec<String> {
        let told = g.told().into_iter();
        told.filter(|told| told.starts_with("answer")).collect()
    };
    assert!(answers(&g).is_empty(), "nobody has clicked it");

    g.shows(ask(true, true));
    g.enter();
    assert_eq!(answers(&g), ["answer Once"]);
    // it presses the button that has the keyboard, and not another one
    g.rt.focus_by_role("button", words::REFUSE);
    g.rt.frame(1.0 / 60.0);
    g.enter();
    assert_eq!(answers(&g), ["answer No"]);
    g.key(space());
    assert_eq!(answers(&g), ["answer No"]);
}

/// Who cannot see the screen presses without a mouse and without a key.
#[test]
fn a_screen_reader_can_answer_once_the_question_takes_a_press() {
    let mut g = Glass::new(NOTCH, true);
    let press = |g: &mut Glass| -> Vec<String> {
        let click = rune::a11y::Action::Click;
        g.rt.accessibility_action_by_role("button", words::REFUSE, click, None)
            .expect("it is there");
        g.rt.frame(1.0 / 60.0);
        g.told().into_iter().filter(|told| told.starts_with("answer")).collect()
    };
    g.shows(ask(false, false));
    assert!(press(&mut g).is_empty());
    g.shows(ask(false, true));
    assert_eq!(press(&mut g), ["answer No"]);
}

#[test]
fn the_name_of_a_question_hides_nothing() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::ask_long());
    let name = g.name();
    assert!(
        !name.contains('\u{202e}') && !name.contains("rm "),
        "the command is read where it stands: {name}"
    );
    assert!(
        name.contains(words::NEEDS_YOU) && name.contains(words::WHY_CHANGE),
        "{name}"
    );
}

/// A question comes up in the place of the panel, while somebody is about to type.
#[test]
fn keys_meant_for_the_field_answer_no_question() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    g.rt.frame(1.0 / 60.0);
    g.told();
    g.shows(ask(false, true));
    for key in [Key::Text("ล".into()), Key::Text(" ".into()), Key::Enter, Key::Tab] {
        g.key(key);
    }
    g.key(Key::Text(" ".into()));
    g.enter();
    let told = g.told();
    assert!(!told.iter().any(|told| told.starts_with("answer")), "{told:?}");
}

/// They type on while the panel goes: a space must not press what comes up in its place.
#[test]
fn keys_meant_for_the_field_press_no_button() {
    for (name, shown) in scenes::ALL.iter().filter(|(name, _)| !name.starts_with("island-panel")) {
        let mut g = Glass::new(NOTCH, true);
        g.shows(scenes::panel());
        g.key(Key::Text("a".into()));
        g.rt.update(move |s, tx| s.show(shown(), tx));
        g.told();
        for _ in 0..3 {
            g.key(Key::Text(" ".into()));
        }
        assert!(g.told().is_empty(), "{name}");
        g.settle();
        assert_eq!(g.rt.next_wake(), None, "{name}: no caret goes on blinking");
    }
}

#[test]
fn escape_is_told_from_every_state() {
    let mut g = Glass::new(NOTCH, true);
    for (name, shown) in scenes::ALL {
        g.shows(shown());
        g.told();
        g.key(Key::Escape);
        assert_eq!(g.told(), ["Escape"], "{name}");
    }
}

// ---- the panel ----

#[test]
fn the_field_has_the_keyboard_when_the_panel_opens() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    g.told();
    g.key(Key::Text("ก".into()));
    g.key(Key::Text("า".into()));
    assert_eq!(g.rt.state.draft.text, "กา");
    assert_eq!(g.told(), ["type ก", "Typing(true)", "type กา"]);
    g.key(Key::Backspace);
    g.key(Key::Backspace);
    assert_eq!(g.told(), ["type ก", "type ", "Typing(false)"]);
}

#[test]
fn enter_sends_what_was_typed_and_nothing_else_does() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    g.enter();
    let blank: Vec<String> = g.told();
    assert!(
        !blank.contains(&"send".to_string()),
        "there is nothing to send: {blank:?}"
    );
    g.key(Key::Text("ทำกราฟ".into()));
    g.told();
    g.enter();
    assert_eq!(g.told(), ["send", "Sent"]);
    // also what was typed in the same moment
    g.rt.state.draft.clear();
    for key in [Key::Text("ก".into()), Key::Text("า".into()), Key::Enter] {
        g.rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
    }
    g.rt.frame(1.0 / 60.0);
    let told = g.told();
    let last = told
        .iter()
        .rposition(|told| told.starts_with("type "))
        .expect("it is told");
    assert_eq!(told[last], "type กา");
    assert_eq!(told[last + 1..], ["send", "Sent"], "{told:?}");
    // the button does the same
    g.rt.click_by_role("button", words::SEND);
    let told = g.told();
    assert_eq!(told[told.len() - 2..], ["send", "Sent"], "{told:?}");
}

#[test]
fn what_is_typed_is_not_touched_by_what_arrives() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    g.key(Key::Text("half a tho".into()));
    for (_, shown) in scenes::ALL {
        g.shows(shown());
        assert_eq!(g.rt.state.draft.text, "half a tho");
    }
    // the app took the text, but for what was typed behind it meanwhile
    g.shows(scenes::panel());
    g.rt.update(|s, _| s.took("half a"));
    g.rt.frame(1.0 / 60.0);
    assert_eq!(g.rt.state.draft.text, " tho");
    assert_eq!(g.told().last().map(String::as_str), Some("type  tho"));
    g.rt.update(|s, _| s.took("something else"));
    assert_eq!(g.rt.state.draft.text, " tho", "it was not this text");
    g.told();
    g.rt.update(|s, _| s.took(" tho"));
    assert_eq!(
        g.told(),
        ["Typing(false)"],
        "the field is empty, and a question may come up"
    );
}

#[test]
fn the_panel_gives_its_orders() {
    let mut g = Glass::new(NOTCH, true);
    let shown = scenes::panel_busy();
    let Card::Panel(panel) = shown.card.clone() else {
        panic!("a panel")
    };
    g.shows(shown);
    g.told();
    let orders = |g: &Glass| -> Vec<String> {
        let told = g.told().into_iter();
        told.filter(|told| !told.starts_with("Typing") && !matches!(told.as_str(), "Enter" | "Leave { really: false }"))
            .collect()
    };
    g.rt.click_by_role("button", words::NEW_CHAT);
    assert_eq!(orders(&g), ["new"]);
    let stops = g.rt.find_all_by_role("button", words::STOP);
    assert_eq!(stops.len(), panel.works.len(), "each has its own");
    for (button, work) in stops.iter().zip(&panel.works) {
        g.rt.click(&button.path);
        assert_eq!(orders(&g), [format!("stop {}", work.slot)]);
    }
    g.rt.click("waits-0");
    assert_eq!(orders(&g), [format!("page {:?}", Page::Needs)]);
    g.rt.click_by_role("button", words::OPEN_APP);
    assert_eq!(orders(&g), [format!("page {:?}", Page::Chat)]);
}

#[test]
fn a_panel_that_cannot_send_says_why_and_opens_the_setup() {
    let mut g = Glass::new(NOTCH, true);
    let mut shown = scenes::panel();
    if let Card::Panel(panel) = &mut shown.card {
        panel.missing = Some(words::NO_KEY.into());
    }
    g.shows(shown);
    let whole: Vec<String> = g.rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(whole.iter().any(|text| text == words::NO_KEY), "{whole:?}");
    assert!(!whole.iter().any(|text| text == words::READY), "{whole:?}");
    g.told();
    g.rt.click_by_role("button", words::SET_UP);
    assert!(g.told().contains(&format!("page {:?}", Page::Setup)));
}

#[test]
fn long_lists_scroll_inside_the_panel() {
    let mut g = Glass::new(NOTCH, true);
    let mut shown = scenes::panel_busy();
    let Card::Panel(Panel { works, .. }) = &mut shown.card else {
        panic!("a panel")
    };
    let one = works[0].clone();
    for slot in 100..140 {
        works.push(waja_app::card::Working { slot, ..one.clone() });
    }
    g.shows(shown);
    let [_, _, _, h] = g.rect("island");
    assert!(h + 60.0 <= island::canvas(NOTCH).1, "{h}");
    let open = g.rt.find_by_role("button", words::OPEN_APP).unwrap().rect;
    assert!(open[1] + open[3] <= h, "the last row is there: {open:?} in {h}");
}

// ---- work and its end ----

#[test]
fn work_can_be_stopped_and_told_more() {
    let mut g = Glass::new(NOTCH, true);
    for shown in [scenes::act(), scenes::act_waits()] {
        let Card::Act(act) = shown.card.clone() else {
            panic!("work")
        };
        g.shows(shown);
        g.told();
        g.rt.click_by_role("button", words::STOP);
        assert!(g.told().contains(&format!("stop {}", act.work.slot)));
        g.rt.click_by_role("button", words::TELL_MORE);
        assert_eq!(g.told().last().map(String::as_str), Some("Press"), "it opens the panel");
        if let Some((why, Mark::Waits)) = act.lines.last() {
            let whole: Vec<String> = g.rt.elements().into_iter().filter_map(|e| e.text).collect();
            assert!(whole.contains(why), "the reason is there: {whole:?}");
        }
    }
    // the panel goes to another chat, so more would go there
    let mut shown = scenes::act();
    if let Card::Act(act) = &mut shown.card {
        (act.named, act.work.stops) = (true, false);
    }
    g.shows(shown);
    g.told();
    assert!(g.rt.find_all_by_role("button", words::TELL_MORE).is_empty());
    let _ = g.rt.try_click_by_role("button", words::STOP);
    assert!(
        !g.told().iter().any(|told| told.starts_with("stop")),
        "it stops already"
    );
}

#[test]
fn an_end_leads_to_the_chat_and_a_failure_on() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::say());
    g.told();
    g.rt.click_by_role("button", words::SEE_CHAT);
    let told = g.told();
    assert_eq!(told[told.len() - 2], "Escape", "it has been seen");
    assert!(told.last().unwrap().starts_with("show "), "{told:?}");
    assert!(g.rt.find_all_by_role("button", words::GO_ON).is_empty());

    for (again, name, order) in [
        (Again::GoOn, words::GO_ON, "go on"),
        (Again::Message(12), words::AGAIN, "again 12"),
    ] {
        let mut shown = scenes::say_failed();
        if let Card::Say(said) = &mut shown.card {
            said.again = Some((name, again));
        }
        g.shows(shown);
        g.told();
        g.rt.click_by_role("button", name);
        assert_eq!(g.told().last().map(String::as_str), Some(order));
    }
}

#[test]
fn a_click_beside_the_buttons_opens_the_panel() {
    let mut g = Glass::new(NOTCH, true);
    for shown in [scenes::rest(), scenes::compact(), scenes::peek(), scenes::say()] {
        let state = shown.now;
        g.shows(shown);
        g.told();
        let [x, y, _, _] = g.rect("island");
        g.rt.pointer_move(x + 30.0, y + 8.0);
        g.rt.pointer_down(x + 30.0, y + 8.0);
        g.rt.pointer_up(x + 30.0, y + 8.0);
        g.rt.frame(1.0 / 60.0);
        let told = g.told();
        assert_eq!(
            told.iter().filter(|told| *told == "Press").count(),
            1,
            "{state:?}: {told:?}"
        );
    }
}

#[test]
fn a_touch_is_told_with_what_was_on_the_screen() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::peek());
    g.told();
    g.key(Key::Escape);
    let Told::Touch(Touch::Escape, Island::Peek) = g.heard.borrow()[0] else {
        panic!("{:?}", brief(&g.heard.borrow()[0]))
    };
}

#[test]
fn the_pointer_is_told_when_it_comes_and_goes() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::compact());
    g.told();
    let [x, y, w, h] = g.rect("island");
    g.rt.pointer_move(x + w / 2.0, y + h / 2.0);
    g.rt.frame(1.0 / 60.0);
    assert_eq!(g.told(), ["Enter"]);
    g.rt.pointer_move(x + w / 2.0, 500.0);
    g.rt.frame(1.0 / 60.0);
    assert_eq!(g.told(), ["Leave { really: false }"]);
    // the app looks again
    g.rt.update(|s, tx| s.look(tx));
    assert_eq!(g.told(), ["Leave { really: true }"]);
    g.rt.pointer_move(x + w / 2.0, y + h / 2.0);
    g.rt.frame(1.0 / 60.0);
    g.told();
    g.rt.update(|s, tx| s.look(tx));
    assert_eq!(g.told(), ["Enter"]);
}

#[test]
fn a_click_outside_is_one_where_the_pointer_is_not_on_it() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    let [x, y, _, _] = g.rect("island");
    for (at, wanted) in [((x + 20.0, y + 60.0), 0), ((x - 20.0, y + 60.0), 1)] {
        g.rt.pointer_move(at.0, at.1);
        g.rt.frame(1.0 / 60.0);
        g.told();
        g.rt.update(|s, tx| s.pressed_somewhere(tx));
        assert_eq!(g.told().iter().filter(|told| *told == "PressOutside").count(), wanted);
    }
}

// ---- motion ----

#[test]
fn it_grows_from_its_middle_and_comes_to_rest() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::compact());
    let middle = island::canvas(NOTCH).0 / 2.0;
    g.rt.update(|s, tx| s.show(scenes::panel(), tx));
    let mut widths = Vec::new();
    for _ in 0..6 {
        g.rt.frame(1.0 / 60.0);
        let [x, y, w, _] = g.rect("island");
        assert!((x + w / 2.0 - middle).abs() < 0.6, "{x} {w}");
        assert_eq!(y, 0.0, "it hangs from the top");
        widths.push(w);
    }
    assert!(widths[0] < 320.0, "it does not jump: {widths:?}");
    assert!(widths.windows(2).all(|pair| pair[0] < pair[1]), "{widths:?}");
    let mut frames = 0;
    while g.rt.animating() {
        g.rt.frame(1.0 / 60.0);
        frames += 1;
        assert!(frames < 60, "it comes to rest within a second");
    }
    assert_eq!(g.rect("island")[2], NOTCH.0 + 370.0);
}

/// The overlay becomes larger first. What is shown in the same moment would jump to its place.
#[test]
fn what_comes_before_there_is_room_is_shown_once_there_is() {
    let mut g = Glass::new(NOTCH, true);
    g.rt.update(|s, _| s.hold());
    g.shows(scenes::act());
    g.shows(scenes::panel());
    assert_eq!(g.rt.state.now, Island::Rest);
    assert_eq!(g.rect("island")[2], NOTCH.0);
    g.rt.update(|s, tx| s.release(tx));
    g.rt.frame(1.0 / 60.0);
    assert_eq!(g.rt.state.now, Island::Panel, "the last one counts");
    assert!(g.rect("island")[2] < 320.0, "and it grows");
    g.settle();
    g.shows(scenes::act());
    assert!(matches!(g.rt.state.now, Island::Act { .. }), "nothing is kept any more");
}

#[test]
fn less_motion_is_no_motion() {
    let mut g = Glass::new(NOTCH, true);
    g.rt.set_system_reduced_motion(true);
    g.shows(scenes::compact());
    g.rt.update(|s, tx| s.show(scenes::panel(), tx));
    g.rt.frame(1.0 / 60.0);
    g.rt.frame(1.0 / 60.0);
    assert_eq!(g.rect("island")[2], NOTCH.0 + 370.0, "its size changes at once");
    let fades = g.rt.presented("panel").expect("it is there").1;
    assert!(fades < 1.0, "what it says fades in: {fades}");
}

#[test]
fn at_rest_nothing_is_drawn_and_nothing_is_waited_for() {
    let mut g = Glass::new(NOTCH, true);
    for (name, shown) in scenes::ALL {
        if shown().now == Island::Panel {
            continue; // its field has a caret
        }
        g.shows(shown());
        g.rt.frame(1.0);
        assert!(!g.rt.animating(), "{name}");
        assert_eq!(g.rt.next_wake(), None, "{name}");
    }
}
