//! A question of the model, in the place of the field: its answers in a card, and below it a field for an
//! answer of one's own. What was typed for the chat stays where it is.
//!
//! Adapted from the question dock of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).
use std::f32::consts::PI;

use rune::{
    Anim, Color, Curve, Easing, El, Key, KeyEvent, PhysicalKeyCode as Code, ScrollSpec, Shadow, Spring, TextEdit,
    Transition, Tx, col, el, icon, row, text,
};
use rune_kit::TextArea;
use waja_protocol::Selection;

use super::{
    dock::{self, Fill},
    parts::icons,
    talk,
    window::Screen,
};
use crate::{
    chat::{PendingChoice, Slot},
    look::{self, Ground, Look, radius},
    shell::{Action, Page},
    words,
};

/// How long a single choice is seen before it is sent, in seconds.
const BEAT: f64 = 0.12;
/// How long no key answers a question that has just come: it may have been meant for the field.
const GUARD: f64 = 0.8;
/// How the card folds.
const FOLDS: Spring = Spring::new(0.3, 0.0);
/// The least that the card gets, what is left free above it, and how high the field below it is.
const LEAST: f32 = 240.0;
const FREE: f32 = 8.0;
const FOOT: f32 = 52.0;
/// The most lines of an own answer that are seen at once, and the most characters it can have.
const LINES: usize = 6;
const LONGEST: usize = 4000;

const INPUT: &str = "choice-input";
const SKIP: &str = "choice-skip";
const FOLD: &str = "choice-fold";

/// What the user has done with a question so far.
pub(super) struct Draft {
    edit: TextEdit,
    /// The numbers of what is picked, from 1.
    selected: Vec<u64>,
    /// Whether what was typed belongs to the answer.
    own: bool,
    /// Where the pointer or the keyboard is, from 0.
    active: Option<usize>,
    folded: bool,
    /// Whether the pointer is over the head, and whether it is over a button there.
    over_head: bool,
    over_button: bool,
    /// Whether the button that folds shows that it has the keyboard.
    fold_has_keys: bool,
    /// Whether it was to be sent without an answer.
    checked: bool,
    /// Until when no key answers it.
    guard: Option<f64>,
    /// When the only choice goes out.
    due: Option<f64>,
}

impl Default for Draft {
    fn default() -> Draft {
        Draft {
            edit: TextEdit::default(),
            selected: vec![],
            own: false,
            active: Some(0),
            folded: false,
            over_head: false,
            over_button: false,
            fold_has_keys: false,
            checked: false,
            guard: None,
            due: None,
        }
    }
}

impl Draft {
    fn has_text(&self) -> bool {
        !self.edit.text.trim().is_empty()
    }

    fn reply(&self) -> Selection {
        Selection {
            selected: self.selected.clone(),
            text: if self.own {
                self.edit.text.trim().into()
            } else {
                String::new()
            },
            skip: false,
        }
    }

    /// Takes what was typed as the answer, or as one of them.
    fn takes_own(&mut self, multiple: bool) {
        self.own = true;
        if !multiple {
            self.selected.clear();
        }
    }

    /// The answer that the list begins at.
    fn rest(&self) -> usize {
        self.selected.first().map_or(0, |n| *n as usize - 1)
    }

    /// Whether a key may answer now.
    fn takes_key(&mut self, now: f64) -> bool {
        if self.guard.is_some_and(|until| now < until) {
            return false;
        }
        self.guard = None;
        true
    }
}

type Id = (Slot, u64);

/// The key of the answers to the question with this number.
pub(super) fn list(question: u64) -> String {
    format!("choices-{question}")
}

fn current(s: &Screen, id: Id) -> Option<&PendingChoice> {
    s.shell.chat(id.0)?.choice.as_ref().filter(|q| q.id == id.1 && !q.sent)
}

/// The draft of a question that still takes an answer, how many answers there are, and whether more than
/// one can be picked.
fn open(s: &mut Screen, id: Id) -> Option<(&mut Draft, usize, bool)> {
    let q = current(s, id)?;
    let (count, multiple) = (q.prompt.options.len(), q.prompt.multiple);
    Some((s.decisions.entry(id).or_default(), count, multiple))
}

