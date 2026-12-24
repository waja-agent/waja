//! What the model thought before it answered or used a tool: one line that says so, with the last
//! heading of the thought beside it, and the thought itself below once the line is opened.
//!
//! Adapted from the thoughts of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{El, col, memo, row};

use super::activity::arrow;
use super::{
    Chat, Ground, Item, Screen, inside, look, parts, said, shallow, shimmer, thread, turns, worked_for, written,
};
use crate::words;

/// From so many seconds on the line tells how long it took, also while it is folded.
const LONG: u64 = 10;
/// The room between the parts of the line.
const BESIDE: f32 = 6.0;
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

/// How a thought is drawn: in which open group of steps it stands (`inner`), if in one, how `wide` the
/// conversation is, how `deep` lists may lie in it, whether no pointer can rest on anything (`touch`),
/// whether nothing may move (`still`), and whether the line is the last one, which tells what goes on
/// (`now`), with how many seconds the turn has taken.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct How {
    pub inner: Option<u64>,
    pub wide: f32,
    pub deep: usize,
    pub touch: bool,
    pub still: bool,
    pub now: Option<Option<u64>>,
}

pub(super) fn thought(s: &Screen, on: &Ground, key: &str, chat: &Chat, index: usize, how: How) -> Option<El> {
    let lang = on.lang;
    let Item::Thought { text, live, took } = chat.items.get(index)? else {
        return None;
    };
    let number = chat.items.number(index);
    let id = (chat.slot, number);
    let live = *live && chat.works();
    let open = s.open_steps.contains(&id);
    let native = s.studio.embedded;
    let version = (
        text,
        (live, open, native, id),
        took.map(f64::to_bits),
        (how.inner, how.touch, how.still, how.wide.to_bits(), how.deep, how.now),
        ([on.ink, on.mute], lang, rune::text::font_epoch()),
    );
    let line = memo(key.to_string(), version, || {
        let word = lang.text(if live { words::THINKING } else { words::THOUGHT });
        let about = heading(text).filter(|_| !open);
        let took = took
            .filter(|took| *took >= 1.0)
            .map(|took| took.min(1e9).round() as u64)
            .filter(|took| open || *took >= LONG)
            .map(|took| lang.lasted(took));
        let told = [Some(word), about.as_deref(), took.as_deref()];
        let told = told.into_iter().flatten().collect::<Vec<&str>>().join(" ");
        let word = if live {
            shimmer::words(on, word.into(), look::UI, how.wide, how.still)
        } else {
            parts::line(word, on.mute)
        };
        let took = took.map(|took| match about {
            None => parts::line(took, on.mute),
            Some(_) => parts::line(format!("· {took}"), on.faint),
        });
        let about = about.map(|about| parts::line(about, on.mute).shrink().min_w(0.0).truncate_fade());
        let head = row()
            .max_w_full()
            .h(28.)
            .role("button")
            .label(told)
            .expanded(open)
            .focusable(true)
            .hover_group()
            .radius(look::radius::SMALL)
            .items_center()
            .on_press(move |s: &mut Screen| {
                if !s.open_steps.remove(&id) {
                    s.open_steps.insert(id);
                }
            })
            .children(how.now.map(|_| turns(on).mr(8.)))
            .child(word)
            .children(about.map(|about| about.ml(BESIDE)))
            .children(took.map(|took| took.ml(BESIDE)))
            .children(how.now.flatten().map(|worked| worked_for(on, worked).ml(8.)))
            .child(arrow(on, open, how.touch).ml(BESIDE));
        let body = open.then(|| said(written(&shallow(text, how.deep), live, native), &on.thought()));
        if let Some(group) = how.inner {
            let body = body.map(|body| body.pt(8.).pb(6.));
            return inside(on, group, col().w_full().items_start().child(head).children(body));
        }
        // the thread at its side begins below the line, and ends with the words
        let body = body.map(|body| {
            let body = inside(on, number, body).pt(4.);
            col().w_full().pb(6.).child(body)
        });
        let whole = col().w_full().items_start().child(head).children(body);
        whole.hover_group_shared(thread(number))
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
