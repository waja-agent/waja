//! The last request piece by piece, in the order in which it was sent, with the text of the one that is
//! picked.
//!
//! Adapted from the raw context dialog of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, el, memo, row, text};
use rune_kit::{Dialog, ScrollBar};
use waja_protocol::{Piece, PieceText};

use super::super::copied::{self, Size};
use super::super::parts::{self, icons};
use super::super::window::Screen;
use super::tr;
use super::usage::{category, percent, short, whole};
use crate::chat::{Request, Slot};
use crate::look::{self, Ground};
use crate::shell::Action;

/// How wide the list is beside the text, and under which width it stands above it.
const LIST: f32 = 276.;
const NARROW: f32 = 640.;
const ROW: f32 = 32.;
/// How many characters of a text are drawn. All of them are copied.
const DRAWN: usize = 60_000;

/// Which pieces are listed, by their place in the request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    System,
    Tools,
    Messages,
}

impl Filter {
    fn slot(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::System => Some("system"),
            Self::Tools => Some("tools"),
            Self::Messages => Some("messages"),
        }
    }
}

/// What of a call is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Side {
    #[default]
    Both,
    Input,
    Output,
}

pub(super) struct Raw {
    slot: Slot,
    filter: Filter,
    at: u64,
    side: Side,
    /// The piece under the pointer.
    over: Option<u64>,
}

/// Opens the dialog, at a piece if one is named.
pub(super) fn open(s: &mut Screen, at: Option<u64>, tx: &mut Tx) {
    let Some(slot) = s.inspect.slot else { return };
    let at = at.unwrap_or_default();
    shown(s, slot, at);
    load(s, slot, at, tx);
}

pub(in crate::views) fn shown(s: &mut Screen, slot: Slot, at: u64) {
    s.inspect.over = None;
    s.inspect.raw = Some(Raw {
        slot,
        filter: Filter::All,
        at,
        side: Side::Both,
        over: None,
    });
}

fn pick(s: &mut Screen, at: u64, tx: &mut Tx) {
    let Some(raw) = &mut s.inspect.raw else { return };
    (raw.at, raw.side) = (at, Side::Both);
    let slot = raw.slot;
    load(s, slot, at, tx);
}

/// Asks for what is not known yet. After another request all of it is asked for again, so that a text
/// is the one of the piece beside it.
fn load(s: &mut Screen, slot: Slot, at: u64, tx: &mut Tx) {
    let Some(request) = s.shell.chat(slot).map(|chat| &chat.request) else {
        return;
    };
    let told = matches!(request.pieces, Some(Ok(_))) && !request.old;
    let read = told && matches!(request.texts.get(&at), Some(Ok(_)));
    if !told {
        s.act(Action::LoadRequest { slot, at: None }, tx);
    }
    if !read {
        s.act(Action::LoadRequest { slot, at: Some(at) }, tx);
    }
}

fn title(piece: &Piece) -> String {
    parts::honest(&piece.title.chars().take(160).collect::<String>())
}

/// A button in one of the bars.
fn tab(on: &Ground, key: &str, name: &'static str, active: bool, high: f32) -> El {
    let button = row()
        .key(key.to_string())
        .role("button")
        .label(name)
        .checked(active)
        .focusable(true)
        .h(high)
        .items_center()
        .gap(5.)
        .press(on.press());
    if active {
        button.fill(on.second())
    } else {
        button.hover(on.hover())
    }
}

