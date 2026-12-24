//! How the context grew from one request to the next, how large it was, and how much of it came from the
//! cache of the provider.
//!
//! Adapted from the chart of the context tab of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{Color, El, Shape, canvas_with, col, el, row, text};

use super::super::window::Screen;
use super::tr;
use super::usage::{Step, Usage, short};
use crate::look::{self, Ground};

const HIGH: f32 = 44.;
/// Above the bars, and below them.
const ABOVE: f32 = 3.;
const BELOW: f32 = 1.;
const INNER: f32 = HIGH - ABOVE - BELOW;
/// Under this part of a request from the cache it counts as missed.
const MISSED: f64 = 0.5;

/// What the chart shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Added,
    Total,
    Cache,
}

/// Dots, so that an empty place is seen as one.
fn dots(colour: Color) -> El {
    const APART: f32 = 5.6;
    const SIZE: f32 = 1.4;
    let build = move |[w, h]: [f32; 2], _| {
        let mut shape = Shape::new();
        let mut y = 2.;
        while y + SIZE <= h {
            let mut x = 2.;
            while x + SIZE <= w {
                shape = shape.rect([x, y, SIZE, SIZE], colour);
                x += APART;
            }
            y += APART;
        }
        shape
    };
    canvas_with(build).absolute(0., 0.).w_full().h(HIGH).a11y_hidden()
}

/// The steps that share each of the columns.
fn columns(count: usize, most: usize) -> Vec<std::ops::Range<usize>> {
    let columns = count.min(most);
    let from = |column: usize| column * count / columns.max(1);
    (0..columns).map(|n| from(n)..from(n + 1).max(from(n) + 1)).collect()
}

/// What the steps of a column grew by the most.
fn mostly(steps: &[Step]) -> &'static str {
    let mut sums: Vec<(&'static str, u64)> = Vec::new();
    for step in steps {
        let Some(kind) = step.grew.first() else { continue };
        match sums.iter_mut().find(|(name, _)| name == kind) {
            Some((_, sum)) => *sum += step.added,
            None => sums.push((kind, step.added)),
        }
    }
    // of two that are even the first counts
    let most = sums.iter().rev().max_by_key(|(_, sum)| *sum);
    most.map_or("tools", |(kind, _)| kind)
}

fn bar(high: f32, colour: Color) -> El {
    el().grow(1.).w(0.).max_w(28.).h(high).radius(1.).fill(colour)
}

fn plot(on: &Ground, bars: impl Iterator<Item = El>) -> El {
    let ground = if on.kit.dark {
        on.third()
    } else {
        look::over(on.first(), Color::BLACK, 0.08)
    };
    el().w_full().h(HIGH).child(dots(ground.alpha(0.72))).child(
        row()
            .absolute(0., 0.)
            .w_full()
            .h(HIGH - BELOW)
            .gap(2.)
            .items_end()
            .children(bars),
    )
}

fn added(s: &Screen, on: &Ground, usage: &Usage, most: usize) -> (El, String) {
    let steps = &usage.steps;
    let columns = columns(steps.len(), most);
    let sums: Vec<u64> = columns
        .iter()
        .map(|column| steps[column.clone()].iter().map(|step| step.added).sum())
        .collect();
    // the first request would dwarf all that came after it
    let after = sums.iter().enumerate().skip(usize::from(sums.len() >= 4));
    let peak = after
        .max_by_key(|(n, sum)| (**sum, std::cmp::Reverse(*n)))
        .map_or(0, |(n, _)| n);
    let most = sums.get(peak).copied().unwrap_or_default().max(1);
    let chosen = s.inspect.over.or(s.inspect.chosen);
    let bars = columns.iter().zip(&sums).enumerate().map(|(n, (column, sum))| {
        if *sum == 0 {
            return bar(1., on.third());
        }
        let steps = &steps[column.clone()];
        let kind = mostly(steps);
        let high = (*sum as f32 / most as f32 * INNER).round().clamp(3., INNER);
        let hit = steps
            .iter()
            .flat_map(|step| &step.grew)
            .any(|kind| usage.is(chosen, kind));
        let dot = on.share(kind).dot;
        bar(
            high,
            match chosen {
                Some(_) if hit => on.ink,
                Some(_) => dot.alpha(0.3),
                None => dot.alpha(if n == peak { 0.96 } else { 0.8 }),
            },
        )
    });
    let bars: Vec<El> = bars.collect();
    let middle = if steps.len() > 1 {
        format!("{} +{}", tr(on, "peak", "สูงสุด"), short(most))
    } else {
        String::new()
    };
    (plot(on, bars.into_iter()), middle)
}

