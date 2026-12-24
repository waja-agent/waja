//! What fills the context in rows: a category with its share, and below the chosen one the largest of
//! what it holds.
//!
//! Adapted from the ledger of the context tab of opencode's desktop app (MIT, Copyright (c) 2026
//! Anomaly).

use rune::{El, Tx, canvas_with, col, el, row, text, tok::TextStyle};

use super::super::parts::{self, icons};
use super::super::window::Screen;
use super::usage::{Bucket, REST, Usage, category, percent, short};
use super::{choose, map, over, raw, tr};
use crate::look::{self, Ground};

/// How many of what a category holds are shown at first.
const FIRST: usize = 8;
/// Where the rows below a category begin, and where every row ends.
const INDENT: f32 = 33.;
const SIDE: f32 = 12.;

/// A number that ends where the one above it does.
fn number(words: String, width: f32, font: TextStyle, colour: rune::Color) -> El {
    row().w(width).justify_end().child(text(words).font(font).color(colour))
}

/// How much of a row is seen while another one matters.
fn seen(s: &Screen, usage: &Usage, kind: &str) -> f32 {
    let (over, chosen) = (s.inspect.over, s.inspect.chosen);
    match (over, chosen) {
        _ if usage.is(over.or(chosen), kind) => 1.,
        (Some(_), _) => 0.7,
        (None, Some(_)) => 0.54,
        (None, None) => 1.,
    }
}

fn bar(on: &Ground, wide: f32, part: f64, seen: f32, fill: impl FnOnce(f32) -> El) -> El {
    let full = (part.clamp(0., 1.) as f32 * wide).round();
    el().w(wide)
        .h(3.)
        .radius(1.5)
        .fill(on.third().alpha(seen))
        .children((full > 0.).then(|| fill(full.max(2.).min(wide)).absolute(0., 0.)))
}

fn category_row(s: &Screen, on: &Ground, usage: &Usage, bucket: &Bucket, inner: f32) -> El {
    let kind = bucket.category.kind;
    let wide = inner >= 420.;
    let opens = !bucket.items.is_empty();
    let chosen = usage.is(s.inspect.chosen, kind);
    let focus = usage.is(s.inspect.over.or(s.inspect.chosen), kind);
    let seen = seen(s, usage, kind);
    let tint = on.share(kind);
    let name = if wide {
        bucket.category.name(on)
    } else {
        bucket.category.short(on)
    };
    let hint = bucket.sent.filter(|_| wide && kind == "code").map(|sent| {
        if on.lang.english() {
            format!("{sent}% in")
        } else {
            format!("เข้า {sent}%")
        }
    });
    let (tokens, part) = (short(bucket.tokens), percent(bucket.share));
    let told = [Some(name), hint.as_deref(), Some(&tokens), Some(&part)];
    let label = told.into_iter().flatten().collect::<Vec<_>>().join(" ");
    let hint = hint.map(|says| text(says).font(look::MICRO).color(on.faint.alpha(seen)));
    let width = bar_width(inner);
    let share = bar(on, width, bucket.share, seen, |full| {
        let colour = if focus { on.ink } else { tint.dot };
        el().w(full).h(3.).radius(1.5).fill(colour.alpha(seen))
    });
    let mut line = row()
        .key(format!("share-row-{kind}"))
        .w_full()
        .h(28.)
        .px(SIDE)
        .gap(8.)
        .items_center()
        .child(
            rune::icon(bucket.category.icon, 13.)
                .color(if focus { on.ink } else { tint.icon.alpha(seen) })
                .a11y_hidden(),
        )
        .child(
            text(name)
                .font(if chosen { look::medium(look::UI) } else { look::UI })
                .color(on.ink.alpha(seen))
                .truncate()
                .grow(1.)
                .shrink(),
        )
        .children(hint)
        .child(share)
        .child(number(tokens, 42., look::medium(look::TOKENS), on.ink.alpha(seen)))
        .child(number(part, 36., look::MICRO, on.faint.alpha(seen)));
    if chosen {
        line = line.fill(on.first());
    } else if focus {
        line = line.fill(on.touched(on.paper));
    }
    if opens {
        line = line
            .role("button")
            .label(label)
            .expanded(s.inspect.chosen == Some(kind))
            .focusable(true)
            .press(on.press())
            .on_press(move |s: &mut Screen, _: &mut Tx| choose(s, kind));
    }
    over(line, kind)
}

