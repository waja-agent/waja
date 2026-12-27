//! What goes on when the app is gone: how the user is asked when they quit, what they are told of it, and what
//! they set.

use rune::{Key, Mods};
use waja_app::language::Language;
use waja_app::port::{Incoming, Tie, Tied};
use waja_app::shell::{Action, Event, Leave, Page};
use waja_app::{Screen, words};
use waja_protocol::keeper::{Ceiling, KeeperSettings};

use crate::drive::{SETUP, TURN, brief, item};
use crate::window::{WIDE, Window, kept_chat};

fn ties(w: &mut Window, tie: Tie) {
    w.on(Event::Tied(Tied { tie, held: vec![] }));
    w.settle();
}

/// A chat works, and the keeper would go on with it.
fn working(tie: Tie) -> Window {
    let (mut w, _) = Window::working();
    ties(&mut w, tie);
    w.did();
    w.asked_host();
    w
}

/// The user wants to quit, and the shell asks about it.
fn asks(w: &mut Window, working: usize, open: bool, schedules: usize) {
    w.rt.update(move |s, _| s.ask_to_quit(working, open, schedules));
    w.settle();
}

fn done(w: &mut Window) -> Vec<String> {
    brief(&w.did())
}

fn leave(w: &Window) -> Leave {
    w.rt.state.shell.settings().background.leave
}

fn keeper(w: &Window) -> KeeperSettings {
    w.rt.state.shell.settings().background.keeper.clone()
}

fn focused(w: &Window) -> Option<String> {
    w.all().into_iter().find(|e| e.focused).and_then(|e| e.accessible_name)
}

/// Whether a switch or a box with this name is on, as a screen reader is told.
pub fn checked(w: &Window, name: &str) -> Option<bool> {
    let tree = w.rt.accessibility_tree();
    let mut found = tree.nodes.iter().filter(|(_, node)| node.label() == Some(name));
    found.find_map(|(_, node)| Some(format!("{:?}", node.toggled()?) == "True"))
}

/// The page of the settings about it.
fn page(tie: Tie) -> Window {
    let mut w = Window::new(WIDE, vec![item("a1", "One", "/work", false)]);
    w.rt.update(|s, _| *s = std::mem::take(s).desktop(true));
    ties(&mut w, tie);
    w.act(Action::Page(Page::Setup));
    w.tells(SETUP);
    w.asked_host();
    w.button("ทำงานเบื้องหลัง");
    w.did();
    w
}

#[test]
fn quitting_with_work_offers_three_ways() {
    let mut w = working(Tie::Kept);
    asks(&mut w, 2, false, 0);
    assert!(w.says_it("มี 2 งานกำลังทำ") && !w.says_it(words::APP_GONE_STOPS));
    assert_eq!(focused(&w).as_deref(), Some(words::GO_ON_BEHIND));
    w.button(words::QUIT_NOT);
    assert!(!w.says_it("มี 2 งานกำลังทำ") && done(&mut w).is_empty());

    asks(&mut w, 1, true, 0);
    assert!(
        w.says_it(words::STOP_ALL_CLOSES),
        "a program that was left open goes on too"
    );
    w.button(words::GO_ON_BEHIND);
    assert_eq!(done(&mut w), ["hang up", "quit"]);

    let mut w = working(Tie::Kept);
    asks(&mut w, 1, false, 0);
    assert!(!w.says_it(words::STOP_ALL_CLOSES));
    w.button(words::STOP_ALL);
    assert_eq!(done(&mut w), ["stop all"]);
    assert_eq!(leave(&w), Leave::Ask, "nobody has said that it is to be kept");

    // nothing works, and a server runs on that the agent has started
    let mut w = working(Tie::Kept);
    asks(&mut w, 0, true, 0);
    assert!(w.says_it(words::STILL_OPEN) && w.has_button(words::GO_ON_BEHIND));
}

#[test]
fn an_answer_is_kept_when_the_user_says_so() {
    for (button, kept) in [
        (words::GO_ON_BEHIND, Leave::Keep),
        (words::STOP_ALL, Leave::Stop),
        (words::QUIT_NOT, Leave::Ask),
    ] {
        let mut w = working(Tie::Kept);
        asks(&mut w, 1, false, 0);
        assert_eq!(checked(&w, words::KEEP_ANSWER), Some(false));
        w.press("checkbox", words::KEEP_ANSWER);
        assert_eq!(checked(&w, words::KEEP_ANSWER), Some(true));
        w.button(button);
        assert_eq!(leave(&w), kept);
        assert_eq!(done(&mut w).contains(&"keep".to_string()), kept != Leave::Ask);
        // it is not ticked the next time
        if kept == Leave::Ask {
            asks(&mut w, 1, false, 0);
            assert_eq!(checked(&w, words::KEEP_ANSWER), Some(false));
        }
    }
}

