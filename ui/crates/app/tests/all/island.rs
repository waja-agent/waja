//! What the island shows. Each test has a shell that is told what happens, and the hands of a user.

use waja_app::chat::{From, Slot, Trouble, Work};
use waja_app::island::{ACT, FRESH, Hands, Island, SAY, Touch, island, until};
use waja_app::shell::Action;
use waja_protocol::Allow;

use crate::drive::{DONE, Drive, FOLDER, OK, TURN, call, item, opened, session};

const QUEUE: &str = r#"{"turn":{"why":"queue"}}"#;
const CONTINUE: &str = r#"{"turn":{"why":"continue"}}"#;
const BACKGROUND: &str = r#"{"turn":{"why":"background"}}"#;
const ANOTHER: &str = r#"{"turn":{"why":"something new"}}"#;
const ASK: &str =
    r#"{"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm -rf build"},"cwd":"/work","reason":"change"}}"#;
const ASKED: &str = r#"{"asked":{"id":4,"allow":"once"}}"#;
const STOPPED: &str = r#"{"error":{"text":"Interrupted"}}"#;
const ERROR: &str = r#"{"error":{"text":"custom answered 500"}}"#;

struct Desk {
    d: Drive,
    hands: Hands,
}

impl Desk {
    fn new() -> Desk {
        Desk {
            d: Drive::new(),
            hands: Hands::default(),
        }
    }

    fn at(&self, now: f64) -> Island {
        island(&self.d.shell, &self.hands, now)
    }

    fn state(&self) -> Island {
        self.at(self.d.now)
    }

    fn until(&self) -> Option<f64> {
        until(&self.d.shell, &self.hands, self.d.now)
    }

    /// The user touches what is on the screen now.
    fn touch(&mut self, touch: Touch) {
        let current = self.state();
        self.hands.on(touch, &current, &self.d.shell, self.d.now);
    }

    fn wait(&mut self, seconds: f64) {
        self.d.now += seconds;
    }

    /// The host has drawn the state, and gives it.
    fn draws(&mut self) -> Island {
        let shown = self.state();
        self.hands.shows(&shown, &self.d.shell);
        if let Island::Ask { ask, .. } = shown {
            self.hands.seen(ask, self.d.now);
        }
        assert_eq!(self.state(), shown, "to draw it changes nothing");
        shown
    }

    /// Whether the buttons of a question take a press now.
    fn takes(&self, ask: u64) -> bool {
        self.hands.takes_press(ask, self.d.now)
    }

    /// A message from the island to a chat of its own. Its program has said nothing yet.
    fn sends(&mut self, text: &str) -> Slot {
        self.d.act(Action::NewChat {
            from: From::Island,
            cwd: None,
        });
        opened(&self.d.send(From::Island, text))
    }

    /// Work from the island that begins now, in a chat of its own with the id `id`.
    fn works(&mut self, id: &str) -> Slot {
        let slot = self.sends(id);
        self.d.says(slot, &session(id));
        self.d.says(slot, TURN);
        slot
    }

    /// A question of a chat. Gives the number the app knows it by.
    fn asks(&mut self, slot: Slot) -> u64 {
        self.d.says(slot, ASK);
        self.d.chat(slot).asks.last().expect("a question is open").id
    }

    fn answers(&mut self, slot: Slot, ask: u64) {
        let allow = Allow::Once;
        let effects = self.d.act(Action::Answer { slot, ask, allow });
        assert_eq!(effects.len(), 1, "the answer goes out");
    }
}

// ---- the table ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fact {
    /// A question of work from the island waits.
    Question,
    /// The panel was opened.
    Panel,
    /// Work from the island began a second ago.
    Began,
    /// Work from the island ended a second ago.
    Ended,
    /// The pointer is on the island.
    Over,
    /// Work from the island goes on for long.
    Own,
    /// Work of the window goes on for long.
    Other,
}
use Fact::{Began, Ended, Other, Over, Own, Panel, Question};

/// The table of section 6.2 of the design, in its order: the first row counts whose facts are all
/// there. Work has two kinds, as the row of `act` is for that of the island.
const TABLE: [(&[Fact], &str); 11] = [
    (&[Question], "ask"),
    (&[Panel], "panel"),
    (&[Began], "act, began"),
    (&[Own, Over], "act, own"),
    (&[Ended], "say"),
    (&[Over], "peek"),
    (&[Question], "compact"),
    (&[Began], "compact"),
    (&[Own], "compact"),
    (&[Other], "compact"),
    (&[], "rest"),
];

/// The first row of the table whose facts are all among these.
fn row(facts: &[Fact]) -> &'static str {
    let row = TABLE
        .iter()
        .find(|(needs, _)| needs.iter().all(|fact| facts.contains(fact)));
    row.expect("the last row needs nothing").1
}

/// Makes a desk for every combination of the facts. `wanted` names the row that counts there.
fn every_combination(pointer_comes_last: bool, wanted: fn(&[Fact]) -> &'static str) {
    let all = [Question, Panel, Began, Ended, Over, Own, Other];
    for bits in 0..1_u32 << all.len() {
        let picked = all.iter().enumerate().filter(|(at, _)| bits & (1 << at) != 0);
        let facts: Vec<Fact> = picked.map(|(_, fact)| *fact).collect();
        let is = |fact| facts.contains(&fact);

        let mut k = Desk::new();
        if is(Over) && !pointer_comes_last {
            k.touch(Touch::Enter);
        }
        let own = is(Own).then(|| k.works("own"));
        let ended = is(Ended).then(|| k.works("ended"));
        let asking = is(Question).then(|| k.works("asking"));
        if is(Other) {
            k.d.working("other");
        }
        if is(Panel) {
            k.touch(Touch::Press);
        }
        k.wait(10.0);
        let ask = asking.map(|slot| (slot, k.asks(slot)));
        k.wait(50.0);
        if let Some(slot) = ended {
            k.d.says(slot, DONE);
        }
        let began = is(Began).then(|| k.works("began"));
        k.wait(1.0);
        if is(Over) && pointer_comes_last {
            k.touch(Touch::Enter);
        }

        let wanted = match wanted(&facts) {
            "ask" => ask.map(|(slot, ask)| Island::Ask { slot, ask }),
            "panel" => Some(Island::Panel),
            "act, began" => began.map(|slot| Island::Act { slot }),
            "act, own" => own.map(|slot| Island::Act { slot }),
            "say" => ended.map(|slot| Island::Say { slot }),
            "peek" => Some(Island::Peek),
            "compact" => Some(Island::Compact),
            "rest" => Some(Island::Rest),
            row => panic!("{row}"),
        };
        assert_eq!(Some(k.state()), wanted, "{facts:?}");
        changes(&k);
    }
}

