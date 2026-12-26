//! What the last request held, how the requests grew, and what the calls to the models took.
//!
//! The size of the last request and the tokens of all calls are different quantities. Only streams
//! that came to their end count. The time of tools belongs to that of the turn.
//!
//! The page is adapted from the context tab of opencode's desktop app (MIT, Copyright (c) 2026
//! Anomaly).
mod calls;
mod ledger;
mod map;
pub(super) mod raw;
mod time;
mod usage;

use std::collections::BTreeSet;

use rune::{El, FileDialogOptions, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;
use waja_protocol::{Compose, Sample, Share};

use super::{
    copied::{self, Size},
    panel::Tab,
    parts::{self, Kind, icons, strong},
    picker,
    window::Screen,
};
use crate::{
    chat::{Chat, Item, Slot},
    look::{self, Ground},
    shell::Action,
    words,
};
use calls::Totals;
pub(super) use calls::worker;
use usage::{Usage, short, whole};

#[derive(Default)]
pub(super) struct Inspect {
    pub slot: Option<Slot>,
    /// The turn whose calls are shown, or all of them.
    answer: Option<u64>,
    /// What the chart over time shows.
    mode: time::Mode,
    /// The category under the pointer, and the one that is picked out.
    over: Option<&'static str>,
    chosen: Option<&'static str>,
    /// Those that show all they hold.
    all: BTreeSet<&'static str>,
    /// The agent whose calls are listed.
    expanded: Option<Option<u64>>,
    raw: Option<raw::Raw>,
    /// The file could not be written.
    unsaved: bool,
}

/// Picks a category out, or shows all again.
pub(super) fn choose(s: &mut Screen, kind: &'static str) {
    s.inspect.chosen = (s.inspect.chosen != Some(kind)).then_some(kind);
}

/// Tells which category the pointer is on. Those that lie side by side leave no gap, so nothing
/// flickers on the way from one to the next.
fn over(el: El, kind: &'static str) -> El {
    el.on_hover_change(move |s: &mut Screen, inside: bool, _: &mut Tx| {
        if inside {
            s.inspect.over = Some(kind);
        } else if s.inspect.over == Some(kind) {
            s.inspect.over = None;
        }
    })
}

pub(super) fn visible(s: &Screen) -> bool {
    s.studio.panel == Some(Tab::Context) && s.inspect.slot.is_some() && s.inspect.slot == s.shell.shown()
}

fn open(s: &mut Screen, slot: Slot, answer: Option<u64>, tx: &mut Tx) {
    s.inspect = Inspect {
        slot: Some(slot),
        answer,
        ..Default::default()
    };
    s.select_panel(Tab::Context);
    s.act(Action::LoadModels, tx);
}

fn tr(on: &Ground, en: &'static str, th: &'static str) -> &'static str {
    if on.lang.english() { en } else { th }
}
fn model(s: &Sample) -> String {
    let effort = match s.effort.as_str() {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra",
        other => other,
    };
    format!("{} {effort}", picker::name(&s.model)).trim().to_string()
}
fn main(s: &Sample) -> bool {
    s.kind == "chat" && s.worker.is_none()
}
fn current(chat: &Chat) -> Option<&Sample> {
    chat.items
        .live
        .iter()
        .rev()
        .chain(chat.items.usage.values().rev().flat_map(|t| t.samples.iter().rev()))
        .find(|s| main(s))
}

/// How full the context is, as a ring.
fn meter(on: &Ground, used: Option<u64>, limit: Option<u64>) -> El {
    // a ring of 14 points with a line of 1.5, drawn at 16
    const RADIUS: f32 = 6.25 * 16. / 14.;
    const LINE: f32 = 1.5 * 16. / 14.;
    let arc = |fraction: f32| {
        (0..=48)
            .map(|i| {
                let a = fraction * std::f32::consts::TAU * i as f32 / 48.;
                [8. + RADIUS * a.sin(), 8. - RADIUS * a.cos()]
            })
            .collect::<Vec<_>>()
    };
    let mut shape = rune::Shape::new().stroke(arc(1.), LINE, on.fourth());
    if let Some((used, limit)) = used.zip(limit)
        && used > 0
    {
        shape = shape.stroke(arc((used as f32 / limit as f32).min(1.)), LINE, on.icon());
    }
    rune::canvas(shape).size(16., 16.).a11y_hidden()
}

