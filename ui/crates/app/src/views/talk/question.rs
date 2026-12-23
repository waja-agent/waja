//! A question of the model in the conversation. While it is open the panel in place of the field asks it,
//! and nothing of it stands here. Answered, it is a line of its own that starts open, with each question
//! above its answer. Skipped, it is a quiet word at the right.
//!
//! Adapted from the questions of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{Direction, El, col, memo, row, text};
use waja_protocol::Reply;

use super::activity::arrow;
use super::{Chat, Ground, Item, Screen, StepState, look, parts};
use crate::words;

/// The name of the tool that asks.
const TOOL: &str = "ask_user";
const HIGH: f32 = 28.0;

pub(super) fn is_question(item: &Item) -> bool {
    matches!(item, Item::Step { tool, .. } if tool == TOOL)
}

/// Whether the user is still to answer it.
pub(super) fn is_open(item: &Item) -> bool {
    is_question(item) && matches!(item, Item::Step { state, .. } if *state == StepState::Running)
}

/// The line of a question that was answered or skipped. One that went wrong has none: it is told as any
/// other step.
pub(super) fn line(s: &Screen, on: &Ground, key: &str, chat: &Chat, index: usize, touch: bool) -> Option<El> {
    let item = chat.items.get(index).filter(|item| is_question(item))?;
    let Item::Step {
        text: first,
        state: StepState::Ok,
        output,
        ..
    } = item
    else {
        return None;
    };
    let lang = on.lang;
    let answers = match Reply::read(output)? {
        Reply::Answered(answers) => answers,
        Reply::Skipped => {
            let word = parts::line(lang.text(words::QUESTION_SKIPPED), on.faint);
            return Some(row().w_full().h(HIGH).items_center().justify_end().child(word));
        }
    };
    let id = (chat.slot, chat.items.number(index));
    // it starts open: what is kept is that the user folded it
    let open = !s.open_steps.contains(&id);
    let version = (
        (first, output),
        (id, open, touch),
        ([on.ink, on.mute], lang, rune::text::font_epoch()),
    );
    Some(memo(key.to_string(), version, || {
        let title = lang.text(words::QUESTIONS);
        let many = lang.answered_questions(answers.len());
        let head = row()
            .role("button")
            .label(format!("{title} {many}"))
            .expanded(open)
            .focusable(true)
            .hover_group()
            .self_start()
            .h(HIGH)
            .gap(8.0)
            .items_center()
            .radius(look::radius::SMALL)
            .on_press(move |s: &mut Screen| {
                if !s.open_steps.remove(&id) {
                    s.open_steps.insert(id);
                }
            })
            .child(text(title).font(look::medium(look::UI)).color(on.ink))
            .child(parts::line(many, on.mute))
            .child(arrow(on, open, touch));
        let says = |what: String, colour| {
            text(what)
                .font(look::ANSWERED)
                .color(colour)
                .dir(Direction::Auto)
                .wrap_anywhere()
                .w_full()
                .selectable(true)
                .selection_color(on.kit.selection())
        };
        let body = open.then(|| {
            let answers = answers.iter().map(|answer| {
                let asked = Some(&answer.question).filter(|asked| !asked.is_empty());
                // what the user wrote stands behind what the user chose
                let wrote = Some(&answer.text).filter(|wrote| !wrote.is_empty());
                let given: Vec<&str> = answer.selected.iter().chain(wrote).map(String::as_str).collect();
                let given = match given.is_empty() {
                    true => lang.text(words::NO_ANSWER).to_string(),
                    false => given.join(", "),
                };
                col()
                    .w_full()
                    .gap(2.0)
                    .child(says(asked.unwrap_or(first).clone(), on.mute))
                    .child(says(given, on.ink))
            });
            col().w_full().pl(12.0).pt(8.0).pb(4.0).gap(12.0).children(answers)
        });
        col().w_full().child(head).children(body)
    }))
}
