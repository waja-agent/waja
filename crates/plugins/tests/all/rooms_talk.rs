//! Who works in a room next, and when it is enough.

use waja_plugins::rooms::talk::{Cut, End, Go, SAME, Says, TURNS, Talk, Task};
use waja_protocol::{LineKind, NoReply, RoomCause};

fn talk(called: &[&str]) -> Talk {
    let mut talk = Talk::new(Some("a".into()));
    talk.user(1, &names(called));
    talk
}

fn names(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// Who could have a turn now.
fn ready(talk: &Talk) -> Vec<String> {
    talk.ready().into_iter().map(|go| go.agent).collect()
}

/// The next turn of this agent begins.
fn begin(talk: &mut Talk, agent: &str) -> Go {
    let ready = talk.ready();
    let go = ready.iter().find(|go| go.agent == agent);
    let go = go.unwrap_or_else(|| panic!("{agent} is not ready: {ready:?}")).clone();
    talk.began(go.task);
    go
}

fn ask(talk: &mut Talk, task: Task, to: &str, seq: u64) {
    assert_eq!(talk.may_ask(task, to), Ok(()), "{to}");
    talk.asked(task, to, seq);
}

fn say(talk: &mut Talk, task: Task, seq: u64) {
    talk.ended(task, End::Said, Some(seq));
}

fn reply(to: &[&str], about: u64) -> Says {
    Says {
        kind: LineKind::Reply,
        to: names(to),
        about: Some(about),
    }
}

const ON_THE_WAY: Says = Says {
    kind: LineKind::Message,
    to: vec![],
    about: None,
};

#[test]
fn each_who_is_called_gets_one_turn() {
    let mut talk = talk(&["a", "b", "c"]);
    assert_eq!(ready(&talk), ["a", "b", "c"]);
    let go = begin(&mut talk, "b");
    assert_eq!(
        (go.cause, go.about.as_slice(), go.request),
        (RoomCause::User, &[1][..], 1)
    );
    assert_eq!(ready(&talk), ["a", "c"]);
    assert_eq!(talk.says(go.task, End::Said), reply(&[], 1));
    say(&mut talk, go.task, 2);
    for agent in ["a", "c"] {
        let go = begin(&mut talk, agent);
        say(&mut talk, go.task, 3);
    }
    assert!(!talk.goes_on() && talk.ready().is_empty());
    assert_eq!(talk.turns(), 3);
}

#[test]
fn an_answer_wakes_who_asked() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    assert_eq!(ready(&talk), ["b"], "also while the one that asks still works");
    assert_eq!(talk.says(a.task, End::Said), ON_THE_WAY);
    say(&mut talk, a.task, 3);
    let b = begin(&mut talk, "b");
    assert_eq!(
        (b.cause, b.about.as_slice(), b.request),
        (RoomCause::Question, &[2][..], 1)
    );
    assert_eq!(talk.says(b.task, End::Said), reply(&["a"], 2));
    say(&mut talk, b.task, 4);
    let a = begin(&mut talk, "a");
    assert_eq!((a.cause, a.about.as_slice()), (RoomCause::Replies, &[4][..]));
    assert_eq!(talk.says(a.task, End::Said), reply(&[], 1));
    say(&mut talk, a.task, 5);
    assert!(!talk.goes_on());
}

#[test]
fn who_asked_two_is_woken_once_by_both() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    ask(&mut talk, a.task, "c", 3);
    say(&mut talk, a.task, 4);
    let (b, c) = (begin(&mut talk, "b"), begin(&mut talk, "c"));
    say(&mut talk, c.task, 5);
    assert!(talk.ready().is_empty(), "one answer is missing");
    say(&mut talk, b.task, 6);
    assert_eq!(begin(&mut talk, "a").about, [5, 6]);
    assert!(talk.ready().is_empty());
}

