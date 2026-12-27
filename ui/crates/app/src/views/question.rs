//! A question of `waja`, as the island and the window show it: both say the same, in the same words.

use rune::{El, col, row};

use super::parts::{self, small};
use crate::card::Question;
use crate::look::{self, Ground};
use crate::words;

pub fn head(question: &Question) -> &'static str {
    if matches!(&question.texts[..], [(None, _)]) {
        words::MAY_IT_RUN
    } else {
        words::MAY_IT
    }
}

/// Why it is asked, a line for each reason. A rule is in the words of a file, and shown as honestly as a command.
pub fn reasons(on: &Ground, question: &Question) -> Vec<El> {
    let (ask, why) = (question.ask, question.why(on.lang));
    let line = |(n, says): (usize, String)| parts::told(on, format!("why-{ask}-{n}"), &says, false);
    why.into_iter().enumerate().map(line).collect()
}

/// All that a person decides by: what would run or be typed, whole, where, and why it is asked.
pub fn says(on: &Ground, question: &Question) -> El {
    let lang = on.lang;
    let ask = question.ask;
    let mut all = col().w_full().gap(12.0);
    for (n, (name, says)) in question.texts.iter().enumerate() {
        let text = parts::command_text(on, &format!("command-{ask}-{n}"), says);
        let name = name.as_ref().map(|name| {
            // the maker of an app has named its tools
            parts::lines(parts::honest(lang.text(name)), on.mute).wrap_anywhere()
        });
        all = all.child(col().w_full().gap(4.0).children(name).child(text));
    }
    let fact = |name: &str, says: El| {
        row()
            .key(format!("fact-{name}"))
            .w_full()
            .gap(12.0)
            .child(small(name, on.mute).w(60.0))
            .child(says.grow(1.0).w(0.0))
    };
    let folder = if question.folder.is_empty() {
        small(lang.text(words::FOLDER_UNKNOWN), on.ink)
    } else {
        parts::folder_text(on, &format!("folder-{ask}"), &question.folder)
    };
    let mut facts = col()
        .w_full()
        .gap(2.0)
        .child(fact(lang.text(words::FOLDER), folder))
        .child(fact(
            lang.text(words::WHY),
            col().children(reasons(on, question).into_iter().map(|says| says.font(look::SMALL))),
        ));
    for (n, note) in question.notes.iter().enumerate() {
        let note = fact(lang.text(words::ALSO), small(lang.text(note), on.ink));
        facts = facts.child(note.key(format!("note-{n}")));
    }
    if let Some(title) = &question.title {
        facts = facts.child(fact(lang.text(words::CHAT), small(title, on.ink).truncate()));
    }
    all.child(facts)
}