/// How large each piece is, side by side in the order of the request.
fn tape(on: &Ground, raw: &Raw, pieces: &[Piece]) -> El {
    /// Pieces that lie side by side and are too small to be drawn each for itself.
    struct Run<'a> {
        tokens: u64,
        most: u64,
        from: u64,
        to: u64,
        piece: &'a Piece,
        at: u64,
    }
    let all: u64 = pieces.iter().map(|piece| piece.tokens).sum::<u64>().max(1);
    let little = match pieces.len() {
        181.. => 0.011,
        81.. => 0.006,
        _ => 0.003,
    };
    let part = |tokens: u64| tokens as f64 / all as f64;
    let mut runs: Vec<Run> = Vec::new();
    for (at, piece) in (0..).zip(pieces) {
        let tokens = piece.tokens.max(1);
        let last = runs.last_mut().filter(|run| {
            at != raw.at
                && !(run.from..=run.to).contains(&raw.at)
                && run.piece.slot == piece.slot
                && part(tokens) < little
                && part(run.tokens) < little * 2.4
        });
        if let Some(run) = last {
            run.tokens += tokens;
            run.to = at;
            if tokens > run.most {
                (run.most, run.piece, run.at) = (tokens, piece, at);
            }
            continue;
        }
        runs.push(Run {
            tokens,
            most: tokens,
            from: at,
            to: at,
            piece,
            at,
        });
    }
    let total: u64 = runs.iter().map(|run| run.tokens).sum();
    let mut line = row().absolute(0., 0.).w_full().h(12.).gap(1.).items_center();
    let mut before: Option<&str> = None;
    for run in &runs {
        if before.is_some_and(|slot| slot != run.piece.slot) {
            line = line.child(el().w(1.).h(12.).mx(2.).fill(on.firm_border()));
        }
        before = Some(&run.piece.slot);
        let at = run.at;
        let picked = (run.from..=run.to).contains(&raw.at);
        let over = raw.over.is_some_and(|over| (run.from..=run.to).contains(&over));
        let dot = on.share(category(&run.piece.kind).kind).dot;
        let (high, colour) = match (picked, over, raw.over) {
            (true, ..) => (12., on.ink),
            (_, true, _) => (10., dot.alpha(0.96)),
            (_, _, Some(_)) => (6., dot.alpha(0.22)),
            _ => (6., dot.alpha(0.46)),
        };
        // it can be pressed at its whole height
        let segment = el()
            .key(format!("raw-tape-{at}"))
            .grow(run.tokens as f32 / total as f32)
            .w(0.)
            .min_w(if picked { 3. } else { 1.5 })
            .h(12.)
            .center()
            .on_press(move |s: &mut Screen, tx: &mut Tx| pick(s, at, tx))
            .child(el().w_full().h(high).radius(1.5).fill(colour));
        line = line.child(pointed(segment, at));
    }
    let shown = raw.over.unwrap_or(raw.at) as usize;
    let told = pieces.get(shown).map(|piece| {
        let before: u64 = pieces[..shown].iter().map(|piece| piece.tokens).sum();
        let help = if on.lang.english() {
            format!("About {} tokens stand before this part", short(before))
        } else {
            format!("มีประมาณ {} โทเคนอยู่ก่อนส่วนนี้", short(before))
        };
        row()
            .w_full()
            .h(14.)
            .gap(6.)
            .items_center()
            .child(
                el().size(5., 5.)
                    .radius(1.5)
                    .fill(on.share(category(&piece.kind).kind).dot),
            )
            .child(text(title(piece)).font(look::MICRO).color(on.mute).truncate().shrink())
            .child(text(short(piece.tokens)).font(look::MICRO).color(on.faint))
            .child(el().grow(1.))
            .child(text(percent(part(before))).font(look::MICRO).color(on.faint).help(help))
    });
    col()
        .w_full()
        .gap(6.)
        .child(
            // the list has the same pieces with their names
            el().w_full()
                .h(12.)
                .a11y_hidden()
                .child(el().absolute(0., 3.).w_full().h(6.).radius(1.5).fill(on.second()))
                .child(line),
        )
        .children(told)
}

/// Tells which piece the pointer is on.
fn pointed(el: El, at: u64) -> El {
    el.on_hover_change(move |s: &mut Screen, inside: bool, _: &mut Tx| {
        let Some(raw) = &mut s.inspect.raw else { return };
        if inside {
            raw.over = Some(at);
        } else if raw.over == Some(at) {
            raw.over = None;
        }
    })
}

/// A row of the list: the head of a slot with how many pieces and tokens it has, or a piece.
#[derive(Clone)]
enum Entry {
    Head { slot: String, count: usize, tokens: u64 },
    Piece(u64),
}

fn entries(pieces: &[Piece], filter: Filter) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut before: Option<&str> = None;
    for (at, piece) in (0..).zip(pieces) {
        if filter.slot().is_some_and(|slot| slot != piece.slot) {
            continue;
        }
        if before != Some(&piece.slot) {
            let same = || pieces.iter().filter(|other| other.slot == piece.slot);
            // a request has its slots one after another
            entries.push(Entry::Head {
                slot: piece.slot.clone(),
                count: same().count(),
                tokens: same().map(|other| other.tokens).sum(),
            });
            before = Some(&piece.slot);
        }
        entries.push(Entry::Piece(at));
    }
    entries
}