#[test]
fn the_button_that_ends_waja_says_so_in_english_too() {
    let mut w = working(Tie::Alone);
    asks(&mut w, 1, false, 0);
    assert!(w.has_button(words::QUIT_NOW));
    w.act(Action::SetLanguage(Language::English));
    assert!(w.has_button("Quit") && !w.has_button("Close"), "{:?}", w.texts());
}

/// The system asks only while the app is there, and its question would go with it.
#[test]
fn the_app_waits_until_the_system_has_asked_about_notifications() {
    let waits = || {
        let mut w = working(Tie::Kept);
        w.notifies.set(true);
        asks(&mut w, 1, false, 0);
        w.button(words::GO_ON_BEHIND);
        assert_eq!(w.asked_host(), ["ask to notify"]);
        assert!(done(&mut w).is_empty() && w.says_it(words::SYSTEM_ASKS));
        w
    };
    let mut w = waits();
    w.rt.update(|s, tx| s.may_notify(tx));
    assert_eq!(done(&mut w), ["hang up", "quit"]);
    let mut w = waits();
    w.button(words::QUIT_NOW);
    assert_eq!(done(&mut w), ["hang up", "quit"]);
    let mut w = waits();
    w.button(words::QUIT_NOT);
    w.rt.update(|s, tx| s.may_notify(tx));
    assert!(done(&mut w).is_empty(), "they have gone back meanwhile");
    // nobody has to be told when nothing goes on
    let mut w = working(Tie::Kept);
    asks(&mut w, 1, false, 0);
    w.button(words::STOP_ALL);
    assert!(w.asked_host().is_empty());
}

#[test]
fn schedules_that_go_on_are_told_before_the_first_quit() {
    let mut w = Window::new(WIDE, vec![]);
    ties(&mut w, Tie::Kept);
    w.did();
    asks(&mut w, 0, false, 3);
    assert!(w.says_it(words::SCHEDULES_GO_ON) && !w.has("checkbox", words::KEEP_ANSWER));
    w.button(words::QUIT_NOT);
    assert!(done(&mut w).is_empty());
    asks(&mut w, 0, false, 3);
    assert_eq!(focused(&w).as_deref(), Some(words::CLOSE_WAJA));
    w.button(words::CLOSE_WAJA);
    assert_eq!(w.asked_host(), ["ask to notify"], "they may want to hear of it");
    assert_eq!(done(&mut w), ["keep", "hang up", "quit"]);
    assert!(w.rt.state.shell.settings().background.told);
}

#[test]
fn without_a_keeper_quitting_says_that_work_stops() {
    let refused = Tie::Refused { working: 0, waiting: 0 };
    for tie in [Tie::Alone, refused] {
        let mut w = working(tie);
        asks(&mut w, 1, false, 0);
        assert!(w.says_it("มี 1 งานกำลังทำ") && w.says_it(words::APP_GONE_STOPS));
        assert!(!w.has_button(words::GO_ON_BEHIND) && !w.has("checkbox", words::KEEP_ANSWER));
        w.button(words::QUIT_NOW);
        assert_eq!(done(&mut w), ["close"]);
    }
}

#[test]
fn a_lost_key_tells_the_count_and_stops_only_after_a_yes() {
    let lost = |working| Tie::Refused { working, waiting: 1 };
    let mut w = working(Tie::Alone);
    ties(&mut w, lost(2));
    let says = "มี 2 งานเดินอยู่ แต่ Waja ยืนยันตัวกับงานเหล่านั้นไม่ได้";
    assert!(w.says_it(says));
    w.button(words::WAIT_FOR_END);
    assert!(!w.says_it(says));
    ties(&mut w, lost(1));
    assert!(!w.has_button(words::WAIT_FOR_END), "it is told once");
    assert!(done(&mut w).iter().all(|what| what != "stop all"));

    let mut w = working(Tie::Alone);
    ties(&mut w, lost(2));
    w.did();
    w.button(words::STOP_ALL);
    assert!(done(&mut w).is_empty() && w.says_it(words::STOPS_LOST));
    w.button(words::CANCEL);
    assert!(done(&mut w).is_empty());
    // it can still be done in the settings
    w.rt.update(|s, _| *s = std::mem::take(s).desktop(true));
    w.act(Action::Page(Page::Setup));
    w.tells(SETUP);
    w.button("ทำงานเบื้องหลัง");
    assert!(w.says_it(says));
    w.did();
    w.button(words::STOP_ALL);
    w.first_button(words::STOP_ALL_NOW);
    assert_eq!(done(&mut w), ["stop all"]);

    // a question about what has ended meanwhile goes
    let mut w = working(Tie::Alone);
    ties(&mut w, lost(2));
    ties(&mut w, Tie::Kept);
    assert!(!w.has_button(words::WAIT_FOR_END));
    // and the next time it is news again
    ties(&mut w, lost(1));
    assert!(w.has_button(words::WAIT_FOR_END));
}