fn cache(on: &Ground, usage: &Usage, most: usize) -> (El, String) {
    let steps = &usage.steps;
    let missed = |step: &Step| step.number > 1 && (step.cached as f64) < step.tokens as f64 * MISSED;
    let bars = columns(steps.len(), most).into_iter().enumerate().map(|(n, column)| {
        let steps = &steps[column];
        let sum = |of: fn(&Step) -> u64| steps.iter().map(of).sum::<u64>() as f64;
        let part = (sum(|step| step.cached) / sum(|step| step.tokens).max(1.)).clamp(0., 1.);
        if part <= 0.01 {
            let colour = if n == 0 { on.third() } else { on.warning().alpha(0.85) };
            return bar(2., colour);
        }
        let high = (part as f32 * INNER).round().max(3.);
        if part < 0.65 && steps.iter().any(missed) {
            bar(high, on.warning().alpha(0.82))
        } else {
            bar(high, on.mute.alpha(if part >= 0.9 { 0.85 } else { 0.62 }))
        }
    });
    let bars: Vec<El> = bars.collect();
    let misses = steps.iter().filter(|step| missed(step)).count();
    let middle = match misses {
        0 => String::new(),
        1 => tr(on, "1 miss", "พลาด 1 ครั้ง").into(),
        n if on.lang.english() => format!("{n} misses"),
        n => format!("พลาด {n} ครั้ง"),
    };
    (plot(on, bars.into_iter()), middle)
}

/// The size of each request as a line, with what is below it filled.
fn total(on: &Ground, usage: &Usage) -> El {
    let sizes: Vec<f32> = usage.steps.iter().map(|step| step.tokens as f32).collect();
    let peak = sizes.iter().copied().fold(1., f32::max);
    let top = match usage.limit.map(|limit| limit as f32) {
        Some(limit) if peak >= limit * 0.35 => limit.max(peak * 1.04),
        _ => peak * 1.16,
    };
    let (ink, below) = (on.ink, on.ink.alpha(0.09));
    let build = move |[w, h]: [f32; 2], _| {
        let (left, right, above, under) = (2., 5., 6., 3.);
        let (wide, high) = (w - left - right, h - above - under);
        let base = above + high;
        let last = sizes.len().saturating_sub(1);
        let point = |(n, size): (usize, &f32)| {
            let x = if last == 0 { 0.5 } else { n as f32 / last as f32 };
            [left + x * wide, base - size / top * high]
        };
        let line: Vec<[f32; 2]> = sizes.iter().enumerate().map(point).collect();
        let mut shape = Shape::new();
        if let [first, .., end] = line[..] {
            let mut area = line.clone();
            area.extend([[end[0], base], [first[0], base]]);
            shape = shape.fill(area, below).stroke(line.clone(), 1.5, ink);
        }
        match line.last() {
            Some([x, y]) => shape.rounded_rect([x - 2.8, y - 2.8, 5.6, 5.6], 2.8, ink),
            None => shape,
        }
    };
    let curve = canvas_with(build).absolute(0., 0.).w_full().h(HIGH).a11y_hidden();
    plot(on, std::iter::empty()).child(curve)
}

