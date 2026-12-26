//! When a turn that nobody watches has worked long enough.

use std::time::Duration;

use serde_json::{Value, json};
use waja_plugins::keeper::meter::Meter;
use waja_protocol::keeper::{Ceiling, KeeperSettings};
use waja_protocol::{FromWaja, decode_from};

fn min(minutes: u64) -> Duration {
    Duration::from_secs(minutes * 60)
}

fn settings(minutes: impl Into<Option<u64>>, tokens: Option<u64>) -> KeeperSettings {
    KeeperSettings {
        minutes: minutes.into(),
        tokens,
        ..KeeperSettings::default()
    }
}

fn said(line: Value) -> FromWaja {
    decode_from(&line.to_string()).unwrap()
}

fn turn() -> FromWaja {
    said(json!({"turn": {"why": "schedule", "at": 0}}))
}

fn ask(id: u64) -> FromWaja {
    said(json!({"ask": {"id": id, "tool": "terminal", "args": {}, "cwd": "/", "reason": "change"}}))
}

fn asked(id: u64) -> FromWaja {
    said(json!({"asked": {"id": id, "allow": "once"}}))
}

fn done() -> FromWaja {
    said(json!({"done": {}}))
}

/// What one request took; `worker` is the number of the helper that made it.
fn usage(input: u64, cached: u64, output: u64, worker: Option<u64>) -> FromWaja {
    let mut sample = json!({"provider": "p", "model": "m", "kind": "chat", "ms": 1, "decode_ms": 1,
        "input": input, "cached": cached, "output": output});
    if let Some(worker) = worker {
        sample["worker"] = worker.into();
    }
    said(json!({"usage": {"waja": sample}}))
}

fn working_alone() -> Meter {
    let mut m = Meter::default();
    m.alone(min(0));
    m.heard(&turn(), min(0));
    m
}

#[test]
fn waiting_for_an_answer_does_not_count() {
    let mut m = working_alone();
    m.heard(&ask(1), min(10));
    m.heard(&asked(1), min(300));
    assert_eq!(m.reached(&settings(60, None), min(349)), None);
    assert_eq!(m.reached(&settings(60, None), min(350)), Some(Ceiling::Time));
    // two questions at a time, of which one is answered
    let mut m = working_alone();
    m.heard(&ask(1), min(10));
    m.heard(&ask(2), min(11));
    m.heard(&asked(2), min(20));
    assert_eq!(m.reached(&settings(60, None), min(1000)), None);
    assert_eq!(m.left(&settings(60, None), min(1000)), None, "nothing comes by itself");
}

#[test]
fn tokens_are_what_was_not_cached_and_those_of_workers() {
    let mut m = working_alone();
    m.heard(&usage(900_000, 850_000, 10_000, None), min(1));
    assert_eq!(
        (m.tokens(), m.reached(&KeeperSettings::default(), min(1))),
        (60_000, None)
    );
    m.heard(&usage(940_001, 0, 0, Some(2)), min(1));
    assert_eq!(m.tokens(), 1_000_001);
    assert_eq!(m.reached(&KeeperSettings::default(), min(1)), Some(Ceiling::Tokens));
}

/// What the user watched is not held against the turn, though it is told as what the turn took.
#[test]
fn the_count_begins_when_the_app_hangs_up() {
    let mut m = Meter::default();
    m.heard(&turn(), min(0));
    m.heard(&usage(2_000_000, 0, 0, None), min(30));
    assert_eq!(m.reached(&KeeperSettings::default(), min(500)), None);
    m.alone(min(500));
    m.heard(&usage(5, 0, 0, None), min(501));
    assert_eq!(
        (m.tokens(), m.reached(&KeeperSettings::default(), min(559))),
        (2_000_005, None)
    );
    assert_eq!(m.left(&KeeperSettings::default(), min(559)), Some(min(1)));
    assert_eq!(m.reached(&KeeperSettings::default(), min(560)), Some(Ceiling::Time));
    // and each turn has its own
    m.heard(&done(), min(560));
    assert_eq!(m.reached(&KeeperSettings::default(), min(900)), None);
    m.heard(&turn(), min(1000));
    assert_eq!(
        (m.tokens(), m.reached(&KeeperSettings::default(), min(1059))),
        (0, None)
    );
}

