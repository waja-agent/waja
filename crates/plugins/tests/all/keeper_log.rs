//! What the keeper keeps of a chat for an app that comes back.

use serde_json::{Map, Value, json};
use waja_plugins::keeper::log::{LOG, Log};
use waja_protocol::keeper::{FromKeeper, encode_from_keeper};
use waja_protocol::*;

/// A limit that a test reaches soon.
const SMALL: usize = 64 * 1024;

fn from(line: Value) -> FromWaja {
    decode_from(&line.to_string()).unwrap()
}

fn message(id: u64, text: &str) -> ToWaja {
    decode_to(&json!({"message": {"id": id, "text": text}}).to_string()).unwrap()
}

fn turn(why: Why, at: u64) -> FromWaja {
    FromWaja::Turn {
        why,
        at: Some(at),
        text: None,
        from: None,
    }
}

fn delta(text: &str) -> FromWaja {
    FromWaja::Delta { text: text.into() }
}

fn queued(id: u64) -> FromWaja {
    FromWaja::Queued { id }
}

fn read(id: u64) -> FromWaja {
    FromWaja::Read { id }
}

fn done() -> FromWaja {
    FromWaja::Done {}
}

fn ask(id: u64) -> FromWaja {
    from(json!({"ask": {"id": id, "tool": "terminal", "args": {}, "cwd": "/", "reason": "change"}}))
}

fn choice(id: u64) -> FromWaja {
    from(
        json!({"choice": {"id": id, "question": "Which?", "multiple": false, "options": [
        {"label": "a", "description": "", "recommended": false}, {"label": "b", "description": "", "recommended": false}]}}),
    )
}

fn step_begun(id: u64) -> FromWaja {
    from(json!({"step": {"id": id, "state": "running", "tool": "terminal", "text": "make"}}))
}

fn step_ended(id: u64, output: String) -> FromWaja {
    from(json!({"step": {"id": id, "state": "ok", "output": output, "diff": "--- a\n+++ b\n"}}))
}

fn texts_sent(said: &[FromKeeper]) -> Vec<&str> {
    let text = |line| match line {
        &FromKeeper::Sent {
            line: ToWaja::Message { ref text, .. },
            ..
        } => Some(text.as_str()),
        _ => None,
    };
    said.iter().filter_map(text).collect()
}

/// What the chat itself said.
fn heard(said: &[FromKeeper]) -> Vec<FromWaja> {
    let line = |line: &FromKeeper| match line {
        FromKeeper::Chat { number: 5, line } => Some(line.clone()),
        FromKeeper::Sent { number: 5, .. } => None,
        other => panic!("{other:?}"),
    };
    said.iter().filter_map(line).collect()
}

fn size(said: &[FromKeeper]) -> usize {
    said.iter().map(|line| encode_from_keeper(line).len()).sum()
}

fn output_of(said: &[FromKeeper], wanted: u64) -> String {
    let output = |line: FromWaja| match line {
        FromWaja::Step(step) if step.id == wanted => step.output,
        _ => None,
    };
    heard(said).into_iter().find_map(output).unwrap_or_default()
}

fn has_ask(said: &[FromKeeper], wanted: u64) -> bool {
    heard(said)
        .iter()
        .any(|line| matches!(line, FromWaja::Ask(ask) if ask.id == wanted))
}

fn text(said: &[FromKeeper]) -> String {
    let piece = |line: FromWaja| match line {
        FromWaja::Delta { text } => Some(text),
        _ => None,
    };
    heard(said).into_iter().filter_map(piece).collect()
}

fn working_log() -> Log {
    working_log_of(LOG)
}

fn working_log_of(most: usize) -> Log {
    let mut log = Log::of(most);
    log.sent(&message(1, "go"));
    log.heard(&turn(Why::Message, 0));
    log
}

#[test]
fn a_turn_keeps_the_message_that_began_it_and_those_that_wait() {
    let mut log = Log::default();
    log.sent(&message(1, "แรก"));
    log.heard(&turn(Why::Message, 0));
    log.heard(&delta("ตอบ"));
    log.heard(&done());
    log.sent(&message(2, "สอง"));
    log.sent(&message(3, "สาม"));
    log.heard(&queued(3));
    log.heard(&turn(Why::Message, 2));
    let said = log.replay(5);
    assert_eq!(texts_sent(&said), ["สอง", "สาม"]);
    assert_eq!(heard(&said), [queued(3), turn(Why::Message, 2)]);
    assert_eq!((log.at(), log.generation(), log.last_id()), (Some(2), 1, 3));
    log.heard(&done());
    log.heard(&turn(Why::Queue, 4));
    assert_eq!(texts_sent(&log.replay(5)), ["สาม"], "the second one is in the past now");
}