#[test]
fn the_state_follows_the_table() {
    // the pointer was there before everything else, so it has found nothing
    every_combination(false, row);
}

#[test]
fn what_the_pointer_finds_goes_before_the_table() {
    every_combination(true, |facts| {
        let without: Vec<Fact> = facts.iter().copied().filter(|fact| *fact != Over).collect();
        match row(&without) {
            found @ ("act, began" | "say") => found,
            _ => row(facts),
        }
    });
}

#[test]
fn nothing_to_show_is_rest() {
    let mut k = Desk::new();
    assert_eq!(k.state(), Island::Rest);
    // chats that rest are nothing, nor is a text that nobody sent
    k.d.rested("a1");
    k.d.started(vec![item("b1", "Saved", "/work", true)]);
    k.d.types(From::Island, "half a tho");
    assert_eq!(k.state(), Island::Rest);
    let slot = k.works("a2");
    k.d.says(slot, DONE);
    k.wait(3000.0);
    assert_eq!(k.state(), Island::Rest);
    assert_eq!(k.until(), None);
}

// ---- work ----

#[test]
fn long_work_folds_after_four_seconds_and_opens_under_the_pointer() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    assert_eq!(k.state(), Island::Act { slot });
    k.wait(3.9);
    assert_eq!(k.state(), Island::Act { slot });
    k.wait(0.2);
    assert_eq!(k.state(), Island::Compact);
    k.wait(600.0);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot });
    // also while it stops, or the button would go under the pointer
    k.d.act(Action::Stop { slot });
    assert_eq!(k.d.chat(slot).work, Work::Stopping);
    assert_eq!(k.state(), Island::Act { slot });
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Compact);
}

#[test]
fn what_is_on_its_way_to_a_turn_is_work() {
    let mut k = Desk::new();
    let slot = k.sends("a1");
    assert_eq!(k.state(), Island::Compact);
    k.wait(9.0); // the program was slow, but the work begins only now
    k.d.says(slot, &session("a1"));
    k.d.says(slot, TURN);
    assert_eq!(k.state(), Island::Act { slot });
}

#[test]
fn work_of_the_window_is_shown_small_and_under_the_pointer() {
    let mut k = Desk::new();
    let slot = k.d.working("a1");
    assert_eq!(k.state(), Island::Compact);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Peek);
    k.touch(Touch::Leave { really: true });
    k.d.says(slot, DONE);
    assert_eq!(k.state(), Island::Rest, "its answer is in the window");
}

#[test]
fn every_turn_of_the_user_is_work_from_the_island_and_no_other() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    for turn in [QUEUE, CONTINUE, TURN] {
        k.d.says(slot, DONE);
        assert_eq!(k.state(), Island::Say { slot });
        k.d.says(slot, turn);
        assert_eq!(k.state(), Island::Act { slot }, "{turn}");
        k.wait(5.0);
    }
    k.d.says(slot, DONE);
    k.wait(60.0);
    for turn in [BACKGROUND, ANOTHER] {
        k.d.says(slot, turn);
        assert_eq!(k.state(), Island::Compact, "{turn}");
        k.asks(slot);
        assert_eq!(k.state(), Island::Compact, "{turn}: nobody is asked out of the blue");
        k.touch(Touch::Enter);
        assert_eq!(k.state(), Island::Peek, "{turn}");
        k.touch(Touch::Leave { really: true });
        k.d.says(slot, DONE);
        assert_eq!(k.state(), Island::Rest, "{turn}");
    }
}

#[test]
fn a_chat_belongs_to_where_its_last_order_came_from() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let ask = k.asks(slot);
    assert_eq!(k.state(), Island::Ask { slot, ask });
    k.d.act(Action::Show { slot });
    k.d.send(From::Window, "and this");
    assert_eq!(k.state(), Island::Compact, "the user is in the window now");
}

// ---- the panel ----

#[test]
fn the_panel_opens_while_something_works() {
    let mut k = Desk::new();
    let first = k.works("a1");
    k.touch(Touch::Press);
    assert_eq!(k.state(), Island::Panel, "also over work that has just begun");
    k.wait(10.0);
    k.touch(Touch::PressOutside);
    assert_eq!(k.state(), Island::Compact);
    k.touch(Touch::Enter);
    k.touch(Touch::Press);
    let second = k.works("a2");
    assert_eq!(k.state(), Island::Panel, "other work is given meanwhile");
    k.d.says(first, DONE);
    assert_eq!(k.state(), Island::Panel);
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Panel, "only a click or a key closes it");
    k.touch(Touch::PressOutside);
    assert_eq!(k.state(), Island::Act { slot: second });
}

#[test]
fn a_click_opens_the_panel_from_every_state_but_a_question() {
    let press = |k: &mut Desk, before: Island| {
        assert_eq!(k.state(), before);
        k.touch(Touch::Press);
        assert_eq!(k.state(), Island::Panel, "{before:?}");
        k.touch(Touch::Press);
        assert_eq!(k.state(), Island::Panel, "a click into it");
        k.touch(Touch::Escape);
    };
    let mut k = Desk::new();
    press(&mut k, Island::Rest);
    k.touch(Touch::Enter);
    press(&mut k, Island::Peek);
    let slot = k.works("a1");
    press(&mut k, Island::Act { slot });
    k.wait(10.0);
    press(&mut k, Island::Compact);
    k.d.says(slot, DONE);
    press(&mut k, Island::Say { slot });
    // a click on a question only wants the keyboard for it
    let slot = k.works("a2");
    let ask = k.asks(slot);
    k.touch(Touch::Press);
    assert_eq!(k.state(), Island::Ask { slot, ask });
    k.answers(slot, ask);
    k.d.says(slot, ASKED);
    assert_eq!(k.state(), Island::Act { slot }, "no panel was behind it");
}

