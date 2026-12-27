//! What stands in the place of the field while Waja waits for the user: the buttons there, and the card
//! that asks for a permission. The page of all that waits shows the same card.
//!
//! Adapted from the docks of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{Color, El, Live, ScrollSpec, Shadow, Spring, SpringPair, Transition, Tx, col, el, icon, row, text};
use rune_kit::{Placement, ScrollBar};
use waja_protocol::Allow;

use super::composer::{self, Menu};
use super::parts::{self, icons};
use super::question;
use super::still::{self, Place};
use super::window::Screen;
use crate::card::{self, Question};
use crate::chat::Chat;
use crate::look::{self, Ground, Look, radius};
use crate::shell::{Action, Page};
use crate::words;

/// The card that asks for a permission in a chat. It has the keyboard when the field had it: no key can
/// answer from there.
pub(super) const CARD: &str = "permission-card";

/// The key of the place at the end of a chat, where the field is or what stands there instead.
pub(super) const PLACE: &str = "write";

/// The highest the details of a request get before they scroll, and that as a part of the window.
const DETAILS: f32 = 240.0;
const PART: f32 = 0.4;

/// How what comes here rises and fades in, and what goes fades out, in points and seconds.
const RISES: f32 = 6.0;
const COMES: f32 = 0.4;
const GOES: f32 = 0.15;

pub(super) fn comes(still: bool) -> Transition {
    if still {
        return Transition::none();
    }
    let enter = Transition::offset(0.0, RISES).combined(Transition::opacity());
    Transition::asymmetric(enter, Transition::opacity())
        .springs(SpringPair::new(Spring::new(COMES, 0.0), Spring::new(GOES, 0.0)))
}

/// How a button looks: the one that is meant to be pressed, and the others.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fill {
    Neutral,
    Submit,
}

/// A shadow at its place, or inside of its box.
fn shade(y: f32, blur: f32, color: Color, inset: bool) -> Shadow {
    Shadow {
        y,
        blur,
        color,
        inset,
        ..Shadow::default()
    }
}

/// A line around a box, half a point thick.
pub(super) fn ring(color: Color, inset: bool) -> Shadow {
    Shadow {
        spread: 0.5,
        color,
        inset,
        ..Shadow::default()
    }
}

/// One that is not `live` takes no press.
pub(super) fn button(on: &Ground, fill: Fill, name: &str, live: bool) -> El {
    let dark = on.kit.dark;
    let (black, white) = (|a| Color::BLACK.alpha(a), |a| Color::WHITE.alpha(a));
    let (plate, ink) = match fill {
        Fill::Neutral if dark => (look::over(on.first(), Color::WHITE, 0.06), on.ink),
        Fill::Neutral => (on.base(), on.ink),
        Fill::Submit => on.plate(),
    };
    let button = row()
        .role("button")
        .label(name.to_string())
        .h(28.0)
        .px(12.0)
        .gap(6.0)
        .items_center()
        .radius(radius::CONTROL)
        .fill(plate)
        .child(text(name).font(look::PRESS).color(ink));
    let (hover, press) = match fill {
        Fill::Neutral => (on.hover(), on.press()),
        Fill::Submit if dark => (black(0.08), black(0.4)),
        Fill::Submit => (white(0.12), white(0.24)),
    };
    let button = if live {
        button
            .focusable(true)
            .tab_always(true)
            .focus_ring(2.0, 2.0, on.focus())
            .hover(hover)
            .press(press)
    } else {
        button
            .opacity(if fill == Fill::Submit { 0.4 } else { 0.5 })
            .disabled(true)
            .focusable(false)
    };
    let shades = match (fill, dark) {
        (Fill::Neutral, true) => vec![
            shade(1.0, 2.0, black(0.4), false),
            ring(white(0.2), false),
            shade(-0.5, 0.0, white(0.1), false),
        ],
        (Fill::Neutral, false) => vec![shade(1.0, 1.5, black(0.1), false), ring(black(0.14), false)],
        (Fill::Submit, true) => vec![
            shade(1.0, 2.0, black(0.4), false),
            ring(white(0.4), false),
            shade(-0.5, 0.0, white(0.3), false),
        ],
        (Fill::Submit, false) => vec![
            shade(1.0, 1.5, black(0.2), false),
            ring(on.icon(), false),
            shade(1.0, 2.0, white(0.14), true),
            shade(-1.0, 2.0, black(0.06), true),
        ],
    };
    let button = if fill == Fill::Submit {
        button.gradient(white(if dark { 0.6 } else { 0.2 }), white(0.0))
    } else {
        button
    };
    shades.into_iter().fold(button, El::box_shadow)
}

/// What a request stands on. [`Ground::raised`] gives it its shadow.
pub(super) fn card(on: &Ground) -> El {
    col()
        .w_full()
        .padding(12.0)
        .gap(10.0)
        .radius(radius::ROW)
        .fill(on.paper)
        .box_shadow(ring(on.base(), false))
}