#[test]
fn a_message_that_was_read_refused_or_dropped_does_not_wait() {
    // read in the turn that runs
    let mut log = working_log();
    log.sent(&message(2, "joins"));
    log.heard(&queued(2));
    log.heard(&read(2));
    assert_eq!(log.generation(), 0);
    log.heard(&done());
    log.heard(&turn(Why::Background, 4));
    assert_eq!(texts_sent(&log.replay(5)), [""; 0]);
    assert_eq!(log.generation(), 2, "the turn and what it read");
    // refused
    let mut log = Log::default();
    log.sent(&message(1, "no"));
    log.heard(&from(json!({"bad": {"id": 1, "text": "The message is empty"}})));
    assert_eq!(heard(&log.replay(5)).len(), 1, "until then both are told");
    log.heard(&turn(Why::Background, 0));
    assert_eq!(log.replay(5).len(), 1);
    // a turn of the queue that did not read it dropped it; after any other turn it still waits
    for (why, waits) in [(Why::Queue, false), (Why::Background, true)] {
        let mut log = working_log();
        log.sent(&message(2, "waits"));
        log.heard(&queued(2));
        log.heard(&done());
        log.heard(&turn(why, 2));
        assert_eq!(texts_sent(&log.replay(5)), ["waits"]);
        log.heard(&done());
        log.heard(&turn(Why::Background, 4));
        assert_eq!(texts_sent(&log.replay(5)).len(), usize::from(waits), "{why:?}");
    }
}

/// The next turn takes only the messages that ask for the same as the first of them, and a goal alone.
#[test]
fn a_message_that_does_not_join_the_next_turn_waits_for_its_own() {
    let of = |id: u64, text: &str, mode: &str| {
        decode_to(&json!({"message": {"id": id, "text": text, "mode": mode}}).to_string()).unwrap()
    };
    let mut log = working_log();
    let all = [
        of(2, "plan it", "plan"),
        of(3, "and this", "plan"),
        of(4, "build it", "build"),
        of(5, "/goal resume", "build"),
        of(6, "last", "build"),
    ];
    for (id, message) in (2..).zip(&all) {
        log.sent(message);
        log.heard(&queued(id));
    }
    log.heard(&done());
    for (at, waits) in [
        (2, vec!["plan it", "and this", "build it", "/goal resume", "last"]),
        (4, vec!["build it", "/goal resume", "last"]),
        (6, vec!["/goal resume", "last"]),
        (8, vec!["last"]),
    ] {
        assert!(log.busy(), "those that wait have turns to come");
        log.heard(&turn(Why::Queue, at));
        assert_eq!(texts_sent(&log.replay(5)), waits);
        // nobody read them: what was to join this turn is dropped
        log.heard(&FromWaja::Error { text: "no".into() });
    }
    assert!(!log.busy());
}

/// As a line that is too long to be read: nobody can say which one it was.
#[test]
fn what_is_refused_without_a_number_is_the_first_that_nothing_was_said_of() {
    let mut log = working_log();
    log.sent(&message(2, "waits"));
    log.heard(&queued(2));
    log.sent(&message(3, "too long"));
    log.heard(&from(json!({"bad": {"text": "The line is too long"}})));
    log.heard(&done());
    log.heard(&turn(Why::Queue, 2));
    log.heard(&done());
    assert!(!log.busy());
}

#[test]
fn a_question_is_told_until_it_is_answered_or_its_turn_ends() {
    let mut log = working_log();
    log.heard(&ask(7));
    log.heard(&choice(8));
    assert_eq!(log.waiting(), 2);
    assert!(log.asks(7) && log.asks(8) && !log.asks(9));
    log.heard(&from(json!({"asked": {"id": 7, "allow": "once"}})));
    log.heard(&FromWaja::Chosen { id: 8 });
    assert_eq!(log.waiting(), 0);
    assert_eq!(log.replay(5).len(), 2, "neither the questions nor their ends");
    for end in [
        done(),
        FromWaja::Error {
            text: "Interrupted".into(),
        },
    ] {
        let mut log = working_log();
        assert!(log.working());
        log.heard(&ask(7));
        log.heard(&end);
        assert_eq!((log.waiting(), log.working()), (0, false));
    }
}