#[test]
fn closing_the_panel_keeps_what_was_typed() {
    for close in [Touch::Escape, Touch::PressOutside, Touch::OpenedWindow] {
        let mut k = Desk::new();
        k.touch(Touch::Press);
        k.touch(Touch::Typing(true));
        k.d.types(From::Island, "half a tho");
        k.touch(close);
        assert_eq!(k.state(), Island::Rest, "{close:?}");
        assert_eq!(k.d.shell.island_draft(), "half a tho");
        k.touch(Touch::Press);
        assert_eq!(k.state(), Island::Panel);
        assert_eq!(k.d.shell.island_draft(), "half a tho");
    }
}

#[test]
fn opening_the_window_closes_the_panel_and_no_question() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.wait(5.0);
    k.touch(Touch::Enter);
    k.touch(Touch::Press);
    k.touch(Touch::OpenedWindow);
    assert_eq!(k.state(), Island::Compact, "its button was under the pointer");
    let ask = k.asks(slot);
    k.touch(Touch::OpenedWindow);
    assert_eq!(k.state(), Island::Ask { slot, ask });
}

// ---- questions ----

#[test]
fn a_question_never_covers_what_is_typed() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    k.wait(5.0);
    let ask = k.asks(slot);
    assert_eq!(k.state(), Island::Panel);
    k.wait(5.0);
    k.touch(Touch::Typing(false));
    assert_eq!(
        k.state(),
        Island::Panel,
        "a second Enter must not meet a question that was not there"
    );
    k.touch(Touch::Typing(true));
    k.touch(Touch::Typing(false));
    assert_eq!(k.state(), Island::Panel);
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Ask { slot, ask }, "it was not folded, only put off");
}

#[test]
fn a_question_comes_after_the_typing_also_when_the_panel_closes_in_the_middle() {
    for close in [Touch::Escape, Touch::PressOutside] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        k.touch(Touch::Press);
        k.touch(Touch::Typing(true));
        let ask = k.asks(slot);
        k.touch(close);
        assert_eq!(k.state(), Island::Ask { slot, ask }, "{close:?}");
        k.touch(Touch::Typing(true)); // told too late, and there is no field any more
        assert_eq!(k.state(), Island::Ask { slot, ask }, "{close:?}");
        k.touch(Touch::Escape);
        k.touch(Touch::Press);
        let ask = k.asks(slot);
        assert_eq!(
            k.state(),
            Island::Ask { slot, ask },
            "{close:?}: nobody types in the new one"
        );
    }
}

#[test]
fn a_question_that_is_over_before_the_panel_closes_does_not_unfold() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    k.asks(slot);
    k.wait(5.0);
    k.d.says(slot, ASKED);
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Compact);
}

#[test]
fn a_question_covers_a_panel_that_nobody_types_in() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    k.wait(5.0);
    k.touch(Touch::Typing(false));
    k.wait(5.0);
    let ask = k.asks(slot);
    assert_eq!(k.state(), Island::Ask { slot, ask });
    k.touch(Touch::Typing(false));
    assert_eq!(k.state(), Island::Ask { slot, ask }, "nobody has typed since");
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Panel, "the panel was not closed");
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Compact);
    // a click outside closes both
    k.touch(Touch::Press);
    k.d.says(slot, ASKED);
    let ask = k.asks(slot);
    assert_eq!(k.state(), Island::Ask { slot, ask });
    k.touch(Touch::PressOutside);
    assert_eq!(k.state(), Island::Compact);
}

#[test]
fn a_folded_question_stays_folded_and_a_new_one_opens() {
    for fold in [Touch::Escape, Touch::PressOutside] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        k.wait(5.0);
        let first = k.asks(slot);
        assert_eq!(k.state(), Island::Ask { slot, ask: first });
        k.touch(fold);
        assert_eq!(k.state(), Island::Compact, "{fold:?}");
        assert_eq!(k.d.chat(slot).asks.len(), 1, "it waits still");
        k.wait(3000.0);
        assert_eq!(k.state(), Island::Compact);
        k.touch(Touch::Enter);
        k.touch(Touch::Leave { really: true });
        k.touch(Touch::Press);
        k.touch(Touch::Escape);
        assert_eq!(k.state(), Island::Compact, "no touch brings it back");
        let second = k.asks(slot);
        assert_eq!(k.state(), Island::Ask { slot, ask: second });
    }
}

#[test]
fn a_question_is_known_by_the_number_of_the_app() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let first = k.asks(slot);
    k.touch(Touch::Escape);
    k.d.gone(slot, None);
    k.d.act(Action::GoOn { slot });
    k.d.says(slot, &session("a1"));
    k.d.says(slot, CONTINUE);
    let second = k.asks(slot); // the next program calls it 4 again
    assert_ne!(first, second);
    assert_eq!(k.state(), Island::Ask { slot, ask: second });
}

#[test]
fn questions_of_the_window_do_not_open_the_island() {
    let mut k = Desk::new();
    let slot = k.d.working("a1");
    k.asks(slot);
    assert_eq!(k.state(), Island::Compact);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Peek);
}

#[test]
fn an_answered_question_stays_until_waja_says_it_is_over() {
    let mut k = Desk::new();
    let (one, two) = (k.works("a1"), k.works("a2"));
    let first = k.asks(one);
    k.wait(5.0);
    let second = k.asks(two);
    k.answers(one, first);
    assert_eq!(k.state(), Island::Ask { slot: one, ask: first });
    k.wait(60.0);
    assert_eq!(k.state(), Island::Ask { slot: one, ask: first });
    k.d.says(one, ASKED);
    assert_eq!(k.state(), Island::Ask { slot: two, ask: second });
}

// ---- answers ----