pub(super) fn indicator(s: &Screen, on: &Ground, chat: &Chat, narrow: bool) -> Option<El> {
    let latest = current(chat);
    if latest.is_none() && chat.items.live.is_empty() {
        return None;
    }
    let slot = chat.slot;
    let used = if matches!(chat.items.last(), Some(Item::ManualCompacted)) {
        tr(on, "Compacted", "ย่อแล้ว").into()
    } else {
        latest.and_then(|s| s.input).map(short).unwrap_or_else(|| "—".into())
    };
    let help = tr(on, "Context and token usage", "บริบทและการใช้โทเคน");
    let active = visible(s);
    let compacted = matches!(chat.items.last(), Some(Item::ManualCompacted));
    let full = latest.and_then(|s| s.input).filter(|_| !compacted);
    let ring = meter(on, full, latest.and_then(|sample| s.shell.window(sample)));
    let button = row()
        .key("usage-context")
        .role("button")
        .label(if narrow { help.to_owned() } else { used.clone() })
        .expanded(active)
        .focusable(true)
        .tab_always(true)
        .h(28.)
        .px(6.)
        .gap(8.)
        .items_center()
        .radius(look::radius::CONTROL)
        .hover(on.hover())
        .press(on.press())
        .help(help)
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            if active && s.inspect.answer.is_none() {
                s.close_panel()
            } else {
                open(s, slot, None, tx)
            }
        })
        .child(ring)
        .children((!narrow).then(|| {
            text(used)
                .font(look::SLASH)
                .color(if on.kit.dark { on.faint } else { on.mute })
        }));
    Some(button)
}

/// The line below an answer: a button that copies it, and what it took. It comes with the pointer; the
/// button of the `last` answer is always there, and so is everything where nothing can point (`touch`).
pub(super) fn footer(s: &Screen, on: &Ground, chat: &Chat, number: u64, answer: &str, last: bool, touch: bool) -> El {
    let slot = chat.slot;
    let key = format!("copy-answer-{number}");
    let copy = answer.to_owned();
    let name = on.lang.text(words::COPY_ANSWER);
    let seen = |always: bool| if always { 1.0 } else { 0.0 };
    let copy = copied::button(on, &key, name, s.copied.has(&key), Size::Small, move || copy.clone());
    let own = format!("thread-from-answer-{number}");
    let start = super::room::thread::start_in_chat(s, on, slot, own, answer, last || touch);
    let line = row()
        .items_center()
        .gap(4.)
        .child(copy.group_opacity(seen(last || touch), 1.0))
        .children(start);
    let Some(stats) = chat.items.usage.get(&number) else {
        return line;
    };
    let lead = stats.samples.iter().filter(|s| main(s));
    let Some(newest) = lead.clone().next_back() else {
        return line;
    };
    let took = stats.seconds.map(|s| on.lang.lasted(s.clamp(0., 1e9).round() as u64));
    let all = Totals::of(lead);
    let speed = (all.decode > 0 && all.generated > 0).then(|| all.speed());
    let facts: Vec<String> = [Some(model(newest).to_string()), took, speed]
        .into_iter()
        .flatten()
        .collect();
    let word = |says: &str| text(says.to_string()).font(look::META).color(on.faint);
    let title = facts.join(" · ");
    let mut told = row()
        .key(format!("usage-{number}"))
        .label(title)
        .h_full()
        .shrink()
        .min_w(0.)
        .items_center()
        .gap(4.)
        .radius(look::radius::SMALL);
    // the page with all of it is that of the chat in the window
    told = match s.is_beside(slot) {
        true => told.role("group"),
        false => told
            .role("button")
            .focusable(true)
            .help(tr(on, "Show usage for this turn", "ดูการใช้งานรอบนี้"))
            .help_above()
            .on_press(move |s: &mut Screen, tx: &mut Tx| open(s, slot, Some(number), tx)),
    };
    for (n, fact) in facts.iter().enumerate() {
        told = told.children((n > 0).then(|| word("·")));
        told = told.child(word(fact).shrink().truncate_fade());
    }
    line.child(told.group_opacity(seen(touch), 1.0))
}

