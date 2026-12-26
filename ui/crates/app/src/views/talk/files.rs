//! What was done to files, as a card: a row for each of them, that opens to the lines that changed. Steps
//! that follow each other share a card, and all changes of one file its row.
//!
//! Adapted from the file tools of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::sync::Arc;

use rune::{El, Span, Tx, col, el, icon, memo, rich, row, text};
use rune_kit::diff::{FileDiff, FileStatus};
use waja_protocol::StepState;

use super::super::parts::{self, file_icons, icons};
use super::{Chat, Ground, Item, Screen, diff, look, words};
use crate::chat::Slot;
use crate::language::Language;

/// How high a row is.
const ROW: f32 = 32.0;
/// How round the card is.
const ROUND: f32 = 8.0;
/// How far its edge stands from the lines before and behind it.
const APART: f32 = 6.0;

/// Whether what a step did to files stands in its place.
pub(super) fn is_change(item: &Item) -> bool {
    matches!(item, Item::Step { state: StepState::Ok, changes, .. } if !changes.is_empty())
}

/// A change among those of its step.
type Change = (Arc<[FileDiff]>, usize);

/// A file, and everything that the steps of a card did to it.
pub(super) struct File {
    pub path: String,
    changes: Vec<Change>,
}

impl File {
    fn all(&self) -> impl DoubleEndedIterator<Item = &FileDiff> {
        self.changes.iter().map(|(changes, n)| &changes[*n])
    }

    fn is_gone(&self) -> bool {
        self.all()
            .next_back()
            .is_some_and(|last| last.status == FileStatus::Deleted)
    }

    fn is_new(&self) -> bool {
        !self.is_gone() && self.all().next().is_some_and(|first| first.status == FileStatus::Added)
    }

    /// Whether it was not there before all of this, and is not there after it.
    pub fn is_passing(&self) -> bool {
        self.is_gone() && self.all().next().is_some_and(|first| first.status == FileStatus::Added)
    }

    /// How many lines came, and how many went.
    pub fn counts(&self) -> (usize, usize) {
        self.all().fold((0, 0), |(came, went), change| {
            (came + change.additions(), went + change.deletions())
        })
    }
}

/// The files that these steps changed, in the order in which each was changed first.
pub(super) fn of<'a>(steps: impl Iterator<Item = &'a Item>) -> Vec<File> {
    let mut files: Vec<File> = vec![];
    for item in steps.filter(|item| is_change(item)) {
        let Item::Step { changes, .. } = item else { continue };
        for (n, change) in changes.iter().enumerate() {
            let change = (change.path(), (Arc::clone(changes), n));
            match files.iter_mut().find(|file| file.path == change.0) {
                Some(file) => file.changes.push(change.1),
                None => files.push(File {
                    path: change.0.to_string(),
                    changes: vec![change.1],
                }),
            }
        }
    }
    files
}

pub(super) fn card(s: &Screen, on: &Ground, chat: &Chat, steps: &[usize]) -> Option<El> {
    let first = chat.items.number(*steps.first()?);
    let done = steps
        .iter()
        .flat_map(|n| std::iter::once(&chat.items[*n]).chain(chat.items.repeats(*n)));
    let files = of(done);
    (!files.is_empty()).then(|| rows(s, on, chat.slot, files, first, false).py(APART))
}

/// What the head of a file is known by, in the conversation or `beside` it.
pub(super) fn key(beside: bool, first: u64, path: &str) -> String {
    let place = if beside { "beside" } else { "file" };
    format!("{place}-{first}-{path}")
}

/// A row for each file, that opens to its lines. `first` is the number of the step that began it.
pub(super) fn rows(s: &Screen, on: &Ground, slot: Slot, files: Vec<File>, first: u64, beside: bool) -> El {
    let last = files.len().saturating_sub(1);
    let rows = files.into_iter().enumerate().map(|(n, file)| {
        let id = (slot, first, file.path.clone());
        let open = if beside { &s.beside_files } else { &s.open_files }.contains(&id);
        let place = Place {
            first: n == 0,
            last: n == last,
        };
        let version = (
            id.clone(),
            (open, place.first, place.last, file.changes.len()),
            (on.lang, on.kit.dark, [on.paper, on.ink, on.mute, on.good, on.bad]),
            rune::text::font_epoch(),
        );
        let key_of_head = key(beside, first, &file.path);
        let key = format!("changed-{key_of_head}");
        memo(key.clone(), version, || {
            let head =
                head(on, key_of_head.clone(), &file, open, place).on_press(move |s: &mut Screen, tx: &mut Tx| {
                    let open = if beside { &mut s.beside_files } else { &mut s.open_files };
                    let shuts = open.remove(&id);
                    if !shuts {
                        open.insert(id.clone());
                    }
                    // the row stays under the pointer, but at the end of the chat what opens is followed
                    if beside || shuts || !s.is_at_end(slot) {
                        tx.keep_on_screen(key_of_head.clone());
                    }
                });
            let head = row().w_full().fill(on.paper).child(head);
            // two rows share the line between them
            let shared = if place.first { 0.0 } else { -1.0 };
            let file_row = col().key(key).w_full().mt(shared);
            if !open {
                return file_row.child(head);
            }
            // its name stays as long as anything of its lines is seen
            file_row.child(head.sticky_top(0.0)).child(body(on, &file, place.last))
        })
    });
    col().w_full().children(rows)
}

