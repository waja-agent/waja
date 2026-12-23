//! Activity stays in transcript order. A disclosure never replaces the underlying
//! command or its output, and a status comes from tool events, not model prose.
use super::label::{self, Label};
use super::{Chat, El, Ground, Item, Screen, Slot, StepState, el, icons, look, row, small, waits};
use crate::{chat::Items, words};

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

/// Leave the introduction and final answer in the chat. Fold an update only
/// once another tool actually follows it, never while an answer is streaming.
/// On long jobs let the next real update after a batch stand on its own.
pub(super) fn group_end(items: &Items, start: usize, limit: usize) -> usize {
    const BATCH: usize = 8;
    let mut n = start;
    let mut commands = 0;
    while n < limit {
        if n != start && items.activity(items.number(n)).is_some() {
            break;
        }
        match &items[n] {
            Item::Step { .. } => commands += usize::from(!poll(&items[n])),
            Item::Assistant { whole: true, .. }
                if n + 1 < limit
                    && matches!(items[n + 1], Item::Step { .. })
                    && !items.usage.contains_key(&items.number(n))
                    && items.activity(items.number(n + 1)).is_none()
                    && (commands < BATCH || poll(&items[n + 1])) => {}
            _ => break,
        }
        n += 1;
    }
    n
}

/// The line that opens and folds what is below it. [`arrow`] comes at its end.
fn head(on: &Ground, label: &Label, open: bool) -> El {
    row()
        .role("button")
        .expanded(open)
        .focusable(true)
        .hover_group()
        .min_h(32.)
        .max_w_full()
        .items_center()
        .gap(8.)
        .radius(look::radius::CONTROL)
        .child(label.draw(on))
}

/// It comes with the pointer or the keyboard, and stays while the line is open. Where neither can rest
/// on the line, as on a phone, it is always there.
pub(super) fn arrow(on: &Ground, open: bool, touch: bool) -> El {
    rune::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, 12.)
        .color(on.mute)
        .group_opacity(if open || touch { 1. } else { 0. }, 1.)
        .a11y_hidden()
}

pub(super) fn summary(
    on: &Ground,
    id: (Slot, u64),
    items: &[Item],
    seconds: Option<f64>,
    open: bool,
    touch: bool,
) -> El {
    let lang = on.lang;
    let label = match (lang.english(), seconds) {
        (true, Some(s)) => format!("Worked for {}", lang.took(s)),
        (false, Some(s)) => format!("ใช้เวลา {}", lang.took(s)),
        (true, None) => "Work details".into(),
        (false, None) => "รายละเอียดการทำงาน".into(),
    };
    let button = head(on, &Label::counted(label), open)
        .key(format!("work-{}", id.1))
        .on_press(move |s: &mut Screen| {
            if !s.open_activity.remove(&id) {
                s.open_activity.insert(id);
            }
        });
    let button = outcomes(button, on, items, open).child(arrow(on, open, touch));
    el().w_full().items_start().child(button)
}

// Show counts only on the folded level. When expanded, the children explain
// their own outcomes, so a single blocked call never looks like three.
fn outcomes(mut button: El, on: &Ground, items: &[Item], open: bool) -> El {
    if open {
        return button;
    }
    let count = |which| {
        items
            .iter()
            .filter(|item| matches!(item, Item::Step {state, ..} if *state == which))
            .count()
    };
    button = button.flex_wrap();
    for (state, word, colour) in [
        (StepState::Partial, words::STEP_PARTIAL, on.partial()),
        (StepState::Skipped, words::STEP_SKIPPED, on.mute),
        (StepState::Blocked, words::STEP_BLOCKED, on.blocked()),
        (StepState::Stopped, words::STEP_STOPPED, on.mute),
    ] {
        let n = count(state);
        if n != 0 {
            button = button.child(small(format!("{} {n}", on.lang.text(word)), colour));
        }
    }
    let failed = count(StepState::Failed);
    let background = items
        .iter()
        .filter(|item| {
            matches!(item, Item::Step { state: StepState::Open, tool, output, .. }
            if tool != "terminal" || (!foreground(output) && !poll(item)))
        })
        .count();
    if failed != 0 {
        button = button.child(small(on.lang.steps_failed(failed), on.bad));
    }
    if background != 0 {
        button = button.child(small(on.lang.steps_open(background), on.mute));
    }
    button
}

pub(super) fn fold(on: &Ground, chat: &Chat, first: u64, steps: &[Item], open: bool, touch: bool) -> El {
    let id = (chat.slot, first);
    let running = steps.iter().any(|step| {
        matches!(
            step,
            Item::Step {
                state: StepState::Running,
                ..
            }
        ) && !waits(chat, step)
    });
    // one of them can wait for the user while another goes on
    let both = running && steps.iter().any(|step| waits(chat, step));
    let button = head(on, &label::group(on.lang, chat, steps), open)
        .key(format!("tools-{first}"))
        .on_press(move |s: &mut Screen| {
            if !s.unfolded.remove(&id) {
                s.unfolded.insert(id);
            }
        })
        .children(both.then(|| small(on.lang.text(words::STEP_RUNS), on.mute)));
    let button = outcomes(button, on, steps, open).child(arrow(on, open, touch));
    el().w_full().items_start().child(button)
}
