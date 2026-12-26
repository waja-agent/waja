//! What a turn did to files, as a card below its last words: how many files, their names, and the ways to
//! see the changes beside the chat and to take them back.

use rune::{El, Tx, col, el, row, text};

use super::super::panel::viewer;
use super::super::parts::{self, file_icons, small};
use super::files::{self, File};
use super::{Chat, Ground, Item, Items, Screen, label, look, words};
use crate::chat::Slot;
use crate::language::Language;
use crate::shell::Action;

/// So many files are named at first.
const FIRST: usize = 3;
/// So many files are open at first beside the chat. Each has its lines laid out.
const OPEN: usize = 10;

/// The steps of a turn that changed files.
pub(super) struct Changed {
    /// The steps themselves, by where they are in the list.
    steps: Vec<usize>,
    /// The row stands before the item here.
    pub end: usize,
    /// What the turn is called for `waja`, which can take the changes back then.
    turn: Option<String>,
}

/// The turns that changed files, but not the one that goes on, which begins at `now`.
pub(super) fn turns(items: &Items, now: usize) -> Vec<Changed> {
    let mut found: Vec<Changed> = vec![];
    // whether the user has said something since the last change
    let mut later = true;
    for (n, item) in items.iter().enumerate().take(now) {
        match item {
            Item::User { .. } | Item::Heard { .. } => {
                if let Some(last) = found.last_mut().filter(|_| !later) {
                    last.end = n;
                }
                later = true;
            }
            Item::Step { changes, turn, .. } if !changes.is_empty() || turn.is_some() => {
                // a message of the user can join a turn
                let same = |last: &&mut Changed| !later && turn.is_none() || turn.is_some() && last.turn == *turn;
                match found.last_mut().filter(same) {
                    Some(last) => {
                        last.steps.push(n);
                        last.end = now;
                    }
                    None => {
                        if let Some(last) = found.last_mut().filter(|_| !later) {
                            last.end = last.end_before(items, n);
                        }
                        found.push(Changed {
                            steps: vec![n],
                            end: now,
                            turn: turn.clone(),
                        });
                    }
                }
                later = false;
            }
            _ => {}
        }
    }
    found.retain(|turn| !files(items, turn).is_empty());
    found
}

/// The files of a turn, without those that came and went within it.
fn files(items: &Items, turn: &Changed) -> Vec<File> {
    let mut files = files::of(turn.steps.iter().map(|n| &items[*n]));
    files.retain(|file| !file.is_passing());
    files
}

impl Changed {
    /// The number of the first step, by which the card is known.
    pub fn number(&self, items: &Items) -> u64 {
        items.number(self.steps[0])
    }

    /// Where it ends when the step at `next` is of another turn, and the user said nothing between them.
    fn end_before(&self, items: &Items, next: usize) -> usize {
        let last = self.steps[self.steps.len() - 1];
        // what a turn used is told with its last words
        let mut said = last..next;
        said.find(|n| items.usage.contains_key(&items.number(*n)))
            .map_or(next, |n| n + 1)
    }

    /// Whether files may be other ones for something that the card does not tell: what a command did to them
    /// is not known, and what looks like a key is not told.
    fn may_be_more(&self, items: &Items) -> bool {
        let begin = items[..self.steps[0]]
            .iter()
            .rposition(|item| matches!(item, Item::User { .. } | Item::Heard { .. }));
        items[begin.unwrap_or(0)..self.end].iter().any(|item| match item {
            Item::Step {
                tool, turn, changes, ..
            } => {
                let runs = matches!(tool.as_str(), "terminal" | "delegate" | "delegate_many");
                runs || (turn.is_some() && changes.is_empty())
            }
            _ => false,
        })
    }
}