/// Where a row stands in its card.
#[derive(Clone, Copy)]
struct Place {
    first: bool,
    last: bool,
}

fn head(on: &Ground, key: String, file: &File, open: bool, place: Place) -> El {
    let path = parts::honest(&file.path);
    let folder = path.rfind('/').map_or(0, |at| at + 1);
    let name = if folder == 0 {
        text(path.clone()).font(look::PATH).color(on.ink).truncate_fade()
    } else {
        // the folders are cut first, from the beginning on
        rich(path.clone(), vec![Span::new(folder, path.len()).color(on.ink)])
            .font(look::PATH)
            .color(on.mute)
            .truncate_head()
    };
    let (told, change) = change(on, file);
    let info = row()
        .h_full()
        .gap(8.)
        .items_center()
        .grow(1.)
        .shrink()
        .min_w(0.)
        .child(icon(file_icons::of(&path), 16.).a11y_hidden())
        .child(name.dir(rune::Direction::Ltr).shrink().min_w(0.))
        .children(change);
    let top = if place.first { ROUND } else { 0.0 };
    let bottom = if place.last && !open { ROUND } else { 0.0 };
    row()
        .key(key)
        .role("button")
        .label(format!("{path}{told}"))
        .expanded(open)
        .focusable(true)
        .w_full()
        .h(ROW)
        .px(12.)
        .gap(20.)
        .items_center()
        .fill(on.paper)
        .hover(on.hardly())
        .border(1., on.border())
        .border_layout()
        .corners([top, top, bottom, bottom])
        .child(info)
        .child(icon(&icons::GRABBER, 16.).color(on.ink).mr(-4.).a11y_hidden())
}

/// The same in words.
pub(super) fn told(on: &Ground, file: &File) -> String {
    change(on, file).0
}

/// What became of a file: that it is new or gone, or how many lines came and went. In words, and as it
/// is drawn.
fn change(on: &Ground, file: &File) -> (String, Option<El>) {
    let word = |says: &'static str, ink| {
        let says = on.lang.text(says);
        (format!(" {says}"), Some(text(says).font(look::CHANGE).color(ink)))
    };
    if file.is_gone() {
        return word(words::DELETED, on.changed(false).mark);
    }
    if file.is_new() {
        return word(words::CREATED, on.changed(true).mark);
    }
    let (came, went) = file.counts();
    let counts = [('+', came, on.good), ('-', went, on.bad)];
    let counts: Vec<_> = counts
        .into_iter()
        .filter(|(_, count, _)| *count > 0)
        .map(|(mark, count, ink)| (format!("{mark}{count}"), ink))
        .collect();
    let told = counts.iter().map(|(count, _)| format!(" {count}")).collect();
    let count = |(count, ink): (String, _)| text(count).font(look::COUNTS).color(ink);
    let drawn = (!counts.is_empty()).then(|| {
        row()
            .dir(rune::Direction::Ltr)
            .gap(8.)
            .items_center()
            .children(counts.into_iter().map(count))
    });
    (told, drawn)
}

/// The lines that changed, below the row of their file and with the same line around them.
fn body(on: &Ground, file: &File, last: bool) -> El {
    let round = if last { ROUND } else { 0.0 };
    let corners = |round: f32| [0.0, 0.0, round, round];
    let inner = (round - 1.0).max(0.0);
    let new = file.is_new();
    let end = file.changes.len() - 1;
    let changes = file.changes.iter().enumerate().map(|(n, (changes, at))| {
        let round = if n == end { inner } else { 0.0 };
        diff::lines(on, format!("lines-{n}"), (Arc::clone(changes), *at), new, round)
    });
    let edge = el()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .corners(corners(round))
        .border(1., on.border())
        .inert()
        .a11y_hidden();
    col()
        .w_full()
        .mt(-1.)
        .px(1.)
        .py(1.)
        .fill(on.first())
        .corners(corners(round))
        .clip_soft(0.0)
        .child(col().w_full().clip_soft(0.0).children(changes))
        .child(edge)
}

/// What a line of a change is called for who does not see it.
pub(super) fn line(lang: Language, came: Option<bool>, number: u32, says: &str) -> String {
    let says = says.trim();
    let what = match (lang.english(), came) {
        (true, Some(true)) => "Added, line",
        (true, Some(false)) => "Removed, line",
        (true, None) => "Line",
        (false, Some(true)) => "เพิ่มแล้ว บรรทัด",
        (false, Some(false)) => "ลบแล้ว บรรทัด",
        (false, None) => "บรรทัด",
    };
    format!("{what} {number}: {says}")
}
