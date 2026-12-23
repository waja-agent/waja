//! The lines of a change, one below the other: what went on red and what came on green, with a bar at the
//! edge and the words that differ on a stronger ground, and a quiet row where lines are left out. The code
//! of each stretch is coloured as a whole, so a comment over many lines keeps its colour.
//!
//! Adapted from the diffs of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Color, El, GrowthSpec, Span, col, el, row, text};
use rune_kit::diff::{FileDiff, Hunk, Line, LineKind};
use rune_kit::syntax::{Highlight, Highlighter, SyntaxTheme, lang_for_path};

use super::super::parts;
use super::{Ground, Screen, files, look};
use crate::language::Language;
use crate::look::Changed;

/// How high a line is.
const ROW: f32 = 24.0;
/// How round the ground of a word is that differs.
const WORD: f32 = 3.0;
/// The bar at the edge of what changed.
const BAR: f32 = 2.0;
/// A tab is as wide as so many spaces.
const TAB: &str = "  ";
/// Of more lines than these, only those are drawn that are seen.
const MOST: usize = 64;

/// The change `of` a file. All of a `new` one came, so nothing of it is marked. `round` is how round its
/// lower corners are.
pub(in crate::views) fn lines(on: &Ground, key: String, of: (Arc<[FileDiff]>, usize), new: bool, round: f32) -> El {
    let lines = Lines::new(on, of, new, round);
    let count = lines.rows.len();
    let all = col()
        .key(key)
        .dir(rune::Direction::Ltr)
        .w_full()
        .fill(on.code())
        .corners([0.0, 0.0, round, round]);
    if count <= MOST {
        return all.children((0..count).map(|n| lines.row(n).key(n.to_string())));
    }
    all.growth(GrowthSpec::default()).virtual_rows(
        count,
        ROW,
        |_: &Screen, n| Cow::Owned(n.to_string()),
        move |_: &Screen, n| lines.row(n),
    )
}

/// A row: a line by its stretch and its place there, or `None` where lines are left out.
type Row = Option<(usize, usize)>;

/// What each row is drawn from.
struct Lines {
    changes: Arc<[FileDiff]>,
    at: usize,
    new: bool,
    round: f32,
    rows: Vec<Row>,
    code: Vec<Code>,
    theme: SyntaxTheme,
    lang: Language,
    /// The ink of code that no token colours, that of numbers, that of a code for what nobody would see,
    /// the ground of a row between two stretches, and that of a line under the pointer.
    inks: [Color; 5],
    came: Changed,
    went: Changed,
    /// How wide a digit is, and the column of the numbers.
    digit: f32,
    numbers: f32,
    selection: Color,
}

impl Lines {
    fn new(on: &Ground, (changes, at): (Arc<[FileDiff]>, usize), new: bool, round: f32) -> Lines {
        let change = &changes[at];
        let mut rows = vec![];
        for (n, stretch) in change.hunks.iter().enumerate() {
            rows.extend((n > 0).then_some(None));
            rows.extend((0..stretch.lines.len()).map(|line| Some((n, line))));
        }
        let lang = lang_for_path(change.path());
        let code = change.hunks.iter().map(|stretch| Code::of(lang, stretch)).collect();
        let digit = rune::text::measure("0", &[], look::LINES_OF_CODE, None).0;
        let digits = change.last_line().max(1).ilog10().max(2) + 1;
        Lines {
            at,
            new,
            round,
            rows,
            code,
            theme: look::syntax(on),
            lang: on.lang,
            inks: [on.weak(), on.faint, on.bad, on.between(), on.over_code()],
            came: on.changed(true),
            went: on.changed(false),
            digit,
            numbers: digit * (2 + digits) as f32,
            selection: on.kit.selection(),
            changes,
        }
    }

    fn row(&self, n: usize) -> El {
        let [.., between, _] = self.inks;
        match self.rows[n] {
            Some((stretch, line)) => self.line(stretch, line, n + 1 == self.rows.len()),
            None => el().w_full().h(ROW).fill(between),
        }
    }

    fn line(&self, stretch: usize, n: usize, last: bool) -> El {
        let [ink, faint, bad, _, hover] = self.inks;
        let line = &self.changes[self.at].hunks[stretch].lines[n];
        let (changed, number) = match line.kind {
            LineKind::Added if self.new => (None, line.new),
            LineKind::Added => (Some(&self.came), line.new),
            LineKind::Removed => (Some(&self.went), line.old),
            LineKind::Context => (None, line.new),
        };
        let number = number.unwrap_or_default();
        let mut spans = self.theme.spans(&self.code[stretch].words(line, n), 0);
        if let Some(changed) = changed {
            let word = |words: &Range<usize>| {
                Span::new(words.start, words.end)
                    .bg(changed.words, 0.0)
                    .color(changed.ink)
            };
            spans.extend(line.changes.iter().map(word));
        }
        let (says, spans) = shown(&line.text, spans, bad);
        let came = changed.map(|_| line.kind == LineKind::Added);
        let says_it = files::line(self.lang, came, number, &says);
        let number = row().w(self.numbers).h(ROW).justify_end().items_center().child(
            text(number.to_string())
                .font(look::LINES_OF_CODE)
                .color(changed.map_or(faint, |changed| changed.bar)),
        );
        let code = text(says)
            .font(look::LINES_OF_CODE)
            .color(ink)
            .spans(spans)
            .span_radius(WORD)
            .wrap_anywhere()
            .selectable(true)
            .selection_color(self.selection);
        let code = code.grow(1.).min_w(0.).pl(2. * self.digit).pr(self.digit);
        let round = if last { self.round } else { 0.0 };
        let whole = row()
            .role("listitem")
            .label(says_it)
            .w_full()
            .min_h(ROW)
            .items_start()
            .corners([0.0, 0.0, round, round])
            .child(number.a11y_hidden())
            .child(code);
        match changed {
            None => whole.hover(hover),
            Some(changed) => {
                // it ends where the corner begins to turn
                let bar = el().w(BAR).fill(changed.bar);
                let bar = bar.pin(Some(0.0), Some(0.0), None, Some(round / 2.0));
                whole.fill(changed.ground).child(bar)
            }
        }
    }
}

