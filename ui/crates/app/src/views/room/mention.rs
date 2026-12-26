//! The names that can be called. They stand above the field as soon as an `@` is typed, and the keyboard stays
//! in the field.

use rune::{Align, El, Key, KeyEvent, Mods, Side, TextEdit, Tx, col, row};

use super::{CARD, FIELD, line};
use crate::look::{self, Ground};
use crate::views::agents;
use crate::views::window::Screen;

pub(super) const PICKS: &str = "เลือกคนรับ";

/// What the user did in the list.
#[derive(Default)]
pub(super) struct Names {
    /// Which of the names that fit is picked.
    at: usize,
    /// Where the `@` stands behind which the list was closed.
    shut: Option<usize>,
}

/// An `@` with what is typed behind it, and the agents that this may mean.
pub(super) struct Called {
    sign: usize,
    end: usize,
    pub ids: Vec<String>,
    at: usize,
}

impl Called {
    fn picked(&self) -> &str {
        &self.ids[self.at]
    }

    /// The key of the row that is picked.
    pub fn active(&self) -> String {
        key(self.picked())
    }
}

fn key(id: &str) -> String {
    format!("name-of-{id}")
}

/// Where the `@` is that is typed at the caret, and what stands between them. An address of mail has none.
fn begun(edit: &TextEdit) -> Option<(usize, &str)> {
    if edit.anchor != edit.focus || edit.is_composing() {
        return None;
    }
    let before = &edit.text[..edit.focus];
    let sign = before.rfind('@')?;
    let name = &before[sign + 1..];
    let mail = before[..sign].ends_with(|c: char| c.is_ascii_alphanumeric());
    (!mail && !name.starts_with(char::is_whitespace) && !name.contains('\n')).then_some((sign, name))
}

/// The agents of whose names one begins so, and behind them those that have it within. `None` when it is the
/// whole name of the only one: that one is called already.
fn fitting(cast: &[(String, String)], typed: &str) -> Option<Vec<String>> {
    let typed = typed.to_lowercase();
    let names = |id: &str| -> Vec<String> {
        let own = cast.iter().filter(|(one, _)| one == id);
        own.map(|(_, name)| name.trim().to_lowercase()).collect()
    };
    let mut ids: Vec<&str> = vec![];
    for (id, _) in cast {
        if !ids.contains(&id.as_str()) {
            ids.push(id);
        }
    }
    let begins = |id: &&str| names(id).iter().any(|name| name.starts_with(&typed));
    let holds = |id: &&str| names(id).iter().any(|name| name.contains(&typed));
    let (mut all, rest): (Vec<&str>, Vec<&str>) = ids.into_iter().partition(begins);
    all.extend(rest.into_iter().filter(holds));
    let whole = matches!(all[..], [only] if names(only).contains(&typed));
    (!all.is_empty() && !whole).then(|| all.into_iter().map(str::to_owned).collect())
}

impl Screen {
    /// The list that is open now.
    pub(super) fn names_here(&self) -> Option<Called> {
        let room = self.room_here().filter(|room| !room.is_only_read() && !room.goes)?;
        let cast = self.shell.cast(room.item);
        let names = &self.room.names;
        self.room_text(|edit| {
            let (sign, typed) = begun(edit).filter(|(sign, _)| edit.focused && names.shut != Some(*sign))?;
            let ids = fitting(&cast, typed)?;
            Some(Called {
                sign,
                end: edit.focus,
                at: names.at.min(ids.len() - 1),
                ids,
            })
        })
    }

    pub(super) fn names_typed(&mut self) {
        let sign = begun(&self.room.edit).map(|(sign, _)| sign);
        let names = &mut self.room.names;
        names.at = 0;
        names.shut = names.shut.filter(|_| names.shut == sign);
    }

    /// The keys that belong to the list while it is open.
    pub(super) fn names_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(called) = self.names_here().filter(|_| event.mods == Mods::NONE) else {
            return false;
        };
        let many = called.ids.len();
        match event.key {
            Key::Down => self.room.names.at = (called.at + 1) % many,
            Key::Up => self.room.names.at = (called.at + many - 1) % many,
            Key::Enter | Key::Tab => self.names_pick(called.picked(), &called, tx),
            Key::Escape => self.room.names.shut = Some(called.sign),
            _ => return false,
        }
        true
    }

    /// Writes the whole name where it was begun.
    fn names_pick(&mut self, id: &str, called: &Called, tx: &mut Tx) {
        let Some(room) = self.room_here() else { return };
        let name = format!("{} ", waja_protocol::mention(id, &self.shell.cast(room.item)));
        let edit = self.room_edit();
        edit.set_selection(called.sign, called.end);
        edit.insert(&name);
        self.typed_in_room(tx);
        tx.focus_when_shown(FIELD, false);
    }
}

pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(called) = s.names_here() else { return };
    let rows = called.ids.iter().enumerate().map(|(n, id)| {
        let name = agents::who(s, Some(id), id).0;
        let (picked, own) = (n == called.at, id.clone());
        let row = row()
            .key(key(id))
            .role("option")
            .label(name.to_owned())
            .a11y_selected(picked)
            .w_full()
            .h(32.)
            .px(8.)
            .gap(8.)
            .items_center()
            .radius(look::radius::SMALL)
            .child(agents::face(s, Some(id), id, 20.))
            .child(line(name.to_owned(), on.ink).truncate_fade().grow(1.).w(0.))
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if let Some(called) = s.names_here() {
                    s.names_pick(&own, &called, tx);
                }
            });
        if picked {
            row.fill(on.press())
        } else {
            row.hover(on.hover())
        }
    });
    let list = col()
        .key("names")
        .role("listbox")
        .label(on.lang.text(PICKS))
        .w(240.)
        .padding(4.)
        .gap(1.)
        .radius(look::radius::CONTROL + 2.)
        .fill(on.sheet())
        .preserve_focus_on_press(true)
        .children(rows);
    over.push(on.raised(list).anchored(CARD, Side::Top, Align::Start, 6.));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_end(text: &str) -> TextEdit {
        let mut edit = TextEdit::new(text);
        edit.set_caret(text.len());
        edit
    }

    #[test]
    fn what_is_typed_behind_the_last_sign_looks_for_a_name() {
        for (text, found) in [
            ("@", Some((0, ""))),
            ("ถาม @นัก", Some((10, "นัก"))),
            ("@เบน และ @", Some((21, ""))),
            ("me@work", None),
            ("@ แล้ว", None),
            ("@เบน\nต่อ", None),
            ("ไม่มี", None),
        ] {
            assert_eq!(begun(&at_end(text)), found, "{text}");
        }
        let mut edit = at_end("@เบน ดู");
        edit.set_selection(0, 5);
        assert_eq!(begun(&edit), None, "something is marked");
    }

    #[test]
    fn those_that_begin_so_come_first() {
        let cast = [("a", "Anna"), ("b", "Hanna"), ("b", "ฮันนา"), ("c", "Ben")];
        let cast = cast.map(|(id, name)| (id.to_string(), name.to_string()));
        let fits = |typed| fitting(&cast, typed).unwrap_or_default();
        assert_eq!(fits(""), ["a", "b", "c"]);
        assert_eq!(fits("an"), ["a", "b"]);
        assert_eq!(fits("ฮัน"), ["b"]);
        assert!(fits("ben").is_empty(), "it is called already");
        assert!(fits("ben, look").is_empty());
    }
}
