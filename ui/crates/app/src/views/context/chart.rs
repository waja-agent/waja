use super::*;
use rune::Color;

struct Part {
    label: &'static str,
    color: Color,
    share: f64,
    tokens: u64,
    setup: bool,
}

fn style(on: &Ground, key: &str) -> (&'static str, Color, bool) {
    let (title, tint, setup) = match key {
        "skills" => (tr(on, "Skills", "ทักษะ"), 0xc18daa, true),
        "catalog" => (tr(on, "Tool catalog", "รายการเครื่องมือ"), 0x909cce, true),
        "context" => ("AGENTS.md", 0xd09679, true),
        "system" => (tr(on, "System", "ระบบ"), 0xb3b3b3, true),
        "shell" => ("Shell", 0x71ce93, false),
        "team" => (tr(on, "Team", "ทีม"), 0x9b8ede, false),
        "tools" => (tr(on, "Tools", "เครื่องมือ"), 0x84bddd, false),
        "media" => (tr(on, "Media", "สื่อ"), 0xe59793, false),
        _ => (tr(on, "Messages", "ข้อความ"), 0xe1c47a, false),
    };
    (title, Color::srgb(tint), setup)
}

fn parts(on: &Ground, latest: &Sample) -> Vec<Part> {
    let n = latest.input.unwrap_or_default();
    let sum: f64 = latest.parts.values().map(|&n| n as f64).sum();
    if sum <= 0. || n == 0 {
        return vec![];
    }
    let mut rows = latest
        .parts
        .iter()
        .map(|(key, &weight)| {
            let (label, color, setup) = style(on, key);
            let share = weight as f64 / sum;
            Part {
                label,
                color,
                setup,
                share,
                tokens: (n as f64 * share).floor() as u64,
            }
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| b.share.total_cmp(&a.share));
    let used = rows.iter().fold(0u64, |sum, p| sum.saturating_add(p.tokens));
    rows[0].tokens = rows[0].tokens.saturating_add(n.saturating_sub(used));
    rows
}
fn pct(v: f64) -> String {
    if v < 0.001 {
        "<0.1%".into()
    } else if v < 0.01 {
        format!("{:.1}%", v * 100.)
    } else {
        format!("{:.0}%", v * 100.)
    }
}
fn tiles(on: &Ground, parts: &[Part], width: f32) -> El {
    let mut map = row()
        .w_full()
        .h(104.)
        .gap(3.)
        .radius(9.)
        .padding(4.)
        .fill(on.field)
        .border(1., on.line);
    // The long tail shares its own column, with exact labels in the table below.
    let mut tail = 1f32;
    for (i, p) in parts.iter().enumerate() {
        if i >= 3 || p.share as f32 * width < 68. {
            let mut right = col().w(0.).grow(tail.max(0.03)).h_full().gap(2.);
            for other in &parts[i..] {
                let block = el()
                    .w_full()
                    .h(0.)
                    .grow((other.share as f32).max(0.012) * 100.)
                    .radius(4.)
                    .fill(look::toward(on.field, other.color, 0.44))
                    .help(format!(
                        "{}  ·  {}  ·  ≈{}",
                        other.label,
                        pct(other.share),
                        other.tokens
                    ));
                right = right.child(block);
            }
            return map.child(right);
        }
        let portion = p.share as f32;
        tail -= portion;
        let mut tile = col()
            .h_full()
            .w(0.)
            .grow(portion)
            .padding(8.)
            .radius(6.)
            .fill(look::toward(on.field, p.color, 0.23))
            .border(1., look::toward(on.field, p.color, 0.34));
        if portion * width > 92. {
            let name = if p.label == tr(on, "Tool catalog", "รายการเครื่องมือ") {
                tr(on, "Catalog", "เครื่องมือ")
            } else {
                p.label
            };
            tile = tile.child(strong(name, on.ink).w_full().wrap())
        } else {
            tile = tile.child(el().size(10., 10.).radius(3.).fill(p.color))
        }
        tile = tile.child(el().grow(1.)).child(strong(pct(p.share), on.ink));
        if portion * width > 81. {
            tile = tile.child(small(format!("≈{}", compact(p.tokens)), on.ink))
        }
        map = map.child(tile.help(format!("{} · ≈{}", p.label, p.tokens)));
    }
    map
}

fn history(on: &Ground, s: &Screen, steps: &[&Sample], width: f32) -> El {
    let mode = s.inspect.trend;
    let names = [tr(on, "Added", "เพิ่ม"), tr(on, "Total", "รวม"), tr(on, "Cache", "แคช")];
    let mut head = row()
        .w_full()
        .items_center()
        .gap(2.)
        .child(small(tr(on, "Over time", "ตามเวลา"), on.mute).shrink())
        .child(el().grow(1.));
    for (i, name) in names.into_iter().enumerate() {
        head = head.child(
            row()
                .role("button")
                .key(format!("usage-trend-{i}"))
                .focusable(true)
                .px(8.)
                .min_h(32.)
                .center()
                .radius(6.)
                .fill(if mode == i { on.button } else { on.paper })
                .hover_fill(on.touched(on.paper))
                .on_press(move |s: &mut Screen| s.inspect.trend = i)
                .child(small(name, if mode == i { on.ink } else { on.mute })),
        );
    }
    let start = steps.len().saturating_sub(40);
    let bars = (start..steps.len())
        .map(|i| {
            let m = steps[i];
            let n = match mode {
                1 => m.input,
                2 => m.cached,
                _ if i == 0 => m.input,
                _ => m.input.zip(steps[i - 1].input).map(|(a, b)| a.saturating_sub(b)),
            };
            (i, n)
        })
        .collect::<Vec<_>>();
    let peak = bars
        .iter()
        .filter(|(i, _)| mode != 0 || *i > 0)
        .filter_map(|x| x.1)
        .max()
        .unwrap_or(0);
    let mut plot = row().w_full().h(48.).gap(2.).items_end();
    for (i, n) in bars {
        let height = n.map_or(0., |v| {
            if v == 0 {
                1.
            } else {
                (46. * v as f32 / peak.max(1) as f32).clamp(3., 46.)
            }
        });
        let color = if i == 0 {
            on.edge
        } else if mode == 2 {
            Color::srgb(0x909cce)
        } else if let Some(tool) = steps[i - 1].tools.first() {
            style(on, if tool == "terminal" { "shell" } else { "team" }).1
        } else {
            style(on, "messages").1
        };
        plot = plot.child(
            el().grow(1.)
                .w(0.)
                .max_w(30.)
                .h(height.max(1.))
                .radius(1.)
                .fill(if n.is_none() { on.line } else { color })
                .help(format!(
                    "#{}  {}  {}",
                    i + 1,
                    names[mode],
                    n.map_or_else(|| "—".into(), |v| v.to_string())
                )),
        );
    }
    let label = |i: usize| {
        format!(
            "#{} · {}",
            i + 1,
            (if mode == 2 { steps[i].cached } else { steps[i].input })
                .map(compact)
                .unwrap_or_else(|| "—".into())
        )
    };
    col().w_full().gap(4.).child(head).child(
        col()
            .w_full()
            .fill(on.field)
            .radius(8.)
            .padding(9.)
            .gap(6.)
            .child(plot)
            .child(
                row()
                    .w_full()
                    .child(small(label(start), on.mute))
                    .child(el().grow(1.))
                    .children(
                        (width > 345. && steps.len() > 1 && peak > 0)
                            .then(|| small(format!("{} · {}", tr(on, "Peak", "สูงสุด"), compact(peak)), on.mute)),
                    )
                    .child(el().grow(1.))
                    .children((steps.len() > 1).then(|| small(label(steps.len() - 1), on.mute))),
            ),
    )
}

pub(super) fn charts(
    s: &Screen,
    on: &Ground,
    steps: &[&Sample],
    latest: &Sample,
    limit: Option<u64>,
    width: f32,
) -> El {
    let rows = parts(on, latest);
    let capacity = latest
        .input
        .zip(limit)
        .map(|(used, max)| (used as f32 / max as f32).clamp(0., 1.));
    let mut stack = col().w_full().gap(11.);
    if !rows.is_empty() {
        let fill = capacity.unwrap_or(1.);
        let mut strip = row().w_full().h(4.).fill(on.line).radius(2.);
        for p in &rows {
            strip = strip.child(el().h_full().w(0.).grow(p.share as f32 * fill * 1000.).fill(p.color));
        }
        if fill < 1. {
            strip = strip.child(el().w(0.).grow((1. - fill) * 1000.))
        }
        stack = stack
            .child(strip)
            .child(small(
                tr(on, "Context used  ·  estimated split", "บริบทที่ใช้  ·  สัดส่วนโดยประมาณ"),
                on.mute,
            ))
            .child(tiles(on, &rows, width));
    }
    stack = stack.child(history(on, s, steps, width));
    for setup in [false, true] {
        let subset: Vec<_> = rows.iter().filter(|p| p.setup == setup).collect();
        if subset.is_empty() {
            continue;
        }
        let title = if setup {
            tr(on, "Setup & rules", "การตั้งค่าและกฎ")
        } else {
            tr(on, "Session", "บทสนทนา")
        };
        let count = subset.iter().fold(0u64, |a, p| a.saturating_add(p.tokens));
        let mut table = col().w_full().radius(8.).border(1., on.line);
        for (i, p) in subset.iter().enumerate() {
            if i > 0 {
                table = table.child(el().w_full().h(1.).fill(on.line))
            }
            let w = (width * 0.20).clamp(44., 118.);
            table = table.child(
                row()
                    .w_full()
                    .items_center()
                    .px(10.)
                    .min_h(32.)
                    .gap(8.)
                    .child(el().size(8., 8.).radius(3.).fill(p.color))
                    .child(small(p.label, on.ink).grow(1.).w(0.).wrap())
                    .child(
                        row()
                            .w(w)
                            .h(4.)
                            .radius(2.)
                            .fill(on.line)
                            .child(el().w((w * p.share as f32).max(2.)).h_full().radius(2.).fill(p.color)),
                    )
                    .child(row().w(55.).justify_end().child(strong(compact(p.tokens), on.ink)))
                    .child(row().w(47.).justify_end().child(small(pct(p.share), on.mute))),
            );
        }
        stack = stack
            .child(
                row()
                    .w_full()
                    .child(small(title, on.mute))
                    .child(el().grow(1.))
                    .child(small(format!("≈{}", compact(count)), on.mute)),
            )
            .child(table);
    }
    stack
}
