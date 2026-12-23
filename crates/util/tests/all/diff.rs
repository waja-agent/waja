use waja_util::diff::patch;

#[test]
fn what_changed_stands_between_three_lines_that_did_not() {
    let before = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
    let after = before.replace("5\n", "five\nand a half\n");
    assert_eq!(
        patch("src/a b.txt", Some(before), Some(&after)),
        "--- a/src/a b.txt\n+++ b/src/a b.txt\n\
         @@ -2,7 +2,8 @@\n 2\n 3\n 4\n-5\n+five\n+and a half\n 6\n 7\n 8\n"
    );
}

#[test]
fn changes_that_stand_apart_are_told_apart_and_near_ones_together() {
    let lines: Vec<String> = (1..=20).map(|n| format!("{n}\n")).collect();
    let with = |changed: &[usize]| -> String {
        let line = |(n, line): (usize, &String)| match changed.contains(&(n + 1)) {
            true => format!("new {line}"),
            false => line.clone(),
        };
        lines.iter().enumerate().map(line).collect()
    };
    let hunks = |changed: &[usize]| {
        let patch = patch("a", Some(&lines.concat()), Some(&with(changed)));
        let heads: Vec<String> = patch
            .lines()
            .filter(|l| l.starts_with("@@"))
            .map(str::to_owned)
            .collect();
        heads
    };
    assert_eq!(hunks(&[2, 18]), ["@@ -1,5 +1,5 @@", "@@ -15,6 +15,6 @@"]);
    assert_eq!(hunks(&[5, 12]), ["@@ -2,14 +2,14 @@"], "their lines around them touch");
    assert_eq!(hunks(&[5, 13]), ["@@ -2,7 +2,7 @@", "@@ -10,7 +10,7 @@"]);
}

#[test]
fn a_file_that_comes_or_goes_has_no_other_side() {
    assert_eq!(
        patch("a", None, Some("x\ny")),
        "--- /dev/null\n+++ b/a\n@@ -0,0 +1,2 @@\n+x\n+y\n\\ No newline at end of file\n"
    );
    assert_eq!(
        patch("a", Some("x\n"), None),
        "--- a/a\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n"
    );
    assert_eq!(patch("a", None, Some("")), "--- /dev/null\n+++ b/a\n");
}

#[test]
fn a_line_break_at_the_end_that_comes_is_a_change() {
    assert_eq!(
        patch("a", Some("x\ny"), Some("x\ny\n")),
        "--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n x\n-y\n\\ No newline at end of file\n+y\n"
    );
}

/// Takes the lines that a patch has of one side.
fn side(patch: &str, mark: char) -> String {
    let of = |line: &str| line.starts_with([mark, ' ']) && !line.starts_with("--- ") && !line.starts_with("+++ ");
    patch
        .lines()
        .filter(|line| of(line))
        .map(|line| format!("{}\n", &line[1..]))
        .collect()
}

#[test]
fn whatever_changed_the_patch_has_both_sides_and_no_line_more_than_it_needs() {
    // every pair of texts of up to four lines out of three kinds
    let texts: Vec<String> = (0..=4u32)
        .flat_map(|len| {
            (0..3u32.pow(len)).map(move |code| {
                (0..len)
                    .map(|at| ["a\n", "b\n", "c\n"][(code / 3u32.pow(at) % 3) as usize])
                    .collect()
            })
        })
        .collect();
    for before in &texts {
        for after in &texts {
            let patch = patch("f", Some(before), Some(after));
            if before == after {
                assert_eq!(patch, "--- a/f\n+++ b/f\n");
                continue;
            }
            assert_eq!((&side(&patch, '-'), &side(&patch, '+')), (before, after), "{patch}");
            let kept = patch.lines().filter(|line| line.starts_with(' ')).count();
            assert_eq!(kept, longest(before, after), "{before:?} {after:?}\n{patch}");
        }
    }
}

/// How many lines two texts have in common in the same order, by trying.
fn longest(a: &str, b: &str) -> usize {
    match (a.split_once('\n'), b.split_once('\n')) {
        (Some((x, xs)), Some((y, ys))) if x == y => 1 + longest(xs, ys),
        (Some((_, xs)), Some((_, ys))) => longest(xs, b).max(longest(a, ys)),
        _ => 0,
    }
}

#[test]
fn a_text_that_is_all_new_takes_no_time() {
    let text = |word: &str| (0..20_000).map(|n| format!("{word} {n}\n")).collect::<String>();
    let (before, after) = (text("old"), text("new"));
    let began = std::time::Instant::now();
    let patch = patch("a", Some(&before), Some(&after));
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
    assert_eq!(patch.lines().filter(|line| line.starts_with('+')).count(), 20_001);
}
