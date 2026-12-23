//! When a press on an answer counts: only when its button has stood at the same place for a while, seen
//! and uncovered, and nothing else was pressed meanwhile. The same holds in a chat, on the page of what
//! waits and on the island.

use rune::{Key, KeyEvent, Live, Mods};
use waja_app::island::FRESH;
use waja_app::port::Incoming;
use waja_app::shell::{Action, Event, Page};
use waja_app::views::still::{Place, Still};
use waja_app::words;
use waja_protocol::decode_from;

use crate::drive::{FOLDER, brief, item};
use crate::shell_random::Dice;
use crate::window::{WIDE, Window};

/// More navigation targets now compete with the answer buttons in each random walk.
const SEEDS: u64 = 16;
/// How long the page that was there before may still be seen a little, so that a press does not count yet.
const FADES: f64 = 0.25;

/// The answers that are seen at once. The one for the whole task lies in a list beside them.
const ANSWERS: [&str; 2] = [words::ALLOW_ONCE, words::REFUSE];

fn ask(id: u64, command: &str) -> String {
    format!(
        r#"{{"step":{{"id":{id},"state":"running","tool":"terminal","text":"{command}"}}}}
           {{"ask":{{"id":{id},"step":{id},"tool":"terminal","args":{{"command":"{command}"}},"cwd":"{FOLDER}","reason":"change"}}}}"#
    )
}

/// A chat with a question that stands there, below `n` others in the list.
fn asked_below(size: (f32, f32), n: usize) -> (Window, u64) {
    // so much was said that the end of the conversation is at the end of what is seen
    asked_after(size, n, 20)
}