/// The room that whatever stands here has in a chat.
pub(super) fn stands(what: El) -> El {
    col().key(PLACE).w_full().px(12.0).pt(8.0).pb(12.0).child(what)
}

/// The request of a chat that waits longest, in the place of its field. The others come one after the
/// other.
pub(super) fn of(s: &Screen, look: &Look, chat: &Chat, high: f32) -> Option<El> {
    let first = chat.asks.first()?;
    let question = card::question(s.shell.settings().language, chat, first.id, &s.home, false)?;
    let card = permission(s, look, &question, chat.asks.len(), high, None);
    // only the window gives it the keyboard
    let card = card.key(CARD).focusable(true).tab_index(-1).no_focus_ring();
    Some(card.transition(comes(s.reduced.get())))
}

/// A request with its buttons, of `total` that wait. `within` is the place of what it scrolls in.
pub(super) fn permission(
    s: &Screen,
    look: &Look,
    question: &Question,
    total: usize,
    high: f32,
    within: Option<&Live<Place>>,
) -> El {
    let on = &look.write;
    let lang = on.lang;
    // Once Stop is requested, a request can no longer be answered. It stays readable until the work has
    // stopped.
    let stopping = !question.open && question.answered.is_none();
    let head = if stopping {
        words::STOPS
    } else {
        question::head(question)
    };
    let prompt = row()
        .grow(1.0)
        .min_w(156.0)
        .gap(8.0)
        .items_center()
        .child(
            el().size(20.0, 20.0)
                .center()
                .child(icon(&icons::WARNING, 16.0).color(on.warning()).a11y_hidden()),
        )
        .child(
            text(lang.text(head))
                .font(look::SLASH)
                .color(on.mute)
                .shrink()
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .children((total > 1).then(|| text(lang.one_of(total)).font(look::COUNT).color(on.mute)));
    let answers = row()
        .gap(8.0)
        .flex_wrap()
        .justify_end()
        .child(answer(s, on, question, Allow::No, within))
        .child(approve(s, on, question, within));
    let footer = row()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap(8.0)
        .items_center()
        .child(prompt)
        .children((!stopping).then_some(answers));
    let given = question.answered.map(|allow| lang.answered(lang.text(name(allow))));
    let card = card(on)
        .role("region")
        .label(format!("{}: {}", lang.text(words::NEEDS_YOU), lang.text(head)))
        .description(given.unwrap_or_else(|| parts::honest(&question.why(lang).join(". "))))
        .child(details(on, question, (high * PART).min(DETAILS)))
        .child(footer);
    on.raised(card)
}

fn name(allow: Allow) -> &'static str {
    match allow {
        Allow::Once => words::ALLOW_ONCE,
        Allow::Turn => words::ALLOW_TURN,
        Allow::No => words::REFUSE,
    }
}

fn key(allow: Allow, ask: u64) -> String {
    let what = match allow {
        Allow::Once => "once",
        Allow::Turn => "whole-turn",
        Allow::No => "refuse",
    };
    format!("{what}-{ask}")
}

/// What an answer does, if the press on it is meant.
fn answers(question: &Question, allow: Allow) -> impl Fn(&mut Screen, &mut Tx) + 'static {
    let (slot, ask, own) = (question.slot, question.ask, key(allow, question.ask));
    move |s: &mut Screen, tx: &mut Tx| {
        if s.is_meant(&own, tx) {
            s.studio.composer = None;
            s.act(Action::Answer { slot, ask, allow }, tx);
            s.leaves_button(tx);
        }
    }
}

fn answer(s: &Screen, on: &Ground, question: &Question, allow: Allow, within: Option<&Live<Place>>) -> El {
    let fill = if allow == Allow::No {
        Fill::Neutral
    } else {
        Fill::Submit
    };
    let button = button(on, fill, on.lang.text(name(allow)), question.open).on_press(answers(question, allow));
    s.careful(button, &key(allow, question.ask), within)
}

/// The key of the button beside it that opens the list of the other ways to say yes, and of that list.
fn others(ask: u64) -> String {
    format!("allow-{ask}")
}

