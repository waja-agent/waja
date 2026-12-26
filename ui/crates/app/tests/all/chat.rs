use waja_app::chat::{From, Item, Sent, Slot, Trouble, Work};
use waja_app::shell::{Action, Effect, Event};
use waja_app::words;
use waja_protocol::{Allow, StepState, Why};

use crate::drive::{Drive, FOLDER, brief, command, opened};

const TURN: &str = r#"{"turn":{"why":"message"}}"#;
const QUEUE: &str = r#"{"turn":{"why":"queue"}}"#;
const DONE: &str = r#"{"done":{}}"#;

/// What the list of a chat holds, a line for each.
fn list(d: &Drive, slot: Slot) -> Vec<String> {
    let line = |item: &Item| match item {
        Item::ManualCompacted => "manually compacted".into(),
        Item::Compacted => "compacted".into(),
        Item::User { text, .. } => format!("user {text}"),
        Item::Heard { from, text } => format!("heard {}: {text}", from.as_deref().unwrap_or("user")),
        Item::Thought { text, live, took } => match took {
            Some(took) if !live => format!("thought {text} {took}"),
            _ => format!("{} {text}", if *live { "thinks" } else { "thought" }),
        },
        Item::Assistant { text, whole: true } => format!("whole {text}"),
        Item::Assistant { text, whole: false } => format!("piece {text}"),
        Item::Step {
            id,
            tool,
            text,
            state,
            output,
            ..
        } => format!("{tool} {id} {state:?} {text}: {output}").trim_end().to_string(),
    };
    d.chat(slot).items.iter().map(line).collect()
}

fn says(text: &str) -> Option<Trouble> {
    Some(Trouble::Said(text.into()))
}

// ---- what the program says ----

#[test]
fn pieces_of_an_answer_become_one_whole() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"delta":{"text":"one "}}"#);
    d.says(slot, r#"{"delta":{"text":"two "}}"#);
    assert_eq!(list(&d, slot), ["user begin a1", "piece one two "]);
    d.says(slot, r#"{"delta":{"text":"three"}}"#);
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"one two three"}}"#);
    assert_eq!(list(&d, slot), ["user begin a1", "whole one two three"]);
    // the next answer is another one, with pieces or without
    d.says(slot, r#"{"delta":{"text":"four"}}"#);
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"four"}}"#);
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"five"}}"#);
    assert_eq!(list(&d, slot)[1..], ["whole one two three", "whole four", "whole five"]);
}

#[test]
fn a_message_sent_meanwhile_does_not_cut_the_answer() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"delta":{"text":"one "}}"#);
    d.send(From::Window, "and this");
    d.says(slot, r#"{"delta":{"text":"two"}}"#);
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"one two"}}"#);
    assert_eq!(list(&d, slot)[1..], ["whole one two", "user and this"]);
}

#[test]
fn steps_are_shown_as_they_run() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.now += 5.0;
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}
           {"step":{"id":2,"state":"running","tool":"terminal","text":"make"}}"#,
    );
    let busy = |steps, now: &str| Work::Busy {
        since: 1000.0,
        steps,
        now: now.into(),
        why: Why::Message,
        waiting: None,
    };
    assert_eq!(d.chat(slot).work, busy(2, "make"));
    d.says(
        slot,
        r#"{"step":{"id":2,"state":"failed","took":1.0,"output":"no rule"}}"#,
    );
    assert_eq!(d.chat(slot).work, busy(2, "ls"), "the other one runs still");
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"ok","took":2.0,"output":"README.md"}}"#,
    );
    assert_eq!(d.chat(slot).work, busy(2, ""));
    assert_eq!(
        list(&d, slot)[1..],
        ["terminal 1 Ok ls: README.md", "terminal 2 Failed make: no rule"]
    );
    d.says(slot, DONE);
    assert_eq!(d.chat(slot).work, Work::Idle);
}