/// The same, with so many paragraphs before it.
fn asked_after(size: (f32, f32), n: usize, said: usize) -> (Window, u64) {
    let others = (0..n).map(|n| item(&format!("b{n}"), &format!("Other {n}"), FOLDER, false));
    let items = others.chain([item("a1", "Waits", FOLDER, false)]).collect();
    let mut w = Window::new(size, items);
    if n > 0 {
        w.saved("b0", &["user y", "said z"]);
    }
    let slot = w.begin("a1");
    let said = vec!["a line"; said].join("\\n\\n");
    w.says(slot, &format!(r#"{{"assistant":{{"text":"{said}"}}}}"#));
    w.says(slot, &ask(4, "rm a"));
    w.wait(1.0);
    w.did();
    (w, slot)
}

fn asked(size: (f32, f32)) -> (Window, u64) {
    asked_below(size, 1)
}

/// What the chat with the question is called in the list.
fn waiting() -> String {
    format!("Waits {}", words::NEEDS_YOU)
}

/// What `waja` says, without waiting for anything to come to rest.
fn tells(w: &mut Window, slot: u64, lines: &str) {
    for line in lines.lines() {
        let what = Incoming::Message(decode_from(line.trim()).unwrap());
        w.on(Event::Incoming { slot, what });
    }
}

fn answers(w: &mut Window) -> Vec<String> {
    let mut all = brief(&w.did());
    all.retain(|effect| effect.starts_with("answer"));
    all
}

/// Where somebody would press it, if it can be seen at all.
fn middle(w: &Window, role: &str, name: &str) -> Option<(f32, f32)> {
    let [x, y, wide, h] = w.rt.find_by_role(role, name).ok()?.visible;
    (wide > 4.0 && h > 4.0).then(|| (x + wide / 2.0, y + h / 2.0))
}

fn click_at(w: &mut Window, (x, y): (f32, f32)) {
    w.rt.pointer_move(x, y);
    w.rt.pointer_down(x, y);
    w.rt.pointer_up(x, y);
    w.frame();
}

fn double_click_at(w: &mut Window, at: (f32, f32), pause: f64) {
    click_at(w, at);
    w.wait(pause);
    click_at(w, at);
    w.frame();
}

/// Presses as often as it takes until somebody has answered, and says after how many seconds.
fn answered_after(w: &mut Window, at: (f32, f32)) -> f64 {
    let began = w.rt.clock();
    while answers(w).is_empty() {
        assert!(w.rt.clock() < began + 5.0, "it never takes a press");
        w.wait(0.45); // a press that follows another one too soon does not count
        click_at(w, at);
        w.frame();
    }
    w.rt.clock() - began
}

// ---- the rule by itself ----

/// One button at this place, looked at every 10 ms.
struct One {
    still: Still,
    drawn: Live<Place>,
    now: f64,
}

impl One {
    fn new() -> One {
        let (mut still, drawn) = (Still::default(), Live::new([10.0, 10.0, 80.0, 40.0]));
        still.comes("a".into(), drawn.clone(), None);
        One {
            still,
            drawn,
            now: 100.0,
        }
    }

    fn wait(&mut self, seconds: f64, covered: bool) {
        for _ in 0..(seconds * 100.0).round() as usize {
            let drawn = self.now;
            self.now += 0.01;
            self.still.look(drawn, self.now, |_| covered);
        }
    }

    fn press(&mut self) -> bool {
        self.still.pressed(self.now);
        self.still.takes_press("a")
    }
}

#[test]
fn a_press_counts_when_the_button_has_stood() {
    let after = |before: &dyn Fn(&mut One), seconds: f64| {
        let mut one = One::new();
        one.wait(2.0, false);
        before(&mut one);
        one.wait(seconds, false);
        (one.press(), one.still.takes_reader("a", one.now))
    };
    let moves = |one: &mut One| {
        one.drawn.set([10.0, 14.0, 80.0, 40.0]);
    };
    let narrower = |one: &mut One| {
        one.drawn.set([10.0, 10.0, 70.0, 40.0]);
    };
    let comes = |one: &mut One| one.still.comes("a".into(), one.drawn.clone(), None);
    let glides = |one: &mut One| {
        for n in 1..40 {
            one.drawn.set([10.0, 10.0 + n as f32 * 0.4, 80.0, 40.0]);
            one.wait(0.01, false);
        }
    };
    let all: [&dyn Fn(&mut One); 4] = [&moves, &narrower, &comes, &glides];
    for (n, before) in all.into_iter().enumerate() {
        assert_eq!(after(before, 0.37), (false, false), "{n}");
        assert_eq!(after(before, 0.45), (true, true), "{n}");
    }
    // what covered it fades first
    let covered = |one: &mut One| one.wait(0.5, true);
    assert_eq!(after(&covered, 0.6), (false, false));
    assert_eq!(after(&covered, 0.7), (true, true));
    let turns = |one: &mut One| one.still.turns(one.now);
    assert_eq!(after(&turns, 0.6), (false, false));
    assert_eq!(after(&turns, 0.7), (true, true));
    // a screen reader does not care for what was pressed before
    let pressed = |one: &mut One| one.still.pressed(one.now);
    assert_eq!(after(&pressed, 0.37), (false, true));
    assert_eq!(after(&pressed, 0.45), (true, true));
    // nothing is there
    let goes = |one: &mut One| one.still.goes("a", one.now);
    assert_eq!(after(&goes, 1.0), (false, false));
    let mut one = One::new();
    one.wait(2.0, false);
    assert!(!one.still.takes_press("a"), "nobody has pressed anything");
}

#[test]
fn only_a_visible_departing_answer_can_cover_another() {
    for (before, after, accepts) in [
        (200., 200., true), // fully clipped both times
        (99., 200., false), // a sliver was visible at the last look
        (200., 99., false), // it became visible before unmount
        (50., 50., false),
    ] {
        let mut one = One::new();
        let viewport = Live::new([0., 0., 100., 100.]);
        let other = Live::new([10., before, 80., 40.]);
        one.still.comes("other".into(), other.clone(), Some(viewport));
        one.wait(2., false);
        other.set([10., after, 80., 40.]);
        one.still.goes("other", one.now);
        one.wait(0.3, false);
        assert_eq!(one.press(), accepts, "{before} -> {after}");
        assert_eq!(one.still.takes_reader("a", one.now), accepts);
        one.wait(0.5, false);
        assert!(one.press());
    }
}

// ---- in the window ----

/// Where each answer is seen.
fn places(w: &Window) -> Vec<[f32; 4]> {
    let found = ANSWERS.iter().filter_map(|name| w.rt.find_by_role("button", name).ok());
    found.map(|e| e.visible).filter(|[.., h]| *h > 0.0).collect()
}

/// The middle of what two things share, if it is enough to press.
fn shared([a, b, c, d]: [f32; 4], [x, y, w, h]: [f32; 4]) -> Option<(f32, f32)> {
    let (left, right) = (a.max(x), (a + c).min(x + w));
    let (top, bottom) = (b.max(y), (b + d).min(y + h));
    (right - left > 4.0 && bottom - top > 4.0).then_some(((left + right) / 2.0, (top + bottom) / 2.0))
}

fn visible(w: &Window, role: &str, name: &str) -> Option<[f32; 4]> {
    Some(w.rt.find_by_role(role, name).ok()?.visible)
}

const PAUSES: [f64; 2] = [0.1, 0.3];

/// The button of a dialog that lies over an answer: on the page of what waits, as the card of a chat is
/// far below.
#[test]
fn a_double_click_on_a_dialog_answers_nothing_below_it() {
    let mut tried = 0;
    for height in (400..=500).step_by(10) {
        for pause in PAUSES {
            let (mut w, _) = asked((820.0, height as f32));
            w.act(Action::Page(Page::Needs));
            w.settle();
            let below = places(&w);
            let [x, y, wide, h] = visible(&w, "option", "Other 0").expect("it is in the list");
            w.rt.secondary_down(x + wide / 2.0, y + h / 2.0);
            w.rt.secondary_up(x + wide / 2.0, y + h / 2.0);
            w.settle();
            w.press("menuitem", words::DELETE);
            let button = visible(&w, "button", words::DELETE).expect("it can be pressed");
            let Some(at) = below.into_iter().find_map(|place| shared(place, button)) else {
                continue;
            };
            tried += 1;
            double_click_at(&mut w, at, pause);
            w.settle();
            assert!(answers(&mut w).is_empty(), "{height}, {pause}");
            assert!(!w.says_it(words::DELETE_MEANS));
        }
    }
    assert!(tried >= 8, "{tried}");
}

/// What lies below a dialog is uncovered when it closes by a key too.
#[test]
fn what_a_dialog_has_covered_takes_no_press_at_once() {
    let (mut w, _) = asked((900.0, 700.0));
    for name in ANSWERS {
        w.button(words::CHAT_MENU);
        w.press("menuitem", words::DELETE);
        w.key(Key::Escape);
        w.wait(0.2);
        let at = middle(&w, "button", name).unwrap();
        click_at(&mut w, at);
        w.frame();
        assert!(answers(&mut w).is_empty(), "{name}");
        w.wait(1.0);
    }
    w.button(words::REFUSE);
    assert_eq!(answers(&mut w), ["answer 4 No"], "and then it does");
}

/// The row of the chat that waits lies where one of the buttons comes up.
#[test]
fn a_double_click_on_a_waiting_chat_answers_nothing() {
    let mut tried = 0;
    for height in (480..=780).step_by(150) {
        // Sample adjacent rows too. Smaller type changes where a row overlaps an answer.
        for n in 1..=10 {
            let (mut w, _) = asked_below((360.0, height as f32), n);
            let below = places(&w);
            // from the chat itself, and from another one
            for other in [false, true] {
                if other {
                    w.act(Action::Pick { chat: "b0".into() });
                    w.settle();
                }
                w.button(words::ALL_CHATS);
                let row = visible(&w, "option", &waiting()).expect("it is in the list");
                w.button(words::BACK);
                for at in below.iter().filter_map(|place| shared(*place, row)) {
                    for pause in PAUSES {
                        tried += 1;
                        if other {
                            w.act(Action::Pick { chat: "b0".into() });
                        }
                        w.button(words::ALL_CHATS);
                        double_click_at(&mut w, at, pause);
                        w.settle();
                        assert!(answers(&mut w).is_empty(), "{height}, {n}, {pause}, {other}");
                        assert!(w.says_it("rm a"), "the chat is there");
                    }
                }
            }
        }
    }
    assert!(tried >= 20, "{tried}");
}

/// Whoever comes back to a question sees it for the first time, wherever they were meanwhile.
#[test]
fn a_question_that_comes_back_takes_no_press_at_once() {
    let ways: [fn(&mut Window, u64); 2] = [
        |w, slot| w.act(Action::Show { slot }),
        |w, slot| {
            if w.rt.state.shell.page() == Page::Chat {
                w.click("option", &waiting());
            } else {
                w.act(Action::Show { slot });
            }
        },
    ];
    let away: [fn(&mut Window); 3] = [
        |w| w.click("option", "Other 0"),
        |w| w.act(Action::Page(Page::Setup)),
        |w| {
            w.act(Action::Page(Page::Needs));
        },
    ];
    for (n, goes) in away.into_iter().enumerate() {
        for (stays, back) in ways
            .into_iter()
            .flat_map(|back| [0.0, 0.1, 1.5].map(|stays| (stays, back)))
        {
            for frames in [1, 12, 22] {
                let (mut w, slot) = asked(WIDE);
                let at = middle(&w, "button", words::ALLOW_ONCE).unwrap();
                goes(&mut w);
                w.wait(stays);
                back(&mut w, slot);
                w.wait(f64::from(frames) / 60.0);
                click_at(&mut w, at);
                w.frame();
                assert!(answers(&mut w).is_empty(), "{n}, {stays}, {frames} frames");
                let took = answered_after(&mut w, at);
                assert!(took < 1.0, "{took}");
            }
        }
    }
}

/// A screen reader finds a button without seeing it, and may be on its way to another one.
#[test]
fn a_screen_reader_waits_as_long_but_for_no_other_press() {
    let (mut w, slot) = asked(WIDE);
    w.press("option", "Other 0");
    w.act(Action::Show { slot });
    w.frame();
    w.frame();
    let click = rune::a11y::Action::Click;
    let press = |w: &mut Window| {
        let pressed =
            w.rt.accessibility_action_by_role("button", words::ALLOW_ONCE, click, None);
        assert!(pressed.is_ok(), "{pressed:?}");
        w.frame();
        w.frame();
    };
    press(&mut w);
    assert!(answers(&mut w).is_empty());
    w.wait(1.0);
    w.click("text", words::MAY_IT_RUN);
    press(&mut w);
    assert_eq!(answers(&mut w), ["answer 4 Once"]);
}

/// Presses at every frame in which a button moves, each time in a window of its own.
fn no_press_while_it_moves(size: (f32, f32), moves: fn(&mut Window, u64)) {
    let mut answered = vec![];
    for frames in (0..90).step_by(6) {
        let (mut w, slot) = asked(size);
        moves(&mut w, slot);
        for _ in 0..frames {
            w.frame();
        }
        let Some(at) = middle(&w, "button", words::ALLOW_ONCE) else {
            continue;
        };
        // where it is drawn now, and where it was drawn for 400 ms
        let seen = w.stood("once");
        click_at(&mut w, at);
        w.frame();
        let answers = answers(&mut w);
        if !answers.is_empty() {
            assert!(seen >= 0.38, "{frames} frames: it stood there for {seen}");
            answered.push(frames);
        }
    }
    assert!(
        answered.last().is_some_and(|last| *last >= 84),
        "at last it takes one: {answered:?}"
    );
}

#[test]
fn a_question_that_glides_takes_no_press() {
    // the one above it has its answer, and it goes up to that place
    no_press_while_it_moves((900.0, 700.0), |w, slot| {
        tells(w, slot, &ask(5, "rm b"));
        w.act(Action::Page(Page::Needs));
        w.settle();
        tells(w, slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    });
    // a note comes up below it
    no_press_while_it_moves((900.0, 700.0), |w, slot| {
        tells(w, slot, r#"{"bad":{"text":"Unknown command"}}"#);
    });
    no_press_while_it_moves((900.0, 700.0), |w, _| w.rt.set_viewport((900.0, 640.0), 2.0));
    no_press_while_it_moves((900.0, 300.0), |w, _| {
        w.act(Action::Page(Page::Needs));
        w.settle();
        w.rt.pointer_move(600.0, 200.0);
        w.rt.wheel(600.0, 200.0, 2.0);
    });
}

/// A menu closes by a click outside, and that click is for nothing else.
#[test]
fn a_click_that_closes_a_menu_answers_nothing() {
    for name in ANSWERS {
        for pause in PAUSES {
            let (mut w, _) = asked((900.0, 700.0));
            let at = middle(&w, "button", name).unwrap();
            w.button(words::CHAT_MENU);
            assert!(w.has("menuitem", words::DELETE));
            double_click_at(&mut w, at, pause);
            assert!(answers(&mut w).is_empty(), "{name}, {pause}");
            w.settle();
            assert!(!w.has("menuitem", words::DELETE));
            w.button(name);
            assert_eq!(answers(&mut w).len(), 1);
        }
    }
}

/// A higher window shows a button that stood below its end all the time.
#[test]
fn a_button_that_comes_into_sight_takes_no_press_at_once() {
    for by in [0.2, 0.5] {
        let (mut w, _) = asked((900.0, 250.0));
        w.act(Action::Page(Page::Needs));
        w.settle();
        let hidden = middle(&w, "button", words::ALLOW_ONCE);
        assert!(hidden.is_none(), "it lies below what is seen: {hidden:?}");
        w.rt.set_viewport((900.0, 700.0), 2.0);
        w.wait(by);
        let Some(at) = middle(&w, "button", words::ALLOW_ONCE) else {
            panic!("it is seen now");
        };
        click_at(&mut w, at);
        w.frame();
        assert_eq!(answers(&mut w).len(), usize::from(by > 0.4), "after {by}");
    }
}

/// The answer for the whole task is in a list beside the other one. It takes no press of the hand that
/// has just opened the list, and one that is meant.
#[test]
fn the_wider_answer_takes_no_press_at_once() {
    for (by, takes) in [(0.05, false), (0.3, false), (0.8, true)] {
        let (mut w, _) = asked((900.0, 700.0));
        w.click("button", words::ALLOW_OTHERS);
        w.wait(by);
        let at = middle(&w, "menuitem", words::ALLOW_TURN).expect("it is in the list");
        click_at(&mut w, at);
        w.frame();
        let wanted: &[&str] = if takes { &["answer 4 Turn"] } else { &[] };
        assert_eq!(answers(&mut w), wanted, "after {by}");
    }
    // two presses of Enter: the first one opens the list
    let (mut w, _) = asked((900.0, 700.0));
    w.rt.focus_by_role("button", words::ALLOW_OTHERS);
    w.key(Key::Enter);
    w.key(Key::Enter);
    assert!(w.has("menuitem", words::ALLOW_TURN) && answers(&mut w).is_empty());
}

/// A menu goes with the page that it belongs to, and covers nothing any more.
#[test]
fn a_menu_that_is_gone_covers_nothing() {
    let (mut w, _) = asked((900.0, 700.0));
    w.button(words::CHAT_MENU);
    w.act(Action::Page(Page::Needs)); // from the island
    w.settle();
    w.button(words::REFUSE);
    assert_eq!(answers(&mut w), ["answer 4 No"]);
    w.act(Action::Page(Page::Chat));
    w.settle();
    assert!(!w.has("menuitem", words::DELETE), "nor does it come back with the page");
}

/// Nor does the menu of a list that has gone, as there is no room for the list any more.
#[test]
fn a_menu_goes_with_its_list_when_the_window_gets_narrow() {
    let (mut w, _) = asked((900.0, 700.0));
    w.button("ตัวเลือกโปรเจกต์");
    w.rt.set_viewport((560.0, 700.0), 2.0);
    w.settle();
    w.wait(1.0);
    w.button(words::REFUSE);
    assert_eq!(answers(&mut w), ["answer 4 No"]);
}

/// An answer can come above the question for trust, and that stays where it is.
#[test]
fn a_folder_can_be_trusted_while_an_answer_comes() {
    let (mut w, slot) = Window::working();
    w.act(Action::Show { slot });
    let effects = w.did();
    let folders = r#"{"folder":[{"path":"/home/me/Waja"}]}"#;
    w.answer(crate::drive::call(&effects, "query folder"), Ok(folders));
    let mut places = vec![];
    for n in 0..60 {
        tells(
            &mut w,
            slot,
            r#"{"delta":{"text":"a piece of an answer that goes on, "}}"#,
        );
        if n % 5 == 0 {
            tells(&mut w, slot, r#"{"delta":{"text":"\n\n"}}"#);
        }
        w.wait(0.05);
        places.push(visible(&w, "button", &words::trust("~/Waja")).unwrap());
    }
    let last = *places.last().unwrap();
    let stood = places
        .iter()
        .rev()
        .take_while(|place| (place[1] - last[1]).abs() < 1.0)
        .count();
    assert!(stood > 20);
}

/// The button that leads to the end of the conversation lies over no answer, wherever they have scrolled
/// to: what looks as if it could be pressed can be.
#[test]
fn the_way_to_the_end_lies_over_no_answer() {
    let mut partly = 0;
    for size in SIZES {
        for lines in [420.0, 800.0, 1200.0, 9000.0] {
            let (mut w, _) = asked_after(size, 1, 80);
            w.wheel(lines);
            let Ok(way) = w.rt.find_by_role("button", words::TO_END) else {
                continue;
            };
            let way = way.rect;
            for name in ANSWERS {
                let Some(place) = visible(&w, "button", name).filter(|place| place[3] > 4.0) else {
                    continue;
                };
                assert_eq!(shared(place, way), None, "{name} at {place:?} below {way:?}, {size:?}");
                let at = middle(&w, "button", name).unwrap();
                click_at(&mut w, at);
                w.frame();
                assert_eq!(answers(&mut w).len(), 1, "{name} at {place:?}, {size:?}");
                partly += 1;
                break;
            }
        }
    }
    assert!(partly > 3, "answers were seen beside it: {partly}");
    let (mut w, slot) = asked((900.0, 700.0));
    // on another page there is none
    w.wheel(40.0);
    w.act(Action::Page(Page::Needs));
    w.settle();
    for name in ANSWERS {
        w.button(name);
        assert_eq!(answers(&mut w).len(), 1, "{name}");
        tells(&mut w, slot, r#"{"bad":{"id":4,"text":"No question 4 is open"}}"#);
        w.settle();
    }
}

/// A press anywhere else counts for 400 ms: the second one may have been meant for what was there.
#[test]
fn a_press_that_follows_another_one_too_soon_does_not_count() {
    for pause in [0.05, 0.3, 0.5] {
        let (mut w, _) = asked(WIDE);
        let at = middle(&w, "button", words::ALLOW_ONCE).unwrap();
        w.click("text", words::MAY_IT_RUN);
        w.wait(pause);
        click_at(&mut w, at);
        w.frame();
        assert_eq!(answers(&mut w).len(), usize::from(pause > 0.4), "{pause}");
    }
}

/// The page of what waits shows the same questions, and they go and move there.
#[test]
fn the_page_of_what_waits_takes_no_accident_either() {
    for frames in [2, 12, 22, 40] {
        let (mut w, slot) = asked((900.0, 700.0));
        let before = middle(&w, "button", words::ALLOW_ONCE).unwrap();
        w.act(Action::Page(Page::Needs));
        w.wait(f64::from(frames) / 60.0);
        let at = middle(&w, "button", words::ALLOW_ONCE).unwrap();
        click_at(&mut w, at);
        w.frame();
        assert_eq!(answers(&mut w).len(), usize::from(frames > 24), "{frames}");
        // a double click on the name of its chat, which leads there
        w.settle();
        let name = middle(&w, "button", words::NEW_CHAT).expect("the name of the chat");
        double_click_at(&mut w, name, 0.2);
        assert!(answers(&mut w).is_empty());
        let _ = (before, slot);
    }
    // the upper question goes, and the lower one takes its place
    let (mut w, slot) = asked((900.0, 700.0));
    tells(&mut w, slot, &ask(5, "rm b"));
    w.act(Action::Page(Page::Needs));
    w.settle();
    w.did();
    let at = middle_of(&w, words::ALLOW_ONCE, 0);
    click_at(&mut w, at);
    w.frame();
    assert_eq!(answers(&mut w), ["answer 4 Once"]);
    tells(&mut w, slot, r#"{"asked":{"id":4,"allow":"once"}}"#);
    for _ in 0..30 {
        click_at(&mut w, at);
        w.wait(0.1);
        assert!(answers(&mut w).is_empty(), "who goes on clicking means nothing by it");
    }
    let took = answered_after(&mut w, at);
    assert!(took < 1.0, "{took}");
}

/// The `n`th button of this name, from the top.
fn middle_of(w: &Window, name: &str, n: usize) -> (f32, f32) {
    let mut all = w.rt.find_all_by_role("button", name);
    all.sort_by(|one, other| one.rect[1].total_cmp(&other.rect[1]));
    let [x, y, wide, h] = all[n].rect;
    (x + wide / 2.0, y + h / 2.0)
}

// ---- whatever somebody does ----

/// Somebody who does everything at once, and a judge who only looks at what is drawn.
struct Hand {
    seed: u64,
    w: Window,
    slot: u64,
    dice: Dice,
    /// When something was pressed: the mouse, Enter or the space bar.
    presses: Vec<f64>,
    asks: u64,
    /// The presses on an answer that had to count, and those that must not.
    good: usize,
    bad: usize,
}

impl Hand {
    fn new(seed: u64) -> Hand {
        let mut dice = Dice(seed * 7919 + 1);
        let size = dice.pick(&SIZES).unwrap();
        let (w, slot) = asked_below(size, 3);
        Hand {
            seed,
            w,
            slot,
            dice,
            presses: vec![],
            asks: 4,
            good: 0,
            bad: 0,
        }
    }

    fn frames(&mut self, most: u64) {
        for _ in 0..self.dice.roll(most) {
            self.w.frame();
        }
    }

    /// The middle of something that can be pressed.
    fn any_button(&mut self) -> Option<(f32, f32)> {
        let all = self.w.all().into_iter();
        let all = all.filter(|e| ["button", "option", "menuitem"].contains(&e.role) && e.visible[3] > 4.0);
        // what would delete the chat or end it is for another day
        let ends = [
            words::DELETE,
            words::STOP_AND_COPY,
            words::STOP,
            words::RENEW,
            words::SAVE,
        ];
        let menu = self.w.has("menuitem", words::DELETE);
        let all = all.filter(|e| {
            let name = e.accessible_name.as_deref().unwrap_or_default();
            (menu && e.role == "menuitem") || !ends.contains(&name)
        });
        let all: Vec<[f32; 4]> = all.map(|e| e.visible).collect();
        self.dice.pick(&all).map(|[x, y, w, h]| (x + w / 2.0, y + h / 2.0))
    }

    /// The answer that lies there now.
    fn answer_at(&self, (x, y): (f32, f32)) -> Option<String> {
        let buttons = &self.w.seen.last()?.buttons;
        let here = |[a, b, c, d]: &[f32; 4]| (*a..a + c).contains(&x) && (*b..b + d).contains(&y);
        buttons
            .iter()
            .find(|(_, place)| here(place))
            .map(|(key, _)| key.clone())
    }

    /// A press on that answer, if it is one. Nothing else may give an answer, and this only when it stood
    /// there long enough; and then it has to.
    fn judge(&mut self, key: Option<String>, alone: bool, press: impl FnOnce(&mut Window)) {
        let now = self.w.rt.clock();
        self.w.did();
        let stood = key.as_ref().map_or(0.0, |key| self.w.stood(key));
        let since = self.presses.last().map_or(9.0, |last| now - last);
        let closed = self.w.seen.iter().any(|seen| seen.closed && seen.at > now - 0.8);
        let open = key.as_ref().is_some_and(|key| {
            let id: u64 = key.rsplit('-').next().unwrap().parse().unwrap();
            let mut asks = self.w.rt.state.shell.chats().iter().flat_map(|chat| &chat.asks);
            asks.any(|ask| ask.id == id && ask.answered.is_none())
        });
        press(&mut self.w);
        let answers = answers(&mut self.w);
        let (seed, frame) = (self.seed, 1.0 / 60.0 + 0.001);
        if answers.is_empty() {
            // nothing has changed for so long that nothing can fade either
            let calm = now - FRESH - FADES - 3.0 * frame;
            let mut lately = self.w.seen.iter().rev().take_while(|seen| seen.at > calm);
            let buttons = &self.w.seen[self.w.seen.len() - 3].buttons;
            let clear = open && !closed && lately.all(|seen| seen.buttons == *buttons);
            let free = !alone || since > FRESH + frame;
            assert!(
                !(clear && free),
                "{seed}: {key:?} stood for {stood}, {since} after another press"
            );
            self.bad += usize::from(open);
        } else {
            assert!(open, "{seed}: {answers:?}, and nobody has pressed it: {key:?}");
            assert!(
                stood > FRESH - 2.0 * frame,
                "{seed}: {answers:?}, and it stood for {stood}"
            );
            assert!(
                !alone || since > FRESH - frame,
                "{seed}: {answers:?}, {since} after another press"
            );
            self.good += 1;
        }
    }

    fn click(&mut self, at: (f32, f32)) {
        let key = self.answer_at(at);
        self.judge(key, true, |w| {
            click_at(w, at);
            w.frame();
        });
        self.presses.push(self.w.rt.clock() - 1.0 / 60.0);
    }

    fn key(&mut self, key: Key) {
        let presses = key == Key::Enter || key == Key::Text(" ".into());
        let focused = self.w.all().into_iter().find(|e| e.focused).and_then(|e| e.key);
        let focused = focused.filter(|key| ["once", "whole", "refuse"].iter().any(|what| key.starts_with(what)));
        self.judge(focused.filter(|_| presses), true, |w| w.key(key));
        if presses {
            self.presses.push(self.w.rt.clock() - 1.0 / 60.0);
        }
    }

    fn does_something(&mut self) {
        match self.dice.roll(16) {
            0..=2 => {
                let wait = self.dice.roll(40);
                let Some(at) = self.any_button() else { return };
                for _ in 0..wait {
                    self.w.frame(); // the hand is on its way to what was there
                }
                self.click(at);
            }
            3 | 4 => {
                let Some(at) = self.any_button() else { return };
                self.click(at);
                self.frames(30);
                self.click(at);
            }
            5 | 6 => {
                let name = self.dice.pick(&ANSWERS).unwrap();
                if let Some(at) = middle(&self.w, "button", name) {
                    self.frames(50);
                    self.click(at);
                }
            }
            7 => {
                let name = self.dice.pick(&ANSWERS).unwrap();
                let Ok(found) = self.w.rt.find_by_role("button", name) else {
                    return;
                };
                let closed = self.w.seen.last().is_some_and(|seen| seen.closed);
                let key = found.key.filter(|_| !closed && found.visible[3] > 0.0);
                self.judge(key, false, |w| {
                    let click = rune::a11y::Action::Click;
                    let _ = w.rt.accessibility_action_by_role("button", name, click, None);
                    w.frame();
                    w.frame();
                });
            }
            8 => {
                let keys = [Key::Tab, Key::Tab, Key::Enter, Key::Text(" ".into()), Key::Escape];
                for _ in 0..self.dice.roll(6) {
                    let key = self.dice.pick(&keys).unwrap();
                    self.key(key);
                    self.frames(20);
                }
            }
            9 => {
                let size = self.dice.pick(&SIZES).unwrap();
                self.w.rt.set_viewport(size, 2.0);
            }
            10 => {
                let up = self.dice.roll(240) as f32 - 120.0;
                let (wide, high) = self.w.rt.viewport();
                self.w.rt.pointer_move(wide * 0.6, high * 0.4);
                self.w.rt.wheel(wide * 0.6, high * 0.4, up);
            }
            11 => {
                let said = self
                    .dice
                    .pick(&["one", "two\\n\\nlines", "[a link](https://example.com/a)"])
                    .unwrap();
                tells(
                    &mut self.w,
                    self.slot,
                    &format!(r#"{{"assistant":{{"text":"{said}"}}}}"#),
                );
            }
            12 => tells(&mut self.w, self.slot, r#"{"bad":{"text":"Unknown command"}}"#),
            13 => {
                if !self.w.focused().contains("message") {
                    self.w.rt.update(|_, tx| tx.focus("message", false));
                }
                if self.dice.once_in(3) {
                    self.w.key(Key::Text("x".into())); // the button that sends is one of those that are pressed
                }
                for _ in 0..self.dice.roll(4) {
                    self.w.rt.key(KeyEvent {
                        key: Key::Enter,
                        mods: Mods {
                            shift: true,
                            ..Mods::default()
                        },
                    });
                    self.w.frame();
                    self.presses.push(self.w.rt.clock());
                }
            }
            14 => {
                let pages = [Page::Chat, Page::Needs, Page::Needs, Page::Setup];
                let page = self.dice.pick(&pages).unwrap();
                self.w.act(Action::Page(page));
            }
            _ => self.w.act(Action::Show { slot: self.slot }),
        }
        self.frames(40);
        self.asks();
    }

    /// There is always a question that is open, and those that have their answer go at some time.
    fn asks(&mut self) {
        let chat = self.w.rt.state.shell.chat(self.slot).expect("nobody deletes it");
        let done: Vec<u64> = chat
            .asks
            .iter()
            .filter(|ask| ask.answered.is_some())
            .map(|ask| ask.id)
            .collect();
        let open = chat.asks.len() - done.len();
        if !done.is_empty() && self.dice.once_in(3) {
            // the numbers of `waja` go up like those of the app
            let first = chat.asks.iter().map(|ask| ask.id).min().unwrap();
            let theirs = self.asks + 1 - chat.asks.len() as u64 + (done[0] - first);
            let line = format!(r#"{{"asked":{{"id":{theirs},"allow":"once"}}}}"#);
            tells(&mut self.w, self.slot, &line);
        }
        if open == 0 || (open < 3 && self.dice.once_in(6)) {
            self.asks += 1;
            let line = ask(self.asks, &format!("rm {}", self.asks));
            tells(&mut self.w, self.slot, &line);
        }
    }
}

const SIZES: [(f32, f32); 6] = [
    (900.0, 700.0),
    (900.0, 480.0),
    (1140.0, 780.0),
    (720.0, 480.0),
    (360.0, 480.0),
    (360.0, 700.0),
];

#[test]
fn nobody_answers_by_accident_whatever_they_do() {
    let seeds: Vec<u64> = (0..SEEDS).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let counts = std::thread::scope(|scope| {
        let parts = seeds.chunks(seeds.len().div_ceil(threads)).map(|seeds| {
            scope.spawn(|| {
                let runs = seeds.iter().map(|seed| {
                    let mut hand = Hand::new(*seed);
                    for _ in 0..60 {
                        hand.does_something();
                    }
                    (hand.good, hand.bad)
                });
                runs.fold((0, 0), |sum, run| (sum.0 + run.0, sum.1 + run.1))
            })
        });
        let parts: Vec<_> = parts.collect();
        let parts = parts.into_iter().map(|part| part.join().expect("nothing goes wrong"));
        parts.fold((0, 0), |sum, part| (sum.0 + part.0, sum.1 + part.1))
    });
    assert!(counts.0 > 10 && counts.1 > 10, "both have to happen: {counts:?}");
}