#[test]
fn an_answer_folds_after_eight_seconds_unless_pointed_at() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.wait(60.0);
    k.d.says(slot, DONE);
    let end = k.d.now;
    assert_eq!(k.state(), Island::Say { slot });
    assert_eq!(k.at(end + 7.9), Island::Say { slot });
    assert_eq!(k.at(end + 8.1), Island::Rest);

    k.wait(2.0);
    k.touch(Touch::Enter);
    k.wait(1.0);
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Say { slot }, "its time is not over");
    k.wait(4.0);
    k.touch(Touch::Enter);
    k.wait(60.0);
    assert_eq!(k.state(), Island::Say { slot }, "somebody reads it");
    k.touch(Touch::Leave { really: false });
    assert_eq!(k.state(), Island::Say { slot });
    k.touch(Touch::Enter); // the pointer was only at the edge
    assert_eq!(k.state(), Island::Say { slot });
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Rest);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Peek, "an answer that is over does not come back");
}

#[test]
fn an_answer_that_comes_under_the_pointer_stays_under_it() {
    let mut k = Desk::new();
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Peek);
    let slot = k.works("a1");
    k.d.says(slot, DONE);
    k.wait(60.0);
    assert_eq!(k.state(), Island::Say { slot });
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Rest);
}

#[test]
fn the_answer_to_the_island_stays_when_waja_goes_on_by_itself() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.says(slot, DONE);
    k.wait(2.0);
    k.d.says(slot, BACKGROUND);
    assert_eq!(k.state(), Island::Say { slot });
    k.wait(5.9);
    k.d.says(slot, DONE);
    assert_eq!(k.state(), Island::Say { slot });
    k.wait(0.2);
    assert_eq!(k.state(), Island::Rest, "the end of the other turn is no answer");
}

#[test]
fn work_that_failed_or_died_is_told() {
    type End = fn(&mut Desk, Slot);
    let failed: End = |k, slot| {
        k.d.says(slot, ERROR);
    };
    let died: End = |k, slot| {
        k.d.gone(slot, Some("out of memory"));
    };
    let said = Trouble::Said("custom answered 500".into());
    for (end, trouble) in [(failed, said), (died, Trouble::Died)] {
        for fold in [Some(Touch::Escape), None] {
            let mut k = Desk::new();
            let slot = k.works("a1");
            k.wait(60.0);
            end(&mut k, slot);
            assert_eq!(k.state(), Island::Say { slot });
            match fold {
                Some(fold) => k.touch(fold),
                None => k.wait(8.1),
            }
            assert_eq!(k.state(), Island::Rest);
            assert_eq!(k.d.chat(slot).trouble, Some(trouble.clone()), "the chat keeps it");
        }
    }
}

#[test]
fn work_whose_program_did_not_live_to_begin_it_is_told() {
    // the program does not start
    let mut k = Desk::new();
    let slot = k.sends("a1");
    k.d.gone(slot, Some("no such folder"));
    assert_eq!(k.state(), Island::Say { slot });
    assert_eq!(k.d.chat(slot).trouble, Some(Trouble::Said("no such folder".into())));
    // it ends while it goes on by itself, with a message that no turn has taken
    let slot = k.works("a2");
    k.d.says(slot, DONE);
    k.wait(60.0);
    k.d.says(slot, BACKGROUND);
    k.d.send(From::Island, "and this");
    k.d.gone(slot, None);
    assert_eq!(k.state(), Island::Say { slot });
    // with nothing of the user in it, its end is for the chat alone
    let slot = k.works("a3");
    k.d.says(slot, DONE);
    k.wait(60.0);
    k.d.gone(slot, Some("killed"));
    assert_eq!(k.state(), Island::Rest);
    // nor is it told when the user took the chat away
    let slot = k.works("a4");
    k.d.says(slot, DONE);
    k.wait(60.0);
    k.d.send(From::Island, "more");
    k.d.act(Action::ToTerminalNow { slot });
    k.d.gone(slot, None);
    assert_eq!(k.state(), Island::Rest);
}

#[test]
fn a_folded_answer_stays_folded_and_the_next_one_is_told() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.says(slot, DONE);
    k.touch(Touch::PressOutside);
    assert_eq!(
        k.state(),
        Island::Say { slot },
        "a click into another program is no folding"
    );
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Rest);
    k.touch(Touch::Enter);
    k.wait(60.0);
    k.touch(Touch::Leave { really: false });
    assert_eq!(k.state(), Island::Peek, "the pointer does not bring it back");
    k.touch(Touch::Leave { really: true });
    k.d.send(From::Island, "more");
    k.d.says(slot, TURN);
    k.d.says(slot, DONE);
    assert_eq!(k.state(), Island::Say { slot });
}

#[test]
fn work_that_the_user_stopped_is_not_told() {
    // with and without the pointer on it
    for (over, after) in [(false, Island::Rest), (true, Island::Peek)] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        if over {
            k.touch(Touch::Enter);
        }
        k.d.act(Action::Stop { slot });
        assert_eq!(k.state(), Island::Act { slot }, "it has not ended yet");
        k.d.says(slot, STOPPED);
        assert_eq!(k.state(), after);
        assert_eq!(k.until(), None);
        k.d.says(slot, BACKGROUND);
        k.d.says(slot, DONE);
        assert_eq!(k.state(), after, "nor when waja goes on by itself");
        k.touch(Touch::Leave { really: true });
        k.d.send(From::Island, "more");
        k.d.says(slot, TURN);
        k.d.says(slot, DONE);
        assert_eq!(k.state(), Island::Say { slot }, "the next one is");
    }
}

#[test]
fn work_that_ended_otherwise_than_by_the_stop_is_told() {
    type End = fn(&mut Desk, Slot);
    let done: End = |k, slot| {
        k.d.says(slot, DONE); // it was faster
    };
    let failed: End = |k, slot| {
        k.d.says(slot, ERROR);
    };
    let died: End = |k, slot| {
        k.d.gone(slot, None);
    };
    for end in [done, failed, died] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        k.d.act(Action::Stop { slot });
        end(&mut k, slot);
        assert_eq!(k.state(), Island::Say { slot });
    }
    // somebody else stopped it
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.says(slot, STOPPED);
    assert_eq!(k.state(), Island::Say { slot });
}