fn slot_name(on: &Ground, slot: &str) -> &'static str {
    match slot {
        "system" => tr(on, "System", "ระบบ"),
        "tools" => tr(on, "Tools", "เครื่องมือ"),
        _ => tr(on, "Messages", "ข้อความ"),
    }
}

fn entry(s: &Screen, on: &Ground, entry: &Entry) -> El {
    let at = match entry {
        Entry::Head { slot, count, tokens } => {
            let word = |words: String| text(words).font(look::MICRO).color(on.faint);
            return row()
                .w_full()
                .h(ROW)
                .px(8.)
                .pt(6.)
                .items_center()
                .justify_between()
                .child(word(format!("{}  {count}", slot_name(on, slot))))
                .child(word(short(*tokens)));
        }
        Entry::Piece(at) => *at,
    };
    let raw = s.inspect.raw.as_ref();
    let piece = raw
        .and_then(|raw| s.shell.chat(raw.slot))
        .and_then(|chat| chat.request.pieces.as_ref())
        .and_then(|pieces| pieces.as_ref().ok()?.get(at as usize));
    let Some(piece) = piece else {
        return el().w_full().h(ROW);
    };
    let picked = raw.is_some_and(|raw| raw.at == at);
    let over = raw.is_some_and(|raw| raw.over == Some(at));
    let title = title(piece);
    let dot = on.share(category(&piece.kind).kind).dot;
    let strong = |font| if picked { look::medium(font) } else { font };
    let mut line =
        row()
            .role("button")
            .label(format!("{title} {}", short(piece.tokens)))
            .checked(picked)
            .focusable(true)
            .w_full()
            .h(ROW)
            .px(8.)
            .gap(9.)
            .items_center()
            .radius(6.)
            .press(on.press())
            .on_press(move |s: &mut Screen, tx: &mut Tx| pick(s, at, tx))
            .child(
                el().size(5., 5.)
                    .radius(1.5)
                    .fill(dot.alpha(if picked || over { 1. } else { 0.52 })),
            )
            .child(
                text(title)
                    .font(strong(look::PART))
                    .color(if picked { on.ink } else { on.mute })
                    .truncate()
                    .grow(1.)
                    .shrink(),
            )
            .child(
                row().w(36.).justify_end().child(
                    text(short(piece.tokens))
                        .font(strong(look::MICRO))
                        .color(if picked { on.ink } else { on.faint }),
                ),
            );
    if picked {
        line = line.fill(on.second());
    } else if over {
        line = line.fill(on.touched(on.paper));
    }
    pointed(line, at)
}

fn key_of(entry: &Entry) -> String {
    match entry {
        Entry::Head { slot, .. } => format!("raw-head-{slot}"),
        Entry::Piece(at) => format!("raw-piece-{at}"),
    }
}

fn list(on: &Ground, raw: &Raw, pieces: &[Piece]) -> El {
    let shown = entries(pieces, raw.filter);
    let keys: Vec<String> = shown.iter().map(key_of).collect();
    let picked = key_of(&Entry::Piece(raw.at));
    let picked = keys.contains(&picked).then_some(picked);
    let dark = on.kit.dark;
    let rows = col()
        .key(format!("raw-list-{:?}", raw.filter))
        .label(tr(on, "Parts of the request", "ส่วนต่าง ๆ ของคำขอ"))
        .w_full()
        .focus_group()
        .growth(GrowthSpec::default())
        .virtual_rows(
            shown.len(),
            ROW,
            move |_: &Screen, n| Cow::Owned(keys[n].clone()),
            move |s: &Screen, n| entry(s, &s.look.of(dark).window, &shown[n]),
        )
        .reveal_selected(true)
        .virtual_selected_row(picked.as_deref());
    col()
        .key(format!("raw-list-view-{:?}", raw.filter))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .pr(10.)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(rows)
        .scroll_bar_styled(on.bar())
}

/// JSON on lines of its own, and any other text as it is.
fn laid_out(text: &str) -> Cow<'_, str> {
    let json = text.trim_start().starts_with(['{', '[']);
    let value = json
        .then(|| serde_json::from_str::<serde_json::Value>(text).ok())
        .flatten();
    match value.and_then(|value| serde_json::to_string_pretty(&value).ok()) {
        Some(pretty) => Cow::Owned(pretty),
        None => Cow::Borrowed(text),
    }
}