#[test]
fn an_answer_that_is_faster_than_the_end_of_the_turn_is_not_lost() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    let b = begin(&mut talk, "b");
    say(&mut talk, b.task, 3);
    assert_eq!(talk.says(a.task, End::Said), ON_THE_WAY, "it has not read the answer");
    assert!(talk.ready().is_empty(), "it still works");
    say(&mut talk, a.task, 4);
    assert_eq!(begin(&mut talk, "a").about, [3]);
}

#[test]
fn nobody_asks_back_who_asks_them() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    say(&mut talk, a.task, 3);
    let b = begin(&mut talk, "b");
    assert_eq!(talk.may_ask(b.task, "a"), Err(Cut::Back));
    talk.cut(Cut::Back);
    ask(&mut talk, b.task, "c", 4);
    say(&mut talk, b.task, 5);
    let c = begin(&mut talk, "c");
    say(&mut talk, c.task, 6);
    let b = begin(&mut talk, "b");
    say(&mut talk, b.task, 7);
    let a = begin(&mut talk, "a");
    assert_eq!(a.cause, RoomCause::Replies);
    say(&mut talk, a.task, 8);
    assert!(!talk.goes_on(), "that is no limit, so nobody sums up");
}

#[test]
fn the_same_one_is_asked_three_times() {
    let mut talk = talk(&["a"]);
    let mut a = begin(&mut talk, "a");
    for seq in 0..SAME as u64 {
        ask(&mut talk, a.task, "b", 10 + seq);
        say(&mut talk, a.task, 20 + seq);
        let b = begin(&mut talk, "b");
        say(&mut talk, b.task, 30 + seq);
        a = begin(&mut talk, "a");
    }
    assert_eq!(talk.may_ask(a.task, "b"), Err(Cut::Same));
    assert_eq!(talk.may_ask(a.task, "c"), Ok(()), "another one is not meant");
}

#[test]
fn a_fourth_step_down_is_not_asked() {
    let mut talk = talk(&["a"]);
    let mut seq = 10;
    let mut last = begin(&mut talk, "a");
    for next in ["b", "c", "d"] {
        ask(&mut talk, last.task, next, seq);
        say(&mut talk, last.task, seq + 1);
        last = begin(&mut talk, next);
        seq += 2;
    }
    assert_eq!(talk.may_ask(last.task, "e"), Err(Cut::Deep));
    assert_eq!(talk.may_ask(last.task, "a"), Err(Cut::Deep));
}

#[test]
fn the_twelfth_turn_is_the_last_before_the_summary() {
    let called: Vec<String> = (0..14).map(|n| format!("x{n}")).collect();
    let mut talk = Talk::new(Some("a".into()));
    talk.user(1, &called);
    for seq in 0..TURNS as u64 {
        let go = talk.ready()[0].clone();
        talk.began(go.task);
        if seq + 1 == TURNS as u64 {
            assert_eq!(talk.may_ask(go.task, "b"), Err(Cut::Turns));
            assert_eq!(talk.may_thread(go.task), Err(Cut::Turns));
            assert!(talk.ready().is_empty());
        }
        say(&mut talk, go.task, 10 + seq);
    }
    let [go] = &talk.ready()[..] else {
        panic!("{:?}", talk.ready())
    };
    assert_eq!((go.agent.as_str(), go.cause, go.request), ("a", RoomCause::SumUp, 1));
    let go = go.clone();
    talk.began(go.task);
    assert_eq!(talk.may_ask(go.task, "b"), Err(Cut::SumUp));
    assert_eq!(talk.may_thread(go.task), Err(Cut::SumUp));
    talk.cut(Cut::SumUp);
    assert_eq!(talk.says(go.task, End::Said), reply(&[], 1));
    say(&mut talk, go.task, 40);
    assert!(!talk.goes_on(), "it sums up once");
}