#[test]
fn steps_are_matched_within_one_run() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let step = r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"make"}}"#;
    d.says(slot, step);
    d.gone(slot, None);
    assert_eq!(
        list(&d, slot)[1..],
        ["terminal 1 Unknown make:"],
        "nobody knows how it ended"
    );
    d.act(Action::GoOn { slot });
    d.says(slot, r#"{"turn":{"why":"continue"}}"#);
    d.says(slot, step);
    d.says(slot, r#"{"step":{"id":1,"state":"ok","output":"built"}}"#);
    assert_eq!(
        list(&d, slot)[1..],
        ["terminal 1 Unknown make:", "terminal 1 Ok make: built"]
    );
}

#[test]
fn waiting_takes_back_the_unfinished_piece() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    let waiting = |d: &Drive| match &d.chat(slot).work {
        Work::Busy { waiting, .. } => waiting.clone(),
        other => panic!("a turn runs, not {other:?}"),
    };
    // a piece that was counted is an answer of its own
    d.says(slot, r#"{"delta":{"text":"first"}}"#);
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"first"}}"#);
    d.says(slot, r#"{"waiting":{"text":"busy"}}"#);
    assert_eq!(list(&d, slot)[1..], ["whole first"]);
    // one that broke off goes, also when it was repeated as a whole
    for broken in [
        r#"{"delta":{"text":"sec"}}"#,
        "{\"delta\":{\"text\":\"sec\"}}\n{\"assistant\":{\"text\":\"sec\"}}",
    ] {
        d.says(slot, broken);
        assert_eq!(list(&d, slot).len(), 3);
        assert_eq!(waiting(&d), None, "the answer came");
        d.says(slot, r#"{"waiting":{"text":"cannot be reached"}}"#);
        assert_eq!(list(&d, slot)[1..], ["whole first"]);
        assert_eq!(waiting(&d).as_deref(), Some("cannot be reached"));
    }
    // a message of the user behind it stays
    d.says(slot, r#"{"delta":{"text":"sec"}}"#);
    d.send(From::Window, "hurry");
    d.says(slot, r#"{"waiting":{"text":"busy"}}"#);
    assert_eq!(list(&d, slot)[1..], ["whole first", "user hurry"]);
    assert_eq!(waiting(&d).as_deref(), Some("busy"));
    // what is no part of the turn does not end it; everything else does
    let number = d.number(slot, "hurry");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    d.says(slot, r#"{"reply":{"id":7,"output":"","code":0}}"#);
    assert_eq!(waiting(&d).as_deref(), Some("busy"));
    for end in [
        r#"{"delta":{"text":"second"}}"#,
        r#"{"usage":{}}"#,
        r#"{"assistant":{"text":"second"}}"#,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}"#,
    ] {
        d.says(slot, end);
        assert_eq!(waiting(&d), None, "{end}");
        d.says(slot, r#"{"waiting":{"text":"busy"}}"#);
    }
    d.says(slot, DONE);
    assert_eq!(d.chat(slot).work, Work::Idle);
}

#[test]
fn a_thought_is_over_when_something_else_comes() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.now = 100.0;
    d.says(slot, r#"{"thinking":{"text":"The "}}"#);
    d.says(slot, r#"{"thinking":{"text":"folder"}}"#);
    assert_eq!(list(&d, slot)[1..], ["thinks The folder"]);
    assert!(d.chat(slot).items.thinks());
    d.now = 112.0;
    d.says(slot, r#"{"delta":{"text":"It"}}"#);
    assert_eq!(list(&d, slot)[1..], ["thought The folder 12", "piece It"]);
    assert!(!d.chat(slot).items.thinks());
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"It is"}}"#);
    // what it thinks for the next reply is another thought
    d.says(slot, r#"{"thinking":{"text":"And"}}"#);
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}"#,
    );
    let wanted = [
        "thought The folder 12",
        "whole It is",
        "thought And 0",
        "terminal 1 Running ls:",
    ];
    assert_eq!(list(&d, slot)[1..], wanted);
    d.says(slot, r#"{"step":{"id":1,"state":"ok","output":"a"}}"#);
    // the end of the turn ends a thought too
    d.says(slot, r#"{"thinking":{"text":"So"}}"#);
    d.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
    assert_eq!(list(&d, slot).last().unwrap(), "thought So 0");
}

#[test]
fn a_thought_that_broke_off_is_taken_back() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"thinking":{"text":"first"}}"#);
    d.says(slot, r#"{"usage":{}}"#);
    // the first one was counted, the second was not
    d.says(slot, r#"{"thinking":{"text":"second"}}"#);
    d.says(slot, r#"{"delta":{"text":"so"}}"#);
    d.send(From::Window, "hurry");
    d.says(slot, r#"{"waiting":{"text":"busy"}}"#);
    assert_eq!(list(&d, slot)[1..], ["thought first 0", "user hurry"]);
    d.says(slot, r#"{"thinking":{"text":"again"}}"#);
    assert_eq!(list(&d, slot)[1..], ["thought first 0", "user hurry", "thinks again"]);
    assert!(matches!(&d.chat(slot).work, Work::Busy { waiting: None, .. }));
}

#[test]
fn an_unknown_message_changes_nothing() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}
           {"ask":{"id":1,"step":1,"tool":"terminal","args":{},"cwd":"","reason":"change"}}"#,
    );
    let before = format!("{:?}", d.shell);
    let lines = r#"{"member":{"id":2,"step":1,"agent":"reviewer","chat":"t8","line":{"delta":{"text":"x"}}}}
        {"step":{"id":1,"state":"paused"}}
        {"step":{"id":9,"state":"ok","output":"of nothing"}}
        {"asked":{"id":9,"allow":"once"}}
        {"read":{"id":9}}
        {"queued":{"id":9}}
        {"reply":{"id":9,"output":"No running terminals\n","code":0}}
        {"bad":{"id":9,"text":"No question 9 is open"}}"#;
    let effects = d.says(slot, lines);
    assert!(effects.is_empty(), "{effects:?}");
    assert!(d.says(slot + 1000, DONE).is_empty(), "nor does one of no chat");
    assert_eq!(format!("{:?}", d.shell), before);
}

// ---- questions ----

const ASK: &str = r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"rm -rf build"}}
    {"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm -rf build"},"cwd":"/work","reason":"change"}}"#;

#[test]
fn a_question_leaves_only_when_waja_says_so() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.now = 1007.0;
    d.says(slot, ASK);
    let ask = d.chat(slot).asks[0].clone();
    let number = ask.id;
    assert_eq!((ask.came, ask.answered), (1007.0, None));
    assert_eq!((ask.what.id, ask.what.cwd.as_str()), (4, "/work"));
    assert_eq!(ask.what.args["command"], "rm -rf build");
    let answer = |allow| Action::Answer {
        slot,
        ask: number,
        allow,
    };
    assert_eq!(brief(&d.act(answer(Allow::Once))), ["answer 4 Once"]);
    assert_eq!(d.chat(slot).asks[0].answered, Some(Allow::Once), "it is there still");
    assert!(d.act(answer(Allow::No)).is_empty(), "a second answer goes nowhere");
    assert_eq!(d.chat(slot).asks[0].answered, Some(Allow::Once));
    let of_no_question = Action::Answer {
        slot,
        ask: 4,
        allow: Allow::Once,
    };
    assert!(d.act(of_no_question).is_empty(), "that is the number of waja");
    d.says(slot, r#"{"asked":{"id":4,"allow":"once"}}"#);
    assert!(d.chat(slot).asks.is_empty());
}

#[test]
fn a_question_whose_answer_was_refused_can_be_answered_again() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, ASK);
    let ask = d.chat(slot).asks[0].id;
    let answer = || Action::Answer {
        slot,
        ask,
        allow: Allow::Once,
    };
    d.act(answer());
    d.says(slot, r#"{"bad":{"id":4,"text":"answer: no"}}"#);
    assert_eq!(d.chat(slot).asks[0].answered, None);
    assert_eq!(d.chat(slot).note.as_deref(), Some("answer: no"));
    assert_eq!(brief(&d.act(answer())), ["answer 4 Once"]);
}

#[test]
fn questions_go_with_the_program() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, ASK);
    let ask = d.chat(slot).asks[0].id;
    d.gone(slot, None);
    assert!(d.chat(slot).asks.is_empty());
    let late = Action::Answer {
        slot,
        ask,
        allow: Allow::Once,
    };
    assert!(d.act(late).is_empty());
}

