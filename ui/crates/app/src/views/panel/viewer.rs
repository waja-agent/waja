//! A file beside the chat, to be read only: its lines with their numbers and colours. Where a name stands
//! for several files, the user chooses one.
//!
//! Adapted from the file panel of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use std::rc::Rc;
use std::sync::Arc;

use rune::{El, ScrollSpec, Tx, col, el, memo, row};
use rune_kit::ScrollBar;
use rune_kit::diff::{self, FileDiff};

use super::{Screen, Tab};
use crate::card;
use crate::chat::Slot;
use crate::look::Ground;
use crate::views::image_preview::picture;
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::views::talk;
use crate::words;

/// The pane that the lines scroll in.
pub(in crate::views) const VIEW: &str = "file-view";

/// Why the text of a file is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    Gone,
    TooLong,
    NotText,
}

impl Unread {
    fn says(self) -> &'static str {
        match self {
            Unread::Gone => "ไม่พบไฟล์นี้แล้ว หรือเปิดอ่านไม่ได้",
            Unread::TooLong => "ไฟล์นี้ใหญ่เกินกว่าจะแสดงที่นี่",
            Unread::NotText => "ไฟล์นี้ไม่ใช่ข้อความ จึงแสดงที่นี่ไม่ได้",
        }
    }
}

pub struct Open {
    /// Where the file is, or the name that several files have.
    path: String,
    line: Option<u32>,
    state: State,
}

enum State {
    Which(Vec<String>),
    Reads,
    /// The text as a file of which every line came. `None` if there is none in it.
    Text(Option<Arc<[FileDiff]>>),
    Fails(Unread),
    /// What a turn did to files, by its chat and the number of its first change.
    Turn(Slot, u64),
}

impl Screen {
    /// Shows the file at this whole path. False if it is gone.
    pub(in crate::views) fn open_file(&mut self, path: &str, line: Option<u32>) -> bool {
        let Some(host) = &self.host else { return false };
        let Some(path) = host.file(path) else { return false };
        if picture(&path) {
            self.show_image(&path, None, Rc::from([path.clone()]));
            return true;
        }
        if !host.read_file(&path) {
            return host.reveal(&path); // a folder
        }
        self.shows(path, line, State::Reads);
        true
    }

    /// Shows the file of this project that has such a name, or lets the user choose among several.
    pub(in crate::views) fn open_named(&mut self, name: &str, line: Option<u32>) -> bool {
        let of_room = || Some(self.shell.room(self.shell.open_room()?)?.item.folder.clone());
        let shown = self.shell.shown().and_then(|slot| self.shell.chat(slot));
        let folder = of_room().or_else(|| shown.map(|chat| chat.cwd.clone()));
        let (Some(folder), Some(host)) = (folder, &self.host) else {
            return false;
        };
        let found = host.named(&folder, name);
        match found.as_slice() {
            [] => false,
            [one] => self.open_file(one, line),
            _ => {
                self.shows(name.into(), line, State::Which(found));
                true
            }
        }
    }

    fn shows(&mut self, path: String, line: Option<u32>, state: State) {
        self.studio.open = Some(Open { path, line, state });
        self.select_panel(Tab::Files);
    }

    /// Shows what a turn did to files.
    pub(in crate::views) fn shows_turn(&mut self, slot: Slot, first: u64) {
        self.shows(String::new(), None, State::Turn(slot, first));
    }

    /// Shows this text as that of a file.
    pub(in crate::views) fn shows_text(&mut self, path: &str, text: &str) {
        self.shows(path.into(), None, State::Text(whole(path, text)));
    }

    /// What the host has read, if the user still waits for it.
    pub fn file_read(&mut self, path: &str, text: Result<String, Unread>, tx: &mut Tx) {
        let open = self.studio.open.as_mut();
        let Some(open) = open.filter(|open| open.path == path && matches!(open.state, State::Reads)) else {
            return;
        };
        open.state = match text {
            Ok(text) => State::Text(whole(path, &text)),
            Err(why) => State::Fails(why),
        };
        if let (State::Text(Some(_)), Some(line)) = (&open.state, open.line) {
            tx.scroll_into_view_in(VIEW, line.saturating_sub(1).to_string());
        }
    }

    /// The host knows more files by their names than before.
    pub fn files_known(&mut self) {
        self.names_known += 1;
    }
}