/// So many files, as the head of the card says it.
fn title(lang: Language, files: usize, undone: bool) -> String {
    let s = if files == 1 { "" } else { "s" };
    match (lang.english(), undone) {
        (true, false) => format!("Changed {} file{s}", label::thousands(files)),
        (true, true) => format!("Undid {} file{s}", label::thousands(files)),
        (false, false) => format!("เปลี่ยน {} ไฟล์", label::thousands(files)),
        (false, true) => format!("ย้อนกลับแล้ว {} ไฟล์", label::thousands(files)),
    }
}

/// Words that can be pressed.
fn press(on: &Ground, says: String) -> El {
    row()
        .role("button")
        .label(says.clone())
        .focusable(true)
        .hover_group()
        .h(28.0)
        .items_center()
        .radius(look::radius::SMALL)
        .child(text(says).font(look::UI).color(on.mute).group_color(on.ink))
}

/// `wide` is how wide the conversation is.
pub(super) fn card(s: &Screen, on: &Ground, chat: &Chat, turn: &Changed, wide: f32) -> El {
    /// Between the edge of the card and what is in it.
    const IN: f32 = 14.0;
    let (lang, slot, first) = (on.lang, chat.slot, turn.number(&chat.items));
    let files = files(&chat.items, turn);
    let undone = turn
        .turn
        .as_ref()
        .is_some_and(|turn| chat.items.undone.contains_key(turn));
    let title = title(lang, files.len(), undone);
    let (came, went) = files
        .iter()
        .map(File::counts)
        .fold((0, 0), |all, one| (all.0 + one.0, all.1 + one.1));
    let counts = [('+', came, on.good), ('-', went, on.bad)];
    let counts = counts.into_iter().filter(|(_, count, _)| *count > 0);
    let counts: Vec<_> = counts
        .map(|(mark, count, ink)| (format!("{mark}{}", label::thousands(count)), ink))
        .collect();
    let told: String = counts.iter().map(|(count, _)| format!(" {count}")).collect();
    let count = |(count, ink): (String, _)| text(count).font(look::UI).color(ink);

    let view = press(on, lang.text(words::VIEW_CHANGES).into())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.shows_changes(slot, first, None, tx));
    let undo = turn.turn.clone().map(|turn| {
        let says = lang.text(if undone { words::REDO } else { words::UNDO });
        let button = press(on, says.into()).key(format!("undo-{first}"));
        if !s.shell.can_undo(slot) {
            return button.opacity(0.5).disabled(true).focusable(false);
        }
        button.on_press(move |s: &mut Screen, tx: &mut Tx| {
            let turn = turn.clone();
            s.act(Action::Undo { slot, turn }, tx);
        })
    });
    let says = row()
        .gap(8.0)
        .items_center()
        .child(text(title.clone()).font(look::UI).color(on.ink))
        .children(counts.into_iter().map(count));
    let head = if wide < super::NARROW {
        let ways = row()
            .w_full()
            .items_center()
            .child(view)
            .child(el().grow(1.0))
            .children(undo);
        col().py(6.0).child(says.h(28.0)).child(ways)
    } else {
        let head = row().min_h(40.0).gap(12.0).items_center();
        head.child(says).child(view).child(el().grow(1.0)).children(undo)
    };
    let head = head.w_full().px(IN);

    let all = s.all_changed.contains(&(slot, first)) || files.len() <= FIRST;
    let shown = if all { files.len() } else { FIRST };
    let more = files.len() - shown;
    let rows = files.iter().take(shown).map(|file| {
        let path = file.path.clone();
        entry(on, file).on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.shows_changes(slot, first, Some(path.clone()), tx);
        })
    });
    /// Where the names begin, behind the picture of the file.
    const NAMES: f32 = 16.0 + 8.0;
    let more = (more > 0).then(|| {
        let says = match lang.english() {
            true => format!("Show {} more", label::thousands(more)),
            false => format!("แสดงอีก {} ไฟล์", label::thousands(more)),
        };
        press(on, says).pl(NAMES).on_press(move |s: &mut Screen| {
            s.all_changed.insert((slot, first));
        })
    });
    let note = turn
        .may_be_more(&chat.items)
        .then(|| parts::lines(lang.text(words::MORE_CHANGES), on.mute).pl(NAMES).py(5.0));
    let list = col()
        .w_full()
        .px(IN)
        .py(6.0)
        .children(rows)
        .children(more)
        .children(note);
    col()
        .key(format!("changed-in-{first}"))
        .role("group")
        .label(format!("{title}{told}"))
        .w_full()
        .radius(look::radius::FIELD)
        .border(1., on.border())
        .child(head)
        .child(el().w_full().h(1.0).fill(on.border()))
        .child(list)
}

