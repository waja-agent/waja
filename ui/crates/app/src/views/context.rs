//! Latest prompt size and cumulative token use are different quantities.
//! Only completed model streams contribute. Tool runtime belongs to wall time.
mod chart;

use super::{
    copied::{self, Size},
    panel::Tab,
    parts::{self, Kind, icons, lines, small, strong},
    picker,
    window::Screen,
};
use crate::{
    chat::{Chat, Slot},
    look::{self, Ground},
    shell::Action,
    words,
};
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;
use std::collections::BTreeMap;
use waja_protocol::Sample;

#[derive(Default)]
pub(super) struct Inspect {
    pub slot: Option<Slot>,
    answer: Option<u64>,
    trend: usize,
    raw: bool,
    expanded: Option<Option<u64>>,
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
fn compact(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..10000 => format!("{:.1}k", n as f64 / 1000.),
        10000..1000000 => format!("{:.0}k", n as f64 / 1000.),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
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

#[derive(Default)]
struct Totals {
    input: u64,
    output: u64,
    cached: u64,
    eligible: u64,
    decode: u64,
    generated: u64,
    ms: u64,
    calls: usize,
    missing: usize,
}
impl Totals {
    fn of<'a>(samples: impl Iterator<Item = &'a Sample>) -> Self {
        let mut t = Self::default();
        for s in samples {
            t.calls += 1;
            t.ms = t.ms.saturating_add(s.ms);
            t.input = t.input.saturating_add(s.input.unwrap_or_default());
            t.output = t.output.saturating_add(s.output.unwrap_or_default());
            if s.input.is_none() || s.output.is_none() {
                t.missing += 1;
            }
            if let (Some(n), Some(read)) = (s.input, s.cached) {
                t.cached = t.cached.saturating_add(read.min(n));
                t.eligible = t.eligible.saturating_add(n);
            }
            if let Some(output) = s.output
                && s.decode_ms > 0
            {
                t.decode = t.decode.saturating_add(s.decode_ms);
                t.generated = t.generated.saturating_add(output);
            }
        }
        t
    }
    fn speed(&self) -> String {
        if self.decode == 0 || self.generated == 0 {
            "— tok/s".into()
        } else {
            format!("{:.1} tok/s", self.generated as f64 * 1000. / self.decode as f64)
        }
    }
    fn tokens(&self) -> String {
        let n = self.input.saturating_add(self.output);
        if self.missing == 0 {
            n.to_string()
        } else if n > 0 {
            format!("≥{n}")
        } else {
            "—".into()
        }
    }
    fn cache(&self) -> String {
        if self.eligible == 0 {
            "—".into()
        } else {
            format!("{:.2}%", 100. * self.cached as f64 / self.eligible as f64)
        }
    }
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
    let used = if matches!(chat.items.last(), Some(crate::chat::Item::ManualCompacted)) {
        tr(on, "Compacted", "ย่อแล้ว").into()
    } else {
        latest.and_then(|s| s.input).map(compact).unwrap_or_else(|| "—".into())
    };
    let help = tr(on, "Context and token usage", "บริบทและการใช้โทเคน");
    let active = visible(s);
    let compacted = matches!(chat.items.last(), Some(crate::chat::Item::ManualCompacted));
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
    let line = row()
        .items_center()
        .gap(4.)
        .child(copy.group_opacity(seen(last || touch), 1.0));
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
        .role("button")
        .label(title)
        .focusable(true)
        .h_full()
        .shrink()
        .min_w(0.)
        .items_center()
        .gap(4.)
        .radius(look::radius::SMALL)
        .help(tr(on, "Show usage for this turn", "ดูการใช้งานรอบนี้"))
        .help_above()
        .on_press(move |s: &mut Screen, tx: &mut Tx| open(s, slot, Some(number), tx));
    for (n, fact) in facts.iter().enumerate() {
        told = told.children((n > 0).then(|| word("·")));
        told = told.child(word(fact).shrink().truncate_fade());
    }
    line.child(told.group_opacity(seen(touch), 1.0))
}

fn raw_line(on: &Ground, s: &Sample, index: usize) -> El {
    let label = match s.kind.as_str() {
        "compaction" => tr(on, "Context summary", "สรุปบริบท"),
        "approval" => tr(on, "Permission check", "ตรวจสิทธิ์"),
        "warming" => tr(on, "Cache kept warm", "ต่ออายุ cache"),
        "review" => tr(on, "Review", "ตรวจคำตอบ"),
        _ if s.tools.is_empty() => tr(on, "Reply", "ตอบกลับ"),
        _ => tr(on, "Tool request", "ขอใช้เครื่องมือ"),
    };
    let tools = s.tools.join(", ");
    let show = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
    let who = s.worker.map(|id| format!(" · #{id}")).unwrap_or_default();
    let t = Totals::of(std::iter::once(s));
    col()
        .w_full()
        .gap(3.)
        .py(6.)
        .child(lines(format!("{}  {label}{who}  {tools}", index + 1), on.ink).wrap_anywhere())
        .child(
            lines(
                format!(
                    "{} / {}  ·  {}  ·  {}",
                    s.provider,
                    model(s),
                    on.lang.took(s.ms as f64 / 1000.),
                    t.speed()
                ),
                on.mute,
            )
            .wrap_anywhere(),
        )
        .child(lines(
            format!(
                "↑ {}   ↓ {}   ·   Cache {}   ·   {} {}",
                show(s.input),
                show(s.output),
                show(s.cached),
                tr(on, "Thinking", "คิด"),
                show(s.reasoning)
            ),
            on.mute,
        ))
}

fn tool_names(samples: &[&Sample]) -> String {
    let mut names = BTreeMap::new();
    for name in samples.iter().flat_map(|s| &s.tools) {
        *names.entry(name).or_insert(0usize) += 1;
    }
    names
        .into_iter()
        .map(|(name, n)| format!("{name} ×{n}"))
        .collect::<Vec<_>>()
        .join("  ·  ")
}

pub(super) fn worker(on: &Ground, chat: &Chat, id: u64) -> Option<El> {
    let samples = if chat.works() || !chat.items.live.is_empty() {
        &chat.items.live
    } else {
        &chat.items.usage.last_key_value()?.1.samples
    };
    let group = samples.iter().filter(|s| s.worker == Some(id)).collect::<Vec<_>>();
    let first = group.first()?;
    let t = Totals::of(group.iter().copied());
    Some(
        col()
            .w_full()
            .gap(4.)
            .child(lines(format!("{} · {} tok · {}", model(first), t.tokens(), t.speed()), on.ink).wrap_anywhere())
            .children((!tool_names(&group).is_empty()).then(|| lines(tool_names(&group), on.mute).wrap_anywhere())),
    )
}

fn team(s: &Screen, on: &Ground, samples: &[Sample]) -> El {
    let mut groups = BTreeMap::<Option<u64>, Vec<&Sample>>::new();
    for sample in samples {
        groups.entry(sample.worker).or_default().push(sample);
    }
    let total = Totals::of(samples.iter());
    let header = if groups.keys().all(Option::is_none) {
        tr(on, "Agent", "เอเจนต์")
    } else if s.inspect.answer.is_some() {
        tr(on, "Team · this turn", "ทีม · รอบนี้")
    } else {
        tr(on, "Team · latest turn", "ทีม · รอบล่าสุด")
    };
    let mut list = col().w_full().gap(6.).child(
        row()
            .w_full()
            .items_center()
            .child(strong(header, on.ink))
            .child(el().grow(1.))
            .child(
                small(format!("{} tok  ·  {}", total.tokens(), total.speed()), on.ink).help(tr(
                    on,
                    "Output tokens per second of model generation, weighted by time",
                    "โทเคนขาออกต่อวินาทีที่โมเดลสร้างคำตอบ ถ่วงน้ำหนักตามเวลา",
                )),
            ),
    );
    for (id, streams) in groups {
        let first = streams[0];
        let name = if let Some(id) = id {
            let parent = first.parent.map(|p| format!("#{p} → ")).unwrap_or_default();
            format!("L{}  {parent}#{id}  {}", first.depth, on.lang.text(&first.role))
        } else {
            tr(on, "Lead", "หัวหน้าทีม").into()
        };
        let t = Totals::of(streams.iter().copied());
        let tools = tool_names(&streams);
        let open = s.inspect.expanded == Some(id);
        let label = format!(
            "{} · {} · {} {}",
            model(first),
            on.lang.took(t.ms as f64 / 1000.),
            t.calls,
            tr(on, if t.calls == 1 { "call" } else { "calls" }, "ครั้ง")
        );
        let mut b = col()
            .w_full()
            .gap(4.)
            .radius(8.)
            .padding(9.)
            .fill(on.field)
            .role("button")
            .expanded(open)
            .focusable(true)
            .hover_fill(on.touched(on.field))
            .key(format!("usage-agent-{id:?}"))
            .on_press(move |s: &mut Screen| s.inspect.expanded = (!open).then_some(id))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(5.)
                    .child(parts::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, on.mute))
                    .child(strong(name, on.ink).grow(1.).w(0.).wrap())
                    .child(small(format!("{} tok  ·  {}", t.tokens(), t.speed()), on.ink)),
            )
            .child(lines(label, on.mute).wrap_anywhere());
        if !tools.is_empty() {
            b = b.child(lines(tools, on.mute).wrap_anywhere())
        }
        if open {
            b = b.children(streams.iter().enumerate().map(|(i, s)| raw_line(on, s, i)))
        }
        list = list.child(b);
    }
    list
}