/// A question has come into sight. It gets the keyboard if that was in the field or nowhere.
pub(super) fn comes(s: &mut Screen, id: Id, tx: &mut Tx) {
    let until = tx.clock() + GUARD;
    if let Some((draft, ..)) = open(s, id) {
        draft.guard = Some(until);
        tx.focus_when_shown(list(id.1), false);
    }
}

/// Picks an answer. Without `multiple`, it is the only one.
fn select(s: &mut Screen, id: Id, at: usize) {
    let Some((draft, count, multiple)) = open(s, id) else {
        return;
    };
    if at >= count {
        return;
    }
    let n = at as u64 + 1;
    if !multiple {
        draft.selected = vec![n];
        draft.own = false;
        draft.edit = TextEdit::default();
    } else if draft.selected.contains(&n) {
        draft.selected.retain(|&i| i != n);
    } else {
        draft.selected.push(n);
        draft.selected.sort_unstable();
    }
    draft.active = Some(at);
    draft.guard = None;
}

/// What is picked is seen for a moment before it goes out.
fn confirm(s: &mut Screen, id: Id, tx: &mut Tx) {
    if s.reduced.get() {
        return next(s, id, tx);
    }
    let due = tx.clock() + BEAT;
    if let Some((draft, ..)) = open(s, id) {
        draft.due = Some(due);
        tx.wake_at(due);
    }
}

/// Sends what has waited long enough. Whether something has changed.
pub(super) fn poll(s: &mut Screen, tx: &mut Tx) -> bool {
    let Some((id, due)) = s.decisions.iter().find_map(|(id, draft)| Some((*id, draft.due?))) else {
        return false;
    };
    if s.shell.shown() != Some(id.0) || s.shell.page() != Page::Chat || current(s, id).is_none() {
        if let Some(draft) = s.decisions.get_mut(&id) {
            draft.due = None;
        }
        return true;
    }
    if tx.clock() + 1e-9 < due {
        tx.wake_at(due);
        return false;
    }
    next(s, id, tx);
    true
}

/// Sends the answer, or says that there is none.
fn next(s: &mut Screen, id: Id, tx: &mut Tx) {
    let Some((draft, ..)) = open(s, id) else { return };
    draft.due = None;
    if draft.edit.is_composing() {
        return;
    }
    let reply = draft.reply();
    draft.checked = true;
    if current(s, id).is_some_and(|q| q.prompt.valid(&reply)) {
        answers(s, id, reply, tx);
    }
}

fn skip(s: &mut Screen, id: Id, tx: &mut Tx) {
    if current(s, id).is_some() {
        let reply = Selection {
            skip: true,
            ..Default::default()
        };
        answers(s, id, reply, tx);
    }
}

fn answers(s: &mut Screen, id: Id, reply: Selection, tx: &mut Tx) {
    s.act(
        Action::Choose {
            slot: id.0,
            question: id.1,
            reply,
        },
        tx,
    );
}

fn press(s: &mut Screen, id: Id, at: usize, tx: &mut Tx) {
    let Some((draft, _, multiple)) = open(s, id) else {
        return;
    };
    if draft.due.is_some() {
        return;
    }
    select(s, id, at);
    tx.focus(list(id.1), false);
    if !multiple {
        confirm(s, id, tx);
    }
}

fn fold(s: &mut Screen, id: Id, folded: bool, tx: &mut Tx) {
    let still = s.reduced.get();
    let Some((draft, ..)) = open(s, id) else { return };
    draft.due = None;
    if draft.folded == folded {
        return;
    }
    draft.folded = folded;
    draft.over_button = false;
    draft.fold_has_keys = false;
    if folded {
        draft.edit.focused = false;
        tx.focus(FOLD, tx.focus_visible());
    } else {
        tx.focus_when_shown(list(id.1), false);
    }
    if !still {
        tx.motion(FOLDS);
    }
}

/// The keyboard goes to an answer of the list.
fn reaches(s: &mut Screen, id: Id, at: usize, tx: &mut Tx) {
    if let Some((draft, ..)) = open(s, id) {
        draft.edit.focused = false;
        draft.active = Some(at);
        draft.guard = None;
        tx.focus(list(id.1), false);
        tx.scroll_into_view_in(format!("answers-{}", id.1), format!("choice-option-{}", at + 1));
    }
}

