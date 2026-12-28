//! Who of those that could work in the rooms may begin now.

use waja_plugins::rooms::places::{Seat, Wish, holder};

fn works(room: &str, agent: &str, writes: bool) -> Seat {
    Seat {
        room: room.into(),
        agent: agent.into(),
        chat: format!("{room}-{agent}"),
        writes,
        waits: false,
        by_user: false,
    }
}

fn wants(room: &str, agent: &str, writes: bool) -> Wish {
    Wish {
        room: room.into(),
        agent: agent.into(),
        chat: format!("{room}-{agent}"),
        writes,
        by_user: false,
    }
}

/// Who may begin when no room has a limit of its own.
fn plan(seats: &[Seat], wishes: &[Wish], free: usize) -> Vec<usize> {
    waja_plugins::rooms::places::plan(seats, wishes, free, |_| usize::MAX)
}

#[test]
fn one_writer_in_a_room_and_any_number_of_readers() {
    let wishes = [wants("r", "a", true), wants("r", "b", true), wants("r", "c", false)];
    assert_eq!(plan(&[], &wishes, 4), [0, 2]);
    // also when who writes works in a thread of the room
    let thread = Seat {
        chat: "thread".into(),
        ..works("r", "c", true)
    };
    assert_eq!(plan(std::slice::from_ref(&thread), &wishes, 4), [2]);
    assert_eq!(holder("r", &[works("r", "b", false), thread.clone()]), Some(&thread));
    assert_eq!(holder("other", &[thread]), None);
}

#[test]
fn a_chat_has_one_turn_at_a_time() {
    let twice = [wants("r", "a", false), wants("r", "a", false)];
    assert_eq!(plan(&[], &twice, 4), [0]);
    assert_eq!(plan(&[works("r", "a", false)], &twice, 4), [] as [usize; 0]);
}

#[test]
fn a_writer_that_waits_for_the_user_keeps_the_files_and_gives_its_place() {
    let waits = Seat {
        waits: true,
        ..works("r", "a", true)
    };
    let wishes = [wants("r", "b", true), wants("r", "c", false)];
    // one place, which the one that waits does not take
    assert_eq!(plan(std::slice::from_ref(&waits), &wishes, 1), [1]);
    assert_eq!(holder("r", std::slice::from_ref(&waits)), Some(&waits));
}

#[test]
fn writers_go_in_the_order_they_came() {
    // the first has no place, and the one behind it, which needs none, does not take the files before it
    let behind = Wish {
        by_user: true,
        ..wants("r", "b", true)
    };
    let wishes = [wants("r", "a", true), behind.clone()];
    assert_eq!(plan(&[], &wishes, 0), [] as [usize; 0]);
    assert_eq!(plan(&[], &wishes, 1), [0]);
    assert_eq!(plan(&[], &[behind, wants("r", "a", true)], 1), [0]);
}

#[test]
fn rooms_do_not_hold_up_each_other() {
    let wishes = [wants("r", "a", true), wants("s", "a", true), wants("s", "b", true)];
    assert_eq!(plan(&[works("r", "b", true)], &wishes, 4), [1]);
}

#[test]
fn four_at_once_with_the_rounds() {
    let wishes: Vec<Wish> = (0..6).map(|n| wants("r", &format!("a{n}"), false)).collect();
    assert_eq!(plan(&[], &wishes, 4), [0, 1, 2, 3]);
    // a round of a schedule and somebody in another room have a place already
    assert_eq!(plan(&[works("s", "x", false)], &wishes, 3), [0, 1]);
    let full: Vec<Seat> = (0..5).map(|n| works("s", &format!("x{n}"), false)).collect();
    assert_eq!(plan(&full, &wishes, 4), [] as [usize; 0]);
}

#[test]
fn what_the_user_writes_in_a_thread_takes_no_place() {
    let own = Wish {
        by_user: true,
        ..wants("r", "a", false)
    };
    assert_eq!(plan(&[], std::slice::from_ref(&own), 0), [0]);
    let seat = Seat {
        by_user: true,
        ..works("r", "b", false)
    };
    assert_eq!(plan(&[seat], &[wants("r", "c", false)], 1), [0]);
    // but it does not write beside another one
    let writes = Wish { writes: true, ..own };
    assert_eq!(plan(&[works("r", "b", true)], &[writes], 4), [] as [usize; 0]);
}

#[test]
fn a_room_has_no_more_at_once_than_the_user_has_set() {
    let plan = |seats: &[Seat], wishes: &[Wish]| {
        waja_plugins::rooms::places::plan(seats, wishes, 4, |room| if room == "r" { 1 } else { 4 })
    };
    let wishes = [wants("r", "a", false), wants("r", "b", false), wants("s", "a", false)];
    assert_eq!(plan(&[], &wishes), [0, 2], "the other room is not held up");
    assert_eq!(plan(&[works("r", "c", false)], &wishes), [2]);
    // who waits for the user takes no place, and neither does what the user writes in a thread
    let waits = Seat {
        waits: true,
        ..works("r", "c", false)
    };
    assert_eq!(plan(&[waits], &wishes), [0, 2]);
    let by_user = Seat {
        by_user: true,
        ..works("r", "c", false)
    };
    assert_eq!(plan(&[by_user], &wishes), [0, 2]);
    let thread = Wish {
        by_user: true,
        ..wants("r", "b", false)
    };
    assert_eq!(plan(&[works("r", "c", false)], &[thread]), [0]);
}