#[test]
fn a_thread_of_an_agent_takes_one_of_the_twelve() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    for _ in 1..TURNS {
        assert_eq!(talk.may_thread(a.task), Ok(()));
        talk.threaded(a.task);
    }
    assert_eq!((talk.turns(), talk.may_thread(a.task)), (TURNS, Err(Cut::Turns)));
    talk.cut(Cut::Turns);
    say(&mut talk, a.task, 2);
    assert_eq!(talk.ready()[0].cause, RoomCause::SumUp);
}

#[test]
fn without_a_cut_nobody_sums_up() {
    let mut talk = talk(&["b"]);
    let b = begin(&mut talk, "b");
    ask(&mut talk, b.task, "c", 2);
    say(&mut talk, b.task, 3);
    let c = begin(&mut talk, "c");
    say(&mut talk, c.task, 4);
    let b = begin(&mut talk, "b");
    say(&mut talk, b.task, 5);
    assert!(!talk.goes_on());
}

#[test]
fn a_failed_answer_wakes_too() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    say(&mut talk, a.task, 3);
    let b = begin(&mut talk, "b");
    ask(&mut talk, b.task, "c", 4);
    // what it waits for does not matter any more
    assert_eq!(talk.says(b.task, End::Failed), reply(&["a"], 2));
    talk.ended(b.task, End::Failed, Some(5));
    let c = begin(&mut talk, "c");
    say(&mut talk, c.task, 6);
    let a = begin(&mut talk, "a");
    assert_eq!(a.about, [5]);
    talk.ended(a.task, End::Stopped, Some(7));
    assert!(!talk.goes_on());
}

#[test]
fn a_new_message_counts_anew_and_leaves_the_work() {
    let mut talk = talk(&["a"]);
    let a = begin(&mut talk, "a");
    for seq in 2..5 {
        ask(&mut talk, a.task, "b", seq);
    }
    talk.cut(talk.may_ask(a.task, "b").unwrap_err());
    talk.user(5, &names(&["a", "c"]));
    assert_eq!(talk.turns(), 0);
    assert_eq!(talk.may_ask(a.task, "b"), Ok(()));
    assert_eq!(
        ready(&talk),
        ["b", "c"],
        "the message to the one that works waits for its end"
    );
    say(&mut talk, a.task, 6);
    let again = begin(&mut talk, "a");
    assert_eq!(
        (again.cause, again.about.as_slice(), again.request),
        (RoomCause::User, &[5][..], 5)
    );
    say(&mut talk, again.task, 7);
    // the first one is still answered
    for seq in 8..11 {
        let b = begin(&mut talk, "b");
        assert_eq!(b.request, 1);
        say(&mut talk, b.task, seq);
    }
    let first = begin(&mut talk, "a");
    assert_eq!((first.about.as_slice(), first.request), (&[8, 9, 10][..], 1));
    assert_eq!(talk.says(first.task, End::Said), reply(&[], 1));
    say(&mut talk, first.task, 11);
    let c = begin(&mut talk, "c");
    say(&mut talk, c.task, 12);
    assert!(!talk.goes_on(), "the cut was one of the message before");
}

#[test]
fn one_agent_does_its_tasks_one_after_another() {
    let mut talk = talk(&["a", "b"]);
    let (a, b) = (begin(&mut talk, "a"), begin(&mut talk, "b"));
    ask(&mut talk, a.task, "c", 2);
    ask(&mut talk, b.task, "c", 3);
    assert_eq!(ready(&talk), ["c"]);
    let first = begin(&mut talk, "c");
    assert!(ready(&talk).is_empty());
    say(&mut talk, first.task, 4);
    assert_eq!(
        (first.about, begin(&mut talk, "c").about),
        (vec![2], vec![3]),
        "the older one first"
    );
}