#[test]
fn an_answer_that_was_sent_leaves_nothing_to_answer() {
    let mut log = working_log();
    log.heard(&ask(7));
    log.heard(&choice(8));
    log.sent(&ToWaja::Answer {
        id: 7,
        allow: Allow::Once,
    });
    assert!(!log.asks(7) && log.asks(8));
    let chosen = decode_to(r#"{"choose":{"id":8,"selected":[9],"text":"","skip":false}}"#).unwrap();
    log.sent(&chosen); // which may be refused, and then it is asked still
    assert!(log.asks(8));
}

#[test]
fn a_chat_is_busy_until_all_that_was_asked_of_it_is_answered() {
    let mut log = Log::default();
    assert!(!log.busy());
    // a message has no turn yet
    log.sent(&message(1, "go"));
    assert!(log.busy() && !log.working());
    log.heard(&turn(Why::Message, 0));
    log.sent(&message(2, "waits"));
    log.heard(&queued(2));
    log.heard(&done());
    assert!(log.busy(), "the queue has a turn of its own");
    log.heard(&turn(Why::Queue, 2));
    log.heard(&done());
    assert!(!log.busy());
    for (asked, answers) in [
        (
            r#"{"command":{"id":3,"line":"terminals"}}"#,
            json!({"reply": {"id": 3, "output": "", "code": 0}}),
        ),
        (
            r#"{"turn_access":{"id":4,"generation":1,"enabled":true}}"#,
            json!({"reply": {"id": 4, "output": "", "code": 1}}),
        ),
        (
            r#"{"continue":{}}"#,
            json!({"bad": {"text": "A message is being answered"}}),
        ),
        (r#"{"due":{}}"#, json!({"due": {"sent": false}})),
        (
            r#"{"message":{"id":5,"text":" "}}"#,
            json!({"bad": {"id": 5, "text": "The message is empty"}}),
        ),
    ] {
        log.sent(&decode_to(asked).unwrap());
        assert!(log.busy(), "{asked}");
        log.heard(&from(answers));
        assert!(!log.busy(), "{asked}");
    }
}

#[test]
fn pieces_of_text_are_one_line_and_what_belongs_to_one_app_is_not_told_to_another() {
    let mut log = Log::default();
    let session = from(json!({"session": {"id": "a", "protocol": 2, "features": []}}));
    log.heard(&session);
    log.sent(&message(4, "go"));
    log.heard(&turn(Why::Message, 0));
    for piece in ["คิด", "อยู่"] {
        log.heard(&FromWaja::Thinking { text: piece.into() });
    }
    for piece in ["a", "b", "c"] {
        log.heard(&delta(piece));
    }
    log.heard(&from(
        json!({"browser": {"id": 1, "action": "click", "target": 3, "text": ""}}),
    ));
    log.heard(&from(json!({"reply": {"id": 9, "output": "", "code": 0}})));
    log.heard(&FromWaja::Due { sent: true });
    log.sent(&ToWaja::Command {
        id: 9,
        line: "terminals".into(),
    });
    let whole = [
        session,
        turn(Why::Message, 0),
        FromWaja::Thinking {
            text: "คิดอยู่".into()
        },
        delta("abc"),
    ];
    assert_eq!(heard(&log.replay(5)), whole);
    assert_eq!(log.last_id(), 9);
}

#[test]
fn a_big_log_drops_old_output_first_and_never_a_question() {
    let mut log = working_log();
    for n in 0..12 {
        log.heard(&step_begun(n));
        log.heard(&step_ended(n, "ก".repeat(400_000)));
    }
    log.heard(&ask(7));
    log.heard(&delta("คำตอบ"));
    let said = log.replay(5);
    assert!(size(&said) <= LOG);
    assert_eq!(output_of(&said, 0), "(output dropped)");
    assert!(output_of(&said, 11).len() > 1000);
    assert!(has_ask(&said, 7) && text(&said).ends_with("คำตอบ"));
}

#[test]
fn a_log_of_many_small_steps_drops_the_oldest_and_keeps_what_the_model_said() {
    let mut log = working_log_of(SMALL);
    log.heard(&ask(1));
    log.heard(&delta("begin "));
    for n in 0..3_000 {
        log.heard(&step_begun(n));
        log.heard(&step_ended(n, "ok".into()));
    }
    log.heard(&delta("end"));
    let said = log.replay(5);
    assert!(size(&said) <= SMALL, "{}", size(&said));
    let steps: Vec<u64> = heard(&said)
        .iter()
        .filter_map(|line| match line {
            FromWaja::Step(step) => Some(step.id),
            _ => None,
        })
        .collect();
    assert!(steps[0] > 1000 && steps.last() == Some(&2_999) && steps.len() > 100);
    assert!(has_ask(&said, 1) && text(&said) == "begin end");
}

#[test]
fn an_answer_that_is_longer_than_the_log_is_kept_whole() {
    let mut log = working_log_of(SMALL);
    let piece = "ข".repeat(1_000);
    for _ in 0..40 {
        log.heard(&delta(&piece));
    }
    log.heard(&FromWaja::Usage(Map::new()));
    assert_eq!(text(&log.replay(5)).len(), 40 * piece.len());
}

#[test]
fn a_turn_of_a_room_is_to_come_until_it_begins_or_is_refused() {
    let line = json!({"room": {"id": 90, "cause": "sum_up", "text": "", "request": "x", "upto": 1}});
    let asked = decode_to(&line.to_string()).unwrap();
    let bad = |id: Option<u64>| FromWaja::Bad { id, text: "no".into() };
    for (said, goes_on) in [
        (turn(Why::Room, 0), true),
        (bad(Some(90)), false),
        (bad(None), false),
        (bad(Some(4)), true), // of something else
    ] {
        let mut log = Log::default();
        assert!(!log.goes_on());
        log.sent(&asked);
        assert!(log.goes_on() && log.busy());
        log.heard(&said);
        assert_eq!(log.goes_on(), goes_on, "{said:?}");
    }
}