fn bar_width(inner: f32) -> f32 {
    let part = if inner >= 420. { 0.22 } else { 0.16 };
    (inner * part).round().clamp(44., 116.)
}

/// A line below what a category holds that leads to more.
fn more(on: &Ground, key: String, says: String, colour: rune::Color) -> El {
    row()
        .key(key)
        .role("button")
        .label(says.clone())
        .focusable(true)
        .w_full()
        .h(24.)
        .pl(INDENT)
        .pr(SIDE)
        .items_center()
        .hover(on.hover())
        .press(on.press())
        .child(text(says).font(look::MICRO).color(colour).truncate())
}

/// The largest of what a category holds.
fn held(s: &Screen, on: &Ground, bucket: &Bucket) -> El {
    let kind = bucket.category.kind;
    let all = s.inspect.all.contains(kind);
    let shown = if all { bucket.items.len() } else { FIRST };
    let rows = bucket.items.iter().take(shown).enumerate().map(|(n, item)| {
        let label = parts::honest(&item.label);
        let at = item.at;
        row()
            .key(format!("share-item-{kind}-{n}"))
            .role("button")
            .label(format!("{label} {}", short(item.tokens)))
            .focusable(true)
            .w_full()
            .h(25.)
            .pl(INDENT)
            .pr(SIDE)
            .gap(8.)
            .items_center()
            .hover(on.hover())
            .press(on.press())
            .hover_group()
            .on_press(move |s: &mut Screen, tx: &mut Tx| raw::open(s, Some(at), tx))
            .child(text(label).font(look::PART).color(on.ink).truncate().grow(1.).shrink())
            .child(
                rune::icon(&icons::FOLD, 12.)
                    .color(on.icon_mute())
                    .a11y_hidden()
                    .group_opacity(0., 1.),
            )
            .child(number(short(item.tokens), 42., look::MICRO, on.mute))
    });
    let mut list = col().w_full().py(3.).fill(on.first()).children(rows);
    let hidden = bucket.items.len().saturating_sub(shown);
    if hidden > 0 {
        let says = if on.lang.english() {
            format!("Show {hidden} more")
        } else {
            format!("แสดงอีก {hidden} รายการ")
        };
        list = list.child(
            more(on, format!("share-more-{kind}"), says, on.faint).on_press(move |s: &mut Screen| {
                s.inspect.all.insert(kind);
            }),
        );
    }
    if bucket.count > bucket.items.len() as u64 {
        let (shown, all) = (bucket.items.len(), bucket.count);
        let says = if on.lang.english() {
            format!("Largest {shown} of {all} · View all in Raw")
        } else {
            format!("ใหญ่สุด {shown} จาก {all} · ดูทั้งหมดใน Raw")
        };
        list = list.child(
            more(on, format!("share-raw-{kind}"), says, on.mute)
                .on_press(|s: &mut Screen, tx: &mut Tx| raw::open(s, None, tx)),
        );
    }
    list
}

