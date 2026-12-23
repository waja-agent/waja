//! What the model thought before it answered or used a tool: one line that says so, with the last
//! heading of the thought beside it, and the thought itself below once the line is opened.
//!
//! Adapted from the thoughts of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{El, col, memo, row};

use super::activity::arrow;
use super::{Chat, Ground, Item, Screen, inside, look, parts, said, shallow, shimmer, small};
use crate::words;

/// From so many seconds on the line tells how long it took, also while it is folded.
const LONG: f64 = 10.0;
/// The most characters of a heading.
const HEADING: usize = 120;

/// The last line of a thought that is a heading, which says what it is at.
fn heading(thought: &str) -> Option<String> {
    let words = thought.lines().rev().find_map(|line| {
        let line = line.trim();
        let marks = line.bytes().take_while(|mark| *mark == b'#').count();
        let hashed = (1..=6)
            .contains(&marks)
            .then(|| line[marks..].strip_prefix(' '))
            .flatten();
        let strong = |mark: &str| {
            let words = line.strip_prefix(mark)?.strip_suffix(mark)?;
            (!words.contains(mark)).then_some(words)
        };
        let words = hashed.or_else(|| strong("**")).or_else(|| strong("__"))?;
        let words = words.trim_end_matches('#').replace(['*', '`'], "");
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        (!words.is_empty()).then_some(words)
    })?;
    Some(parts::honest(&words.chars().take(HEADING).collect::<String>()))
}

/// How a thought is drawn: as an `inner` one, which belongs to an open group of steps, how `wide` the
/// conversation is, how `deep` lists may lie in it, whether no pointer can rest on anything (`touch`),
/// and whether nothing may move (`still`).
#[derive(Clone, Copy, PartialEq)]
pub(super) struct How {
    pub inner: bool,
    pub wide: f32,
    pub deep: usize,
    pub touch: bool,
    pub still: bool,
}

pub(super) fn thought(s: &Screen, on: &Ground, key: &str, chat: &Chat, index: usize, how: How) -> Option<El> {
    let lang = on.lang;
    let Item::Thought { text, live, took } = chat.items.get(index)? else {
        return None;
    };
    let id = (chat.slot, chat.items.number(index));
    let live = *live && chat.works();
    let open = s.open_steps.contains(&id);
    let native = s.studio.embedded;
    let version = (
        text,
        (live, open, native, id),
        took.map(f64::to_bits),
        (how.inner, how.touch, how.still, how.wide.to_bits(), how.deep),
        ([on.ink, on.mute], lang, rune::text::font_epoch()),
    );
    let line = memo(key.to_string(), version, || {
        let word = lang.text(if live { words::THINKING } else { words::THOUGHT });
        let about = heading(text).filter(|_| !open);
        let took = took
            .filter(|took| *took >= if open { 1.0 } else { LONG })
            .map(|took| lang.took(took));
        let told = [Some(word), about.as_deref(), took.as_deref()];
        let told = told.into_iter().flatten().collect::<Vec<&str>>().join(" ");
        let word = if live {
            shimmer::words(on, word.into(), look::SMALL, how.wide, how.still)
        } else {
            small(word, on.mute)
        };
        let took = took.map(|took| if open { took } else { format!("· {took}") });
        let head = row()
            .max_w_full()
            .min_h(28.)
            .role("button")
            .label(told)
            .expanded(open)
            .focusable(true)
            .hover_group()
            .radius(look::radius::CONTROL)
            .gap(5.)
            .items_center()
            .on_press(move |s: &mut Screen| {
                if !s.open_steps.remove(&id) {
                    s.open_steps.insert(id);
                }
            })
            .child(word)
            .children(about.map(|about| small(about, on.mute).shrink().truncate()))
            .children(took.map(|took| small(took, on.faint)))
            .child(arrow(on, open, how.touch));
        let body = open.then(|| said(&shallow(text, how.deep), live, native, &on.thought()));
        if how.inner {
            let body = body.map(|body| body.pb(8.));
            return inside(on, col().w_full().items_start().child(head).children(body));
        }
        let body = body.map(|body| inside(on, body.py(4.)).pb(8.));
        col().w_full().items_start().child(head).children(body)
    });
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::heading;

    #[test]
    fn the_last_heading_tells_what_it_is_at() {
        let of = |text: &str| heading(text).unwrap_or_default();
        assert_eq!(
            of("**Look at the folder**\n\nThe user wants a file."),
            "Look at the folder"
        );
        assert_eq!(
            of("## Read `a.rs` ##\nand\n__Then *write* it__\n"),
            "Then *write* it".replace('*', "")
        );
        assert_eq!(of("# One\ntext\n### Two\nmore **strong** words"), "Two");
        for none in [
            "",
            "no heading",
            "#hash",
            "**not whole",
            "**a** and **b**",
            "****",
            "# ",
        ] {
            assert_eq!(heading(none), None, "{none}");
        }
    }

    #[test]
    fn a_heading_is_short() {
        assert_eq!(heading(&format!("# {}", "ก".repeat(500))).unwrap().chars().count(), 120);
    }
}