pub(super) fn threshold(s: &Screen, on: &Ground, width: f32) -> El {
    let current = s.shell.settings().compact_at.unwrap_or(Compose::DEFAULT_COMPACT_AT);
    let lang = on.lang;
    let step = |symbol: &'static str, label: &'static str, value: u8| {
        parts::button(on, Kind::Plain, symbol)
            .small()
            .off(!(1..=100).contains(&value))
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::SetCompactAt(value), tx))
            .build()
            .label(lang.text(label))
    };
    row()
        .w_full()
        .items_center()
        .gap(5.)
        .min_h(37.)
        .child(strong(lang.text("ย่ออัตโนมัติเมื่อถึง"), on.ink).grow(1.).shrink().wrap())
        .children([50, 70, 85, 95].into_iter().filter(|_| width >= 520.).map(|n| {
            let selected = n == current;
            parts::button(on, if selected { Kind::First } else { Kind::Plain }, format!("{n}%"))
                .small()
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::SetCompactAt(n), tx))
                .build()
                .key(format!("compact-at-{n}"))
                .role("radio")
                .checked(selected)
        }))
        .children((width >= 520.).then(|| el().w(1.).h(16.).mx(4.).fill(on.line)))
        .child(step("−", "ลดเกณฑ์การย่อบริบท", current.saturating_sub(1)))
        .child(
            row()
                .w(41.)
                .justify_center()
                .child(strong(format!("{current}%"), on.ink).key("compact-percent")),
        )
        .child(step("+", "เพิ่มเกณฑ์การย่อบริบท", current.saturating_add(1)))
}

/// The tokens of the last request and the window of its model, how much of it that is, and how much of
/// all input came from the cache.
fn head(s: &Screen, on: &Ground, usage: &Usage, cache: &str, inner: f32) -> El {
    let dot = || el().size(2., 2.).mx(7.).radius(1.).fill(on.faint);
    let (tokens, limit) = (usage.tokens, usage.limit);
    let part = limit.map(|limit| tokens as f64 * 100. / limit.max(1) as f64);
    let full = match part {
        _ if tokens == 0 => "—".into(),
        Some(part) if part < 0.5 => "<1%".into(),
        Some(part) => format!("{part:.0}%"),
        None => format!("{} tok", short(tokens)),
    };
    let exact = match limit {
        Some(limit) => format!("{} / {}", whole(tokens), whole(limit)),
        None => whole(tokens),
    };
    let room = limit.map(|limit| {
        if inner < 270. {
            short(tokens)
        } else {
            format!("{} / {}", short(tokens), short(limit))
        }
    });
    // under this there is no room for it beside the rest
    let beside = inner >= 380.;
    let caches = (cache != "—").then(|| cached(s, on, usage, cache, beside));
    let (beside, below) = if beside { (caches, None) } else { (None, caches) };
    let first = row()
        .grow(1.)
        .shrink()
        .clip_x()
        .items_center()
        .child(meter(on, Some(tokens), limit))
        .child(el().w(7.))
        .child(text(full).font(look::FULL).color(on.ink))
        .children(room.map(|room| {
            row()
                .key("room")
                .items_center()
                .child(dot())
                .child(text(room).font(look::TOKENS).color(on.mute))
        }))
        .children(beside.map(|caches| row().key("caches").items_center().child(dot()).child(caches)))
        .help(format!("{}: {exact}", tr(on, "Tokens", "โทเคน")));
    let button = |key: &str, name: &'static str| {
        row()
            .key(key.to_string())
            .role("button")
            .label(name)
            .focusable(true)
            .h(24.)
            .center()
            .radius(4.)
            .hover(on.hover())
            .press(on.press())
    };
    let export = tr(on, "Export as JSON", "ส่งออกเป็น JSON");
    col()
        .w_full()
        .gap(if below.is_some() { 6. } else { 8. })
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(first)
                .child(
                    button("usage-raw", "Raw")
                        .px(7.)
                        .help(tr(on, "Read the last request", "อ่านคำขอล่าสุด"))
                        .on_press(|s: &mut Screen, tx: &mut Tx| raw::open(s, None, tx))
                        .child(text("Raw").font(look::MICRO).color(on.faint)),
                )
                .child(
                    button("usage-export", export)
                        .w(24.)
                        .help(export)
                        .on_press(Screen::export_usage)
                        .child(rune::icon(&icons::DOWNLOAD, 13.).color(on.icon_mute()).a11y_hidden()),
                ),
        )
        .child(rail(s, on, usage))
        .children(below)
}