/// The code of a stretch, coloured as it was and as it is now.
struct Code {
    sides: [Rc<[Highlight]>; 2],
    /// Where each line begins in its side.
    places: Vec<usize>,
}

/// The side that a line is coloured in: what went is in the first one only.
fn side(line: &Line) -> usize {
    usize::from(line.kind != LineKind::Removed)
}

impl Code {
    fn of(lang: Option<&str>, stretch: &Hunk) -> Code {
        let mut sides = [String::new(), String::new()];
        let mut places = Vec::with_capacity(stretch.lines.len());
        for line in &stretch.lines {
            places.push(sides[side(line)].len());
            let [was, is] = &mut sides;
            for (side, not) in [(was, LineKind::Added), (is, LineKind::Removed)] {
                if line.kind != not {
                    side.push_str(&line.text);
                    side.push('\n');
                }
            }
        }
        let colours = Highlighter::builtin();
        Code {
            sides: sides.map(|side| colours.highlight(lang, &side)),
            places,
        }
    }

    /// The tokens of a line, by their places in it.
    fn words(&self, line: &Line, n: usize) -> Vec<Highlight> {
        let all = &self.sides[side(line)];
        let (start, end) = (self.places[n], self.places[n] + line.text.len());
        let first = all.partition_point(|(token, _)| token.end <= start);
        let here = all[first..].iter().take_while(|(token, _)| token.start < end);
        here.map(|(token, paint)| (token.start.max(start) - start..token.end.min(end) - start, *paint))
            .collect()
    }
}

/// A line as it is shown, with its `spans` where their words are then: a tab is some spaces, and a
/// character that nobody would see is its code in `ink`.
fn shown(line: &str, spans: Vec<Span>, ink: Color) -> (String, Vec<Span>) {
    if !line.contains(parts::unseen) {
        return (line.to_string(), spans);
    }
    let mut shown = String::with_capacity(line.len() + 16);
    let (mut longer, mut codes) = (vec![], vec![]);
    for (at, c) in line.char_indices() {
        let from = shown.len();
        if !parts::unseen(c) {
            shown.push(c);
            continue;
        }
        if c == '\t' {
            shown.push_str(TAB);
        } else {
            shown.extend(c.escape_default());
            codes.push(Span::new(from, shown.len()).color(ink).bold());
        }
        longer.push((at as u32, (shown.len() - from - c.len_utf8()) as u32));
    }
    let moved = |at: u32| {
        at + longer
            .iter()
            .take_while(|(c, _)| *c < at)
            .map(|(_, more)| more)
            .sum::<u32>()
    };
    let spans = spans.into_iter().map(|span| Span {
        start: moved(span.start),
        end: moved(span.end),
        ..span
    });
    let spans = spans.chain(codes).collect();
    (shown, spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: Color = Color::WHITE;

    fn places(spans: &[Span]) -> Vec<(u32, u32)> {
        spans.iter().map(|span| (span.start, span.end)).collect()
    }

    #[test]
    fn a_tab_is_two_spaces_and_the_words_behind_it_keep_their_colour() {
        let (says, spans) = shown("\ta\tb", vec![Span::new(1, 2), Span::new(3, 4)], INK);
        assert_eq!(says, "  a  b");
        assert_eq!(places(&spans), [(2, 3), (5, 6)]);
        assert_eq!(shown("a b", vec![Span::new(2, 3)], INK).0, "a b");
    }

    #[test]
    fn what_nobody_would_see_in_a_line_is_told_by_its_code() {
        let (says, spans) = shown("a\u{202e}b\u{200b}", vec![Span::new(4, 5)], INK);
        assert_eq!(says, "a\\u{202e}b\\u{200b}");
        assert_eq!(places(&spans), [(9, 10), (1, 9), (10, 18)]);
        // Thai has marks that take no room of their own
        assert_eq!(shown("ที่นี่", vec![], INK).0, "ที่นี่");
    }

    #[test]
    fn the_code_of_a_stretch_is_coloured_as_a_whole() {
        let patch =
            "--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n /* one\n-two */ let a = 1;\n+two\n three */ let b = 2;\n";
        let changes = rune_kit::diff::parse(patch);
        let stretch = &changes[0].hunks[0];
        let code = Code::of(Some("rust"), stretch);
        let comment = |n: usize| {
            let line = &stretch.lines[n];
            let words = code.words(line, n);
            words.first().map(|(token, _)| line.text[token.clone()].to_string())
        };
        // what went is read with what was before it, and what came with what is behind it now
        let comments: Vec<_> = (0..4)
            .filter_map(comment)
            .map(|says| says.trim_end().to_string())
            .collect();
        assert_eq!(comments, ["/* one", "two */", "two", "three */"]);
    }
}