#[test]
fn a_stop_is_sent_once_and_is_no_trouble() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, ASK);
    let ask = d.chat(slot).asks[0].id;
    assert_eq!(brief(&d.act(Action::Stop { slot })), ["command stop"]);
    assert_eq!(d.chat(slot).work, Work::Stopping);
    assert!(d.act(Action::Stop { slot }).is_empty());
    let answer = Action::Answer {
        slot,
        ask,
        allow: Allow::Once,
    };
    assert!(d.act(answer).is_empty(), "what is stopped is not allowed any more");
    d.says(slot, r#"{"reply":{"id":1000001,"output":"","code":0}}"#);
    d.says(slot, r#"{"asked":{"id":4,"allow":"no"}}"#);
    assert_eq!(d.chat(slot).work, Work::Stopping, "until the turn is over");
    d.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
    assert_eq!((&d.chat(slot).work, &d.chat(slot).trouble), (&Work::Idle, &None));
    assert!(d.act(Action::Stop { slot }).is_empty(), "nothing runs");
}

#[test]
fn interruption_only_stops_unfinished_steps_and_preserves_real_failures() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"test"}}
           {"step":{"id":2,"state":"running","tool":"terminal","text":"scan"}}"#,
    );
    d.act(Action::Stop { slot });
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"failed","output":"no rule"}}
           {"error":{"text":"Interrupted"}}"#,
    );
    assert_eq!(
        list(&d, slot)[1..],
        ["terminal 1 Failed test: no rule", "terminal 2 Stopped scan:"]
    );
}