#[test]
fn work_that_the_app_cut_off_is_told() {
    // the folder lost its trust, so the program has to end, but a turn of the queue had begun
    for word in [true, false] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        k.d.send(From::Island, "two");
        let number = k.d.number(slot, "two");
        k.d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
        let folder = FOLDER.into();
        let effects = k.d.act(Action::Trust { folder, on: false });
        k.d.answer(call(&effects, &format!("trust {FOLDER} false")), Ok(OK));
        k.d.says(slot, ERROR);
        k.d.says(slot, QUEUE);
        assert_eq!(k.d.chat(slot).work, Work::Stopping);
        if word {
            k.d.says(slot, STOPPED);
        }
        k.d.gone(slot, None);
        assert_eq!(k.d.chat(slot).trouble, Some(Trouble::Died));
        assert_eq!(k.state(), Island::Say { slot }, "the user stopped nothing");
    }
}

#[test]
fn stopping_what_waja_does_by_itself_takes_no_answer_away() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.says(slot, DONE);
    k.d.says(slot, BACKGROUND);
    k.d.act(Action::Stop { slot });
    k.d.says(slot, STOPPED);
    assert_eq!(k.state(), Island::Say { slot });
}

#[test]
fn work_of_a_chat_that_the_user_takes_away_is_not_told() {
    let away = |slot| [Action::ToTerminalNow { slot }, Action::Delete { chat: "a1".into() }];
    for which in 0..2 {
        for word in [true, false] {
            let mut k = Desk::new();
            let slot = k.works("a1");
            k.d.act(away(slot).into_iter().nth(which).expect("there are two"));
            if word {
                k.d.says(slot, STOPPED); // it has the time to say so, or not
                assert_eq!(k.state(), Island::Rest);
            }
            k.d.gone(slot, None);
            assert_eq!(k.state(), Island::Rest);
        }
    }
    // an answer from before is not taken back
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.says(slot, DONE);
    k.d.act(Action::ToTerminalNow { slot });
    k.d.gone(slot, None);
    assert_eq!(k.state(), Island::Say { slot });
}

// ---- several at once ----

#[test]
fn the_question_that_waits_longest_comes_first() {
    let mut k = Desk::new();
    let (one, two) = (k.works("a1"), k.works("a2"));
    let first = k.asks(two);
    k.wait(1.0);
    let second = k.asks(one);
    k.wait(1.0);
    let third = k.asks(two);
    for (slot, ask) in [(two, first), (one, second), (two, third)] {
        assert_eq!(k.state(), Island::Ask { slot, ask });
        k.touch(Touch::Escape);
    }
    k.wait(10.0);
    assert_eq!(k.state(), Island::Compact);
}

#[test]
fn the_work_that_began_last_is_shown() {
    let mut k = Desk::new();
    let one = k.works("a1");
    k.wait(1.0);
    let two = k.works("a2");
    assert_eq!(k.state(), Island::Act { slot: two });
    k.wait(60.0);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot: two });
    k.touch(Touch::Leave { really: true });
    k.d.says(one, DONE);
    k.d.says(one, TURN); // the first chat begins again, so it is the last one now
    assert_eq!(k.state(), Island::Act { slot: one });
    k.wait(60.0);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot: one });
}

#[test]
fn the_answer_that_ended_last_is_shown() {
    let mut k = Desk::new();
    let (one, two) = (k.works("a1"), k.works("a2"));
    k.wait(60.0);
    k.d.says(two, DONE);
    k.wait(1.0);
    k.d.says(one, DONE);
    assert_eq!(k.state(), Island::Say { slot: one });
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Say { slot: two }, "nobody has seen that one");
}

#[test]
fn the_answer_that_the_pointer_found_stays_under_it() {
    let mut k = Desk::new();
    let long = k.works("a1");
    let slot = k.works("a2");
    k.wait(60.0);
    k.d.says(slot, DONE);
    k.wait(1.0);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Say { slot }, "other work runs");
    k.wait(60.0);
    let new = k.works("a3");
    assert_eq!(k.state(), Island::Say { slot }, "other work begins");
    k.d.says(new, DONE);
    assert_eq!(k.state(), Island::Say { slot }, "other work ends");
    k.touch(Touch::Leave { really: false });
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Say { slot }, "the pointer was only at the edge");
    // a question goes over it, for as long as it waits
    let ask = k.asks(long);
    assert_eq!(k.state(), Island::Ask { slot: long, ask });
    k.touch(Touch::Leave { really: false });
    k.touch(Touch::Enter);
    k.answers(long, ask);
    k.d.says(long, ASKED);
    assert_eq!(k.state(), Island::Say { slot });
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Say { slot: new });
    k.wait(60.0);
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot: long }, "what it found before is over");
}

#[test]
fn the_work_that_the_pointer_found_stays_under_it() {
    // unfolded because it has just begun, or by the pointer itself
    for before in [1.0, 60.0] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        k.wait(before);
        k.touch(Touch::Enter);
        assert_eq!(k.state(), Island::Act { slot });
        let new = k.works("a2");
        assert_eq!(k.state(), Island::Act { slot }, "other work begins");
        k.wait(60.0);
        assert_eq!(k.state(), Island::Act { slot });
        // a button to stop other work must not come under the pointer
        k.d.says(slot, DONE);
        assert_eq!(k.state(), Island::Say { slot }, "its own answer follows");
        k.wait(60.0);
        assert_eq!(k.state(), Island::Say { slot });
        k.d.send(From::Island, "more");
        k.touch(Touch::Leave { really: true });
        k.touch(Touch::Enter);
        assert_eq!(k.state(), Island::Act { slot: new });
    }
}

#[test]
fn a_click_ends_what_the_pointer_found() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Enter);
    k.touch(Touch::Press);
    assert_eq!(k.state(), Island::Panel);
    let new = k.works("a2");
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Act { slot: new });
    k.wait(60.0);
    assert_eq!(k.state(), Island::Compact);
    k.d.says(slot, DONE);
    assert_eq!(k.state(), Island::Say { slot });
}

#[test]
fn the_pointer_finds_what_is_still_on_the_screen() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.says(slot, DONE);
    let seen = k.state();
    k.wait(SAY); // the time is over, but the host has not drawn since
    k.hands.on(Touch::Enter, &seen, &k.d.shell, k.d.now);
    assert_eq!(k.state(), Island::Say { slot });
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Rest);
}