fn written(on: &Ground, key: String, words: &str, colour: rune::Color) -> El {
    let version = (
        words.as_ptr() as usize,
        words.len(),
        colour,
        on.lang,
        rune::text::font_epoch(),
    );
    memo(key, version, || {
        let laid = laid_out(words);
        let end = laid.char_indices().nth(DRAWN).map(|(end, _)| end);
        let drawn = &laid[..end.unwrap_or(laid.len())];
        let empty = drawn.trim().is_empty();
        let shown = if empty {
            tr(on, "(empty)", "(ว่าง)").to_string()
        } else {
            drawn.to_string()
        };
        let more = end.map(|_| {
            let says = tr(
                on,
                "Only the first part is shown. Copy takes all of it.",
                "แสดงเฉพาะช่วงแรก ปุ่มคัดลอกจะได้ข้อความทั้งหมด",
            );
            text(says).font(look::PART).color(on.faint).wrap().w_full()
        });
        col()
            .w_full()
            .gap(12.)
            .child(
                text(shown)
                    .font(look::RAW)
                    .color(if empty { on.faint } else { colour })
                    .wrap_anywhere()
                    .w_full()
                    .selectable(true)
                    .selection_color(on.kit.selection()),
            )
            .children(more)
    })
}

/// What a press on the button copies: what is shown.
fn copies(piece: &PieceText, side: Side) -> String {
    let output = piece.output.as_deref().unwrap_or_default();
    let (input, output) = (laid_out(&piece.text), laid_out(output));
    match side {
        Side::Both if piece.output.is_none() => input.into_owned(),
        Side::Both => format!("{input}\n\n{output}"),
        Side::Input => input.into_owned(),
        Side::Output => output.into_owned(),
    }
}

/// The text of a piece, and of a call what came back.
fn words(on: &Ground, raw: &Raw, piece: &PieceText) -> El {
    let key = |of: &str| format!("raw-text-{}-{}-{of}", raw.slot, raw.at);
    let body = col().w_full().gap(12.);
    let Some(output) = &piece.output else {
        return body.child(written(on, key("all"), &piece.text, on.ink));
    };
    let head = |name| text(name).font(look::medium(look::MICRO)).color(on.faint);
    match raw.side {
        Side::Input => body.child(written(on, key("input"), &piece.text, on.ink)),
        Side::Output => body.child(written(on, key("output"), output, on.ink)),
        Side::Both => body
            .child(head(tr(on, "Input", "ขาเข้า")))
            .child(written(on, key("input"), &piece.text, on.ink))
            .child(el().w_full().h(0.5).my(4.).fill(on.soft_border()))
            .child(head(tr(on, "Output", "ผลลัพธ์")))
            .child(written(on, key("output"), output, on.mute)),
    }
}