#[test]
fn without_token_counts_the_time_still_ends_it() {
    let mut m = working_alone();
    m.heard(&said(json!({"usage": {}})), min(1));
    m.heard(
        &said(json!({"usage": {"waja": {"provider": "p", "model": "m", "kind": "chat", "ms": 1, "decode_ms": 1}}})),
        min(1),
    );
    assert_eq!((m.tokens(), m.reached(&KeeperSettings::default(), min(59))), (0, None));
    assert_eq!(m.reached(&KeeperSettings::default(), min(60)), Some(Ceiling::Time));
}

#[test]
fn no_ceiling_while_an_app_is_there() {
    let mut m = working_alone();
    m.attended(min(59));
    assert_eq!(m.reached(&settings(60, Some(1)), min(1000)), None);
    assert_eq!(m.left(&settings(60, None), min(1000)), None);
    m.alone(min(1000));
    assert_eq!(m.reached(&settings(60, None), min(1059)), None, "it begins anew");
    assert_eq!(m.reached(&settings(60, None), min(1060)), Some(Ceiling::Time));
}

/// Also while it waits for the user, as an app that stays shows it.
#[test]
fn a_turn_tells_how_long_it_has_worked() {
    let mut m = Meter::default();
    assert_eq!(m.worked(min(5)), None);
    m.heard(&turn(), min(5));
    m.heard(&ask(1), min(6));
    m.alone(min(7));
    assert_eq!(m.worked(min(9)), Some(min(4)));
    m.heard(&done(), min(10));
    assert_eq!(m.worked(min(100)), Some(min(5)));
    m.heard(&turn(), min(100));
    assert_eq!(m.worked(min(101)), Some(min(1)));
}

#[test]
fn a_ceiling_can_be_off() {
    let mut m = working_alone();
    m.heard(&usage(u64::MAX, 0, u64::MAX, None), min(1));
    assert_eq!(m.reached(&settings(None, None), min(100_000)), None);
    assert_eq!(m.left(&settings(None, None), min(1)), None);
    assert_eq!(m.reached(&settings(None, Some(5)), min(1)), Some(Ceiling::Tokens));
}

/// Otherwise a command that is left behind in each turn would keep a chat at work for ever.
#[test]
fn a_turn_that_a_command_begins_goes_on_with_the_count() {
    let again = || said(json!({"turn": {"why": "background"}}));
    let mut m = working_alone();
    m.heard(&usage(600_000, 0, 0, None), min(40));
    m.heard(&done(), min(40));
    m.heard(&again(), min(500));
    assert_eq!(m.tokens(), 0, "what is told of a turn is its own");
    assert_eq!(m.reached(&KeeperSettings::default(), min(519)), None);
    assert_eq!(m.left(&KeeperSettings::default(), min(519)), Some(min(1)));
    assert_eq!(m.reached(&KeeperSettings::default(), min(520)), Some(Ceiling::Time));
    m.heard(&usage(400_000, 0, 0, None), min(510));
    assert_eq!(m.reached(&KeeperSettings::default(), min(510)), Some(Ceiling::Tokens));
    // one that was stopped at its ceiling is stopped again at once
    m.heard(&done(), min(521));
    m.heard(&again(), min(600));
    assert!(m.reached(&KeeperSettings::default(), min(600)).is_some());
    // what somebody has asked for begins anew
    m.heard(&done(), min(601));
    m.heard(&turn(), min(700));
    assert_eq!(m.reached(&KeeperSettings::default(), min(759)), None);
}
