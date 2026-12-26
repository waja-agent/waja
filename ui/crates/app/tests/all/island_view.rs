//! The island as it is drawn, and what it sends when it is touched.

use std::cell::RefCell;
use std::rc::Rc;

use rune::{AppSpec, ElementInfo, Env, Key, KeyEvent, Mods, PresentedOutcome, Runtime};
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
            poll: Some(island::poll),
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

    /// Draws a frame and brings it to the screen, as the overlay does.
    fn frame(&mut self) {
        self.rt.frame(1.0 / 60.0);
        let screen = self.rt.core_mut();
        for id in screen.take_after_presented() {
            screen.answer_after_presented(id, PresentedOutcome::Presented(None));
        }
    }

    fn settle(&mut self) {
        for _ in 0..90 {
            self.frame();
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
        Told::Drawn(_) => "drawn".into(),
        Told::Grown | Told::Covered | Told::Settled => format!("{told:?}"),
    }
}

/// A question, and whether it takes a press.
fn ask(ready: bool) -> Shown {
    Shown {
        ready,
        ..scenes::ask_short()
    }
}

fn answers(g: &Glass) -> Vec<String> {
    let told = g.told().into_iter();
    told.filter(|told| told.starts_with("answer")).collect()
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

/// When nobody does anything no state asks for a frame or a wake. The host wakes up by itself.
#[test]
fn nothing_is_drawn_while_nothing_happens() {
    use waja_app::views::island_scenes as scenes;
    for scene in [
        scenes::rest,
        scenes::compact,
        scenes::peek,
        scenes::act,
        scenes::ask_short,
        scenes::ask_called,
        scenes::say,
        scenes::panel,
        scenes::panel_busy,
    ] {
        let mut g = Glass::new(NOTCH, true);
        let shown = scene();
        let now = shown.now;
        g.shows(shown);
        assert!(g.rt.rests() && g.rt.wake_deadline().is_none(), "{now:?}");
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
fn idle_is_invisible_and_passes_clicks_through_with_or_without_a_notch() {
    for real in [true, false] {
        let mut g = Glass::new(NOTCH, real);
        g.shows(scenes::rest());
        assert!(g.drawn().is_empty());
        assert!(
            !g.rt
                .elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("island") && (e.role == "button" || e.fill.a > 0.0))
        );
        g.told();
        let x = island::canvas(NOTCH).0 / 2.0;
        g.rt.pointer_move(x, 12.);
        g.rt.pointer_down(x, 12.);
        g.rt.pointer_up(x, 12.);
        g.frame();
        assert!(g.told().is_empty());
        g.shows(scenes::compact());
        assert_eq!(g.rect("island")[2], NOTCH.0 + 104.0);
        g.shows(scenes::rest());
        assert!(g.drawn().is_empty());
    }
}

#[test]
fn every_visible_state_names_itself_to_a_screen_reader() {
    let mut g = Glass::new(NOTCH, true);
    let mut names = Vec::new();
    for (name, shown) in scenes::ALL {
        g.shows(shown());
        let says = g.name();
        if g.rt.state.now == Island::Rest {
            assert!(says.is_empty());
            continue;
        }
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
    assert_eq!(names.len(), scenes::ALL.len() - 1, "each one is another: {names:#?}");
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

/// The maker of an app names its tools, so a name hides nothing and pushes nothing out of the island.
#[test]
fn the_name_of_a_tool_is_shown_whole_and_honest() {
    let mut g = Glass::new(NOTCH, true);
    let mut shown = scenes::ask_short();
    if let Card::Ask(question) = &mut shown.card {
        question.texts[0].0 = Some(format!("แอป notion ขอใช้ \u{202e}{}", "read_".repeat(60)));
    }
    g.shows(shown);
    let name = format!(r"แอป notion ขอใช้ \u{{202e}}{}", "read_".repeat(60));
    let all = g.rt.elements();
    let shown = all.iter().find(|e| e.text.as_deref() == Some(&*name));
    let [x, _, w, h] = shown.unwrap_or_else(|| panic!("{all:?}")).rect;
    let [left, _, wide, _] = g.rect("island");
    assert!(x >= left && x + w <= left + wide, "{x} {w} in {left} {wide}");
    assert!(h > 40.0, "it stands in several lines: {h}");
}

/// The buttons are whole and lie in the island, and nothing lies on them.
fn question_stands(g: &Glass) {
    let [x, y, w, h] = g.rect("island");
    assert!(y + h <= island::canvas(NOTCH).1, "{h}");
    let mut buttons = f32::MAX;
    for name in [words::ALLOW_ONCE, words::ALLOW_TURN, words::REFUSE] {
        let button = g.rt.find_by_role("button", name).expect(name);
        let [bx, by, bw, bh] = button.rect;
        assert!(bh >= 44.0, "{name}");
        assert!(
            bx >= x && bx + bw <= x + w && by + bh <= y + h,
            "{name}: {:?}",
            button.rect
        );
        assert_eq!(button.visible, button.rect, "{name} is whole");
        buttons = buttons.min(by);
    }
    let named = |text: &str| [words::ALLOW_ONCE, words::ALLOW_TURN, words::REFUSE].contains(&text);
    for e in g.rt.elements() {
        if e.text.as_deref().is_some_and(|text| !named(text)) {
            let [_, y, _, h] = e.visible;
            assert!(h <= 0.0 || y + h <= buttons, "{:?} lies on the buttons", e.text);
        }
    }
}

#[test]
fn the_buttons_of_a_question_are_whole_however_long_its_facts_are() {
    let lines = "echo a line of a long command\n".repeat(300);
    let mut g = Glass::new(NOTCH, true);
    for (texts, notes, folder) in [(1, 0, 10), (2, 2, 10), (2, 2, 200), (2, 2, 1000)] {
        let mut shown = scenes::ask_long();
        let Card::Ask(question) = &mut shown.card else {
            panic!("a question")
        };
        question.texts = (0..texts).map(|n| (Some(format!("{n}")), lines.clone())).collect();
        question.notes = vec![words::NOTE_BACKGROUND; notes];
        question.folder = "/a-folder".repeat(folder / 9 + 1);
        g.shows(shown);
        question_stands(&g);
        g.told();
        g.rt.click_by_role("button", words::REFUSE);
        assert_eq!(answers(&g), ["answer No"]);
        // what is above them can be reached
        let reason = |g: &Glass| {
            let all = g.rt.elements().into_iter();
            let mut reason = all.filter(|e| e.text.as_deref() == Some(words::WHY_CHANGE));
            reason.next().expect("the reason").visible[3] > 0.0
        };
        let [x, y, _, _] = g.rect("island");
        g.rt.pointer_move(x + 30.0, y + 60.0);
        for _ in 0..20 {
            if !reason(&g) {
                g.rt.wheel(x + 30.0, y + 60.0, 200.0);
                g.settle();
            }
        }
        assert!(reason(&g), "{texts} {notes} {folder}");
        question_stands(&g);
    }
}

/// What scrolls is cut at its edge, and the ring of a command lies four points outside of it.
#[test]
fn the_ring_around_a_command_is_whole() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::ask_facts());
    let [x, y, w, _] = g.rect("read-7");
    let [cx, cy, cw, _] = g.rect("command-7-0");
    assert!(cx - 4.0 >= x && cx + cw + 4.0 <= x + w && cy - 4.0 >= y);
    g.shows(scenes::ask_long());
    let [x, y, w, _] = g.rect("read-7");
    let [cx, cy, cw, _] = g.rect("command-7-0");
    assert!(cx - 4.0 >= x && cx + cw + 4.0 <= x + w && cy - 4.0 >= y);
}

#[test]
fn a_screen_that_is_low_shows_the_buttons_too() {
    let mut g = Glass::new(NOTCH, true);
    g.rt.set_viewport((island::canvas(NOTCH).0, 500.0), 2.0);
    g.shows(scenes::ask_facts());
    let [_, y, _, h] = g.rect("island");
    assert!(y + h <= 500.0, "{h}");
    question_stands(&g);
}

#[test]
fn both_answers_to_a_question_about_a_secret_are_as_wide() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::ask_secret());
    let wide = |name: &str| g.rt.find_by_role("button", name).unwrap().rect[2];
    assert!((wide(words::ALLOW_ONCE) - wide(words::REFUSE)).abs() < 0.01);
}