#[test]
fn a_stopped_room_wakes_nobody() {
    let mut talk = talk(&["a", "d"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    ask(&mut talk, a.task, "c", 3);
    let b = begin(&mut talk, "b");
    talk.cut(Cut::Turns);
    talk.stop();
    assert!(talk.ready().is_empty() && talk.goes_on(), "two still have to stop");
    assert_eq!(talk.says(b.task, End::Stopped), reply(&["a"], 2));
    talk.ended(b.task, End::Stopped, Some(4));
    assert_eq!(talk.says(a.task, End::Stopped), reply(&[], 1));
    talk.ended(a.task, End::Stopped, Some(5));
    assert!(talk.ready().is_empty() && !talk.goes_on());
    talk.user(6, &names(&["a"]));
    assert_eq!(ready(&talk), ["a"]);
}

#[test]
fn an_agent_that_leaves_gives_its_askers_an_answer() {
    let mut talk = talk(&["a", "b"]);
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    say(&mut talk, a.task, 3);
    let left = talk.of("b");
    assert_eq!(left.iter().map(|(_, works)| *works).collect::<Vec<_>>(), [false, false]);
    assert_eq!(talk.says(left[0].0, End::Failed), reply(&[], 1));
    for (task, _) in left {
        talk.ended(task, End::Failed, Some(4));
    }
    assert_eq!(ready(&talk), ["a"]);
    begin(&mut talk, "a");
    talk.user(5, &names(&["b"]));
    begin(&mut talk, "b");
    assert!(talk.of("b")[0].1, "its turn has to be stopped first");
    // another one leads from now on
    talk.leads(None);
    talk.cut(Cut::Turns);
    for agent in ["a", "b"] {
        let task = talk.of(agent)[0].0;
        say(&mut talk, task, 6);
    }
    assert!(!talk.goes_on(), "without a lead nobody sums up");
}

#[test]
fn two_that_ask_each_other_without_end_come_to_one() {
    let mut talk = talk(&["a"]);
    let (mut turns, mut sums) = (0, 0);
    while let Some(go) = talk.ready().first().cloned() {
        turns += 1;
        assert!(turns <= TURNS + 1, "more than 13 turns");
        sums += usize::from(go.cause == RoomCause::SumUp);
        talk.began(go.task);
        let other = if go.agent == "a" { "b" } else { "a" };
        match talk.may_ask(go.task, other) {
            Ok(()) => talk.asked(go.task, other, 100 + turns as u64),
            Err(why) => talk.cut(why),
        }
        say(&mut talk, go.task, 200 + turns as u64);
    }
    assert_eq!(sums, 1);
    assert!(!talk.goes_on());
}

/// Whatever happens in whatever order: a message has at most 13 turns, and the room comes to rest.
#[test]
fn any_order_of_events_ends() {
    let agents = ["a", "b", "c", "d", "e"];
    for seed in 0..1000_u64 {
        let mut dice = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut roll = |n: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % n as u64) as usize
        };
        let mut talk = Talk::new(Some("a".into()));
        let mut seq = 0;
        let mut next = || {
            seq += 1;
            seq
        };
        let (mut works, mut turns, mut messages): (Vec<Go>, usize, usize) = (vec![], 0, 0);
        for step in 0..400 {
            if messages < 3 && (messages == 0 || roll(40) == 0) {
                let called: Vec<&str> = agents.iter().copied().filter(|_| roll(2) == 0).collect();
                talk.user(next(), &names(&called));
                (messages, turns) = (messages + 1, 0);
            } else if roll(150) == 0 {
                talk.stop();
            } else if let Some(go) = (roll(2) == 0)
                .then(|| talk.ready())
                .and_then(|ready| ready.into_iter().next())
            {
                assert!(
                    works.iter().all(|other| other.agent != go.agent),
                    "seed {seed}: two turns of one"
                );
                talk.began(go.task);
                turns += 1;
                assert!(turns <= TURNS + 1, "seed {seed}: turn {turns}");
                works.push(go);
            } else if !works.is_empty() {
                let at = roll(works.len());
                let task = works[at].task;
                if step < 300 && roll(3) > 0 {
                    let to = agents[roll(agents.len())];
                    match talk.may_ask(task, to) {
                        Ok(()) if to != works[at].agent => talk.asked(task, to, next()),
                        Ok(()) => {}
                        Err(why) => talk.cut(why),
                    }
                } else {
                    let end = [End::Said, End::Said, End::Failed, End::Stopped][roll(4)];
                    talk.says(task, end);
                    talk.ended(task, end, Some(next()));
                    works.remove(at);
                }
            }
        }
        for go in works.drain(..) {
            talk.ended(go.task, End::Said, Some(next()));
        }
        let mut left = 0;
        while let Some(go) = talk.ready().into_iter().next() {
            talk.began(go.task);
            talk.ended(go.task, End::Said, Some(next()));
            left += 1;
            assert!(left <= TURNS + 1, "seed {seed}: it goes on for ever");
        }
        assert!(!talk.goes_on(), "seed {seed}: somebody waits for ever");
    }
}

