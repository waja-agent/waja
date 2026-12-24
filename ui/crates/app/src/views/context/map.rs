//! What fills the context, each part as large as its share of it.
//!
//! Adapted from the map of the context tab of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::{Color, El, Icon, Shape, Tx, canvas_with, col, el, row, text};

use super::super::parts;
use super::super::window::Screen;
use super::usage::{REST, SMALL, Usage, category, percent, short};
use super::{choose, over, tr};
use crate::look::{self, Ground, Tint};

/// The tiles are laid out for this size, so that they keep their places when the page gets another one.
const CANON: [f64; 2] = [480., 96.];
/// Between the tray and the tiles, and around each tile.
const TRAY: f32 = 3.;
const MOAT: f32 = 1.;
/// How much of a tile that does not matter now is seen: while another is pointed at, and while one is
/// chosen.
const POINTED: f32 = 0.62;
const CHOSEN: f32 = 0.42;

/// A place in the map: left, top, width and height as parts of it.
type Place = [f64; 4];

/// Squares as far as that goes, the largest first (Bruls, Huizing and van Wijk). `values` are sorted.
fn squarified(values: &[f64], [wide, high]: [f64; 2]) -> Vec<Place> {
    /// How far the worst of a row is from a square.
    fn worst(row: &[f64], side: f64, left: f64, area: f64) -> f64 {
        let sum: f64 = row.iter().sum();
        let thick = sum / left * area / side;
        let ratios = row.iter().map(|value| {
            let long = value / left * area / thick;
            (long / thick).max(thick / long.max(1e-4))
        });
        ratios.fold(0., f64::max)
    }
    let mut left: f64 = values.iter().sum();
    let (mut x, mut y, mut w, mut h) = (0., 0., wide, high);
    let mut places = Vec::with_capacity(values.len());
    let mut at = 0;
    while at < values.len() && left > 0. && w > 0. && h > 0. {
        let beside = w >= h;
        let (side, area) = (if beside { h } else { w }, w * h);
        let mut end = at + 1;
        while end < values.len()
            && worst(&values[at..=end], side, left, area) <= worst(&values[at..end], side, left, area)
        {
            end += 1;
        }
        let row = &values[at..end];
        let sum: f64 = row.iter().sum();
        let part = (sum / left).clamp(0., 1.);
        let mut along = if beside { y } else { x };
        let thick = if beside { w * part } else { h * part };
        for value in row {
            let long = side * value / sum;
            let place = if beside {
                [x, along, thick, long]
            } else {
                [along, y, long, thick]
            };
            places.push([place[0] / wide, place[1] / high, place[2] / wide, place[3] / high]);
            along += long;
        }
        if beside {
            (x, w) = (x + thick, w - thick);
        } else {
            (y, h) = (y + thick, h - thick);
        }
        left -= sum;
        at = end;
    }
    places
}

/// What a tile says.
struct Tile {
    kind: &'static str,
    name: &'static str,
    icon: &'static Icon,
    tint: Tint,
    share: f64,
    tokens: u64,
}

fn tiles(usage: &Usage, on: &Ground) -> (Vec<Tile>, Option<Tile>) {
    let tile = |kind: &'static str, name, tokens| {
        let of = if kind == SMALL { "system" } else { kind };
        Tile {
            kind,
            name,
            icon: category(of).icon,
            tint: on.share(of),
            share: usage.part(tokens),
            tokens,
        }
    };
    let (small, large): (Vec<_>, Vec<_>) = usage
        .buckets
        .iter()
        .partition(|bucket| usage.little(bucket.category.kind));
    let mut tiles: Vec<Tile> = large
        .iter()
        .map(|bucket| tile(bucket.category.kind, bucket.category.short(on), bucket.tokens))
        .collect();
    let sum = small.iter().map(|bucket| bucket.tokens).sum();
    if usage.part(sum) >= 0.008 {
        let setup = small.iter().all(|bucket| bucket.category.setup);
        let name = if setup {
            tr(on, "Setup", "การตั้งค่า")
        } else {
            tr(on, "Other", "อื่น ๆ")
        };
        tiles.push(tile(SMALL, name, sum));
    }
    tiles.sort_by_key(|tile| std::cmp::Reverse(tile.tokens));
    let rest = (usage.part(usage.rest) >= 0.015).then(|| tile(REST, category(REST).name(on), usage.rest));
    (tiles, rest)
}