// ---- messages of the user ----

#[test]
fn a_message_to_a_busy_chat_is_queued_until_it_is_read() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    assert_eq!(d.sent(slot), [("begin a1", Sent::Read)], "the chat was idle");
    assert_eq!(brief(&d.send(From::Window, "and this")), ["message and this"]);
    assert_eq!(d.chat(slot).draft, "", "it is on its way");
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Queued));
    let number = d.number(slot, "and this");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Queued));
    d.says(slot, &format!(r#"{{"read":{{"id":{number}}}}}"#));
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Read));
}

#[test]
fn a_message_that_crosses_the_end_of_a_turn_is_read_by_its_own() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.send(From::Window, "and this");
    d.says(slot, DONE); // said before the message came
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Queued));
    d.says(slot, TURN);
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Read));
    // and the other way: the chat looked idle, but a turn of its own had begun
    d.says(slot, DONE);
    d.send(From::Window, "a third");
    let number = d.number(slot, "a third");
    assert_eq!(d.sent(slot)[2], ("a third", Sent::Read));
    d.says(slot, r#"{"turn":{"why":"background"}}"#);
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    assert_eq!(d.sent(slot)[2], ("a third", Sent::Queued));
}

#[test]
fn the_turn_of_the_queue_loses_what_it_did_not_read() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.send(From::Window, "two");
    d.send(From::Window, "three");
    let (two, three) = (d.number(slot, "two"), d.number(slot, "three"));
    d.says(slot, &format!(r#"{{"queued":{{"id":{two}}}}}"#));
    d.says(slot, &format!(r#"{{"queued":{{"id":{three}}}}}"#));
    d.says(slot, r#"{"error":{"text":"custom answered 500"}}"#);
    let queued = |d: &Drive| d.sent(slot).iter().filter(|(_, sent)| *sent == Sent::Queued).count();
    assert_eq!(queued(&d), 2, "they wait for a turn of their own");
    d.says(slot, QUEUE);
    d.send(From::Window, "four");
    let four = d.number(slot, "four");
    d.says(slot, &format!(r#"{{"queued":{{"id":{four}}}}}"#));
    d.says(slot, &format!(r#"{{"read":{{"id":{two}}}}}"#));
    d.says(slot, r#"{"error":{"text":"custom answered 500"}}"#);
    assert_eq!(
        d.sent(slot)[1..],
        [
            ("two", Sent::Read),
            ("three", Sent::Lost),
            ("four", Sent::Queued) // it came behind the beginning of that turn
        ]
    );
    d.says(slot, QUEUE);
    d.says(slot, &format!(r#"{{"read":{{"id":{four}}}}}"#));
    d.says(slot, DONE);
    assert_eq!(d.sent(slot)[3], ("four", Sent::Read));
}

#[test]
fn a_lost_message_can_be_sent_again() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.send(From::Window, "two");
    let number = d.number(slot, "two");
    d.says(
        slot,
        &format!(r#"{{"bad":{{"id":{number},"text":"The message is empty"}}}}"#),
    );
    assert_eq!(d.sent(slot)[1], ("two", Sent::Lost));
    assert_eq!(d.chat(slot).note.as_deref(), Some("The message is empty"));
    assert!(!d.chat(slot).works());
    let again = |id| Action::SendAgain { slot, id };
    assert!(d.act(again(d.number(slot, "begin a1"))).is_empty(), "that one was read");
    assert_eq!(brief(&d.act(again(number))), ["message two"]);
    assert_eq!(d.sent(slot)[1..], [("two", Sent::Read)], "it is there once");
    assert!(d.number(slot, "two") > number, "under a number of its own");
    assert_eq!(d.chat(slot).note, None);
}

#[test]
fn a_refusal_without_a_number_is_for_the_first_that_waits_for_word() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.send(From::Window, "far too long");
    d.send(From::Window, "short");
    d.says(slot, r#"{"bad":{"text":"Line too long"}}"#);
    d.says(slot, TURN);
    assert_eq!(d.sent(slot)[1..], [("far too long", Sent::Lost), ("short", Sent::Read)]);
    d.says(slot, DONE);
    assert!(!d.chat(slot).works());
}

#[test]
fn a_blank_text_is_not_sent() {
    let mut d = Drive::new();
    for from in [From::Island, From::Window] {
        assert!(d.send(from, " \n\t ").is_empty());
    }
    assert!(d.shell.chats().is_empty());
    let slot = d.rested("a1");
    assert!(d.send(From::Window, "\n").is_empty());
    assert_eq!(d.sent(slot).len(), 1);
}

// ---- the program of the chat ----

#[test]
fn a_program_that_dies_leaves_the_chat_and_the_draft() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.send(From::Window, "and this");
    d.act(Action::Type {
        slot: Some(slot),
        text: "half a tho".into(),
    });
    d.says(slot, r#"{"delta":{"text":"I will"}}"#);
    let effects = d.gone(slot, Some("out of memory"));
    assert_eq!(
        brief(&effects),
        ["query chats"],
        "a turn ended: it may be in the list now"
    );
    let chat = d.chat(slot);
    assert_eq!(chat.trouble, Some(Trouble::Died));
    assert_eq!((chat.draft.as_str(), &chat.work), ("half a tho", &Work::Idle));
    assert_eq!(
        list(&d, slot),
        ["user begin a1", "user and this", "piece I will"],
        "no answer is whole"
    );
    assert_eq!(d.sent(slot)[1], ("and this", Sent::Lost));
    assert!(chat.broken, "there is something to go on with");
}

#[test]
fn going_on_opens_the_chat_again() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"delta":{"text":"I will"}}"#);
    d.gone(slot, None);
    let effects = d.act(Action::GoOn { slot });
    assert_eq!(brief(&effects), [format!("open a1 in {FOLDER}"), "continue".into()]);
    assert_eq!(d.chat(slot).trouble, None);
    assert!(d.act(Action::GoOn { slot }).is_empty(), "it is on its way");
    d.says(slot, r#"{"turn":{"why":"continue"}}"#);
    assert!(matches!(d.chat(slot).work, Work::Busy { why: Why::Continue, .. }));
    assert!(!d.chat(slot).broken);
    assert!(d.act(Action::GoOn { slot }).is_empty(), "it goes on");
    // a turn that failed leaves the program there
    d.says(slot, r#"{"error":{"text":"custom answered 401"}}"#);
    assert_eq!(d.chat(slot).trouble, says("custom answered 401"));
    assert!(d.chat(slot).broken);
    assert_eq!(brief(&d.act(Action::GoOn { slot })), ["continue"]);
    // and one that cannot be gone on with says so
    d.says(slot, r#"{"bad":{"text":"There is no conversation to go on with"}}"#);
    assert!(!d.chat(slot).works());
    assert_eq!(
        d.chat(slot).note.as_deref(),
        Some("There is no conversation to go on with")
    );
}

#[test]
fn going_on_is_still_there_when_the_program_does_not_start() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"delta":{"text":"I will"}}"#);
    d.gone(slot, None);
    d.act(Action::GoOn { slot });
    d.gone(slot, Some("no such folder"));
    assert_eq!(d.chat(slot).trouble, says("no such folder"));
    assert!(d.chat(slot).broken, "the turn is as broken as before");
}

#[test]
fn going_on_can_be_tried_again_when_the_program_dies_at_once() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(slot, r#"{"delta":{"text":"I will"}}"#);
    d.gone(slot, None);
    d.act(Action::GoOn { slot });
    d.gone(slot, None);
    assert_eq!(d.chat(slot).trouble, Some(Trouble::Died));
    assert_eq!(brief(&d.act(Action::GoOn { slot })).len(), 2);
}

#[test]
fn a_program_that_does_not_start_loses_the_message_and_says_why() {
    let mut d = Drive::new();
    let slot = opened(&d.send(From::Window, "hello"));
    assert!(d.chat(slot).works(), "it is on its way");
    d.gone(slot, Some("config.json: expected value"));
    assert_eq!(d.sent(slot), [("hello", Sent::Lost)]);
    assert_eq!(d.chat(slot).trouble, says("config.json: expected value"));
    assert!(
        !d.chat(slot).broken,
        "no turn ran, so the message is what to send again"
    );
    assert!(d.act(Action::GoOn { slot }).is_empty(), "waja knows no such chat");
    let number = d.number(slot, "hello");
    let effects = d.act(Action::SendAgain { slot, id: number });
    assert_eq!(
        brief(&effects),
        [format!("open new in {FOLDER}"), "message hello".into()]
    );
    assert_eq!(d.chat(slot).trouble, None);
}

#[test]
fn a_program_that_ends_at_rest_is_no_trouble() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    d.gone(slot, None);
    assert_eq!(d.chat(slot).trouble, None);
    assert_eq!(
        brief(&d.send(From::Window, "more")),
        [format!("open a1 in {FOLDER}"), "message more".into()]
    );
}

#[test]
fn an_idle_chat_lets_its_program_go() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    assert!(d.wait(599.0).is_empty());
    let asked = d.wait(1.0);
    assert_eq!(brief(&asked), ["command terminals"]);
    assert!(d.wait(1.0).is_empty(), "it is asked once");
    // a program runs on: the chat stays, and is asked again a minute after
    let number = command(&asked, "terminals");
    let running = format!(r#"{{"reply":{{"id":{number},"output":"1  sleep 600\n","code":0}}}}"#);
    assert!(d.says(slot, &running).is_empty());
    assert!(d.wait(58.0).is_empty());
    let asked = d.wait(1.0);
    let number = command(&asked, "terminals");
    let failed = format!(r#"{{"reply":{{"id":{number},"output":"Error: no\n","code":1}}}}"#);
    assert!(d.says(slot, &failed).is_empty(), "no word of it is no leave");
    let number = command(&d.wait(60.0), "terminals");
    let none = format!(r#"{{"reply":{{"id":{number},"output":"No running terminals\n","code":0}}}}"#);
    assert_eq!(brief(&d.says(slot, &none)), ["close"]);
    let used = d.chat(slot).used;
    d.gone(slot, None);
    assert_eq!(d.chat(slot).trouble, None);
    assert_eq!(d.chat(slot).used, used, "an end is no use of it");
    assert!(d.wait(5000.0).is_empty(), "there is nothing to close");
}

#[test]
fn what_the_user_does_keeps_the_program() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let number = command(&d.wait(600.0), "terminals");
    d.act(Action::Type {
        slot: Some(slot),
        text: "wait".into(),
    });
    let none = format!(r#"{{"reply":{{"id":{number},"output":"No running terminals\n","code":0}}}}"#);
    assert!(d.says(slot, &none).is_empty(), "the answer comes too late");
    assert!(d.wait(599.0).is_empty());
    let number = command(&d.wait(1.0), "terminals");
    // and so does a turn that waja begins itself
    d.says(slot, r#"{"turn":{"why":"background"}}"#);
    assert!(d.wait(5000.0).is_empty(), "a turn runs");
    d.says(slot, DONE);
    let none = format!(r#"{{"reply":{{"id":{number},"output":"No running terminals\n","code":0}}}}"#);
    assert!(d.says(slot, &none).is_empty(), "that was before the turn");
    assert!(d.wait(599.0).is_empty());
    command(&d.wait(1.0), "terminals");
}

#[test]
fn a_chat_with_a_queue_or_a_question_is_not_idle() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.send(From::Window, "two");
    let number = d.number(slot, "two");
    d.says(slot, &format!(r#"{{"queued":{{"id":{number}}}}}"#));
    d.says(slot, DONE);
    assert!(d.wait(700.0).is_empty());
    d.says(slot, QUEUE);
    d.says(slot, ASK);
    assert!(d.wait(700.0).is_empty());
}

#[test]
fn what_is_sent_while_it_closes_waits_for_the_end() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let number = command(&d.wait(600.0), "terminals");
    let none = format!(r#"{{"reply":{{"id":{number},"output":"No running terminals\n","code":0}}}}"#);
    assert_eq!(brief(&d.says(slot, &none)), ["close"]);
    assert!(d.send(From::Window, "one").is_empty());
    assert!(d.send(From::Window, "two").is_empty());
    assert_eq!(
        d.sent(slot)[1..],
        [("one", Sent::Queued), ("two", Sent::Queued)],
        "nobody has them yet"
    );
    assert!(d.chat(slot).works());
    let effects = d.gone(slot, None);
    assert_eq!(
        brief(&effects),
        [
            format!("open a1 in {FOLDER}"),
            "message one".into(),
            "message two".into()
        ]
    );
    assert!(matches!(effects[0], Effect::Open { .. }), "the program comes first");
    assert_eq!(d.sent(slot)[1..], [("one", Sent::Read), ("two", Sent::Queued)]);
    // and it is lost when that one does not start
    d.gone(slot, Some("no"));
    assert_eq!(d.sent(slot)[1..], [("one", Sent::Lost), ("two", Sent::Lost)]);
    assert_eq!(d.on(Event::Tick).len(), 0);
}

#[test]
fn a_title_is_one_line_of_80_characters_at_most() {
    let mut d = Drive::new();
    let slot = d.rested("a1");
    let rename = |title: &str| Action::Rename {
        chat: "a1".into(),
        title: title.into(),
    };
    for (title, why) in [
        ("one\ntwo".to_string(), words::ONE_LINE),
        ("ก".repeat(81), words::TITLE_TOO_LONG),
    ] {
        assert!(d.act(rename(&title)).is_empty());
        assert_eq!(d.chat(slot).note.as_deref(), Some(why));
    }
    let title = "ก".repeat(80);
    let effects = d.act(rename(&title));
    assert_eq!(brief(&effects), [format!("command chat rename a1 {title}")]);
    assert_eq!(d.chat(slot).note, None);
}

#[test]
fn a_step_of_an_open_program_is_over() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"sleep 600"}}
           {"step":{"id":1,"state":"open","output":"[Running in the background]"}}"#,
    );
    assert!(matches!(&d.chat(slot).work, Work::Busy { now, steps: 1, .. } if now.is_empty()));
    let Item::Step { state, .. } = d.chat(slot).items[1].clone() else {
        panic!("a step");
    };
    assert_eq!(state, StepState::Open);
}

#[test]
fn a_step_says_how_long_it_took() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.says(
        slot,
        r#"{"step":{"id":1,"state":"running","tool":"terminal","text":"make"}}"#,
    );
    let took = |d: &Drive| match &d.chat(slot).items[1] {
        Item::Step { took, .. } => *took,
        item => panic!("a step, not {item:?}"),
    };
    assert_eq!(took(&d), None, "it runs");
    d.says(slot, r#"{"step":{"id":1,"state":"ok","took":2.5,"output":""}}"#);
    assert_eq!(took(&d), Some(2.5));
}

/// The views tell the pieces of a list apart by it: what is folded open, and what is kept where it is
/// while others come and go.
#[test]
fn each_piece_of_a_list_keeps_its_number() {
    let mut d = Drive::new();
    let slot = d.working("a1");
    d.send(From::Window, "two");
    d.send(From::Window, "three");
    let numbers = |d: &Drive| -> Vec<(String, u64)> {
        let items = &d.chat(slot).items;
        list(d, slot)
            .into_iter()
            .enumerate()
            .map(|(n, line)| (line, items.number(n)))
            .collect()
    };
    let number = |d: &Drive, line: &str| {
        let found = numbers(d).into_iter().find(|(all, _)| all.starts_with(line));
        found.unwrap_or_else(|| panic!("no {line}")).1
    };
    let (one, three) = (number(&d, "user begin"), number(&d, "user three"));
    d.says(slot, r#"{"delta":{"text":"half"}}"#);
    let half = number(&d, "piece half");
    d.says(slot, r#"{"waiting":{"text":"busy"}}"#); // it is taken back
    d.says(slot, r#"{"delta":{"text":"again"}}"#);
    assert_ne!(number(&d, "piece again"), half, "that is another one");
    let again = number(&d, "piece again");
    d.says(slot, r#"{"usage":{}}"#);
    d.says(slot, r#"{"assistant":{"text":"again."}}"#);
    assert_eq!(number(&d, "whole again."), again, "a piece that has become whole");
    // the second message is taken out and stands at the end
    d.gone(slot, None);
    let id = d.number(slot, "two");
    d.act(Action::SendAgain { slot, id });
    assert_eq!((number(&d, "user begin"), number(&d, "user three")), (one, three));
    let mut all: Vec<u64> = numbers(&d).into_iter().map(|(_, number)| number).collect();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), d.chat(slot).items.len(), "no number is there twice");
}
