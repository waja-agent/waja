//! Which chat gets its round when.

use waja_plugins::keeper::clock::{AHEAD, AT_ONCE, Clock, Do, Round, State};

const NOW: i64 = 1_800_000_000;

fn round(chat: &str, next: i64) -> Round {
    Round {
        chat: chat.into(),
        next,
    }
}

fn due_now(chats: &[&str]) -> Vec<Round> {
    let first = NOW - chats.len() as i64;
    chats.iter().zip(first..).map(|(chat, at)| round(chat, at)).collect()
}

fn idle(chat: &str) -> State {
    State {
        chat: chat.into(),
        ..State::default()
    }
}

fn open(chats: &[&str]) -> Vec<State> {
    chats.iter().map(|chat| idle(chat)).collect()
}

/// It does a round that the keeper began.
fn working(chat: &str) -> State {
    State {
        working: true,
        begun_by_keeper: true,
        ..idle(chat)
    }
}

/// The same, and asks the user something.
fn waiting(chat: &str) -> State {
    State {
        waiting: true,
        ..working(chat)
    }
}

fn elsewhere(chat: &str) -> State {
    State {
        elsewhere: true,
        ..idle(chat)
    }
}

fn dues(done: &[Do]) -> Vec<&str> {
    done.iter()
        .filter_map(|one| match one {
            Do::Due(chat) => Some(chat.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn four_at_once_and_one_that_waits_gives_its_place() {
    let rounds = due_now(&["a", "b", "c", "d", "e", "f"]);
    let mut clock = Clock::default();
    let all = open(&["a", "b", "c", "d", "e", "f"]);
    assert_eq!(dues(&clock.plan(&rounds, &all, NOW)), ["a", "b", "c", "d"]);
    let chats = [
        working("a"),
        waiting("b"),
        working("c"),
        working("d"),
        idle("e"),
        idle("f"),
    ];
    assert_eq!(dues(&clock.plan(&rounds, &chats, NOW)), ["e"]);
    assert_eq!(AT_ONCE, 4);
}

#[test]
fn a_chat_is_opened_thirty_seconds_ahead() {
    let mut clock = Clock::default();
    let rounds = [round("a", NOW)];
    assert_eq!(clock.plan(&rounds, &[], NOW - AHEAD - 1), []);
    assert_eq!(clock.next(&rounds, NOW - 100), Some(NOW - AHEAD));
    assert_eq!(clock.plan(&rounds, &[], NOW - AHEAD), [Do::Open("a".into())]);
    let chats = open(&["a"]);
    assert_eq!(clock.plan(&rounds, &chats, NOW - 1), []);
    assert_eq!(clock.plan(&rounds, &chats, NOW), [Do::Due("a".into())]);
    assert_eq!(AHEAD, 30);
}

#[test]
fn a_round_does_not_begin_while_the_last_one_works_or_waits() {
    let mut clock = Clock::default();
    let rounds = [round("a", NOW - 5)];
    for chat in [working("a"), waiting("a")] {
        assert_eq!(clock.plan(&rounds, &[chat], NOW), []);
    }
    assert_eq!(dues(&clock.plan(&rounds, &open(&["a"]), NOW)), ["a"]);
}

#[test]
fn what_the_user_began_takes_no_place() {
    let mut clock = Clock::default();
    let user = |chat: &str| State {
        begun_by_keeper: false,
        ..working(chat)
    };
    let chats = [
        user("1"),
        user("2"),
        user("3"),
        user("4"),
        user("5"),
        idle("a"),
        user("b"),
    ];
    let rounds = due_now(&["a", "b"]);
    assert_eq!(
        dues(&clock.plan(&rounds, &chats, NOW)),
        ["a"],
        "b waits for the user's own turn"
    );
}

#[test]
fn a_chat_that_cannot_be_opened_is_tried_once_a_round() {
    let mut clock = Clock::default();
    let rounds = [round("a", NOW)];
    assert_eq!(clock.plan(&rounds, &[], NOW), [Do::Open("a".into())]);
    clock.failed(round("a", NOW), Some(NOW + 1800));
    assert_eq!(clock.plan(&rounds, &[], NOW + 1), []);
    assert_eq!(clock.next(&rounds, NOW), Some(NOW + 1800 - AHEAD));
    assert_eq!(clock.plan(&rounds, &[], NOW + 1800 - AHEAD), [Do::Open("a".into())]);
    // one that comes once has no other round
    clock.failed(round("a", NOW), None);
    assert_eq!(clock.plan(&rounds, &[], NOW + 1_000_000), []);
    assert_eq!(clock.next(&rounds, NOW), None);
    // until its time is another one
    let later = [round("a", NOW + 60)];
    assert_eq!(clock.plan(&later, &[], NOW + 60), [Do::Open("a".into())]);
}

/// A terminal that has the chat sends the message itself. Only when it did not, and has left, the round
/// was missed.
#[test]
fn a_round_that_a_terminal_kept_from_going_out_is_missed() {
    let mut clock = Clock::default();
    let rounds = [round("a", NOW)];
    let away = [elsewhere("a")];
    assert_eq!(clock.plan(&rounds, &away, NOW - 10), [], "it may leave until then");
    assert_eq!(clock.plan(&rounds, &[], NOW - 5), [Do::Open("a".into())]);
    assert_eq!(clock.plan(&rounds, &away, NOW), []);
    let missed = Do::Missed {
        round: round("a", NOW),
        why: "terminal",
    };
    assert_eq!(clock.plan(&rounds, &[], NOW + 100), [missed]);
    // the terminal sent it
    let mut clock = Clock::default();
    assert_eq!(clock.plan(&rounds, &away, NOW), []);
    let next = [round("a", NOW + 1800)];
    assert_eq!(clock.plan(&next, &[], NOW + 100), []);
    assert_eq!(clock.plan(&next, &[], NOW + 1800), [Do::Open("a".into())]);
}

#[test]
fn the_messages_of_one_chat_go_out_one_after_another() {
    let mut clock = Clock::default();
    let rounds = [round("a", NOW - 1), round("a", NOW - 2), round("b", NOW)];
    let both = [Do::Open("a".into()), Do::Open("b".into())];
    assert_eq!(clock.plan(&rounds, &[], NOW), both);
    assert_eq!(dues(&clock.plan(&rounds, &open(&["a", "b"]), NOW)), ["a", "b"]);
    // one that never goes out does not hold the others up
    clock.failed(round("a", NOW - 2), None);
    assert_eq!(dues(&clock.plan(&rounds, &open(&["a", "b"]), NOW)), ["a", "b"]);
    clock.failed(round("a", NOW - 1), None);
    assert_eq!(dues(&clock.plan(&rounds, &open(&["a", "b"]), NOW)), ["b"]);
}

/// Each open chat is a program. One that has its message, or that waits for the user, makes room.
#[test]
fn no_more_chats_are_opened_than_may_work() {
    let mut clock = Clock::default();
    let rounds = due_now(&["a", "b", "c", "d", "e", "f"]);
    let opened = |clock: &mut Clock, chats: &[State], now| {
        let plan = clock.plan(&rounds, chats, now).into_iter();
        let open = plan.filter_map(|one| match one {
            Do::Open(chat) => Some(chat),
            _ => None,
        });
        open.collect::<Vec<_>>()
    };
    assert_eq!(opened(&mut clock, &[], NOW - 20), ["a", "b", "c", "d"]);
    assert_eq!(opened(&mut clock, &open(&["a", "b", "c", "d"]), NOW - 10), [""; 0]);
    let chats = [working("a"), waiting("b"), working("c"), idle("d"), elsewhere("e")];
    assert_eq!(opened(&mut clock, &chats, NOW), ["f"]);
}