pub(super) fn threshold(s: &Screen, on: &Ground, width: f32) -> El {
    let current = s
        .shell
        .settings()
        .compact_at
        .unwrap_or(waja_protocol::Compose::DEFAULT_COMPACT_AT);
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

pub(super) fn pane(s: &Screen, on: &Ground, width: f32) -> El {
    let Some(chat) = s.shell.shown().and_then(|slot| s.shell.chat(slot)) else {
        return el();
    };
    let slot = chat.slot;
    let selected = s.inspect.answer.and_then(|id| chat.items.usage.get(&id));
    let recent = selected.or_else(|| chat.items.usage.last_key_value().map(|(_, v)| v));
    let batch = if selected.is_none() && !chat.items.live.is_empty() {
        &chat.items.live[..]
    } else {
        recent.map_or(&[][..], |t| t.samples.as_slice())
    };
    let all = || {
        chat.items
            .usage
            .values()
            .flat_map(|turn| &turn.samples)
            .chain(&chat.items.live)
    };
    let session = Totals::of(all());
    let history: Vec<_> = if selected.is_some() {
        batch.iter().filter(|s| main(s)).collect()
    } else {
        all().filter(|s| main(s)).collect()
    };
    let t = Totals::of(history.iter().copied());
    let name = if selected.is_some() {
        tr(on, "This turn", "รอบนี้")
    } else {
        tr(on, "Context", "บริบท")
    };
    let raw = s.inspect.raw;
    let top = row()
        .w_full()
        .items_center()
        .h(52.)
        .gap(6.)
        .window_drag_only()
        .child(
            row()
                .items_center()
                .gap(7.)
                .fill(on.button)
                .radius(7.)
                .px(10.)
                .h(28.)
                .child(parts::icon(&icons::METER, on.mute))
                .child(strong(name, on.ink)),
        )
        .children(selected.map(|_| {
            parts::button(on, Kind::Plain, tr(on, "Session", "ทั้งแชท"))
                .small()
                .on_press(move |s: &mut Screen, tx: &mut Tx| open(s, slot, None, tx))
                .build()
        }))
        .child(el().grow(1.))
        .child(
            parts::button(on, Kind::Plain, if raw { tr(on, "Chart", "กราฟ") } else { "Raw" })
                .small()
                .on_press(|s: &mut Screen| s.inspect.raw = !s.inspect.raw)
                .build()
                .key("usage-raw"),
        )
        .children((width >= 420. || s.studio.panes.full).then(|| super::panel::expand(s, on)))
        .child(
            parts::button(on, Kind::Plain, on.lang.text("ปิดแผง"))
                .small()
                .round(&icons::CLOSE)
                .on_press(|s: &mut Screen| s.close_panel())
                .build()
                .key("close-context"),
        );
    let mut body = col()
        .key(format!("usage-list-{slot}-{:?}-{raw}", s.inspect.answer))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(14.)
        .pt(12.)
        .pr(4.)
        .pb(24.)
        .scroll(ScrollSpec::default());
    if selected.is_none() {
        body = body.child(threshold(s, on, width - 46.));
    }
    let has_team = batch.iter().any(|m| m.worker.is_some());
    if !raw && has_team {
        body = body.child(team(s, on, batch));
    }
    if let Some(latest) = history.last() {
        if selected.is_none() && matches!(chat.items.last(), Some(crate::chat::Item::ManualCompacted)) {
            body = body.child(
                small(
                    tr(
                        on,
                        "Usage before compaction. Updates on the next reply.",
                        "ยอดก่อนย่อบริบท จะอัปเดตเมื่อได้รับคำตอบถัดไป",
                    ),
                    on.mute,
                )
                .wrap(),
            );
        }
        let limit = s.shell.window(latest);
        let heading = match (latest.input, limit) {
            (Some(n), Some(max)) if n > 0 && (n as f64 * 200.) < max as f64 => {
                format!("<1%  ·  {} / {}", compact(n), compact(max))
            }
            (Some(n), Some(max)) => format!(
                "{:.0}%  ·  {} / {}",
                n as f64 * 100. / max as f64,
                compact(n),
                compact(max)
            ),
            (Some(n), None) => format!("{} tok", compact(n)),
            _ => "— tok".into(),
        };
        body = body.child(
            row()
                .w_full()
                .items_center()
                .gap(8.)
                .child(meter(on, latest.input, limit))
                .child(text(heading).font(look::strong(look::TEXT)).color(on.ink))
                .child(
                    small(format!("{} {}", tr(on, "Cache hit", "อ่านจากแคช"), t.cache()), on.mute)
                        .wrap()
                        .shrink(),
                ),
        );
        if !raw {
            body = body.child(chart::charts(s, on, &history, latest, limit, width - 46.))
        }
    }
    let scope = if selected.is_some() {
        tr(on, "Turn total", "รวมรอบนี้")
    } else {
        tr(on, "Session total", "รวมทั้งแชท")
    };
    let sum = if selected.is_some() {
        Totals::of(batch.iter())
    } else {
        session
    };
    body = body
        .child(
            row()
                .w_full()
                .items_center()
                .child(strong(scope, on.ink))
                .child(el().grow(1.))
                .child(small(format!("{} tok", sum.tokens()), on.ink)),
        )
        .child(lines(
            format!(
                "{} {}    ·    {} {}    ·    {} {}",
                tr(on, "Input", "ขาเข้า"),
                sum.input,
                tr(on, "Output", "ขาออก"),
                sum.output,
                tr(on, "Calls", "จำนวนครั้ง"),
                sum.calls
            ),
            on.mute,
        ));
    if sum.missing > 0 {
        body = body.child(lines(
            tr(on, "Some calls have no token counts.", "บางคำขอไม่มีข้อมูลจำนวนโทเคน"),
            on.mute,
        ))
    }
    if raw {
        let data = if selected.is_some() {
            batch.iter().collect::<Vec<_>>()
        } else {
            all().collect()
        };
        let json = format!(
            "[{}]",
            data.iter().map(|v| v.value().to_string()).collect::<Vec<_>>().join(",")
        );
        body = body
            .child(
                parts::button(on, Kind::Plain, tr(on, "Copy JSON", "คัดลอก JSON"))
                    .small()
                    .icon(&icons::COPY)
                    .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::CopyText(json.clone()), tx))
                    .build(),
            )
            .children(data.into_iter().enumerate().rev().map(|(i, m)| raw_line(on, m, i)));
    } else if !has_team && !batch.is_empty() {
        body = body
            .child(small(
                if selected.is_some() {
                    tr(on, "This turn", "รอบนี้")
                } else {
                    tr(on, "Latest turn", "รอบล่าสุด")
                },
                on.mute,
            ))
            .child(team(s, on, batch));
    }
    col()
        .w(width)
        .h_full()
        .border(1., on.line)
        .radius(13.)
        .px(16.)
        .fill(on.paper)
        .child(top)
        .child(el().w_full().h(1.).fill(on.line))
        .child(body.scroll_bar_styled(on.bar()))
}