// ---- the hands ----

#[test]
fn sending_closes_the_panel_and_shows_the_work() {
    let mut k = Desk::new();
    let old = k.works("a1");
    k.wait(60.0);
    k.touch(Touch::Enter); // and the pointer stays where the click was
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    k.wait(5.0);
    let slot = k.sends("a2");
    k.touch(Touch::Sent);
    assert_eq!(k.state(), Island::Compact);
    k.d.says(slot, &session("a2"));
    k.d.says(slot, TURN);
    assert_eq!(k.state(), Island::Act { slot });
    assert_eq!(changes(&k), Some(k.d.now + ACT));
    k.wait(ACT);
    assert_eq!(k.state(), Island::Compact, "long work does not stay unfolded");
    k.touch(Touch::Leave { really: true });
    // nobody types any more
    k.touch(Touch::Press);
    let ask = k.asks(old);
    assert_eq!(k.state(), Island::Ask { slot: old, ask });
}

#[test]
fn a_question_that_came_while_they_typed_unfolds_when_they_have_sent() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    let ask = k.asks(slot);
    k.d.send(From::Island, "and this");
    k.touch(Touch::Sent);
    assert_eq!(k.state(), Island::Ask { slot, ask });
}

#[test]
fn escape_folds_and_stops_no_work() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let ask = k.asks(slot);
    let before = format!("{:?}", k.d.shell);
    // a question, then the work that has just begun
    assert_eq!(k.state(), Island::Ask { slot, ask });
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Act { slot });
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Compact);
    // work under the pointer, until the pointer comes again
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot });
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Compact);
    k.touch(Touch::Leave { really: true });
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot });
    // the panel, with the pointer on it
    k.touch(Touch::Press);
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Compact);
    assert_eq!(format!("{:?}", k.d.shell), before, "the shell never heard of it");
    assert!(matches!(k.d.chat(slot).work, Work::Busy { .. }));
    assert_eq!(k.d.chat(slot).asks[0].answered, None);
    // and work that was folded is told when it ends
    k.d.says(slot, DONE);
    assert_eq!(k.state(), Island::Say { slot });
}

#[test]
fn escape_with_nothing_unfolded_does_nothing() {
    let mut k = Desk::new();
    for state in [Island::Rest, Island::Compact] {
        if state == Island::Compact {
            k.d.working("a1");
        }
        assert_eq!(k.state(), state);
        let before = k.hands.clone();
        k.touch(Touch::Escape);
        assert_eq!(k.hands, before);
        assert_eq!(k.state(), state);
    }
}

#[test]
fn escape_folds_what_was_on_the_screen() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Press);
    let seen = k.state();
    let ask = k.asks(slot); // it came as the key went down
    k.hands.on(Touch::Escape, &seen, &k.d.shell, k.d.now);
    assert_eq!(k.state(), Island::Ask { slot, ask });
}

#[test]
fn leaving_folds_only_when_it_was_looked_at_again() {
    let mut k = Desk::new();
    k.d.working("a1");
    k.touch(Touch::Enter);
    k.touch(Touch::Leave { really: false });
    assert_eq!(k.state(), Island::Peek);
    k.wait(60.0);
    assert_eq!(k.state(), Island::Peek, "the host has to look");
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Compact);
}

#[test]
fn folds_of_what_is_gone_are_forgotten() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    for _ in 0..50 {
        k.asks(slot);
        k.touch(Touch::Escape); // the question
        k.touch(Touch::Escape); // the work
        assert!(k.hands.folded.len() <= 2, "{:?}", k.hands);
        k.d.says(slot, ASKED);
        k.d.says(slot, DONE);
        assert_eq!(k.state(), Island::Say { slot });
        k.touch(Touch::Escape);
        assert_eq!(k.hands.folded.len(), 1, "{:?}", k.hands);
        assert_eq!(k.state(), Island::Rest);
        k.d.send(From::Island, "more");
        k.d.says(slot, TURN);
        assert_eq!(k.state(), Island::Act { slot });
    }
    k.wait(60.0);
    k.d.says(slot, DONE);
    k.touch(Touch::Escape);
    assert_eq!(k.hands.folded.len(), 1);
    k.wait(SAY);
    k.touch(Touch::Enter);
    assert_eq!(k.hands.folded.len(), 0, "its time is over");
    assert_eq!(k.state(), Island::Peek);
}

#[test]
fn folds_go_with_their_chat() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.asks(slot);
    k.touch(Touch::Escape);
    k.d.act(Action::Delete { chat: "a1".into() });
    let effects = k.d.gone(slot, None);
    k.d.answer(call(&effects, "delete a1"), Ok(OK));
    assert!(k.d.shell.chat(slot).is_none());
    k.touch(Touch::Enter);
    assert!(k.hands.folded.is_empty());
    assert_eq!(k.state(), Island::Peek);
}

#[test]
fn escape_folds_what_the_pointer_unfolded() {
    let mut k = Desk::new();
    k.d.working("a1");
    k.touch(Touch::Enter);
    assert_eq!(k.draws(), Island::Peek);
    k.touch(Touch::Escape);
    assert_eq!(k.draws(), Island::Compact, "though the pointer is still there");
    assert!(
        k.hands.folded.is_empty(),
        "nothing is kept from unfolding: {:?}",
        k.hands
    );
    k.touch(Touch::Leave { really: true });
    k.touch(Touch::Enter);
    assert_eq!(k.draws(), Island::Peek);
}

#[test]
fn two_answers_that_end_at_the_same_time_are_parted_by_their_turn() {
    for first_ends_first in [true, false] {
        let mut k = Desk::new();
        // the chat that was there first has the later turn
        let (one, two) = (k.works("a1"), k.works("a2"));
        k.d.says(one, DONE);
        k.d.act(Action::GoOn { slot: one });
        k.d.says(one, CONTINUE);
        k.wait(1.0);
        let ends = if first_ends_first { [one, two] } else { [two, one] };
        for slot in ends {
            k.d.says(slot, DONE);
        }
        assert_eq!(k.state(), Island::Say { slot: one }, "the turn that began last");
    }
}