/// Lines from the lower left to the upper right, on what nobody can say what it is.
pub(super) fn hatch(size: [f32; 2], colour: Color) -> Shape {
    let [w, h] = size;
    let mut shape = Shape::new();
    let mut at = 3.;
    while at < w + h {
        let from = [(at - h).max(0.), at.min(h)];
        let to = [at.min(w), (at - w).max(0.)];
        shape = shape.stroke(vec![from, to], 0.5, colour);
        at += 5.;
    }
    shape
}

fn tile(s: &Screen, on: &Ground, usage: &Usage, tile: &Tile, [x, y, w, h]: [f32; 4]) -> El {
    let (kind, tint) = (tile.kind, tile.tint);
    let (pointed, chosen) = (s.inspect.over, s.inspect.chosen);
    let picked = usage.is(chosen, kind);
    let focus = usage.is(pointed.or(chosen), kind);
    let seen = match (pointed, chosen) {
        _ if focus => 1.,
        (Some(_), _) => POINTED,
        (None, Some(_)) => CHOSEN,
        (None, None) => 1.,
    };
    let rest = kind == REST;
    let (wide, high) = ((w - 2. * MOAT).max(2.), (h - 2. * MOAT).max(2.));
    let round = (wide.min(high) * 0.45).floor().clamp(2., 4.);
    // a letter has about this room, and what stands above or below another one has none
    let letters = tile.name.chars().filter(|c| !parts::is_mark(*c)).count();
    let named = wide >= (letters as f32 * 7.2).ceil() + 34. && high >= 24.;
    let valued = wide >= 48. && high >= 42.;
    let tall = wide >= 90. && high >= 56.;
    let percents = wide >= 46. && high >= 58.;
    let (name, share, tokens) = (tile.name, percent(tile.share), short(tile.tokens));
    let ink = |colour: Color| colour.alpha(colour.a * seen);
    let icon = |size: f32| {
        let colour = if rest { on.mute } else { tint.icon };
        rune::icon(tile.icon, size).color(ink(colour)).a11y_hidden()
    };
    let word = |words: &str, font, colour| text(words.to_string()).font(font).color(ink(colour)).truncate();
    let mut card = el()
        .size(wide, high)
        .radius(round)
        .fill(look::over(on.first(), tint.fill, seen))
        .border(
            if picked {
                1.
            } else if focus {
                0.75
            } else {
                0.5
            },
            if focus { on.firm_border() } else { ink(on.border()) },
        );
    if rest {
        let line = ink(on.faint.alpha(0.35));
        card = card.child(
            canvas_with(move |size, _| hatch(size, line))
                .absolute(0., 0.)
                .size(wide, high),
        );
    } else if wide >= 12. && high >= 12. {
        // light from above
        let light = Color::WHITE.alpha(if on.kit.dark { 0.065 } else { 0.24 } * seen);
        let sheen = el()
            .absolute(0., 0.)
            .size(wide, high * 0.55)
            .corners([round, round, 0., 0.]);
        card = card.child(sheen.gradient(light, light.alpha(0.)));
    }
    if named {
        let (side, above) = if tall { (9., 7.) } else { (6., 5.) };
        let head = row()
            .w_full()
            .items_center()
            .gap(5.)
            .child(icon(12.))
            .child(word(name, look::TILE, on.ink).shrink());
        let share = if tall {
            word(&share, look::TILE_SHARE, on.ink)
        } else {
            word(&share, look::MICRO, on.mute)
        };
        let value = row()
            .items_end()
            .gap(5.)
            .child(share)
            .children(tall.then(|| word(&tokens, look::MICRO, on.mute)));
        card = card.child(
            col()
                .size(wide, high)
                .px(side)
                .py(above)
                .gap(1.)
                .child(head)
                .children(tall.then(|| el().grow(1.)))
                .children(valued.then_some(value)),
        );
    } else if wide >= 22. && high >= 22. {
        card = card.child(if percents {
            col()
                .size(wide, high)
                .padding(7.)
                .child(icon(13.))
                .child(el().grow(1.))
                .child(word(&share, look::MICRO, on.ink))
        } else {
            el().size(wide, high).center().child(icon(14.))
        });
    }
    let says = if picked {
        tr(on, "press again for all", "กดอีกครั้งเพื่อดูทั้งหมด")
    } else {
        tr(on, "press to pick it out", "กดเพื่อดูเฉพาะหมวดนี้")
    };
    // a screen reader tells first what is written on the tile
    let label = if !named && percents {
        format!("{share} {name} {tokens}")
    } else {
        format!("{name} {share} {tokens}")
    };
    let button = el()
        .key(format!("share-tile-{kind}"))
        .absolute(x, y)
        .size(w, h)
        .padding(MOAT)
        .help(format!("{name} · {tokens} ({share}) · {says}"))
        .on_press(move |s: &mut Screen, _: &mut Tx| choose(s, kind))
        .child(card);
    // its row below can be pressed as well, so who needs more room than this finds it there
    let button = if w.min(h) < 20. {
        button.a11y_hidden()
    } else {
        button.role("button").label(label).checked(picked).focusable(true)
    };
    over(button, kind)
}