/// The keyboard goes to the field for an own answer, behind what is there.
fn to_field(s: &mut Screen, id: Id, tx: &mut Tx) {
    if let Some((draft, _, multiple)) = open(s, id) {
        takes_kept(draft, multiple);
        draft.guard = None;
        let end = draft.edit.text.len();
        draft.edit.set_selection(end, end);
        tx.focus(INPUT, false);
    }
}

/// What was typed before is the answer again when the user goes back to it.
fn takes_kept(draft: &mut Draft, multiple: bool) {
    draft.active = None;
    if draft.has_text() {
        draft.takes_own(multiple);
    }
}

/// The number that a key stands for. On a Thai keyboard the top row produces characters such as _ instead
/// of 3. The digit itself is for the numeric keypad and for hosts without a window.
fn number(event: &KeyEvent, tx: &Tx) -> Option<usize> {
    Some(match tx.physical_key() {
        Some(Code::Digit1) => 1,
        Some(Code::Digit2) => 2,
        Some(Code::Digit3) => 3,
        Some(Code::Digit4) => 4,
        Some(Code::Digit5) => 5,
        Some(Code::Digit6) => 6,
        Some(Code::Digit7) => 7,
        Some(Code::Digit8) => 8,
        Some(Code::Digit9) => 9,
        _ => {
            let Key::Text(value) = &event.key else { return None };
            let [digit @ b'1'..=b'9'] = value.as_bytes() else {
                return None;
            };
            usize::from(digit - b'0')
        }
    })
}

/// The keys of a question, while its list has the keyboard or nothing has it.
pub(super) fn shortcut(s: &mut Screen, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.shell.page() != Page::Chat
        || s.lists
        || s.studio.page.is_some()
        || s.naming.is_some()
        || s.menu.is_some()
        || s.studio.composer.is_some()
    {
        return false;
    }
    let Some(id) = s
        .shell
        .shown()
        .and_then(|slot| Some((slot, s.shell.chat(slot)?.choice.as_ref()?.id)))
    else {
        return false;
    };
    let focused = tx.focused().filter(|key| !key.starts_with("log-"));
    let in_list = focused.is_none_or(|key| key.starts_with("choices-"));
    let anywhere = focused.is_none();
    if !in_list && !matches!(focused, Some(SKIP | FOLD | "choice-send" | "choice-own")) {
        return false;
    }
    let now = tx.clock();
    let Some((draft, count, multiple)) = open(s, id) else {
        return false;
    };
    let mods = event.mods;
    if event.key == Key::Escape {
        skip(s, id, tx);
        return true;
    }
    if event.key == Key::Enter && (mods.cmd || mods.ctrl) && !mods.alt {
        if draft.takes_key(now) && !tx.key_repeat() {
            submit(s, id, in_list, tx);
        }
        return true;
    }
    if draft.folded || mods.alt || mods.ctrl || mods.cmd || !in_list {
        return false;
    }
    if draft.due.is_some() {
        return true;
    }
    let active = draft.active.filter(|&at| at < count);
    let last = count.saturating_sub(1);
    let number = number(event, tx);
    match &event.key {
        Key::Down => match active {
            Some(at) if at >= last => to_field(s, id, tx),
            Some(at) => reaches(s, id, at + 1, tx),
            None => reaches(s, id, 0, tx),
        },
        Key::Up => {
            let to = active.filter(|&at| at > 0).map_or(last, |at| at - 1);
            reaches(s, id, to, tx);
        }
        Key::Home => reaches(s, id, 0, tx),
        Key::End => reaches(s, id, last, tx),
        Key::Right if !mods.shift => to_field(s, id, tx),
        Key::Tab if !mods.shift && (anywhere || !draft.has_text()) => to_field(s, id, tx),
        Key::Enter if !mods.shift => {
            if draft.takes_key(now) && !tx.key_repeat() {
                submit(s, id, true, tx);
            }
        }
        _ if number.is_some_and(|n| n <= count) => {
            if tx.key_repeat() || (!multiple && !draft.takes_key(now)) {
                return true;
            }
            let at = number.unwrap_or(1) - 1;
            select(s, id, at);
            if multiple {
                reaches(s, id, at, tx);
            } else {
                confirm(s, id, tx);
            }
        }
        _ if number == Some(count + 1) => {
            if !tx.key_repeat() {
                to_field(s, id, tx);
            }
        }
        _ if number.is_some() => return false,
        // the answer at which the keyboard is, to be sent with Enter
        Key::Enter => picks(s, id, active, tx),
        Key::Text(space) if space == " " => picks(s, id, active, tx),
        Key::Text(letter) if letter.chars().count() == 1 && !letter.contains(char::is_control) => {
            to_field(s, id, tx);
            if let Some((draft, _, multiple)) = open(s, id) {
                draft.takes_own(multiple);
                draft.edit.key(event, None);
                draft.edit.mark_edited();
            }
        }
        _ => return false,
    }
    true
}