#[test]
fn a_ceiling_is_told_in_the_chat_with_go_on() {
    for (why, says) in [
        (Ceiling::Time, "หยุดเพราะถึงเพดาน 60 นาที"),
        (Ceiling::Tokens, "หยุดเพราะถึงเพดาน 1,000,000 โทเคน"),
    ] {
        let mut w = Window::new(WIDE, vec![item("a1", "One", "/work", false)]);
        let slot = kept_chat(&mut w, "a1");
        w.says(slot, TURN);
        w.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
        w.on(Event::Incoming {
            slot,
            what: Incoming::Limit(why),
        });
        w.on(Event::Incoming {
            slot,
            what: Incoming::Caught { worked: Some(75.0) },
        });
        w.act(Action::Show { slot });
        w.settle();
        assert!(w.says_it(says), "{:?}", w.texts());
        assert!(!w.says_it(words::INTERRUPTED));
        w.did();
        w.told_to_press("button", words::GO_ON);
        assert_eq!(done(&mut w), ["continue"]);
    }
}

#[test]
fn what_is_chosen_on_the_page_holds_at_once() {
    let mut w = page(Tie::Kept);
    w.rt.click("settings-leave");
    w.settle();
    w.press("menuitemradio", "ทำต่อ");
    assert_eq!((leave(&w), done(&mut w)), (Leave::Keep, vec!["keep".to_string()]));
    assert_eq!(w.asked_host(), ["login None", "ask to notify"]);
    w.rt.click("settings-leave");
    w.settle();
    w.press("menuitemradio", words::STOP_ALL);
    assert_eq!(leave(&w), Leave::Stop);
    assert!(w.asked_host().is_empty());

    w.press("switch", words::STAY_AWAKE);
    assert!(!keeper(&w).awake);
    w.press("switch", words::TIME_CEILING);
    w.press("switch", words::TOKEN_CEILING);
    assert_eq!((keeper(&w).minutes, keeper(&w).tokens), (None, None));
    w.press("switch", words::TIME_CEILING);
    assert_eq!(keeper(&w).minutes, Some(60));
}

#[test]
fn a_wrong_ceiling_is_told_at_its_field() {
    let mut w = page(Tie::Kept);
    for (field, other, unset) in [
        (words::TIME_CEILING, words::TOKEN_CEILING, Some(60)),
        (words::TOKEN_CEILING, words::TIME_CEILING, Some(1_000_000)),
    ] {
        let set = |w: &Window| match field {
            words::TIME_CEILING => keeper(w).minutes,
            _ => keeper(w).tokens,
        };
        for wrong in ["0", "abc", "-5", "1.5", "99999999999999999999999"] {
            w.fills(field, wrong);
            assert_eq!(set(&w), unset, "{wrong}");
            let why = w.place(words::WRONG_CEILING);
            let (its, others) = (w.rt.find_by_role("textbox", field), w.rt.find_by_role("textbox", other));
            let below = |rect: [f32; 4]| why[1] - (rect[1] + rect[3]);
            let (its, others) = (below(its.unwrap().rect), below(others.unwrap().rect));
            assert!(
                (0.0..24.0).contains(&its) && !(0.0..24.0).contains(&others),
                "{its} {others}"
            );
        }
        w.press("textbox", field);
        let cmd = Mods {
            cmd: true,
            ..Mods::default()
        };
        w.key_with(Key::Command('a'), cmd);
        w.key(Key::Backspace);
        assert!(
            w.says_it(words::WRONG_CEILING) && set(&w) == unset,
            "nothing is no ceiling"
        );
        w.did();
        w.types_anywhere("2,500");
        w.settle();
        assert!(!w.says_it(words::WRONG_CEILING));
        assert_eq!(set(&w), Some(2500));
        assert!(done(&mut w).contains(&"keep".to_string()));
    }
}