/// `a` has asked `b` and `c`, and sleeps.
fn asks_two(no_reply: NoReply) -> (Talk, Go, Go) {
    let mut talk = Talk::new(Some("a".into()));
    talk.rules(12, no_reply);
    talk.user(1, &names(&["a"]));
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    ask(&mut talk, a.task, "c", 3);
    say(&mut talk, a.task, 4);
    let (b, c) = (begin(&mut talk, "b"), begin(&mut talk, "c"));
    (talk, b, c)
}

fn silent(talk: &Talk) -> Vec<String> {
    talk.silent().into_iter().map(|(_, agent)| agent).collect()
}

#[test]
fn a_room_goes_on_without_who_does_not_answer() {
    let (mut talk, b, c) = asks_two(NoReply::GoOn);
    talk.ended(b.task, End::Failed, Some(5));
    say(&mut talk, c.task, 6);
    assert!(talk.silent().is_empty());
    assert_eq!(begin(&mut talk, "a").about, [5, 6]);
}

#[test]
fn a_room_that_waits_asks_the_user_and_the_others_go_on() {
    let (mut talk, b, c) = asks_two(NoReply::Wait);
    assert!(!talk.rests(), "they work");
    talk.ended(b.task, End::Failed, Some(5));
    assert_eq!(silent(&talk), ["b"]);
    assert!(!talk.rests(), "c works");
    say(&mut talk, c.task, 6);
    assert!(talk.ready().is_empty() && talk.goes_on() && talk.rests(), "a sleeps");
    // it is asked once more, with its question
    let (task, _) = talk.silent()[0].clone();
    talk.answer(task, true);
    let again = begin(&mut talk, "b");
    assert_eq!((again.cause, again.about.as_slice()), (RoomCause::Question, &[2][..]));
    talk.ended(again.task, End::Failed, Some(7));
    assert_eq!(silent(&talk), ["b"]);
    // the one that asked goes on without it, and knows how it ended
    let (task, _) = talk.silent()[0].clone();
    talk.answer(task, false);
    assert!(talk.silent().is_empty());
    assert_eq!(begin(&mut talk, "a").about, [6, 7]);
}

#[test]
fn a_room_tries_once_more_and_then_asks_the_user() {
    let (mut talk, b, _) = asks_two(NoReply::Retry);
    let turns = talk.turns();
    talk.ended(b.task, End::Failed, Some(5));
    assert!(talk.silent().is_empty());
    let again = begin(&mut talk, "b");
    assert_eq!((again.cause, again.about.as_slice()), (RoomCause::Question, &[2][..]));
    assert_eq!(talk.turns(), turns + 1, "it counts");
    talk.ended(again.task, End::Failed, Some(6));
    assert_eq!(silent(&talk), ["b"]);
    // an answer in the second turn is one as any other
    let (mut talk, b, c) = asks_two(NoReply::Retry);
    talk.ended(b.task, End::Failed, Some(5));
    let again = begin(&mut talk, "b");
    say(&mut talk, again.task, 6);
    say(&mut talk, c.task, 7);
    assert_eq!(begin(&mut talk, "a").about, [6, 7]);
}