/// How much of all input came from the cache. A press shows it request by request.
fn cached(s: &Screen, on: &Ground, usage: &Usage, cache: &str, beside: bool) -> El {
    let active = s.inspect.mode == time::Mode::Cache;
    let name = format!("{} {cache}", tr(on, "Cache hit", "อ่านจากแคช"));
    let count = usage.steps.len();
    let help = if on.lang.english() {
        let requests = if count == 1 { "request" } else { "requests" };
        format!("Share of input tokens read from the cache ({count} {requests})")
    } else {
        format!("สัดส่วนโทเคนขาเข้าที่อ่านจากแคช ({count} คำขอ)")
    };
    row()
        .key("usage-cache")
        .role("button")
        .label(name.clone())
        .checked(active)
        .focusable(true)
        .h(22.)
        .radius(4.)
        .items_center()
        .hover(on.hover())
        .press(on.press())
        .help(help)
        .on_press(move |s: &mut Screen| {
            s.inspect.mode = if active { time::Mode::Added } else { time::Mode::Cache };
        })
        .child(
            text(name)
                .font(if beside { look::TOKENS } else { look::MICRO })
                .color(if active { on.ink } else { on.faint }),
        )
}

/// The whole window as a thin line with what fills it, and a tick where the chat is summarized.
fn rail(s: &Screen, on: &Ground, usage: &Usage) -> El {
    let all = usage.limit.unwrap_or_default().max(usage.tokens).max(1);
    let part = |tokens: u64| tokens as f32 / all as f32;
    let (over, chosen) = (s.inspect.over, s.inspect.chosen);
    let segment = |kind: &str, tokens: u64| {
        let focus = usage.is(over.or(chosen), kind);
        let dot = if kind == usage::REST {
            on.third()
        } else {
            on.share(kind).dot
        };
        let colour = match (over, chosen) {
            _ if focus => on.ink,
            (Some(_), _) => dot.alpha(0.36),
            (None, Some(_)) => dot.alpha(0.28),
            (None, None) => dot.alpha(0.92),
        };
        el().grow(part(tokens)).w(0.).h(4.).radius(1.).fill(colour)
    };
    let buckets = usage.buckets.iter().map(|bucket| (bucket.category.kind, bucket.tokens));
    let shown: Vec<_> = buckets
        .chain([(usage::REST, usage.rest)])
        .filter(|(_, tokens)| part(*tokens) >= 0.0025)
        .collect();
    let free = all.saturating_sub(shown.iter().map(|(_, tokens)| tokens).sum());
    let trigger = usage.trigger.filter(|trigger| (1..all).contains(trigger));
    let help = trigger.map(|trigger| {
        if on.lang.english() {
            format!("The tick is where the chat is summarized ({})", short(trigger))
        } else {
            format!("ขีดคือจุดที่จะย่อบริบทให้เอง ({})", short(trigger))
        }
    });
    let line = el()
        .w_full()
        .h(8.)
        .child(el().absolute(0., 2.).w_full().h(4.).radius(1.5).fill(on.second()))
        .child(
            row()
                .absolute(0., 2.)
                .w_full()
                .h(4.)
                .gap(1.)
                .children(shown.into_iter().map(|(kind, tokens)| segment(kind, tokens)))
                .children((free > 0).then(|| el().grow(part(free)).w(0.))),
        )
        .children(trigger.map(|trigger| {
            row()
                .absolute(0., 0.)
                .w_full()
                .h(8.)
                .child(el().grow(part(trigger)).w(0.))
                .child(el().w(1.5).h(8.).radius(0.75).fill(on.faint.alpha(0.85)))
                .child(el().grow(1. - part(trigger)).w(0.))
        }));
    match help {
        Some(help) => line.help(help),
        None => line,
    }
}