fn picks(s: &mut Screen, id: Id, active: Option<usize>, tx: &Tx) {
    if let Some(at) = active.filter(|_| !tx.key_repeat()) {
        select(s, id, at);
    }
}

/// Enter in the list takes the answer at which the keyboard is, unless there are more to pick.
fn submit(s: &mut Screen, id: Id, in_list: bool, tx: &mut Tx) {
    let Some((draft, count, multiple)) = open(s, id) else {
        return;
    };
    let own = draft.own && draft.has_text();
    let active = draft.active.filter(|&at| at < count && in_list && !multiple && !own);
    if let Some(at) = active {
        let picked = draft.selected.contains(&(at as u64 + 1));
        select(s, id, at);
        if !picked {
            return confirm(s, id, tx);
        }
    }
    next(s, id, tx);
}

/// The keys that the field for an own answer does not take itself.
fn field_key(s: &mut Screen, id: Id, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.voice.active() {
        return false;
    }
    let Some((draft, count, _)) = open(s, id) else {
        return false;
    };
    draft.due = None;
    let mods = event.mods;
    let at_top = !draft.edit.is_composing() && draft.edit.anchor == draft.edit.focus;
    let rest = draft.rest();
    match event.key {
        Key::Escape => reaches(s, id, rest, tx),
        Key::Enter if mods.cmd || mods.ctrl => {
            if !tx.key_repeat() {
                next(s, id, tx);
            }
        }
        Key::Up if at_top && mods == Default::default() && tx.input_at_visual_edge("input", true) == Some(true) => {
            reaches(s, id, count.saturating_sub(1), tx);
        }
        _ => return false,
    }
    true
}

// ---- what is drawn ----

/// How something fades in and out under the pointer.
fn fades(still: bool, seconds: f32, how: Easing) -> Anim {
    if still {
        Anim::INSTANT
    } else {
        Anim::new(Curve::tween(seconds, how))
    }
}

/// A line inside of a box.
fn inset(on: &Ground, wide: f32) -> Shadow {
    Shadow {
        spread: wide,
        color: on.firm_border(),
        inset: true,
        ..Shadow::default()
    }
}

/// The box with a tick for what can be picked with others.
fn check(on: &Ground, picked: bool, still: bool) -> El {
    let box_ = el()
        .size(16.0, 16.0)
        .center()
        .radius(radius::SMALL)
        .motion(Spring::NONE);
    let box_ = if picked {
        box_.fill(on.selection())
            .gradient(Color::WHITE.alpha(0.2), Color::WHITE.alpha(0.0))
    } else {
        box_.fill(on.first())
    };
    let tick = icon(&icons::DONE, 16.0)
        .key("tick")
        .color(on.tick())
        .opacity(if picked { 1.0 } else { 0.0 })
        .opacity_motion(fades(still, 0.12, Easing::EASE))
        .a11y_hidden();
    let box_ = box_.box_shadow(inset(on, 0.5)).child(tick);
    el().key("mark").size(16.0, 20.0).center().child(box_)
}

