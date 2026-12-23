//! The line that opens and folds a group of steps. A disclosure never replaces the underlying command or
//! its output.
//!
//! Adapted from the activity of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::ops::Range;

use super::{Chat, El, Ground, Item, Screen, el, label, look, parts, question, row, script};
use crate::chat::Items;

// A terminal can return control to the model many times during one command.
// Only recognise the terminal's own titles and trailers. This affects the
// summary, never the recorded result or the details of a call.
pub(super) fn poll(item: &Item) -> bool {
    matches!(item, Item::Step { tool, text, output, .. }
        if tool == "terminal" && (text.strip_prefix("Waiting for session ").is_some_and(|id| id.parse::<i64>().is_ok())
            || output.ends_with("\n[Waited for the previous command. It was not started again.]")))
}

pub(super) fn foreground(output: &str) -> bool {
    output.lines().next_back().is_some_and(|last| {
        last.strip_prefix("[To wait without restarting this command, call terminal with {\"session\":")
            .and_then(|s| s.strip_suffix("} only.]"))
            .is_some_and(|id| id.parse::<i64>().is_ok())
    })
}

/// Work that another agent does. It stands by itself, and never in a group.
pub(super) fn is_agent(item: &Item) -> bool {
    matches!(item, Item::Step { tool, .. } if tool == "delegate" || tool == "delegate_many")
}

/// The steps from `start` on that stand together, with the thoughts between them. What the model says
/// or asks ends a group. The thoughts that a turn ends on while it `works` stand by themselves, as the model may
/// still be at the last one; and a run of thoughts alone is no group. A group may hold steps that are
/// hidden, but never those alone.
pub(super) fn group(items: &Items, start: usize, works: bool) -> Option<Range<usize>> {
    let of = |item: &Item| matches!(item, Item::Thought { .. }) || is_step(item);
    let shown = |n: usize| is_step(&items[n]) && !script::is_hidden(items, n);
    let mut end = start + items[start..].iter().take_while(|item| of(item)).count();
    if works && end == items.len() {
        end -= (start..end).rev().take_while(|n| !shown(*n)).count();
    }
    (start..end).any(shown).then_some(start..end)
}

fn is_step(item: &Item) -> bool {
    matches!(item, Item::Step { .. }) && !is_agent(item) && !question::is_question(item)
}

/// It comes with the pointer or the keyboard, and stays while the line is open. Where neither can rest
/// on the line, as on a phone, it is always there.
pub(super) fn arrow(on: &Ground, open: bool, touch: bool) -> El {
    el().w(16.0)
        .h(24.0)
        .center()
        .child(parts::arrow(on, open))
        .group_opacity(if open || touch { 1.0 } else { 0.0 }, 1.0)
}

/// How much of the line its arrow takes.
const ARROW: f32 = 4.0 + 2.0 + 16.0;

/// `wide` is how wide the conversation is.
pub(super) fn fold(
    on: &Ground,
    chat: &Chat,
    first: u64,
    steps: Range<usize>,
    open: bool,
    touch: bool,
    wide: f32,
) -> El {
    let id = (chat.slot, first);
    let label = label::group(on.lang, chat, steps);
    row()
        .key(format!("tools-{first}"))
        .role("button")
        .label(label.text())
        .expanded(open)
        .focusable(true)
        .hover_group()
        .w_full()
        .min_w(0.0)
        .h(28.0)
        .gap(4.0)
        .items_center()
        .radius(look::radius::SMALL)
        .on_press(move |s: &mut Screen| {
            if !s.unfolded.remove(&id) {
                s.unfolded.insert(id);
            }
        })
        .child(label.draw(on, wide - ARROW))
        .child(arrow(on, open, touch).ml(2.0))
}