/// The tab of the page, the way back to the whole chat, and the button that makes the page larger.
fn strip(s: &Screen, on: &Ground, slot: Slot, turn: bool, ring: El, width: f32) -> El {
    let name = if turn {
        tr(on, "This turn", "รอบนี้")
    } else {
        tr(on, "Context", "บริบท")
    };
    let close = on.lang.text("ปิดแผง");
    let tab = row()
        .h(28.)
        .pl(8.)
        .pr(4.)
        .gap(6.)
        .items_center()
        .radius(look::radius::CONTROL)
        .fill(on.pressed(on.paper))
        .child(ring)
        .child(text(name).font(look::medium(look::UI)).color(on.ink))
        .child(
            row()
                .key("close-context")
                .role("button")
                .label(close)
                .help(close)
                .focusable(true)
                .tab_always(true)
                .size(20., 20.)
                .center()
                .radius(look::radius::SMALL)
                .hover(on.hover())
                .press(on.press())
                .on_press(|s: &mut Screen| s.close_panel())
                .child(rune::icon(&icons::CLOSE, 12.).color(on.icon_mute()).a11y_hidden()),
        );
    row()
        .w_full()
        .h(44.)
        .px(10.)
        .gap(6.)
        .items_center()
        .window_drag_only()
        .child(tab)
        .children(turn.then(|| {
            parts::button(on, Kind::Plain, tr(on, "Session", "ทั้งแชท"))
                .ghost()
                .on_press(move |s: &mut Screen, tx: &mut Tx| open(s, slot, None, tx))
                .build()
        }))
        .child(el().grow(1.))
        .children((width >= 420. || s.studio.panes.full).then(|| super::panel::expand(s, on)))
}

/// All calls that the page is about: those of one turn, or of the whole chat.
fn samples(chat: &Chat, answer: Option<u64>) -> Vec<&Sample> {
    match answer.and_then(|number| chat.items.usage.get(&number)) {
        Some(turn) => turn.samples.iter().collect(),
        None => {
            let turns = chat.items.usage.values().flat_map(|turn| &turn.samples);
            turns.chain(&chat.items.live).collect()
        }
    }
}

impl Screen {
    /// Closes the dialog with the last request. Whether it was open.
    pub(super) fn close_raw(&mut self) -> bool {
        self.inspect.raw.take().is_some()
    }

    /// Writes what the page is drawn from into a file that the user picks.
    fn export_usage(&mut self, tx: &mut Tx) {
        let Some(chat) = self.inspect.slot.and_then(|slot| self.shell.chat(slot)) else {
            return;
        };
        let samples = samples(chat, self.inspect.answer);
        let samples: Vec<_> = samples.into_iter().map(Sample::value).collect();
        let context: Vec<_> = chat.items.context.iter().map(Share::value).collect();
        let told = serde_json::json!({"chat": chat.id, "context": context, "samples": samples});
        let told = format!("{told:#}\n");
        let name = chat.id.as_deref().unwrap_or("chat");
        let dialog = FileDialogOptions {
            file_name: Some(format!("context-{name}.json")),
            ..Default::default()
        };
        self.inspect.unsaved = false;
        tx.save_file(dialog, move |s: &mut Screen, answer, _| {
            let saved = match answer {
                Ok(None) => return,
                Ok(Some(path)) => s.host.as_ref().is_some_and(|host| host.save_text(&told, &path)),
                Err(_) => false,
            };
            s.inspect.unsaved = !saved;
        });
    }
}

