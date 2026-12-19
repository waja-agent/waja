//! Lists and quotes that lie in one another. Each costs the layout a step, and a few hundred bytes of
//! an answer can hold hundreds of them, so only so many are taken for what they are.

use std::borrow::Cow;

/// A list entry or a quote that the next line may go on with.
#[derive(Clone, Copy)]
enum Open {
    Quote,
    /// With the column from which on something belongs to the entry.
    Entry(usize),
}

/// The text with at most `deepest` lists and quotes in one another. The mark of one that would lie deeper
/// stands there as it was written, and everything behind it too.
///
/// It may count one too many where the rules of Markdown are kinder, never one too few.
pub fn shallow(text: &str, deepest: usize) -> Cow<'_, str> {
    let mut open: Vec<Open> = vec![];
    let mut done = 0;
    let mut out = String::new();
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if let Some(at) = too_deep(line, &mut open, deepest) {
            out.push_str(&text[done..start + at]);
            out.push('\\');
            done = start + at;
        }
        start += line.len();
    }
    if done == 0 && out.is_empty() {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[done..]);
    Cow::Owned(out)
}

/// Where the first mark of the line stands that lies too deep: before the sign of a list entry or of a
/// quote, or before the point behind a number.
fn too_deep(line: &str, open: &mut Vec<Open>, deepest: usize) -> Option<usize> {
    let line = line.trim_end_matches(['\n', '\r']);
    if is_rule(line) {
        return None;
    }
    let bytes = line.as_bytes();
    let (mut at, mut column, mut within) = (0, 0, 0);
    loop {
        while let Some(blank @ (b' ' | b'\t')) = bytes.get(at) {
            column = if *blank == b'\t' {
                column / 4 * 4 + 4
            } else {
                column + 1
            };
            at += 1;
        }
        let (length, kind) = mark(&bytes[at..])?;
        while matches!(open.get(within), Some(Open::Entry(from)) if column >= *from) {
            within += 1;
        }
        let goes_on = matches!((kind, open.get(within)), (Open::Quote, Some(Open::Quote)));
        if !goes_on {
            open.truncate(within);
            if within == deepest {
                return Some(at + length - 1);
            }
            open.push(match kind {
                Open::Quote => Open::Quote,
                Open::Entry(_) => Open::Entry(column + length + 1),
            });
        }
        within += 1;
        at += length;
        column += length;
    }
}

/// The mark that these bytes begin with, and how long it is.
fn mark(bytes: &[u8]) -> Option<(usize, Open)> {
    let length = match bytes.first()? {
        b'>' => return Some((1, Open::Quote)),
        b'-' | b'+' | b'*' => 1,
        _ => {
            let digits = bytes.iter().take_while(|byte| byte.is_ascii_digit()).count();
            let point = matches!(bytes.get(digits), Some(b'.' | b')'));
            (digits > 0 && point).then_some(digits + 1)?
        }
    };
    let ends = matches!(bytes.get(length), None | Some(b' ' | b'\t'));
    ends.then_some((length, Open::Entry(0)))
}

/// A line of nothing but the same sign is a line across the text.
fn is_rule(line: &str) -> bool {
    let mut signs = line.chars().filter(|c| !c.is_whitespace());
    let Some(first @ ('-' | '*' | '_')) = signs.next() else {
        return false;
    };
    let mut count = 1;
    signs.all(|sign| {
        count += 1;
        sign == first
    }) && count >= 3
}
