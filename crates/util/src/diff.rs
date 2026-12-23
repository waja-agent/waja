//! What changed between two texts, as the patch of a file.

use std::ops::Range;

/// The lines around a change that stay as they are and are told with it.
const AROUND: usize = 3;
/// With more lines than these that go or come, all from the first to the last is told as changed. To find
/// what stays among them would take too long.
const MOST: usize = 1000;

/// Lines that go, and those that come in their place.
type Change = (Range<usize>, Range<usize>);

/// The change of the file `name`, as `git diff` would tell it. Without a text there is no file.
pub fn patch(name: &str, before: Option<&str>, after: Option<&str>) -> String {
    let (old, new) = (lines(before), lines(after));
    let name = name.replace(char::is_control, "?");
    let path = |side: &str, text: Option<&str>| match text {
        Some(_) => format!("{side}/{name}"),
        None => "/dev/null".into(),
    };
    let mut patch = format!("--- {}\n+++ {}\n", path("a", before), path("b", after));
    let changes = changes(&old, &new);
    let mut rest = changes.as_slice();
    while let Some(first) = rest.first() {
        // those whose lines around them touch are told together
        let near = rest
            .windows(2)
            .take_while(|pair| pair[1].0.start - pair[0].0.end <= 2 * AROUND);
        let (together, behind) = rest.split_at(near.count() + 1);
        let last = &together[together.len() - 1];
        rest = behind;
        let above = first.0.start.min(AROUND);
        let below = (old.len() - last.0.end).min(AROUND);
        let head = |from: usize, to: usize| {
            let (start, count) = (from - above, to + below + above - from);
            // where there is no line, it is told which one is before it
            match count {
                0 => format!("{start},0"),
                1 => format!("{}", start + 1),
                _ => format!("{},{count}", start + 1),
            }
        };
        patch.push_str(&format!(
            "@@ -{} +{} @@\n",
            head(first.0.start, last.0.end),
            head(first.1.start, last.1.end)
        ));
        let mut at = first.0.start - above;
        for (gone, come) in together {
            tell(&mut patch, ' ', &old[at..gone.start]);
            tell(&mut patch, '-', &old[gone.clone()]);
            tell(&mut patch, '+', &new[come.clone()]);
            at = gone.end;
        }
        tell(&mut patch, ' ', &old[at..at + below]);
    }
    patch
}

fn lines(text: Option<&str>) -> Vec<&str> {
    text.unwrap_or_default().split_inclusive('\n').collect()
}

fn tell(patch: &mut String, mark: char, lines: &[&str]) {
    for line in lines {
        patch.push(mark);
        patch.push_str(line);
        if !line.ends_with('\n') {
            patch.push_str("\n\\ No newline at end of file\n");
        }
    }
}

fn changes(old: &[&str], new: &[&str]) -> Vec<Change> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[start..], &new[start..]);
    let end = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let mut changes = vec![];
    let mut at = (0, 0);
    let ends = (a.len(), b.len());
    for (x, y) in kept(a, b).unwrap_or_default().into_iter().chain([ends]) {
        if (x, y) != at {
            changes.push((start + at.0..start + x, start + at.1..start + y));
        }
        at = (x + 1, y + 1);
    }
    changes
}

/// The most lines that stay, each by its place before and after, or `None` when more than [`MOST`] do not.
///
/// It is the greedy way of Eugene W. Myers, "An O(ND) Difference Algorithm and Its Variations" (1986). A
/// diagonal `k` holds the places whose distance from the start differs by `k` lines, and `far` how far one
/// gets on each with so many changes.
fn kept(a: &[&str], b: &[&str]) -> Option<Vec<(usize, usize)>> {
    let most = (a.len() + b.len()).min(MOST) as isize;
    let (ends, middle) = ((a.len() as isize, b.len() as isize), most + 1);
    // the diagonal that one comes from, with so many changes, and how far one was there
    let from = |far: &dyn Fn(isize) -> isize, k: isize, changes: isize| {
        let down = k == -changes || (k != changes && far(k - 1) < far(k + 1));
        if down { (k + 1, far(k + 1)) } else { (k - 1, far(k - 1)) }
    };
    let mut far = vec![0isize; 2 * middle as usize + 1];
    let mut were = vec![];
    for changes in 0..=most {
        were.push(far[(middle - changes - 1) as usize..=(middle + changes + 1) as usize].to_vec());
        for k in (-changes..=changes).step_by(2) {
            let (before, x) = from(&|k| far[(middle + k) as usize], k, changes);
            let mut x = if before > k { x } else { x + 1 };
            while x < ends.0 && x - k < ends.1 && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            far[(middle + k) as usize] = x;
            if x < ends.0 || x - k < ends.1 {
                continue;
            }
            // it is at both ends: the way back tells which lines stay
            let mut stay = vec![];
            let mut at = ends;
            for (changes, far) in were.iter().enumerate().rev() {
                let changes = changes as isize;
                let (k, x) = from(&|k| far[(k + changes + 1) as usize], at.0 - at.1, changes);
                while at.0 > x && at.1 > x - k && at.0 > 0 && at.1 > 0 {
                    at = (at.0 - 1, at.1 - 1);
                    stay.push((at.0 as usize, at.1 as usize));
                }
                at = (x, x - k);
            }
            stay.reverse();
            return Some(stay);
        }
    }
    None
}