pub(super) fn pane(s: &Screen, on: &Ground, width: f32) -> El {
    let Some(chat) = s.shell.shown().and_then(|slot| s.shell.chat(slot)) else {
        return el();
    };
    let slot = chat.slot;
    let turn = s.inspect.answer.filter(|number| chat.items.usage.contains_key(number));
    let side = if width < 380. { 14. } else { 20. };
    let inner = (width - 2. * side).max(210.);
    let all = samples(chat, turn);
    let history: Vec<&Sample> = all.iter().copied().filter(|sample| main(sample)).collect();
    let limit = history.last().and_then(|last| s.shell.window(last));
    let percent = s.shell.settings().compact_at.unwrap_or(Compose::DEFAULT_COMPACT_AT);
    // of a turn before the last one only its own numbers are known
    let shares = turn.is_none().then_some(chat.items.context.as_slice());
    let usage = Usage::of(&history, shares, limit, percent);
    let word = |says: &'static str| text(says).font(look::MICRO).color(on.faint).wrap().w_full();
    let mut body = col()
        .key(format!("usage-list-{slot}-{turn:?}"))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(9.)
        .px(side)
        .pt(14.)
        .pb(18.)
        .scroll(ScrollSpec::default());
    if let Some(usage) = &usage {
        let cache = Totals::of(history.iter().copied()).cache();
        body = body.child(head(s, on, usage, &cache, inner));
        if s.inspect.unsaved {
            let says = tr(on, "Could not save the file.", "บันทึกไฟล์ไม่ได้");
            body = body.child(text(says).font(look::MICRO).color(on.bad).wrap().w_full());
        }
        if turn.is_none() && matches!(chat.items.last(), Some(Item::ManualCompacted)) {
            body = body.child(word(tr(
                on,
                "Usage before compaction. Updates on the next reply.",
                "ยอดก่อนย่อบริบท จะอัปเดตเมื่อได้รับคำตอบถัดไป",
            )));
        }
        if !usage.buckets.is_empty() {
            body = body.child(map::map(s, on, usage, inner));
        }
        if let Some(drift) = usage.drift {
            let says = if on.lang.english() {
                format!("The parts were estimated {drift}% too high and are scaled to what the provider counted.")
            } else {
                format!("ค่าประมาณของแต่ละส่วนสูงไป {drift}% จึงปรับลงให้ตรงกับยอดที่ผู้ให้บริการนับ")
            };
            body = body.child(text(says).font(look::MICRO).color(on.faint).wrap().w_full());
        }
        if !usage.steps.is_empty() {
            body = body.child(time::over_time(s, on, usage, inner));
        }
        body = body.children(ledger::sections(s, on, usage, inner));
    } else {
        body = body.child(
            col()
                .w_full()
                .px(16.)
                .py(32.)
                .gap(4.)
                .items_center()
                .radius(6.)
                .border(0.5, on.border())
                .child(strong(tr(on, "No context yet", "ยังไม่มีบริบท"), on.ink))
                .child(word(tr(
                    on,
                    "The first answer shows what fills the window.",
                    "คำตอบแรกจะบอกว่ามีอะไรอยู่ในบริบทบ้าง",
                ))),
        );
    }
    let sum = Totals::of(all.iter().copied());
    let name = if turn.is_some() {
        tr(on, "Turn total", "รวมรอบนี้")
    } else {
        tr(on, "Session total", "รวมทั้งแชท")
    };
    body = body.child(ledger::part(
        on,
        name,
        format!("{} tok", sum.tokens()),
        calls::sums(on, &sum),
    ));
    // the agents of the turn that is shown, or of the last one
    let latest = if turn.is_none() && !chat.items.live.is_empty() {
        Some(&chat.items.live)
    } else {
        let turns = &chat.items.usage;
        let found = match turn {
            Some(number) => turns.get(&number),
            None => turns.last_key_value().map(|(_, turn)| turn),
        };
        found.map(|turn| &turn.samples)
    };
    if let Some(latest) = latest.filter(|latest| !latest.is_empty()) {
        body = body.child(calls::team(s, on, latest));
    }
    let tokens = usage.as_ref().map(|usage| usage.tokens);
    let ring = meter(on, tokens, limit);
    col()
        .w(width)
        .h_full()
        .child(strip(s, on, slot, turn.is_some(), ring, width))
        .child(el().w_full().h(0.5).fill(on.border()))
        .child(body.scroll_bar_styled(on.bar()))
}
