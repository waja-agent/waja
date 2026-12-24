//! The plan of the model as a card: what it is about to do, and a row for each step with how far it is.
//! It stands at the end of the conversation, above what goes on now, for as long as the model works on it.
//! The calls that gave it are no steps beside it.

use std::ops::Range;

use rune::{El, col, el, row};
use waja_protocol::{PlanItem, PlanStatus};

use super::{Ground, Item, StepState, look, parts};
use crate::{chat::Items, words};
use parts::icons;

/// How wide the mark of a step is, and how high a line of its words.
const MARK: f32 = 16.0;
const LINE: f32 = 21.0;

/// Whether a step gave a plan. One that was refused gave none, and is told as any other step.
pub(super) fn is_plan(item: &Item) -> bool {
    use StepState::{Blocked, Failed, Skipped};
    matches!(item, Item::Step { plan: Some(_), state, .. } if !matches!(state, Failed | Blocked | Skipped))
}

/// Where the plan of the turn that goes on was given, which begins at `turn`: from its first call to its
/// last. `None` when nothing of it is still to be done.
pub(super) fn open(items: &Items, turn: usize) -> Option<Range<usize>> {
    let first = turn + items[turn..].iter().position(is_plan)?;
    let last = items.iter().rposition(is_plan)?;
    let plan = first..last + 1;
    let open = |step: &PlanItem| matches!(step.status, PlanStatus::Pending | PlanStatus::InProgress);
    given(items, &plan).1.iter().any(open).then_some(plan)
}

/// What the plan is called, by the last call that says so, and its steps as the last call gave them.
fn given<'a>(items: &'a Items, plan: &Range<usize>) -> (Option<&'a str>, &'a [PlanItem]) {
    let mut calls = items[plan.clone()].iter().rev().filter_map(|item| match item {
        Item::Step { plan: Some(plan), .. } if is_plan(item) => Some(plan),
        _ => None,
    });
    let Some(last) = calls.next() else {
        return (None, &[]);
    };
    let title = last.title.as_deref();
    (
        title.or_else(|| calls.find_map(|plan| plan.title.as_deref())),
        &last.items,
    )
}

pub(super) fn card(on: &Ground, items: &Items, plan: &Range<usize>) -> El {
    let (title, steps) = given(items, plan);
    let title = title.map_or_else(|| on.lang.text(words::PLAN).to_string(), parts::honest);
    let rows = steps.iter().map(|step| {
        let says = parts::honest(&step.text);
        let how = on.lang.text(match step.status {
            PlanStatus::Pending => words::PLAN_PENDING,
            PlanStatus::InProgress => words::STEP_RUNS,
            PlanStatus::Completed => words::STEP_DONE,
            PlanStatus::Cancelled => words::PLAN_CANCELLED,
        });
        let ink = match step.status {
            PlanStatus::InProgress => on.ink,
            PlanStatus::Cancelled => on.faint,
            PlanStatus::Pending | PlanStatus::Completed => on.mute,
        };
        // the mark stands in the middle of the first line
        let mark = el()
            .size(MARK, LINE)
            .center()
            .child(mark(on, step.status))
            .a11y_hidden();
        row()
            .role("listitem")
            .label(format!("{how}: {says}"))
            .w_full()
            .gap(10.)
            .child(mark)
            .child(parts::lines(says, ink).grow(1.).w(0.))
    });
    col()
        .role("list")
        .label(title.clone())
        .w_full()
        .px(12.)
        .py(12.)
        .gap(6.)
        .radius(look::radius::FIELD)
        .border(1., on.border())
        .child(parts::lines(title, on.ink).pb(4.))
        .children(rows)
}

fn mark(on: &Ground, status: PlanStatus) -> El {
    /// A tick on a disc is smaller than one by itself.
    const TICK: f32 = 12.0;
    match status {
        PlanStatus::Completed => el()
            .size(14., 14.)
            .radius(7.)
            .fill(on.mute)
            .center()
            .child(rune::icon(&icons::DONE, TICK).color(on.paper)),
        PlanStatus::InProgress => rune_kit::Spinner::new().size(14.).color(on.ink).build(&on.kit),
        PlanStatus::Pending => rune::icon(&icons::PLAN_PENDING, MARK).color(on.mute),
        PlanStatus::Cancelled => rune::icon(&icons::PLAN_CANCELLED, MARK).color(on.faint),
    }
}
