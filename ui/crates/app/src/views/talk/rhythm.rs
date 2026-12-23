//! The room between the rows of a conversation, by who did what: what the user said stands apart, and
//! what Waja said and did reads as one stretch. The room is measured between what is seen, a line of
//! words or the edge of a card, and not between the boxes of the rows.
//!
//! Adapted from the timeline of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

/// Between two pieces of an answer, and between messages of the user that do not belong together.
const S: f32 = 16.0;
/// Between the words of an answer and what was done, and between two lines about that.
const M: f32 = 20.0;
/// Around what the user said, and around what happened to the chat itself.
pub(super) const L: f32 = 32.0;
/// Between messages of the user that came one after the other.
const JOINED: f32 = 4.0;

/// How far the letters stand from the edge of their row: in a line of an answer, and in a line that
/// can be pressed, which is 28 points high.
const IN_WORDS: f32 = 2.7;
const IN_LINE: f32 = 6.0;

/// The buttons below an answer: how high they are, how far below its words, and how far below code that
/// ends it, whose own button they would seem to be.
pub(super) const FOOT: f32 = 20.0;
pub(super) const TO_FOOT: f32 = 8.0;
pub(super) const TO_FOOT_OF_CODE: f32 = 24.0;
/// The buttons below what the user said take the room up to the next row, but for that in a line.
pub(super) const SAID_FOOT: f32 = L - IN_LINE;

/// What stays free below the last row, where the way to the end of the conversation can stand.
pub(super) const END: f32 = 54.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// What the user said, in its bubble. The last one of some that are `joined` has room for its
    /// buttons below it, which is all the room there is to the next row.
    User { joined: bool, foot: bool },
    /// An answer, and whether its buttons are below it. They end the turn, so all of the room to what
    /// the user says next is below them.
    Words { foot: bool },
    /// A line about what was done.
    Line,
    /// A line inside an open group. The thread at its side goes on to the next one.
    Inside,
    /// What happened to the chat itself.
    Event,
    /// A card that asks or tells something.
    Card,
}

impl Kind {
    fn above(self) -> f32 {
        match self {
            Kind::User { .. } | Kind::Card => 0.0,
            Kind::Words { .. } => IN_WORDS,
            Kind::Line | Kind::Inside | Kind::Event => IN_LINE,
        }
    }

    fn below(self) -> f32 {
        match self {
            Kind::User { foot: true, .. } => SAID_FOOT,
            Kind::Words { foot: true } => 0.0,
            _ => self.above(),
        }
    }
}

/// The room above a row, which belongs to it, so that a row that comes moves none of those before it.
/// `opened` tells that the row before is the head of the group that this one is in.
pub(super) fn gap(before: Option<Kind>, row: Kind, opened: bool) -> f32 {
    let Some(before) = before else { return 0.0 };
    let words = |kind| matches!(kind, Kind::Words { .. });
    let room = match (before, row) {
        (Kind::Inside, Kind::Inside) => return 0.0,
        (Kind::Line, Kind::Inside) if opened => return 0.0,
        (Kind::User { .. }, Kind::User { joined: true, .. }) => JOINED,
        (Kind::User { .. }, Kind::User { .. }) => S,
        (Kind::User { .. } | Kind::Event, _) | (_, Kind::User { .. } | Kind::Event) => L,
        (a, b) if words(a) && words(b) => S,
        _ => M,
    };
    (room - before.below() - row.above()).max(0.0)
}

/// The room below the last row, besides [`END`]: the buttons of an answer are as far from the field as
/// its words would be from more words, and a line that tells what goes on stands closer to it.
pub(super) fn end(last: Kind) -> f32 {
    match last {
        Kind::Words { foot: true } => 14.0,
        Kind::Line => 3.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: Kind = Kind::User {
        joined: false,
        foot: false,
    };
    const WORDS: Kind = Kind::Words { foot: false };

    #[test]
    fn the_room_is_measured_between_what_is_seen() {
        assert_eq!(gap(None, USER, false), 0.0, "the first row has none");
        assert_eq!(gap(Some(USER), Kind::Line, false) + IN_LINE, L);
        assert_eq!(gap(Some(WORDS), Kind::Line, false) + IN_WORDS + IN_LINE, M);
        assert_eq!(gap(Some(Kind::Line), Kind::Line, false) + 2.0 * IN_LINE, M);
        assert_eq!(gap(Some(WORDS), WORDS, false) + 2.0 * IN_WORDS, S);
    }

    #[test]
    fn the_thread_of_an_open_group_has_no_gap() {
        assert_eq!(gap(Some(Kind::Line), Kind::Inside, true), 0.0);
        assert_eq!(gap(Some(Kind::Inside), Kind::Inside, false), 0.0);
    }

    #[test]
    fn messages_that_follow_each_other_stand_close() {
        let joined = Kind::User {
            joined: true,
            foot: true,
        };
        assert_eq!(gap(Some(USER), joined, false), JOINED);
        assert_eq!(gap(Some(USER), USER, false), S);
    }

    #[test]
    fn the_buttons_of_a_message_stand_in_the_room_below_it() {
        let said = Kind::User {
            joined: false,
            foot: true,
        };
        assert_eq!(SAID_FOOT + gap(Some(said), Kind::Line, false) + IN_LINE, L);
        assert_eq!(SAID_FOOT + gap(Some(said), WORDS, false) + IN_WORDS, L);
    }

    #[test]
    fn the_buttons_of_an_answer_have_all_the_room_below_them() {
        assert_eq!(gap(Some(Kind::Words { foot: true }), USER, false), L);
    }
}