/// The piece that is picked: what it is, and its text.
fn reader(s: &Screen, on: &Ground, raw: &Raw, request: &Request, pieces: &[Piece]) -> El {
    let card = col()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .radius(8.)
        .clip_rounded(8.)
        .fill(on.first())
        .border(0.5, on.soft_border());
    let note = |words: String| {
        el().key("raw-note")
            .w_full()
            .grow(1.)
            .center()
            .px(28.)
            .child(text(words).font(look::PART).color(on.mute).wrap())
    };
    let Some(piece) = pieces.get(raw.at as usize) else {
        return card.child(note(tr(on, "Select a part to read it.", "เลือกส่วนที่ต้องการอ่าน").into()));
    };
    let of = category(&piece.kind);
    let told = request.texts.get(&raw.at);
    let step = |key: &str, name: &'static str, icon, to: Option<u64>| {
        let button = row()
            .key(key.to_string())
            .role("button")
            .label(name)
            .size(26., 26.)
            .center()
            .radius(5.)
            .child(
                rune::icon(icon, 14.)
                    .color(on.icon_mute().alpha(if to.is_some() { 1. } else { 0.25 }))
                    .a11y_hidden(),
            );
        match to {
            Some(to) => button
                .focusable(true)
                .help(name)
                .hover(on.hover())
                .press(on.press())
                .on_press(move |s: &mut Screen, tx: &mut Tx| pick(s, to, tx)),
            None => button.disabled(true),
        }
    };
    let next = Some(raw.at + 1).filter(|next| *next < pieces.len() as u64);
    let copy = told.and_then(|told| told.as_ref().ok()).map(|told| {
        let what = copies(told, raw.side);
        let key = "copy-raw";
        let name = tr(on, "Copy this part", "คัดลอกส่วนนี้");
        copied::button(on, key, name, s.copied.has(key), Size::Large, move || what.clone())
    });
    let head = row()
        .w_full()
        .h(60.)
        .pl(20.)
        .pr(15.)
        .gap(12.)
        .items_center()
        .child(
            col()
                .grow(1.)
                .shrink()
                .gap(3.)
                .child(
                    row()
                        .w_full()
                        .gap(8.)
                        .items_center()
                        .child(rune::icon(of.icon, 13.).color(on.share(of.kind).icon).a11y_hidden())
                        .child(
                            text(title(piece))
                                .font(look::medium(look::UI))
                                .color(on.ink)
                                .truncate()
                                .shrink(),
                        ),
                )
                .child(
                    text(format!("{} · ~{} tok", parts::honest(&piece.wire), whole(piece.tokens)))
                        .font(look::MICRO)
                        .color(on.faint)
                        .truncate(),
                ),
        )
        .child(
            row()
                .gap(4.)
                .items_center()
                .child(step(
                    "raw-before",
                    tr(on, "Previous part", "ส่วนก่อนหน้า"),
                    &icons::BACK,
                    raw.at.checked_sub(1),
                ))
                .child(step("raw-after", tr(on, "Next part", "ส่วนถัดไป"), &icons::NEXT, next))
                .children(copy),
        );
    let line = || el().w_full().h(0.5).fill(on.soft_border());
    let card = card.child(head).child(line());
    let told = match told {
        None => return card.child(note(tr(on, "Loading…", "กำลังโหลด…").into())),
        Some(Err(why)) => return card.child(note(parts::honest(why))),
        Some(Ok(told)) => told,
    };
    let sides = told.output.is_some().then(|| {
        let side = |key: &str, name, to: Side| {
            let active = raw.side == to;
            let font = if active { look::medium(look::MICRO) } else { look::MICRO };
            tab(on, key, name, active, 22.)
                .px(6.)
                .radius(4.)
                .on_press(move |s: &mut Screen| {
                    if let Some(raw) = &mut s.inspect.raw {
                        raw.side = to;
                    }
                })
                .child(text(name).font(font).color(if active { on.ink } else { on.faint }))
        };
        row()
            .key("raw-sides")
            .w_full()
            .h(32.)
            .px(14.)
            .gap(2.)
            .items_center()
            .child(side("raw-both", tr(on, "All", "ทั้งหมด"), Side::Both))
            .child(side("raw-input", tr(on, "Input", "ขาเข้า"), Side::Input))
            .child(side("raw-output", tr(on, "Output", "ผลลัพธ์"), Side::Output))
    });
    let line = sides.is_some().then(line);
    card.children(sides).children(line).child(
        col()
            .key(format!("raw-body-{}-{:?}", raw.at, raw.side))
            .w_full()
            .grow(1.)
            .min_h(0.)
            .px(20.)
            .py(18.)
            .scroll(ScrollSpec::default())
            .child(words(on, raw, told))
            .scroll_bar_styled(on.bar()),
    )
}

fn filters(on: &Ground, raw: &Raw, pieces: &[Piece]) -> El {
    let filter = |key: &str, name: &'static str, to: Filter| {
        let active = raw.filter == to;
        let font = if active { look::medium(look::PART) } else { look::PART };
        tab(on, key, name, active, 26.)
            .px(8.)
            .radius(5.)
            .on_press(move |s: &mut Screen| {
                if let Some(raw) = &mut s.inspect.raw {
                    (raw.filter, raw.over) = (to, None);
                }
            })
            .child(text(name).font(font).color(if active { on.ink } else { on.mute }))
    };
    let tokens = short(pieces.iter().map(|piece| piece.tokens).sum());
    let count = pieces.len();
    let sum = if on.lang.english() {
        let parts = if count == 1 { "part" } else { "parts" };
        format!("{count} {parts} · ~{tokens}")
    } else {
        format!("{count} ส่วน · ~{tokens}")
    };
    row()
        .w_full()
        .min_h(28.)
        .gap(2.)
        .items_center()
        .child(filter("raw-all", tr(on, "All", "ทั้งหมด"), Filter::All))
        .child(filter("raw-system", slot_name(on, "system"), Filter::System))
        .child(filter("raw-tools", slot_name(on, "tools"), Filter::Tools))
        .child(filter("raw-messages", slot_name(on, "messages"), Filter::Messages))
        .child(el().grow(1.))
        .child(text(sum).font(look::MICRO).color(on.faint).truncate().shrink())
}