/// The number of an answer on a little key.
fn number_key(on: &Ground, n: usize, picked: bool, still: bool) -> El {
    const SIDE: f32 = 15.0;
    const ROUND: f32 = 3.5;
    let layer = |key: &'static str, shown: bool, fill: Color| {
        el().key(key)
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .radius(ROUND)
            .fill(fill)
            .opacity(if shown { 1.0 } else { 0.0 })
            .opacity_motion(fades(still, 0.12, Easing::EASE))
    };
    let glyph = text(n.to_string())
        .font(look::KEY)
        .color(if picked { on.ink } else { on.mute });
    let key = row()
        .w(SIDE)
        .h(SIDE)
        .center()
        .radius(ROUND)
        .child(layer("rests", !picked, on.key(false)))
        .child(layer("picked", picked, on.key(true)).box_shadow(inset(on, 0.75)))
        .child(glyph);
    row()
        .key("number")
        .h(20.0)
        .self_center()
        .items_center()
        .a11y_hidden()
        .child(key)
}

/// A button in the head of the card.
fn round(on: &Ground, key: &'static str, name: &str, glyph: El, live: bool) -> El {
    let button = el()
        .key(key)
        .role("button")
        .label(name.to_string())
        .size(28.0, 28.0)
        .radius(radius::CONTROL)
        .center()
        .child(glyph);
    if live {
        button
            .focusable(true)
            .tab_always(true)
            .focus_ring(2.0, 2.0, on.focus())
            .help(name.to_string())
            .help_above()
            .hover(on.hover())
            .press(on.press())
    } else {
        button.opacity(0.5).disabled(true).focusable(false)
    }
}

/// What the parts of the card are drawn by.
struct How<'a> {
    on: &'a Ground,
    id: Id,
    q: &'a PendingChoice,
    draft: &'a Draft,
    /// Whether it still takes an answer.
    live: bool,
    /// Whether nothing moves.
    still: bool,
    /// The highest that all of it gets.
    max: f32,
}