#[test]
fn work_that_shows_under_the_pointer_stays_there() {
    let mut k = Desk::new();
    k.touch(Touch::Enter);
    assert_eq!(k.draws(), Island::Peek);
    let one = k.works("a1");
    assert_eq!(k.draws(), Island::Act { slot: one });
    k.works("a2");
    assert_eq!(
        k.draws(),
        Island::Act { slot: one },
        "the stop button stays the same one"
    );
    k.wait(60.0);
    k.d.says(one, DONE);
    assert_eq!(k.draws(), Island::Say { slot: one }, "and so does its end");
    k.wait(60.0);
    assert_eq!(k.draws(), Island::Say { slot: one });
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.draws(), Island::Compact);
}

// ---- a question that has just unfolded ----

#[test]
fn the_buttons_of_a_question_take_no_press_for_a_moment() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let ask = k.asks(slot);
    // it is decided that it unfolds, but the display sleeps
    k.hands.shows(&Island::Ask { slot, ask }, &k.d.shell);
    k.wait(3600.0);
    assert!(!k.takes(ask), "nobody has seen it");
    assert!(k.hands.is_fresh(&k.state(), k.d.now));
    assert_eq!(k.hands.fresh_until(k.d.now), None);
    k.hands.seen(ask + 1, k.d.now);
    assert_eq!(k.hands.fresh_until(k.d.now), None, "it is another one");
    k.draws();
    let drawn = k.d.now;
    assert_eq!(k.hands.fresh_until(drawn), Some(drawn + FRESH));
    k.wait(0.3);
    k.draws(); // it is drawn again for its time, and is the same question
    assert!(!k.takes(ask));
    k.d.now = drawn + FRESH;
    assert!(k.takes(ask));
    assert!(!k.hands.is_fresh(&k.state(), k.d.now));
    assert_eq!(k.hands.fresh_until(k.d.now), None);
    // the next one unfolds in the same place, under the finger that has answered the first
    k.d.says(slot, ASKED);
    let next = k.asks(slot);
    assert_eq!(k.draws(), Island::Ask { slot, ask: next });
    assert!(!k.takes(next));
    assert!(!k.takes(ask), "it is gone");
    k.wait(FRESH);
    assert!(k.takes(next));
}

#[test]
fn a_question_is_fresh_again_each_time_it_unfolds() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let ask = k.asks(slot);
    k.draws();
    k.wait(60.0);
    assert!(k.takes(ask));
    // something covers it, and goes again
    k.hands.shows(&Island::Panel, &k.d.shell);
    assert!(!k.takes(ask));
    k.draws();
    assert!(!k.takes(ask));
}

#[test]
fn a_click_on_a_question_arms_nothing() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let ask = k.asks(slot);
    for wait in [0.1, 1.0] {
        k.draws();
        k.wait(wait);
        let before = k.hands.clone();
        k.touch(Touch::Press);
        assert_eq!(k.hands, before, "and no panel opens behind it");
    }
    assert!(!k.hands.called(ask));
}

#[test]
fn the_shortcut_calls_the_keyboard_to_one_question_only() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let ask = k.asks(slot);
    k.draws();
    assert!(!k.hands.called(ask));
    k.touch(Touch::Shortcut);
    assert!(k.hands.called(ask), "also while it takes no press yet");
    assert_eq!(k.draws(), Island::Ask { slot, ask }, "and nothing is folded");
    assert!(!k.hands.panel);
    for touch in [Touch::Press, Touch::Stray, Touch::LetGo { on_button: true }] {
        k.touch(touch);
        assert!(k.hands.called(ask), "{touch:?}");
    }
    k.touch(Touch::LetGo { on_button: false });
    assert!(!k.hands.called(ask), "they use the mouse");
    k.touch(Touch::Shortcut);
    assert!(k.hands.called(ask));
    k.touch(Touch::Away);
    assert!(!k.hands.called(ask), "they went to another program");
    assert_eq!(k.draws(), Island::Ask { slot, ask });
    k.touch(Touch::Shortcut);
    k.d.says(slot, ASKED);
    let next = k.asks(slot);
    assert_eq!(k.draws(), Island::Ask { slot, ask: next });
    assert!(!k.hands.called(next));
}

/// What they typed is kept by the shell.
#[test]
fn who_goes_to_another_program_closes_the_panel_and_folds_no_question() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    k.touch(Touch::Away);
    assert_eq!(k.draws(), Island::Act { slot });
    assert!(!k.hands.panel && !k.hands.typing);
    // the panel is behind a question
    k.touch(Touch::Press);
    let ask = k.asks(slot);
    assert_eq!(k.draws(), Island::Ask { slot, ask });
    k.touch(Touch::Away);
    assert_eq!(k.draws(), Island::Ask { slot, ask });
    assert!(!k.hands.panel);
}

/// Two keys or two clicks that close the panel: the second one must not fold the question that came
/// up behind it.
#[test]
fn nobody_folds_a_question_that_has_just_unfolded() {
    for touch in [Touch::Escape, Touch::PressOutside] {
        let mut k = Desk::new();
        let slot = k.works("a1");
        k.touch(Touch::Press);
        k.touch(Touch::Typing(true));
        let ask = k.asks(slot);
        assert_eq!(k.draws(), Island::Panel);
        k.touch(touch);
        assert_eq!(k.draws(), Island::Ask { slot, ask });
        k.wait(0.1);
        k.touch(touch);
        assert_eq!(k.draws(), Island::Ask { slot, ask }, "{touch:?}");
        k.wait(FRESH);
        k.touch(touch);
        assert_eq!(k.draws(), Island::Act { slot }, "{touch:?}");
    }
}

// ---- the key that opens the panel ----

#[test]
fn the_shortcut_opens_the_panel_and_closes_it() {
    let mut k = Desk::new();
    k.works("a1");
    k.touch(Touch::Shortcut);
    assert_eq!(k.draws(), Island::Panel);
    k.wait(10.0);
    k.touch(Touch::Shortcut);
    assert_eq!(k.draws(), Island::Compact);
    k.touch(Touch::Shortcut);
    k.touch(Touch::Typing(true));
    k.touch(Touch::Shortcut);
    assert_eq!(k.draws(), Island::Compact, "also while they type");
    assert!(!k.hands.typing);
}