/// To say yes. Where that can be for more than once, a list beside it has the other way: it is far wider,
/// so it is never the first one.
fn approve(s: &Screen, on: &Ground, question: &Question, within: Option<&Live<Place>>) -> El {
    let once = answer(s, on, question, Allow::Once, within);
    if !question.whole_turn {
        return once;
    }
    let (ask, open) = (question.ask, s.studio.composer == Some(Menu::Allow(question.ask)));
    let (plate, ink) = on.plate();
    let round = radius::CONTROL;
    let arrow = el()
        .size(28.0, 28.0)
        .center()
        .role("button")
        .label(on.lang.text(words::ALLOW_OTHERS))
        .expanded(open)
        .fill(plate)
        .corners([0.0, round, round, 0.0])
        .child(icon(&icons::UNFOLDED, 14.0).color(ink).a11y_hidden());
    let arrow = if question.open {
        let shade = if on.kit.dark {
            (Color::BLACK.alpha(0.24), Color::BLACK.alpha(0.4))
        } else {
            (Color::WHITE.alpha(0.12), Color::WHITE.alpha(0.24))
        };
        arrow
            .focusable(true)
            .tab_always(true)
            .focus_ring(2.0, -2.0, on.focus())
            .hover(shade.0)
            .press(shade.1)
            .on_press(move |s: &mut Screen| composer::toggle(s, Menu::Allow(ask)))
    } else {
        arrow.disabled(true).focusable(false).opacity(0.4)
    };
    row()
        .child(once.corners([round, 0.0, 0.0, round]).focus_ring(2.0, -2.0, on.focus()))
        .child(el().size(1.0, 28.0).fill(ink.alpha(0.22)))
        .child(rune_kit::Menu::new(others(ask)).trigger(arrow).build_trigger(&on.kit))
}

/// The list of the other ways to say yes.
pub(super) fn overlay(s: &Screen, on: &Ground, ask: u64, over: &mut Vec<El>) {
    let lang = on.lang;
    let mut chats = s.shell.chats().iter();
    let Some(question) = chats
        .find(|chat| chat.asks.iter().any(|one| one.id == ask))
        .and_then(|chat| card::question(lang, chat, ask, &s.home, false))
        .filter(|question| question.open && question.whole_turn)
    else {
        return;
    };
    let turn = super::permissions::choice(on, true)
        .role("menuitem")
        .label(lang.text(words::ALLOW_TURN))
        .child(parts::line(lang.text(words::ALLOW_TURN), on.ink))
        .on_press(answers(&question, Allow::Turn));
    // what lies over the window hears its presses itself
    let turn = still::hears_keys::<Screen>(still::hears::<Screen>(s.careful(turn, &key(Allow::Turn, ask), None)));
    rune_kit::Menu::new(others(ask))
        .open(true)
        .label(lang.text(words::ALLOW_OTHERS))
        .placement(Placement::TopEnd)
        .gutter(6.0)
        .on_close(|s: &mut Screen| s.studio.composer = None)
        .custom(turn)
        .build_overlay(&on.kit, over);
}

/// Whether a button lies in that list, so that the list does not cover it.
pub(super) fn in_list(key: &str) -> bool {
    key.starts_with("whole-turn-")
}

/// All that a person decides by, as [`question::says`] tells it on the island: why it is asked, and what
/// would run or be typed, whole, and where.
fn details(on: &Ground, question: &Question, high: f32) -> El {
    let lang = on.lang;
    let ask = question.ask;
    let says = |words: &str| {
        text(words.to_string())
            .font(look::SLASH)
            .color(on.ink)
            .w_full()
            .wrap_anywhere()
    };
    let mut list = col()
        .w_full()
        .gap(6.0)
        .children(super::question::reasons(on, question))
        .children(question.notes.iter().map(|note| says(lang.text(note))));
    for (n, (name, runs)) in question.texts.iter().enumerate() {
        let name = name
            .as_ref()
            .map(|name| says(&parts::honest(lang.text(name))).color(on.mute));
        let box_ = col()
            .w_full()
            .px(10.0)
            .py(6.0)
            .radius(radius::CONTROL)
            .fill(on.base())
            .box_shadow(ring(on.border(), true))
            .child(parts::told(on, format!("command-{ask}-{n}"), runs, true));
        list = list.children(name).child(box_);
    }
    let folder = if question.folder.is_empty() {
        says(lang.text(words::FOLDER_UNKNOWN))
    } else {
        parts::told(on, format!("folder-{ask}"), &question.folder, false)
    };
    let sign = icon(&icons::FOLDER, 16.0).color(on.icon_mute()).a11y_hidden();
    list = list.child(
        row()
            .w_full()
            .gap(8.0)
            .child(el().size(20.0, 20.0).center().child(sign))
            .child(
                col()
                    .grow(1.0)
                    .w(0.0)
                    .child(folder)
                    .role("group")
                    .label(lang.text(words::FOLDER)),
            ),
    );
    // the bar stays, also on a system that hides them: it says that there is more
    col()
        .key(format!("details-{ask}"))
        .role("scrollview")
        .label(lang.text(words::COMMAND))
        .focusable(true)
        .tab_always(true)
        .focus_ring(2.0, 2.0, on.focus())
        .w_full()
        .max_h(high)
        .scroll(ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(12.0)
        .child(list)
        .scroll_bar_styled(on.bar().always_visible())
}

impl Screen {
    /// The request that stands in the place of the field, if there is one.
    pub(super) fn asked(&self) -> Option<u64> {
        let chat = self.shell.shown().and_then(|slot| self.shell.chat(slot))?;
        let shows = self.shell.page() == Page::Chat && chat.choice.is_none();
        chat.asks.first().filter(|_| shows).map(|ask| ask.id)
    }
}
