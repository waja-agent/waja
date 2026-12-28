//! The line that opens and folds a group of steps. A disclosure never replaces the underlying command or
//! its output.
//!
//! Adapted from the activity of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::ops::Range;

use super::{Chat, El, Ground, Group, Item, Screen, StepState, el, icons, label, look, question, row, script};
use crate::chat::{Items, Slot};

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

/// It is always there, so that a line is seen to open, and clearer under the pointer and the keyboard.
/// Where neither can rest on the line, as on a phone, it is always clear.
pub(super) fn arrow(on: &Ground, open: bool, touch: bool) -> El {
    let icon = if open { &icons::UNFOLDED } else { &icons::FOLD };
    el().w(16.0)
        .h(24.0)
        .center()
        .child(rune::icon(icon, 14.0).color(on.mute).a11y_hidden())
        .group_opacity(if open || touch { 1.0 } else { 0.6 }, 1.0)
}

/// The step that goes on now, if the model said what it is for. Then the last line of the conversation
/// stands for its group.
pub(super) fn now(chat: &Chat) -> Option<usize> {
    let runs = |item: &Item| {
        matches!(
            item,
            Item::Step {
                state: StepState::Running,
                ..
            }
        )
    };
    let last = chat.items.iter().rposition(runs).filter(|_| chat.works())?;
    (is_step(&chat.items[last]) && chat.items.purpose(last).is_some()).then_some(last)
}

/// The steps of a group before the first one that runs, if any of them is shown.
pub(super) fn before(items: &Items, steps: &Range<usize>) -> Option<Range<usize>> {
    let runs = |n: &usize| {
        matches!(
            items[*n],
            Item::Step {
                state: StepState::Running,
                ..
            }
        )
    };
    let end = steps.clone().find(runs).unwrap_or(steps.end);
    let shown = |n: usize| is_step(&items[n]) && !script::is_hidden(items, n);
    (steps.start..end).any(shown).then_some(steps.start..end)
}

/// Opens a group and folds it. If one call is all that there is in it and the line says what that is for,
/// what it ran and printed opens with it.
pub(super) fn turns(s: &mut Screen, slot: Slot, first: u64, steps: &Range<usize>) {
    let id = (slot, first);
    let opens = !s.unfolded.remove(&id);
    if opens {
        s.unfolded.insert(id);
    }
    let Some(chat) = s
        .shell
        .chat(slot)
        .filter(|chat| chat.items.get(steps.clone()).is_some())
    else {
        return;
    };
    let mut shown = steps
        .clone()
        .filter(|n| is_step(&chat.items[*n]) && !script::is_hidden(&chat.items, *n));
    let (Some(only), None) = (shown.next(), shown.next()) else {
        return;
    };
    if opens && chat.items.purpose(only).is_some() {
        let only = chat.items.number(only);
        s.open_steps.insert((slot, only));
    }
}

/// How much of the line its arrow takes.
const ARROW: f32 = 4.0 + 2.0 + 16.0;

/// `wide` is how wide the conversation is. While the turn may still add to the group, its words change without a
/// jump, unless all is to stand `still`.
pub(super) fn fold(on: &Ground, chat: &Chat, group: &Group, touch: bool, wide: f32, still: bool) -> El {
    let slot = chat.slot;
    let (steps, first, open) = (group.steps.clone(), group.first, group.open);
    let label = label::group(on.lang, chat, group.told.clone());
    let grows = !still && chat.works() && steps.start >= chat.items.turn();
    let arrow = arrow(on, open, touch).ml(2.0);
    row()
        .key(format!("tools-{first}"))
        .role("button")
        .label(label.text())
        .expanded(open)
        .focusable(true)
        .hover_group()
        .w_full()
        .min_w(0.0)
        .min_h(28.0)
        .gap(4.0)
        .items_center()
        .radius(look::radius::SMALL)
        .on_press(move |s: &mut Screen| turns(s, slot, first, &steps))
        .child(label.draw(on, wide - ARROW, grows))
        .child(if grows {
            arrow.key("arrow").ml(2.0 - label::EDGE).animated_changes()
        } else {
            arrow
        })
}