/// What was sent and nobody can say what it was, and below it why that can be.
fn rest(s: &Screen, on: &Ground, usage: &Usage, inner: f32) -> Vec<El> {
    let chosen = s.inspect.chosen == Some(REST);
    let seen = if seen(s, usage, REST) < 1. { 0.52 } else { 1. };
    let part = usage.part(usage.rest);
    let line = on.faint;
    let width = bar_width(inner);
    let share = bar(on, width, part, seen, |full| {
        canvas_with(move |size, _| map::hatch(size, line.alpha(seen))).size(full, 3.)
    });
    let (name, mute, faint) = (category(REST).name(on), on.mute.alpha(seen), on.faint.alpha(seen));
    let mut head = row()
        .key("share-row-rest")
        .role("button")
        .label(format!("{name} {} {}", short(usage.rest), percent(part)))
        .expanded(chosen)
        .focusable(true)
        .w_full()
        .h(30.)
        .px(SIDE)
        .gap(8.)
        .items_center()
        .hover(on.hover())
        .press(on.press())
        .on_press(|s: &mut Screen, _: &mut Tx| choose(s, REST))
        .child(
            rune::icon(category(REST).icon, 13.)
                .color(if chosen { on.ink } else { mute })
                .a11y_hidden(),
        )
        .child(text(name).font(look::UI).color(mute).truncate().grow(1.).shrink())
        .child(share)
        .child(number(short(usage.rest), 42., look::TOKENS, mute))
        .child(number(percent(part), 36., look::MICRO, faint));
    if chosen {
        head = head.fill(on.first());
    }
    let mut rows = vec![over(head, REST)];
    if chosen {
        let why = tr(
            on,
            "The model counts tokens in its own way, and its provider may add something to a request.",
            "โมเดลมีวิธีนับโทเคนของตัวเอง และผู้ให้บริการอาจเติมข้อมูลลงในคำขอ",
        );
        rows.push(
            col()
                .w_full()
                .pl(INDENT)
                .pr(SIDE)
                .py(7.)
                .fill(on.first())
                .child(text(why).font(look::MICRO).color(on.faint).wrap().w_full()),
        );
    }
    rows
}

/// A card of rows with thin lines between them.
pub(super) fn card(on: &Ground, rows: Vec<El>) -> El {
    let line = || el().w_full().h(0.5).fill(on.soft_border());
    let mut card = col()
        .w_full()
        .radius(6.)
        .clip_rounded(6.)
        .border(0.5, on.border())
        .fill(on.paper);
    for (n, row) in rows.into_iter().enumerate() {
        card = card.children((n > 0).then(line)).child(row);
    }
    card
}

/// A part of the page: its name, a number at the other end, and what it is about.
pub(super) fn part(on: &Ground, name: &'static str, count: String, body: El) -> El {
    col()
        .w_full()
        .gap(4.)
        .child(
            row()
                .w_full()
                .h(20.)
                .gap(8.)
                .items_center()
                .justify_between()
                .child(text(name).font(look::PART).color(on.mute).truncate().shrink())
                .child(text(count).font(look::MICRO).color(on.faint)),
        )
        .child(body)
}

/// Whether what nobody can account for is worth a row.
fn tells_rest(usage: &Usage) -> bool {
    usage.rest as f64 >= (usage.tokens as f64 * 0.015).max(400.)
}

/// What was said and done, and what is there before that.
pub(super) fn sections(s: &Screen, on: &Ground, usage: &Usage, inner: f32) -> Vec<El> {
    let (setup, session): (Vec<_>, Vec<_>) = usage.buckets.iter().partition(|bucket| bucket.category.setup);
    let last = if setup.is_empty() { 0 } else { 1 };
    let parts = [
        (tr(on, "Session", "บทสนทนา"), session),
        (tr(on, "Setup & rules", "การตั้งค่าและกฎ"), setup),
    ];
    let mut sections = Vec::new();
    for (n, (name, buckets)) in parts.into_iter().enumerate() {
        if buckets.is_empty() {
            continue;
        }
        let sum = buckets.iter().map(|bucket| bucket.tokens).sum();
        let mut rows = Vec::new();
        for bucket in buckets {
            let open = s.inspect.chosen == Some(bucket.category.kind) && !bucket.items.is_empty();
            let line = category_row(s, on, usage, bucket, inner);
            rows.push(if open {
                col().w_full().child(line).child(held(s, on, bucket))
            } else {
                line
            });
        }
        if n == last && tells_rest(usage) {
            rows.push(col().w_full().children(rest(s, on, usage, inner)));
        }
        sections.push(part(on, name, short(sum), card(on, rows)));
    }
    sections
}