impl How<'_> {
    /// Whether the head is lit: the pointer is on it, and on none of its buttons.
    fn lit(&self) -> bool {
        self.live && self.draft.over_head && !self.draft.over_button
    }

    fn asks(&self) -> El {
        let on = self.on;
        let says = &self.q.prompt.question;
        let formatted = says.contains('`') || says.contains("**") || says.contains("- ");
        if formatted && !self.draft.folded {
            return col()
                .w_full()
                .child(talk::written(says, false, true).render(&on.markdown));
        }
        let asks = text(says)
            .key("asks")
            .role("heading")
            .font(look::ASK)
            .color(on.ink)
            .wrap_anywhere()
            .selectable(true);
        if self.draft.folded { asks.max_lines(2) } else { asks }
    }

    /// Why it was not sent.
    fn wrong(&self) -> Option<El> {
        let lang = self.on.lang;
        let reply = self.draft.reply();
        let why = if reply.text.chars().count() > LONGEST {
            words::ANSWER_TOO_LONG
        } else if self.draft.checked && !self.q.prompt.valid(&reply) {
            words::ANSWER_FIRST
        } else {
            return None;
        };
        let why = text(lang.text(why)).font(look::ASK).color(self.on.bad).wrap();
        Some(why.key("wrong").role("alert"))
    }

    fn head(&self) -> El {
        let (on, id, live, folded) = (self.on, self.id, self.live, self.draft.folded);
        let lang = on.lang;
        let says = col()
            .w_full()
            .gap(4.0)
            .child(self.asks())
            .children(self.wrong().filter(|_| !folded));
        let says = col()
            .key(format!("question-{}", id.1))
            .w_full()
            .shrink()
            .min_h(0.0)
            .max_h(((self.max - 120.0) * 0.45).max(48.0))
            .pt(6.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(says);
        let glyph = |turn: f32| {
            icon(&icons::UNFOLDED, 16.0)
                .key("chevron")
                .color(on.icon_mute())
                .icon_rotation(turn)
                .motion(if self.still { Spring::NONE } else { FOLDS })
                .a11y_hidden()
        };
        let lit = self.lit();
        let folds = if folded {
            round(on, FOLD, lang.text(words::UNFOLD_QUESTION), glyph(PI), live).expanded(false)
        } else {
            let shown = lit || self.draft.fold_has_keys;
            let button = el()
                .key(FOLD)
                .role("button")
                .label(lang.text(words::FOLD_QUESTION))
                .expanded(true)
                .size(24.0, 24.0)
                .radius(radius::CONTROL)
                .center()
                .opacity(if shown { 1.0 } else { 0.0 })
                .opacity_motion(fades(self.still, 0.12, Easing::EASE_OUT))
                .child(glyph(0.0));
            if live {
                button
                    .focusable(true)
                    .tab_always(true)
                    .focus_ring(2.0, 2.0, on.focus())
                    .on_focus_change(move |s: &mut Screen, focused: bool, tx: &mut Tx| {
                        let seen = focused && tx.focus_visible();
                        if let Some((draft, ..)) = open(s, id) {
                            draft.fold_has_keys = seen;
                        }
                    })
            } else {
                button.disabled(true).focusable(false)
            }
        };
        let folds = if live {
            folds.on_press(move |s: &mut Screen, tx: &mut Tx| fold(s, id, !folded, tx))
        } else {
            folds
        };
        let close = icon(&icons::CLOSE, 16.0).color(on.icon_mute()).a11y_hidden();
        let mut close = round(on, SKIP, lang.text(words::SKIP_QUESTION), close, live);
        let over = move |s: &mut Screen, inside: bool, _: &mut Tx| {
            if let Some((draft, ..)) = open(s, id) {
                draft.over_button = inside;
            }
        };
        if live {
            close = close.on_press(move |s: &mut Screen, tx: &mut Tx| skip(s, id, tx));
            if !folded {
                close = close.on_hover_change(over);
            }
        }
        let mut buttons = row().mr(-3.0).gap(8.0).items_center().child(folds).child(close);
        if live && folded {
            buttons = buttons.on_hover_change(over);
        }
        let room = if folded { 4.0 } else { 2.0 };
        let light = el()
            .key("light")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .radius(8.0)
            .fill(on.first())
            .opacity(if lit { 1.0 } else { 0.0 })
            .opacity_motion(fades(self.still, 0.12, Easing::EASE_OUT));
        let head = row()
            .key("head")
            .gap(12.0)
            .items_start()
            .ml(-10.0)
            .mr(-6.0)
            .pl(10.0)
            .pr(6.0)
            .my(-room)
            .py(room)
            .clip_x()
            .child(light)
            .child(col().grow(1.0).shrink().min_w(0.0).child(says))
            .child(buttons);
        if !live {
            return head;
        }
        head.on_hover_change(move |s: &mut Screen, inside: bool, _: &mut Tx| {
            if let Some((draft, ..)) = open(s, id) {
                draft.over_head = inside;
            }
        })
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            if tx.text_selection().is_none() {
                fold(s, id, !folded, tx);
            }
        })
        .role("group")
        .focusable(false)
        .no_focus_ring()
    }

    fn options(&self) -> El {
        let (id, live) = (self.id, self.live);
        let all = &self.q.prompt.options;
        let picked = |at: usize| self.draft.selected.contains(&(at as u64 + 1));
        let active = self
            .draft
            .active
            .filter(|&at| at < all.len() && !self.draft.edit.focused);
        let mut answers = col()
            .key(list(id.1))
            .w_full()
            .gap(1.0)
            .role("listbox")
            .label(self.q.prompt.question.clone())
            .multiselectable(self.q.prompt.multiple)
            .focusable(live)
            .no_focus_ring();
        if let Some(at) = active {
            answers = answers.active_descendant(format!("choice-option-{}", at + 1));
        }
        for (at, _) in all.iter().enumerate() {
            let (above, below) = (at > 0 && picked(at - 1), at + 1 < all.len() && picked(at + 1));
            // the light of the head takes that of an answer away
            let here = active == Some(at) && (picked(at) || !self.lit());
            answers = answers.child(self.option(at, picked(at), here, (above, below)));
        }
        let answers = if live {
            answers.on_key(move |s: &mut Screen, event: &KeyEvent, tx: &mut Tx| {
                // Escape is for the window first: something else may be open there
                event.key != Key::Escape && shortcut(s, event, tx)
            })
        } else {
            answers
        };
        col()
            .key(format!("answers-{}", id.1))
            .shrink()
            .min_h(0.0)
            .ml(-10.0)
            .mr(-6.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(answers)
    }

    fn option(&self, at: usize, picked: bool, active: bool, (above, below): (bool, bool)) -> El {
        let (on, id) = (self.on, self.id);
        let all = &self.q.prompt;
        let item = &all.options[at];
        let told = item.label.contains("แนะนำ") || item.label.to_lowercase().contains("recommended");
        let label = if item.recommended && !told {
            format!("{} ({})", item.label, on.lang.text("แนะนำ"))
        } else {
            item.label.clone()
        };
        let one_line = item.description.is_empty();
        let corner = |joined: bool| if picked && joined { 0.0 } else { radius::CONTROL };
        let (top, bottom) = (corner(above), corner(below));
        let fill = match (picked, active) {
            (true, true) => on.touched(on.second()),
            (true, false) => on.second(),
            (false, true) => on.first(),
            (false, false) => Color::TRANSPARENT,
        };
        let words = text(&label).font(look::SLASH).color(on.ink).wrap_anywhere();
        let means = (!one_line).then(|| {
            text(&item.description)
                .font(look::MEANS)
                .color(on.mute)
                .wrap_anywhere()
                .a11y_hidden()
        });
        let option = row()
            .key(format!("choice-option-{}", at + 1))
            .role("option")
            .label(label)
            .checked(picked)
            .position_in_set(at + 1, all.options.len())
            .w_full()
            .min_h(34.0)
            .px(10.0)
            .py(if one_line { 6.0 } else { 7.0 })
            .gap(10.0)
            .corners([top, top, bottom, bottom])
            .fill(fill)
            .motion(Spring::NONE)
            .no_focus_ring()
            .children(all.multiple.then(|| check(on, picked, self.still)))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(words)
                    .children(means),
            )
            .children((at < 9).then(|| number_key(on, at + 1, picked, self.still)));
        let option = if one_line {
            option.items_center()
        } else {
            option.items_start().description(item.description.clone())
        };
        if !self.live {
            return option.disabled(true).focusable(false);
        }
        option
            .focusable(false)
            .on_hover_change(move |s: &mut Screen, inside: bool, _: &mut Tx| {
                if let Some((draft, ..)) = open(s, id)
                    && inside
                    && draft.due.is_none()
                    && !draft.edit.focused
                {
                    draft.active = Some(at);
                }
            })
            .on_press(move |s: &mut Screen, tx: &mut Tx| press(s, id, at, tx))
    }

    /// The field for an own answer and the button that sends, in one line.
    fn foot(&self, look: &Look, comes: Transition) -> El {
        let (on, id, live, draft) = (&look.write, self.id, self.live, self.draft);
        let lang = on.lang;
        let multiple = self.q.prompt.multiple;
        let (has_text, picked) = (draft.has_text(), draft.own && draft.has_text());
        let marked = draft.edit.focused || has_text;
        let moves = fades(self.still, 0.18, Easing::cubic(0.2, 0.0, 0.0, 1.0));
        let mark = multiple.then(|| {
            let mark = row()
                .key("choice-own")
                .role("checkbox")
                .checked(picked)
                .label(lang.text("คำตอบของคุณ"))
                .ml(if marked { 8.0 } else { 0.0 })
                .size(if marked { 16.0 } else { 0.0 }, 28.0)
                .opacity(if marked { 1.0 } else { 0.0 })
                .center()
                .self_start()
                .frame_motion(moves)
                .opacity_motion(moves)
                .focus_ring(2.0, 2.0, on.focus())
                .preserve_focus_on_press(true)
                .child(check(on, picked, self.still));
            if live && has_text {
                mark.focusable(true).tab_always(true).on_press(move |s: &mut Screen| {
                    if let Some((draft, _, multiple)) = open(s, id) {
                        if draft.own {
                            draft.own = false;
                        } else {
                            draft.takes_own(multiple);
                        }
                    }
                })
            } else {
                mark.disabled(true).focusable(false).clip_soft(0.0)
            }
        });
        let mut kit = on.kit.clone();
        // what was typed and then left for an answer of the list is not sent
        if has_text && !draft.own {
            kit.c.text_base = on.faint;
        }
        kit.metrics.text_area = Some(rune_kit::TextAreaMetrics {
            style: look::THOUGHT,
            padding: 0.0,
        });
        let field = TextArea::new(&draft.edit)
            .width(None)
            .plain()
            .disabled(!live)
            .auto_grow(1, LINES)
            .scroll_bar_styled(on.bar())
            .label(lang.text("คำตอบของคุณ"))
            .placeholder(lang.text("พิมพ์คำตอบของคุณ…"))
            .on_edit_opt(move |s: &mut Screen| Some(&mut open(s, id)?.0.edit))
            .on_change(move |s: &mut Screen, _: &mut Tx| {
                if let Some((draft, _, multiple)) = open(s, id) {
                    draft.due = None;
                    if draft.edit.text.is_empty() {
                        draft.own = false;
                    } else {
                        draft.takes_own(multiple);
                    }
                }
            })
            .on_focus_change(move |s: &mut Screen, focused: bool, _: &mut Tx| {
                if let Some((draft, _, multiple)) = open(s, id).filter(|_| focused) {
                    draft.due = None;
                    takes_kept(draft, multiple);
                }
            })
            .on_submit(move |s: &mut Screen, tx: &mut Tx| {
                let now = tx.clock();
                if open(s, id).is_some_and(|(draft, ..)| draft.takes_key(now)) && !tx.key_repeat() {
                    next(s, id, tx);
                }
            })
            .on_key_preview(move |s: &mut Screen, event: &KeyEvent, tx: &mut Tx| field_key(s, id, event, tx))
            .build(&kit);
        let before = match (multiple, marked) {
            (false, _) => 8.0,
            (true, true) => 6.0,
            (true, false) => 4.0,
        };
        let field = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .min_h(28.0)
            .pl(before)
            .py(4.0)
            .frame_motion(moves)
            .child(field.key(INPUT).w_full());
        let send = lang.text(words::SEND);
        let button = dock::button(on, Fill::Submit, send, live).key("choice-send");
        let button = if live {
            button
                .help(send)
                .help_above()
                .on_press(move |s: &mut Screen, tx: &mut Tx| next(s, id, tx))
        } else {
            button
        };
        let foot = on.raised(
            row()
                .key("choice-foot")
                .w_full()
                .mt(8.0)
                .transition(comes)
                .padding(8.0)
                .gap(4.0)
                .items_end()
                .radius(radius::ROW)
                .fill(on.paper)
                .children(mark)
                .child(field)
                .child(button),
        );
        if !live {
            return foot;
        }
        // a press beside the words goes to them
        foot.preserve_focus_on_press(true)
            .press_on_down()
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if open(s, id).is_some_and(|(draft, ..)| !draft.edit.focused) {
                    to_field(s, id, tx);
                }
            })
            .role("group")
            .focusable(false)
    }
}