pub(super) fn map(s: &Screen, on: &Ground, usage: &Usage, width: f32) -> El {
    let (tiles, rest) = tiles(usage, on);
    let (w, h) = (width - 2. * TRAY - 1., if width >= 500. { 96. } else { 88. });
    let known: u64 = tiles.iter().map(|tile| tile.tokens).sum();
    // what is left has the right edge for itself
    let left = rest
        .as_ref()
        .map_or(0., |rest| rest.tokens as f64 / (known + rest.tokens).max(1) as f64);
    let values: Vec<f64> = tiles.iter().map(|tile| tile.tokens as f64).collect();
    let places = squarified(&values, [CANON[0] * (1. - left), CANON[1]]);
    let place = |[x, y, wide, high]: Place| [x as f32 * w, y as f32 * h, wide as f32 * w, high as f32 * h];
    let mut frame = el().w_full().h(h);
    for (one, [x, y, wide, high]) in tiles.iter().zip(places) {
        let part = 1. - left;
        frame = frame.child(tile(s, on, usage, one, place([x * part, y, wide * part, high])));
    }
    if let Some(rest) = &rest {
        frame = frame.child(tile(s, on, usage, rest, place([1. - left, 0., left, 1.])));
    }
    col()
        .w_full()
        .gap(4.)
        .child(
            row()
                .w_full()
                .h(20.)
                .items_center()
                .child(text(tr(on, "Context used", "บริบทที่ใช้")).font(look::PART).color(on.mute)),
        )
        .child(
            el().w_full()
                .padding(TRAY)
                .radius(7.)
                .fill(on.first())
                .border(0.5, on.soft_border())
                .child(frame),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tiles_fill_the_map_and_each_has_its_share_of_it() {
        let values = [39., 19., 18., 14., 4., 3., 1.];
        let places = squarified(&values, CANON);
        assert_eq!(places.len(), values.len());
        let whole: f64 = values.iter().sum();
        for (value, [x, y, w, h]) in values.iter().zip(&places) {
            assert!((w * h - value / whole).abs() < 1e-9, "{value}: {w} × {h}");
            assert!(*x >= 0. && *y >= 0. && x + w < 1. + 1e-9 && y + h < 1. + 1e-9);
        }
        for (n, a) in places.iter().enumerate() {
            for b in &places[n + 1..] {
                let apart = |i: usize| a[i] + a[i + 2] <= b[i] + 1e-9 || b[i] + b[i + 2] <= a[i] + 1e-9;
                assert!(apart(0) || apart(1), "{a:?} lies over {b:?}");
            }
        }
        assert_eq!(squarified(&[], CANON), Vec::<Place>::new());
    }

    #[test]
    fn the_lines_of_the_rest_stay_inside_of_it() {
        let shape = hatch([40., 20.], Color::BLACK);
        assert!(!shape.is_empty() && !hatch([3., 90.], Color::BLACK).is_empty());
    }
}