/// The user can change it in System Settings, so the system is asked each time.
#[test]
fn whether_it_begins_with_the_computer_is_what_the_system_says() {
    let mut w = page(Tie::Kept);
    assert_eq!(w.asked_host(), ["login None"]);
    let told = |w: &mut Window, told: Result<bool, String>| {
        w.rt.update(move |s: &mut Screen, _| s.login_is(told));
        w.settle();
    };
    told(&mut w, Ok(true));
    assert_eq!(checked(&w, words::BEGIN_WITH_COMPUTER), Some(true));
    w.press("switch", words::BEGIN_WITH_COMPUTER);
    assert_eq!(w.asked_host(), ["login Some(false)"]);
    told(&mut w, Ok(false));
    assert_eq!(checked(&w, words::BEGIN_WITH_COMPUTER), Some(false));
    w.press("switch", words::BEGIN_WITH_COMPUTER);
    told(&mut w, Err("approval".into()));
    assert!(w.says_it(words::ALLOW_IN_SYSTEM));
    assert_eq!(checked(&w, words::BEGIN_WITH_COMPUTER), Some(false));
    // it is asked anew when the user comes back from there
    w.button("ทั่วไป");
    w.button("ทำงานเบื้องหลัง");
    assert_eq!(w.asked_host(), ["login Some(true)", "login None"]);
    told(&mut w, Err("the disk is full".into()));
    assert!(w.says_it("the disk is full") && !w.says_it(words::ALLOW_IN_SYSTEM));
    // nothing of it is among what the app keeps itself
    assert!(!done(&mut w).contains(&"keep".to_string()));
}

#[test]
fn the_page_says_why_there_is_nothing_to_set() {
    let mut w = Window::new(WIDE, vec![]);
    w.rt.update(|s, _| *s = std::mem::take(s).desktop(true));
    w.act(Action::Page(Page::Setup));
    w.tells(SETUP);
    w.button("ทำงานเบื้องหลัง");
    assert!(w.says_it(words::ONLY_SIGNED), "{:?}", w.texts());
    assert!(w.all().iter().all(|e| e.role != "switch"));
    // there is a keeper in principle, and it did not come
    ties(&mut w, Tie::Alone);
    assert!(w.says_it(words::NO_KEEPER) && !w.says_it(words::ONLY_SIGNED));
    assert!(w.all().iter().all(|e| e.role != "switch"));
}

#[test]
fn all_of_it_works_with_the_keyboard_alone() {
    // it begins on the way that loses nothing
    let mut w = working(Tie::Kept);
    asks(&mut w, 1, false, 0);
    w.key(Key::Enter);
    w.settle();
    assert_eq!(done(&mut w), ["hang up", "quit"]);

    let tabs_to = |w: &mut Window, name: &str| {
        for _ in 0..60 {
            if focused(w).as_deref() == Some(name) {
                return;
            }
            w.key(Key::Tab);
        }
        panic!("the keyboard does not come to {name}");
    };
    let mut w = working(Tie::Kept);
    asks(&mut w, 1, false, 0);
    tabs_to(&mut w, words::KEEP_ANSWER);
    w.key(Key::Text(" ".into()));
    assert_eq!(checked(&w, words::KEEP_ANSWER), Some(true));
    w.settle(); // a press right after another one is not meant for the button
    tabs_to(&mut w, words::STOP_ALL);
    w.key(Key::Enter);
    w.settle();
    assert_eq!(leave(&w), Leave::Stop);
    assert_eq!(done(&mut w), ["keep", "stop all"]);
    let mut w = working(Tie::Kept);
    asks(&mut w, 1, false, 0);
    w.key(Key::Escape);
    w.settle();
    assert!(!w.has_button(words::GO_ON_BEHIND) && done(&mut w).is_empty());

    let mut w = page(Tie::Kept);
    tabs_to(&mut w, words::TIME_CEILING);
    tabs_to(&mut w, words::STAY_AWAKE);
    w.key(Key::Text(" ".into()));
    assert!(!keeper(&w).awake);
}

/// The keeper ends with all of it, and nothing comes at its time until the app is there again.
#[test]
fn to_stop_all_says_that_schedules_stand_still() {
    let mut w = working(Tie::Kept);
    asks(&mut w, 1, false, 0);
    assert!(!w.says_it(words::STOP_ALL_SCHEDULES), "there are none");
    w.button(words::QUIT_NOT);
    crate::schedule::has_one(&mut w);
    asks(&mut w, 1, true, 0);
    assert!(w.says_it(words::STOP_ALL_SCHEDULES) && w.says_it(words::STOP_ALL_CLOSES));
    // whoever keeps that answer reads it on the page
    let mut w = page(Tie::Kept);
    assert!(!w.says_it(words::STOP_ALL_SCHEDULES));
    let mut background = w.rt.state.shell.settings().background.clone();
    background.leave = Leave::Stop;
    w.act(Action::SetBackground(background));
    w.settle();
    assert!(w.says_it(words::STOP_ALL_SCHEDULES), "{:?}", w.texts());
}