/// The text as a change in which all of it came, which is how the chat draws the lines of a file.
pub(in crate::views) fn whole(path: &str, text: &str) -> Option<Arc<[FileDiff]>> {
    let count = text.lines().count();
    let name: String = name(path).chars().filter(|c| !c.is_control()).collect();
    let mut change = String::with_capacity(text.len() + count + 64);
    change.push_str(&format!("--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,{count} @@\n"));
    for line in text.lines() {
        change.push('+');
        change.push_str(line);
        change.push('\n');
    }
    let changes: Arc<[FileDiff]> = diff::parse(&change).into();
    (count > 0 && !changes.is_empty()).then_some(changes)
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(super) fn view(s: &Screen, on: &Ground, open: &Open) -> El {
    let lang = on.lang;
    let path = open.path.clone();
    let shown = parts::honest(&card::tilde(&open.path, &s.home));
    let is_turn = matches!(open.state, State::Turn(..));
    let title = if is_turn {
        lang.text(words::CHANGES).to_string()
    } else {
        parts::honest(name(&open.path))
    };
    let back = parts::button(on, Kind::Plain, lang.text("กลับไปที่รายการไฟล์"))
        .ghost()
        .small()
        .round(&icons::BACK)
        .on_press(|s: &mut Screen| s.studio.open = None)
        .build();
    let reveal = parts::button(on, Kind::Plain, lang.text("แสดงในโฟลเดอร์"))
        .ghost()
        .small()
        .round(&icons::FOLDER)
        .on_press(move |s: &mut Screen| {
            if !s.host.as_ref().is_some_and(|host| host.reveal(&path)) {
                s.link_not_opened();
            }
        })
        .build();
    let head = row()
        .w_full()
        .gap(6.)
        .px(8.)
        .py(6.)
        .items_center()
        .children(s.shell.open_room().is_none().then_some(back))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(strong(title, on.ink).truncate().w_full())
                .children((!is_turn).then(|| {
                    small(&shown, on.mute)
                        .truncate_head()
                        .w_full()
                        .help_when_truncated(parts::loose(&shown))
                })),
        )
        .children((!matches!(open.state, State::Which(_) | State::Turn(..))).then_some(reveal));
    let body = match &open.state {
        State::Turn(slot, first) => match talk::changed::beside(s, on, *slot, *first) {
            Some(files) => files,
            None => note(on, lang.text(Unread::Gone.says())),
        },
        State::Which(paths) => which(s, on, paths, open.line),
        State::Reads => note(on, lang.text("กำลังอ่านไฟล์…")),
        State::Fails(why) => note(on, lang.text(why.says())),
        State::Text(None) => note(on, lang.text("ไฟล์นี้ว่างเปล่า")),
        State::Text(Some(changes)) => {
            let key = (
                Arc::as_ptr(changes).cast::<u8>() as usize,
                on.ink,
                lang,
                rune::text::font_epoch(),
            );
            let text = memo("file-text", key, || {
                talk::diff::lines(on, "file-lines".into(), (Arc::clone(changes), 0), true, 0.0)
            });
            col().w_full().child(text)
        }
    };
    let body = col()
        .key(VIEW)
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .child(body)
        .scroll_bar_styled(on.bar());
    col()
        .w_full()
        .h_full()
        .child(head)
        .child(el().w_full().h(1.).fill(on.line))
        .child(body)
}

fn note(on: &Ground, says: &str) -> El {
    col().w_full().padding(14.).child(lines(says, on.mute))
}

fn which(s: &Screen, on: &Ground, paths: &[String], line: Option<u32>) -> El {
    let entries = paths.iter().map(|path| {
        let name = parts::honest(&card::tilde(path, &s.home));
        let path = path.clone();
        row()
            .w_full()
            .min_h(36.)
            .px(8.)
            .radius(crate::look::radius::CONTROL)
            .items_center()
            .role("button")
            .label(name.clone())
            .focusable(true)
            .hover_fill(on.touched(on.field))
            .on_press(move |s: &mut Screen| {
                if !s.open_file(&path, line) {
                    s.link_not_opened();
                }
            })
            .child(
                small(&name, on.ink)
                    .truncate_head()
                    .w_full()
                    .help_when_truncated(parts::loose(&name)),
            )
    });
    col()
        .w_full()
        .padding(8.)
        .gap(2.)
        .child(lines(on.lang.text("มีหลายไฟล์ที่ใช้ชื่อนี้ เลือกไฟล์ที่จะดู"), on.mute).px(8.).py(6.))
        .children(entries)
}