/// A title comes from the first message: it may be one long word.
#[test]
fn a_long_title_ends_inside_its_box() {
    let mut g = Glass::new(NOTCH, true);
    let long = [
        "https://example.com/reports/2026/december/branches/north/sales-by-month-and-branch",
        "สรุปยอดขายเดือนธันวาคมของทุกสาขาแล้วทำกราฟเปรียบเทียบกับปีที่แล้วให้ด้วยนะครับผม",
        "Compare the sales of December with those of last year in every branch, and draw it",
    ];
    for title in long {
        for shown in [
            scenes::ask_long(),
            scenes::act(),
            scenes::say(),
            scenes::peek(),
            scenes::panel_busy(),
        ] {
            let state = shown.now;
            let mut shown = shown;
            let long = || title.to_string();
            match &mut shown.card {
                Card::Ask(question) => question.title = Some(long()),
                Card::Act(act) => (act.named, act.work.title) = (true, long()),
                Card::Say(said) => (said.named, said.title) = (true, long()),
                Card::Peek { works } => works[0].title = long(),
                Card::Panel(panel) => {
                    (panel.title, panel.works[0].title) = (long(), long());
                    panel.waits[0].title = long();
                }
                card => panic!("{card:?}"),
            }
            g.shows(shown);
            let [x, _, w, _] = g.rect("island");
            let all = g.rt.elements().into_iter();
            let titles: Vec<ElementInfo> = all
                .filter(|e| e.text.as_deref().is_some_and(|t| t.contains(title)))
                .collect();
            assert!(!titles.is_empty(), "{state:?}");
            for e in titles {
                let fits = e.text_size.expect("a text")[0] <= e.rect[2];
                assert!(fits || e.text_cut, "{state:?}: it ends in an ellipsis");
                assert!(e.rect[0] + e.rect[2] <= x + w - 12.0, "{state:?}: {:?}", e.rect);
            }
            assert!(g.rt.overflow_warnings().is_empty(), "{state:?}");
        }
    }
}

