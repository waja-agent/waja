//! Who may begin a turn now. In a room one works at a time that may change files, and all others that only
//! read. Nothing here touches the system.

use std::collections::{BTreeMap, BTreeSet};

/// A turn that goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seat {
    pub room: String,
    pub agent: String,
    pub chat: String,
    /// Whether it has the files of the room.
    pub writes: bool,
    /// Whether it waits for the user. It takes no place then, but keeps the files.
    pub waits: bool,
    /// Whether the user wrote to it beside the room, which takes no place.
    pub by_user: bool,
}

/// A turn that could begin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
    pub room: String,
    pub agent: String,
    pub chat: String,
    pub writes: bool,
    pub by_user: bool,
}

/// Which of these may begin now. They stand in the order in which they came; `free` is how many places there
/// are beside those of the rounds, and `most` how many turns a room has at the same time.
pub fn plan(seats: &[Seat], wishes: &[Wish], free: usize, most: impl Fn(&str) -> usize) -> Vec<usize> {
    let takes = |seat: &&Seat| !seat.by_user && !seat.waits;
    let mut free = free.saturating_sub(seats.iter().filter(takes).count());
    let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
    for seat in seats.iter().filter(takes) {
        *taken.entry(&seat.room).or_default() += 1;
    }
    let mut busy: BTreeSet<&str> = seats.iter().map(|seat| seat.chat.as_str()).collect();
    let writing = seats.iter().filter(|seat| seat.writes);
    let mut written: BTreeSet<&str> = writing.map(|seat| seat.room.as_str()).collect();
    let mut begin = Vec::new();
    for (at, wish) in wishes.iter().enumerate() {
        if busy.contains(wish.chat.as_str()) {
            continue;
        }
        // nobody behind it gets the files first, also when it has no place yet
        if wish.writes && !written.insert(&wish.room) {
            continue;
        }
        if !wish.by_user {
            let taken = taken.entry(&wish.room).or_default();
            if free == 0 || *taken >= most(&wish.room) {
                continue;
            }
            free -= 1;
            *taken += 1;
        }
        busy.insert(&wish.chat);
        begin.push(at);
    }
    begin
}

/// Who has the files of a room.
pub fn holder<'a>(room: &str, seats: &'a [Seat]) -> Option<&'a Seat> {
    seats.iter().find(|seat| seat.room == room && seat.writes)
}