/// A file by its name, and whether lines came and went.
fn entry(on: &Ground, file: &File) -> El {
    let path = parts::honest(&file.path);
    let name = label::file_name(&path).to_string();
    let (came, went) = file.counts();
    let came = (came > 0).then(|| el().size(4.0, 4.0).radius(2.0).fill(on.good));
    let went = (went > 0).then(|| el().size(6.0, 2.0).radius(1.0).fill(on.bad));
    let marks = row()
        .gap(2.0)
        .items_center()
        .children(came)
        .children(went)
        .a11y_hidden();
    row()
        .role("button")
        .label(format!("{name}{}, {path}", files::told(on, file)))
        .focusable(true)
        .hover_group()
        .w_full()
        .h(28.0)
        .gap(8.0)
        .items_center()
        .radius(look::radius::SMALL)
        .child(rune::icon(file_icons::of(&path), 16.0).a11y_hidden())
        .child(
            text(name)
                .font(look::UI)
                .color(on.ink)
                .truncate_fade()
                .shrink()
                .min_w(0.0)
                .help_when_truncated(parts::loose(&path)),
        )
        .child(el().grow(1.0))
        .child(marks)
}

impl Screen {
    /// Shows what a turn did to files beside the chat: to all of them, or only to the one at `path`.
    fn shows_changes(&mut self, slot: Slot, first: u64, path: Option<String>, tx: &mut Tx) {
        if let Some(path) = &path {
            tx.scroll_into_view_in(viewer::VIEW, files::key(true, first, path));
        }
        self.opens_changes(slot, first, path);
    }

    fn opens_changes(&mut self, slot: Slot, first: u64, path: Option<String>) {
        let Some(chat) = self.shell.chat(slot) else { return };
        let Some(turn) = find(&chat.items, first) else { return };
        let open = match path {
            Some(path) => vec![path],
            None => {
                let files = files(&chat.items, &turn).into_iter().take(OPEN);
                files.map(|file| file.path).collect()
            }
        };
        self.beside_files = open.into_iter().map(|path| (slot, first, path)).collect();
        self.shows_turn(slot, first);
    }
}

/// Shows what the last turn of a chat did to files, for the pictures.
pub(in crate::views) fn shows_last(s: &mut Screen, slot: Slot) {
    let last = s.shell.chat(slot).and_then(|chat| {
        let turn = turns(&chat.items, chat.items.len()).pop()?;
        Some(turn.number(&chat.items))
    });
    if let Some(first) = last {
        s.opens_changes(slot, first, None);
    }
}

/// The turn whose first change is the step with this number.
fn find(items: &Items, first: u64) -> Option<Changed> {
    let found = turns(items, items.len());
    found.into_iter().find(|turn| turn.number(items) == first)
}

/// What a turn did to files, for the pane beside the chat. `None` when nothing is known of it any more.
pub(in crate::views) fn beside(s: &Screen, on: &Ground, slot: Slot, first: u64) -> Option<El> {
    let chat = s.shell.chat(slot)?;
    let files = files(&chat.items, &find(&chat.items, first)?);
    let says = small(title(on.lang, files.len(), false), on.mute);
    let card = files::rows(s, on, slot, files, first, true);
    Some(col().w_full().padding(8.0).gap(6.0).child(says.px(4.0)).child(card))
}