#[test]
fn pressed_again_the_shortcut_opens_the_panel_and_all_questions_wait() {
    let mut k = Desk::new();
    let (one, two) = (k.works("a1"), k.works("a2"));
    let first = k.asks(one);
    k.asks(two);
    assert_eq!(k.draws(), Island::Ask { slot: one, ask: first });
    k.touch(Touch::Shortcut);
    assert_eq!(k.draws(), Island::Ask { slot: one, ask: first }, "it is called");
    k.touch(Touch::Shortcut);
    assert_eq!(k.draws(), Island::Panel);
    k.touch(Touch::Shortcut);
    assert!(
        !matches!(k.draws(), Island::Ask { .. }),
        "they were seen, and wait as rows"
    );
    let last = k.asks(two);
    assert_eq!(k.draws(), Island::Ask { slot: two, ask: last }, "a new one unfolds");
}

// ---- time ----

/// Checks that the state is the same until the time that is told, and another one then.
fn changes(k: &Desk) -> Option<f64> {
    let (now, state) = (k.d.now, k.state());
    let until = k.until();
    let last = until.unwrap_or(now + 100_000.0);
    for part in 0..100 {
        let time = now + (last - now) * f64::from(part) / 100.0;
        assert_eq!(k.at(time), state, "at {time} of {until:?}");
    }
    if let Some(until) = until {
        assert!(until > now);
        assert_eq!(k.at(until.next_down()), state, "a moment before {until}");
        assert_ne!(k.at(until), state, "at {until}");
    }
    until
}

#[test]
fn the_next_change_is_known_beforehand() {
    let mut k = Desk::new();
    k.d.now = 1000.1; // sums of such numbers are rounded
    assert_eq!(changes(&k), None);
    let one = k.works("a1");
    let began = k.d.now;
    assert_eq!(changes(&k), Some(began + ACT));
    // a later one takes its place, so the time of the first does not matter
    k.wait(1.3);
    let two = k.works("a2");
    assert_eq!(changes(&k), Some(k.d.now + ACT));
    k.d.says(two, DONE);
    let ended = k.d.now;
    assert_eq!(k.state(), Island::Act { slot: one });
    assert_eq!(changes(&k), Some(began + ACT));
    k.d.now = began + ACT;
    assert_eq!(k.state(), Island::Say { slot: two });
    assert_eq!(changes(&k), Some(ended + SAY));
    // the pointer keeps the answer that it finds, whatever else works or begins
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Say { slot: two });
    assert_eq!(changes(&k), None);
    let other = k.works("a4");
    assert_eq!(k.state(), Island::Say { slot: two });
    assert_eq!(changes(&k), None);
    k.touch(Touch::Leave { really: true });
    assert_eq!(k.state(), Island::Act { slot: other });
    assert_eq!(changes(&k), Some(k.d.now + ACT));
    k.d.act(Action::Stop { slot: other });
    k.d.says(other, STOPPED);
    assert_eq!(k.state(), Island::Say { slot: two });
    k.touch(Touch::Escape);
    // and the work, and later its answer
    k.touch(Touch::Enter);
    assert_eq!(k.state(), Island::Act { slot: one });
    assert_eq!(changes(&k), None);
    k.d.says(one, DONE);
    assert_eq!(k.state(), Island::Say { slot: one });
    assert_eq!(changes(&k), None);
    k.touch(Touch::Leave { really: true });
    assert_eq!(changes(&k), Some(k.d.now + SAY));
    // what covers it does not change by itself
    k.touch(Touch::Press);
    assert_eq!(changes(&k), None);
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Say { slot: one });
    let ended = k.d.now;
    assert_eq!(changes(&k), Some(ended + SAY));
    k.d.now = ended + SAY;
    assert_eq!((k.state(), changes(&k)), (Island::Rest, None));
    // a question stays, and so does work that is folded
    let slot = k.works("a3");
    k.asks(slot);
    assert_eq!(changes(&k), None);
    k.touch(Touch::Escape);
    assert_eq!(changes(&k), Some(k.d.now + ACT));
    k.touch(Touch::Escape);
    assert_eq!((k.state(), changes(&k)), (Island::Compact, None));
}

#[test]
fn the_time_of_a_change_is_exact_on_every_clock() {
    for tenths in 0..200 {
        let mut k = Desk::new();
        k.d.now = f64::from(tenths) / 10.0;
        let slot = k.works("a1");
        assert_eq!(changes(&k), Some(k.d.now + ACT));
        k.d.says(slot, DONE);
        assert_eq!(changes(&k), Some(k.d.now + SAY));
    }
}

#[test]
fn a_clock_that_stands_still_or_is_behind_does_no_harm() {
    let mut k = Desk::new();
    let (one, two) = (k.works("a1"), k.works("a2"));
    let first = k.asks(one);
    k.asks(two);
    assert_eq!(
        k.state(),
        Island::Ask { slot: one, ask: first },
        "the one that came first"
    );
    k.touch(Touch::Escape);
    k.touch(Touch::Escape);
    assert_eq!(k.state(), Island::Act { slot: two }, "the one that began last");
    k.touch(Touch::Press);
    k.touch(Touch::Typing(true));
    k.asks(one);
    k.touch(Touch::Typing(false));
    assert_eq!(k.state(), Island::Panel, "it came while they typed");
    k.touch(Touch::Escape);
    k.d.says(one, DONE);
    k.d.says(two, DONE);
    k.touch(Touch::Enter);
    for now in [k.d.now - 500.0, 0.0, -1.0, f64::MAX, f64::MIN, f64::INFINITY, f64::NAN] {
        for touch in [Touch::Enter, Touch::Escape, Touch::Leave { really: true }] {
            let mut hands = k.hands.clone();
            let current = k.at(now);
            hands.on(touch, &current, &k.d.shell, now);
            island(&k.d.shell, &hands, now);
            until(&k.d.shell, &hands, now);
        }
    }
    assert_eq!(k.at(0.0), Island::Say { slot: two }, "it ended in a time to come");
}
