//! A script of the model in the conversation. What it called stands there as if the model had called it
//! itself, and nothing of the script does. One that called nothing, or more than there is room for, is a
//! line of its own that counts its calls; and one that went wrong stands ahead of them. A call that it
//! repeats, as in a loop, is one line that counts how often.
//!
//! Adapted from the scripts of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use super::{Item, StepState, activity, label, plan, question};
use crate::{chat::Items, language::Language};

/// The name of the tool that runs a script.
pub(super) const TOOL: &str = "execute";
/// What a script does among the tools themselves: it looks for some, or takes in those of a server.
pub(super) const SEARCH: &str = "search_tools";
pub(super) const LOAD: &str = "load_tools";
/// The most calls of a script that stand in the conversation themselves.
const MOST: usize = 10;

/// Whether what a script called stands there in its place.
fn is_open(calls: usize) -> bool {
    (1..=MOST).contains(&calls)
}

fn went_wrong(state: StepState) -> bool {
    matches!(
        state,
        StepState::Failed | StepState::Partial | StepState::Blocked | StepState::Skipped
    )
}

/// Whether nothing of a step stands in the conversation: a script whose calls do, a call that its script
/// or the call before it counts, one by which a search is done, or one that gave a plan.
pub(super) fn is_hidden(items: &Items, n: usize) -> bool {
    match &items[n] {
        // the card of the plan tells it
        item if plan::is_plan(item) => true,
        Item::Step { tool, state, calls, .. } if tool == TOOL => is_open(*calls) && !went_wrong(*state),
        // the user is asked, and another agent works, whoever called for it
        item if question::is_question(item) => false,
        Item::Step { again: true, .. } => true,
        item if activity::is_agent(item) => false,
        _ => matches!(items.script(n), Some(Item::Step { tool, calls, .. }) if tool != TOOL || !is_open(*calls)),
    }
}

/// Whether a step is a script that went wrong and whose calls stand below it. It is no work beside theirs.
pub(super) fn tells_of_its_calls(item: &Item) -> bool {
    matches!(item, Item::Step { tool, calls, .. } if tool == TOOL && is_open(*calls))
}

/// How much a script called, if that does not stand in the conversation itself.
pub(super) fn counts(lang: Language, items: &Items, n: usize) -> Option<String> {
    match &items[n] {
        Item::Step { tool, calls, .. } if tool == TOOL && *calls > MOST => {}
        _ => return None,
    }
    let script = items.number(n);
    let calls = (n + 1..items.len()).filter(|call| items.script_number(*call) == Some(script));
    Some(label::calls(lang, calls.map(|call| &items[call])))
}

/// What one line tells of a call and of those that only repeat it: how many they are, how they stand, and
/// the one whose result is shown. They go on while one of them does. Else they stand as the last one does
/// that was not stopped.
pub(super) fn joined(items: &Items, n: usize) -> (usize, StepState, &Item) {
    let state = |item: &Item| match item {
        Item::Step { state, .. } => *state,
        _ => StepState::Unknown,
    };
    let first = &items[n];
    items
        .repeats(n)
        .fold((1, state(first), first), |(times, now, shown), item| {
            let (now, shown) = match (now, state(item)) {
                (StepState::Running, StepState::Running | StepState::Stopped) => (now, shown),
                (StepState::Running, _) => (now, item),
                (_, StepState::Running) => (StepState::Running, shown),
                (_, StepState::Stopped) => (now, shown),
                (_, ended) => (ended, item),
            };
            (times + 1, now, shown)
        })
}
