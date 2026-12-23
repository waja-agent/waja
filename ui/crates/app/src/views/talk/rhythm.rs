//! The room between the rows of a conversation, by who did what: what the user said stands apart, and
//! what Waja said and did reads as one stretch. The room is measured between what is seen, a line of
//! words or the edge of a card, and not between the boxes of the rows.
//!
//! Adapted from the timeline of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

/// Between two of the same kind.
const S: f32 = 16.0;
/// Between the words of an answer and what was done.
const M: f32 = 20.0;
/// Around what the user said, and around what happened to the chat itself.
const L: f32 = 32.0;

/// How far the letters stand from the edge of their row: in a line of an answer, and in a line that
/// can be pressed, which is 32 points high.
const IN_WORDS: f32 = 2.5;
const IN_LINE: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// What the user said, in its bubble.
    User,
    /// An answer, and whether the line about its use is below it.
    Words { used: bool },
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
            Kind::User | Kind::Card => 0.0,
            Kind::Words { .. } | Kind::Event => IN_WORDS,
            Kind::Line | Kind::Inside => IN_LINE,
        }
    }

    fn below(self) -> f32 {
        match self {
            Kind::Words { used: true } => IN_LINE,
            _ => self.above(),
        }
    }
}

/// The room above a row, which belongs to it, so that a row that comes moves none of those before it.
/// `opened` tells that the row before is the head of the group that this one is in.
pub(super) fn gap(before: Option<Kind>, row: Kind, opened: bool) -> f32 {
    let Some(before) = before else { return 0.0 };
    let words = |kind| matches!(kind, Kind::Words { .. });
    let line = |kind| matches!(kind, Kind::Line | Kind::Inside);
    let room = match (before, row) {
        (Kind::Inside, Kind::Inside) => return 0.0,
        (Kind::Line, Kind::Inside) if opened => return 0.0,
        (Kind::User | Kind::Event, _) | (_, Kind::User | Kind::Event) => L,
        (a, b) if words(a) && words(b) || line(a) && line(b) => S,
        _ => M,
    };
    (room - before.below() - row.above()).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_is_measured_between_what_is_seen() {
        let words = Kind::Words { used: false };
        assert_eq!(gap(None, Kind::User, false), 0.0, "the first row has none");
        assert_eq!(gap(Some(Kind::User), Kind::Line, false) + IN_LINE, L);
        assert_eq!(gap(Some(words), Kind::Line, false) + IN_WORDS + IN_LINE, M);
        assert_eq!(gap(Some(Kind::Line), Kind::Line, false) + 2.0 * IN_LINE, S);
        assert_eq!(gap(Some(words), words, false) + 2.0 * IN_WORDS, S);
    }

    #[test]
    fn the_thread_of_an_open_group_has_no_gap() {
        assert_eq!(gap(Some(Kind::Line), Kind::Inside, true), 0.0);
        assert_eq!(gap(Some(Kind::Inside), Kind::Inside, false), 0.0);
    }

    #[test]
    fn the_line_about_the_use_is_part_of_its_answer() {
        let used = gap(Some(Kind::Words { used: true }), Kind::User, false);
        assert_eq!(used + IN_LINE, L);
    }
}