#[test]
fn nobody_waits_for_who_was_called_by_the_user_or_was_stopped() {
    for no_reply in [NoReply::Retry, NoReply::Wait] {
        let mut talk = Talk::new(Some("a".into()));
        talk.rules(12, no_reply);
        talk.user(1, &names(&["a"]));
        let a = begin(&mut talk, "a");
        talk.ended(a.task, End::Failed, Some(2));
        assert!(!talk.goes_on(), "{no_reply:?}: the room rests");
        let (mut talk, b, c) = asks_two(no_reply);
        talk.ended(b.task, End::Stopped, Some(5));
        say(&mut talk, c.task, 6);
        assert_eq!(begin(&mut talk, "a").about, [5, 6], "{no_reply:?}");
    }
}

#[test]
fn who_waits_for_nobody_any_more_is_not_asked_about() {
    // the one that asked is over
    let mut talk = Talk::new(Some("a".into()));
    talk.rules(12, NoReply::Wait);
    talk.user(1, &names(&["a"]));
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    let b = begin(&mut talk, "b");
    talk.ended(b.task, End::Failed, Some(3));
    assert_eq!(silent(&talk), ["b"]);
    talk.ended(a.task, End::Failed, Some(4));
    assert!(!talk.goes_on());
    // the room is stopped
    let (mut talk, b, c) = asks_two(NoReply::Wait);
    talk.ended(b.task, End::Failed, Some(5));
    say(&mut talk, c.task, 6);
    talk.stop();
    assert!(!talk.goes_on() && talk.silent().is_empty());
    // the user wants no waiting any more
    let (mut talk, b, c) = asks_two(NoReply::Wait);
    talk.ended(b.task, End::Failed, Some(5));
    say(&mut talk, c.task, 6);
    talk.rules(12, NoReply::GoOn);
    assert_eq!(begin(&mut talk, "a").about, [6, 5]);
}

#[test]
fn a_room_has_as_many_turns_as_the_user_has_set() {
    let mut talk = Talk::new(Some("a".into()));
    talk.rules(4, NoReply::Retry);
    talk.user(1, &names(&["a"]));
    let a = begin(&mut talk, "a");
    ask(&mut talk, a.task, "b", 2);
    ask(&mut talk, a.task, "c", 3);
    ask(&mut talk, a.task, "d", 4);
    say(&mut talk, a.task, 5);
    for agent in ["b", "c"] {
        let go = begin(&mut talk, agent);
        say(&mut talk, go.task, 6);
    }
    let d = begin(&mut talk, "d");
    assert_eq!(talk.may_ask(d.task, "c"), Err(Cut::Turns));
    assert_eq!(talk.may_thread(d.task), Err(Cut::Turns));
    talk.ended(d.task, End::Failed, Some(7));
    // no turn is left to try again: the lead sums up
    assert!(talk.silent().is_empty());
    assert_eq!(begin(&mut talk, "a").cause, RoomCause::SumUp);
}

/// Who waits for a turn that there is none for any more would keep the room for ever.
#[test]
fn a_lower_limit_leaves_nobody_behind() {
    // one is silent and waits for the user
    let (mut talk, b, c) = asks_two(NoReply::Wait);
    talk.ended(b.task, End::Failed, Some(5));
    talk.ended(c.task, End::Said, Some(6));
    assert_eq!((silent(&talk), talk.turns()), (names(&["b"]), 3));
    talk.rules(3, NoReply::Wait);
    let sums = begin(&mut talk, "a");
    assert_eq!(sums.cause, RoomCause::SumUp);
    talk.ended(sums.task, End::Said, Some(7));
    assert!(!talk.goes_on());
    // one has not begun yet
    let mut talk = Talk::new(Some("a".into()));
    talk.user(1, &names(&["a", "b"]));
    let a = begin(&mut talk, "a");
    talk.ended(a.task, End::Said, Some(2));
    talk.rules(1, NoReply::GoOn);
    assert_eq!(begin(&mut talk, "a").cause, RoomCause::SumUp);
}