/// `high` is how high the page of the chat is.
pub(super) fn panel(s: &Screen, look: &Look, slot: Slot, q: &PendingChoice, high: f32) -> El {
    let id = (slot, q.id);
    let empty = Draft::default();
    let how = How {
        on: &look.window,
        id,
        q,
        draft: s.decisions.get(&id).unwrap_or(&empty),
        live: !q.sent,
        still: s.reduced.get(),
        max: (high - FREE).max(LEAST),
    };
    let folded = how.draft.folded;
    let comes = dock::comes(how.still);
    let first_means = q
        .prompt
        .options
        .first()
        .is_some_and(|item| !item.description.is_empty());
    let (above, below) = if folded { (12.0, 12.0) } else { (10.0, 6.0) };
    let card = col()
        .key("question")
        .w_full()
        .pt(above)
        .pr(12.0)
        .pb(below)
        .pl(16.0)
        .gap(match (folded, first_means) {
            (true, _) => 0.0,
            (false, true) => 4.0,
            (false, false) => 2.0,
        })
        .radius(radius::ROW)
        .fill(how.on.paper)
        .transition(comes)
        .max_h(if folded { how.max } else { (how.max - FOOT).max(0.0) })
        .child(how.head())
        .children((!folded).then(|| how.options()));
    col()
        .key("decision")
        .w_full()
        .child(how.on.raised(card))
        .children((!folded).then(|| how.foot(look, comes)))
}