/// It says what does not answer, and its address.
#[test]
fn the_reason_why_nothing_goes_on_is_told_whole() {
    let why = format!(
        "{} litellm cannot be reached at http://127.0.0.1:4000",
        words::PROVIDER_WAITS
    );
    let mut g = Glass::new(NOTCH, true);
    for mut shown in [scenes::peek(), scenes::panel_busy()] {
        let state = shown.now;
        let (Card::Peek { works } | Card::Panel(Panel { works, .. })) = &mut shown.card else {
            panic!("work")
        };
        (works[0].doing, works[0].stuck) = (why.clone(), true);
        g.shows(shown);
        let mut all = g.rt.elements().into_iter();
        let reason = all.find(|e| e.text.as_deref() == Some(&why)).expect("the reason");
        assert!(!reason.text_cut, "{state:?}: {:?}", reason.rect);
    }
}

#[test]
fn each_button_gives_its_answer() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(ask(true));
    g.told();
    for (name, answer) in [
        (words::ALLOW_ONCE, "answer Once"),
        (words::ALLOW_TURN, "answer Turn"),
        (words::REFUSE, "answer No"),
    ] {
        g.settle(); // a press that follows another one at once does not count
        g.rt.click_by_role("button", name);
        let told = g.told();
        assert!(!told.contains(&"Press".to_string()), "it is no click beside it");
        let told = told.iter().filter(|told| told.starts_with("answer"));
        assert_eq!(Vec::from_iter(told), [answer]);
    }
}

#[test]
fn a_secret_has_no_button_for_the_whole_turn() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::ask_secret());
    assert!(g.rt.find_all_by_role("button", words::ALLOW_TURN).is_empty());
    assert_eq!(g.rt.find_all_by_role("button", words::ALLOW_ONCE).len(), 1);
    assert_eq!(g.rt.find_all_by_role("button", words::REFUSE).len(), 1);
}

#[test]
fn a_question_that_is_not_ready_takes_no_press() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(ask(false));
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
    g.shows(ask(true));
    g.rt.pointer_up(x, y);
    g.rt.frame(1.0 / 60.0);
    let told = g.told();
    assert!(!told.iter().any(|told| told.starts_with("answer")), "{told:?}");
    // the next one does
    g.settle();
    g.rt.pointer_down(x, y);
    g.rt.pointer_up(x, y);
    g.rt.frame(1.0 / 60.0);
    assert!(g.told().contains(&"answer Once".to_string()));
}