pub(super) fn over_time(s: &Screen, on: &Ground, usage: &Usage, width: f32) -> El {
    let mode = s.inspect.mode;
    let most = match width {
        w if w >= 520. => 48,
        w if w >= 380. => 36,
        _ => 26,
    };
    let (Some(first), Some(last)) = (usage.steps.first(), usage.steps.last()) else {
        return el();
    };
    let ends = |step: &Step| format!("#{} · {}", step.number, short(step.tokens));
    let of = |step: &Step| (step.cached as f64 * 100. / step.tokens.max(1) as f64).round();
    let (title, (chart, middle), left, right) = match mode {
        Mode::Added => (
            tr(on, "Added over time", "เพิ่มขึ้นในแต่ละครั้ง"),
            added(s, on, usage, most),
            ends(first),
            ends(last),
        ),
        Mode::Total => (
            tr(on, "Cumulative growth", "ยอดรวมที่โตขึ้น"),
            (total(on, usage), String::new()),
            ends(first),
            ends(last),
        ),
        Mode::Cache => (
            tr(on, "Cache hit rate", "อัตราอ่านจากแคช"),
            cache(on, usage, most),
            "0–100%".into(),
            format!("{} {}%", tr(on, "last", "ล่าสุด"), of(last)),
        ),
    };
    let button = |key: &str, name: &'static str, to: Mode| {
        let active = mode == to;
        row()
            .key(format!("usage-trend-{key}"))
            .role("button")
            .checked(active)
            .label(name)
            .focusable(true)
            .h(20.)
            .px(4.)
            .items_center()
            .radius(3.)
            .hover(on.hover())
            .on_press(move |s: &mut Screen| s.inspect.mode = to)
            .child(
                text(name)
                    .font(if active { look::medium(look::MICRO) } else { look::MICRO })
                    .color(if active { on.mute } else { on.faint }),
            )
    };
    let word = |words: String, colour| text(words).font(look::MICRO).color(colour);
    col()
        .w_full()
        .gap(4.)
        .child(
            row()
                .w_full()
                .h(20.)
                .items_center()
                .gap(2.)
                .child(text(title).font(look::PART).color(on.mute).grow(1.).shrink().truncate())
                .child(button("added", tr(on, "Added", "เพิ่ม"), Mode::Added))
                .child(button("total", tr(on, "Total", "รวม"), Mode::Total))
                .child(button("cache", tr(on, "Cache", "แคช"), Mode::Cache)),
        )
        .child(
            col()
                .w_full()
                .px(10.)
                .pt(8.)
                .pb(5.)
                .gap(4.)
                .radius(6.)
                .fill(on.first())
                .border(0.5, on.soft_border())
                .child(chart)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(word(left, on.faint))
                        .child(word(middle, on.faint))
                        .child(word(right, on.mute)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_has_the_colour_of_what_grew_the_most_in_it() {
        let step = |kind, added| Step {
            number: 1,
            tokens: 0,
            cached: 0,
            added,
            grew: vec![kind, "messages"],
        };
        let steps = [step("shell", 30), step("thinking", 50), step("shell", 30)];
        assert_eq!(mostly(&steps), "shell");
        assert_eq!(mostly(&steps[..2]), "thinking");
        assert_eq!(mostly(&[step("files", 0), step("shell", 0)]), "files");
        assert_eq!(mostly(&[]), "tools");
    }

    #[test]
    fn every_step_has_its_place_in_one_column() {
        for (count, most) in [(0, 48), (1, 48), (7, 48), (48, 48), (74, 48), (500, 26)] {
            let columns = columns(count, most);
            assert_eq!(columns.len(), count.min(most));
            let steps: Vec<usize> = columns.iter().cloned().flatten().collect();
            assert_eq!(steps, (0..count).collect::<Vec<_>>(), "{count} in {most}");
        }
    }
}