pub(in crate::views) fn dialog(s: &Screen, on: &Ground, (w, h): (f32, f32), over: &mut Vec<El>) {
    let Some(raw) = &s.inspect.raw else { return };
    let Some(chat) = s.shell.chat(raw.slot).filter(|_| super::visible(s)) else {
        return;
    };
    let width = (w - 32.).clamp(0., 880.);
    let narrow = width < NARROW;
    let side = if narrow { 14. } else { 24. };
    let body = col()
        .key("raw-context-body")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(side)
        .pt(2.)
        .pb(if narrow { 14. } else { 22. })
        .gap(if narrow { 10. } else { 16. });
    let note = |words: String| {
        el().key("raw-note")
            .w_full()
            .grow(1.)
            .center()
            .child(text(words).font(look::PART).color(on.mute).wrap())
    };
    let body = match &chat.request.pieces {
        None => body.child(note(tr(on, "Loading…", "กำลังโหลด…").into())),
        Some(Err(why)) => body.child(note(parts::honest(why))),
        Some(Ok(pieces)) => {
            let list = list(on, raw, pieces);
            let reader = reader(s, on, raw, &chat.request, pieces);
            let both = if narrow {
                col()
                    .gap(10.)
                    .child(col().w_full().h((h * 0.22).max(96.)).child(list))
                    .child(reader)
            } else {
                row()
                    .gap(18.)
                    .child(col().w(LIST).h_full().child(list))
                    .child(col().grow(1.).w(0.).h_full().child(reader))
            };
            body.child(filters(on, raw, pieces).key("raw-filters"))
                .child(tape(on, raw, pieces).key("raw-tape"))
                .child(both.key("raw-parts").w_full().grow(1.).min_h(0.))
        }
    };
    Dialog::new("raw-context", tr(on, "Raw context", "บริบทแบบ Raw"))
        .open(true)
        .width(width)
        .height((h - if narrow { 32. } else { 96. }).clamp(0., 680.))
        .body_padded(false)
        .body_scrollable(false)
        .close_label(tr(on, "Close", "ปิด"))
        .on_close(|s: &mut Screen| s.inspect.raw = None)
        .child(body)
        .build(&on.kit, over);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(slot: &str, tokens: u64) -> Piece {
        Piece {
            slot: slot.into(),
            wire: String::new(),
            role: String::new(),
            kind: "system".into(),
            title: String::new(),
            tokens,
            size: 0,
        }
    }

    #[test]
    fn a_slot_has_one_head_that_tells_what_it_holds() {
        let pieces = [
            piece("system", 5),
            piece("tools", 2),
            piece("tools", 3),
            piece("messages", 1),
        ];
        let told = |filter| -> Vec<String> {
            let told = entries(&pieces, filter).into_iter().map(|entry| match entry {
                Entry::Head { slot, count, tokens } => format!("{slot} {count} {tokens}"),
                Entry::Piece(at) => at.to_string(),
            });
            told.collect()
        };
        assert_eq!(
            told(Filter::All),
            ["system 1 5", "0", "tools 2 5", "1", "2", "messages 1 1", "3"]
        );
        assert_eq!(told(Filter::Tools), ["tools 2 5", "1", "2"]);
        assert!(entries(&[], Filter::All).is_empty());
    }

    #[test]
    fn what_is_copied_is_what_is_shown() {
        let mut piece = PieceText {
            at: 0,
            text: r#"{"b":1,"a":[]}"#.into(),
            output: None,
        };
        let input = "{\n  \"b\": 1,\n  \"a\": []\n}";
        assert_eq!(copies(&piece, Side::Both), input);
        piece.output = Some("{not json".into());
        assert_eq!(copies(&piece, Side::Both), format!("{input}\n\n{{not json"));
        assert_eq!(copies(&piece, Side::Output), "{not json");
    }
}