#[test]
fn a_question_that_has_its_answer_takes_no_other() {
    let mut g = Glass::new(NOTCH, true);
    let mut shown = ask(true);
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
fn a_key_answers_only_on_the_button_that_tab_went_to() {
    let called = |called| Shown { called, ..ask(true) };
    let mut g = Glass::new(NOTCH, true);
    for (name, answer) in [
        (words::ALLOW_ONCE, "answer Once"),
        (words::ALLOW_TURN, "answer Turn"),
        (words::REFUSE, "answer No"),
    ] {
        for key in [Key::Enter, Key::Text(" ".into())] {
            g.shows(scenes::peek());
            g.shows(called(true));
            g.key(key.clone());
            assert!(answers(&g).is_empty(), "no button has the keyboard");
            // the focus alone is not enough: something else than Tab may have put it there
            g.shows(called(false));
            g.rt.focus_by_role("button", name);
            g.rt.frame(1.0 / 60.0);
            g.key(key.clone());
            assert!(answers(&g).is_empty());
            g.shows(called(true));
            for _ in 0..8 {
                if !g.rt.find_by_role("button", name).unwrap().focused {
                    g.key(Key::Tab);
                }
            }
            g.told();
            g.key(key);
            assert_eq!(answers(&g), [answer]);
        }
    }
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
    g.shows(ask(false));
    assert!(press(&mut g).is_empty());
    g.shows(ask(true));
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
    g.shows(Shown {
        covers: true,
        ..ask(true)
    });
    for key in [
        Key::Text(" ".into()),
        Key::Enter,
        Key::Text("ล".into()),
        Key::Text(" ".into()),
    ] {
        g.key(key);
    }
    g.enter();
    let told = g.told();
    assert!(!told.iter().any(|told| told.starts_with("answer")), "{told:?}");
    assert!(told.contains(&"type ล ".to_string()), "{told:?}");
    assert!(told.contains(&"Typing(true)".to_string()), "{told:?}");
    assert_eq!(g.rt.state.draft.text, "ล ", "no text begins with a space");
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
        assert!(g.told().iter().all(|told| told == "Stray"), "{name}");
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
        told.filter(|told| {
            !told.starts_with("Typing") && !matches!(told.as_str(), "Enter" | "Down" | "Leave { really: false }")
        })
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

/// The work ends whose button has the keyboard: a second press must not stop the work beside it.
#[test]
fn a_button_that_goes_hands_the_keyboard_to_nobody() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel_busy());
    let focused = |g: &Glass| g.rt.elements().into_iter().find(|e| e.focused).map(|e| e.path);
    let first = g.rt.find_all_by_role("button", words::STOP)[0].path.clone();
    for _ in 0..8 {
        if focused(&g).as_ref() != Some(&first) {
            g.key(Key::Tab);
        }
    }
    assert_eq!(focused(&g), Some(first));
    let mut shown = scenes::panel_busy();
    if let Card::Panel(panel) = &mut shown.card {
        panel.works.remove(0);
    }
    g.shows(shown);
    assert_eq!(focused(&g), None);
    g.told();
    g.key(Key::Text(" ".into()));
    assert!(!g.told().iter().any(|told| told.starts_with("stop")));
}

/// A click beside the field takes the keyboard from it, but not from the panel.
#[test]
fn who_types_in_the_panel_types_into_its_field() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    g.key(Key::Text("half".into()));
    let [x, y, _, _] = g.rect("island");
    g.rt.pointer_move(x + 30.0, y + 8.0);
    g.rt.pointer_down(x + 30.0, y + 8.0);
    g.rt.pointer_up(x + 30.0, y + 8.0);
    g.rt.frame(1.0 / 60.0);
    for key in [" ", "a", " tho"] {
        g.key(Key::Text(key.into()));
    }
    assert_eq!(g.rt.state.draft.text, "half a tho");
    assert!(g.told().contains(&"type half a tho".to_string()));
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
fn the_island_labels_partial_and_stopped_results_for_screen_readers() {
    use waja_app::language::Language;
    let mut g = Glass::new(NOTCH, true);
    for (lang, mark, name) in [
        (Language::Thai, Mark::Partial, "สำเร็จบางส่วน"),
        (Language::English, Mark::Partial, "Partial"),
        (Language::Thai, Mark::Stopped, "หยุดแล้ว"),
        (Language::English, Mark::Stopped, "Stopped"),
    ] {
        g.rt.update(|s, _| s.set_language(lang));
        let mut shown = scenes::act();
        let Card::Act(act) = &mut shown.card else { panic!() };
        act.lines[0] = ("du -sh .".into(), mark);
        g.shows(shown);
        assert!(g.rt.find_by_role("listitem", &format!("{name}: du -sh .")).is_ok());
        assert!(g.drawn().iter().any(|e| e.text.as_deref() == Some(name) && !e.text_cut));
    }
}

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
    for shown in [scenes::compact(), scenes::peek(), scenes::say()] {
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

#[test]
fn clipboard_on_island_edits_only_the_draft() {
    let mut g = Glass::new(NOTCH, true);
    g.shows(scenes::panel());
    g.key(Key::Text("เดิม".into()));
    crate::clipboard::round_trip(&mut g.rt, "ทดสอบ Waja");
    assert_eq!(g.rt.state.draft.text, "ทดสอบ Waja");
    assert!(!g.told().iter().any(|e| e == "send"));
}
