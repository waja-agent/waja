//! What a room remembers. A note that an agent wrote waits here for the user, and is in no prompt until they
//! keep it.

use rune::{El, LiveRegion, TextEdit, Tx, col, el, row as row_of, text};
use rune_kit::TextInput;
use waja_protocol::{AgentNote, RoomItem};

use super::fields::{about, leads, setting};
use super::{AROUND, Change, Place, Sub, part, wrong};
use crate::look::{self, Ground};
use crate::port::RoomEdit;
use crate::shell::{Action, RoomRefusal, RoomView};
use crate::views::agents::page::{CHANGED, IS_ANOTHER, button_of};
use crate::views::parts::{self, Kind, lines, strong};
use crate::views::setup::preferences::switch;
use crate::views::window::Screen;

/// The row that leads here.
pub(super) const ROW: &str = "room-settings-to-notes";
const WRITES: &str = "room-note";

/// What the user is writing for the room to remember.
#[derive(Default)]
pub(super) struct Memo {
    typed: TextEdit,
    /// What is on its way into the memory.
    sent: Option<String>,
}

impl Screen {
    fn edits_note(&mut self, room: String, what: RoomEdit, tx: &mut Tx) {
        if self.shell.edits_room().is_some() {
            return;
        }
        self.room.settings.right_again(Place::Notes);
        self.act(Action::EditRoom { room, what }, tx);
        if tx.by_keys() {
            tx.focus_when_shown(WRITES, true); // the button goes with its note
        }
    }

    fn memo(&mut self) -> Option<&mut TextEdit> {
        let room = self.shell.open_room()?.to_owned();
        Some(&mut self.room.settings.memos.entry(room).or_default().typed)
    }

    fn writes_note(&mut self, tx: &mut Tx) {
        let Some(memo) = self.memo() else { return };
        memo.finish_composition();
        let text = memo.text.trim().to_owned();
        if !text.is_empty()
            && self.shell.edits_room().is_none()
            && let Some(room) = self.shell.open_room().map(str::to_owned)
        {
            let memo = self.room.settings.memos.entry(room.clone()).or_default();
            memo.sent = Some(text.clone());
            self.edits_note(room, RoomEdit::Remember(text), tx);
        }
    }

    /// Something has happened: what the user wrote is kept by now, or a note was refused.
    pub(super) fn notes_go_on(&mut self, refused: Option<RoomRefusal>, tx: &mut Tx) {
        if let Some(RoomRefusal { room, why, .. }) = refused {
            if let Some(memo) = self.room.settings.memos.get_mut(&room) {
                memo.sent = None;
            }
            let why = if why.starts_with(IS_ANOTHER) { CHANGED } else { &why };
            return self.not_kept(room, Place::Notes, why, tx);
        }
        // the field is empty again once its words are among the notes, unless they are others by now
        for (id, memo) in &mut self.room.settings.memos {
            let kept = |note: &AgentNote| !note.waiting && Some(&note.value) == memo.sent.as_ref();
            let room = self.shell.room(id);
            if !room.is_some_and(|room| room.notes.iter().any(kept)) {
                continue;
            }
            if memo.sent.take().is_some_and(|sent| memo.typed.text.trim() == sent) {
                memo.typed = TextEdit::default();
            }
            let says = self.shell.settings().language.text("จำไว้แล้ว");
            tx.announce(says, LiveRegion::Polite);
        }
    }
}

/// Whether the agents remember at all.
pub(super) fn whether(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    const NAME: &str = "เก็บความจำ";
    let is = room.rules.memory;
    let hint = on.lang.text("เอเจนต์จดเรื่องที่ควรรู้ในครั้งต่อไป และคุณเลือกว่าจะเก็บข้อไหน");
    let switch = switch(on, on.lang.text(NAME), hint, is)
        .key("room-memory")
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.changes_open_room(Change::Memory(!is), tx));
    col()
        .w_full()
        .child(setting(on, NAME, switch))
        .children(wrong(on, s.room.settings.wrong(&room.id, Place::Memory)).map(|why| why.px(AROUND)))
}

pub(super) fn row(on: &Ground, room: &RoomView) -> El {
    let lang = on.lang;
    let says = match room.notes_there() {
        (0, 0) => lang.text("ยังไม่มี").to_owned(),
        (0, kept) => lang.kept_notes(kept),
        (waits, 0) => lang.waiting_notes(waits as u64),
        (waits, kept) => format!("{} · {}", lang.kept_notes(kept), lang.waiting_notes(waits as u64)),
    };
    leads(on, ROW, "ความจำ", says, Sub::Notes)
}

/// A button for a note, with the note in its name. It takes no press that was meant for what stood there before.
fn button(s: &Screen, on: &Ground, room: &str, note: &AgentNote, keeps: bool, name: &'static str) -> El {
    let what = if keeps { RoomEdit::Keep } else { RoomEdit::Forget };
    let (what, id, key) = (what(note.clone()), room.to_owned(), button_of(note, keeps));
    let name = on.lang.text(name);
    let button = parts::button(on, Kind::Plain, name).small();
    let button = if keeps { button.low() } else { button.ghost() };
    let short: String = note.value.chars().take(80).collect();
    let pressed = key.clone();
    let button = button
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            if s.is_meant(&pressed, tx) {
                s.edits_note(id.clone(), what.clone(), tx);
            }
        })
        .build()
        .label(format!("{name} · {}", parts::honest(&short)));
    let busy = s.shell.edits_room().is_some();
    s.careful(if busy { button.opacity(0.6) } else { button }, &key, None)
}

/// It is shown whole and as it is, with the key that would go into the prompt with it.
fn waiting(s: &Screen, on: &Ground, room: &str, note: &AgentNote, replaces: bool) -> El {
    let replaces = replaces.then(|| text(on.lang.text("มาแทนข้อที่จำไว้")).font(look::META).color(on.ink));
    let key = parts::told(on, format!("key-{}", note.key), &note.key, true)
        .font(look::META.mono())
        .color(on.mute);
    col()
        .key(format!("waits-{}", note.key))
        .w_full()
        .px(12.)
        .py(10.)
        .gap(8.)
        .radius(look::radius::FIELD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .border(1., on.line)
        .child(parts::told(on, format!("waits-text-{}", note.key), &note.value, false))
        .children(replaces)
        .child(key)
        .child(
            row_of()
                .w_full()
                .gap(8.)
                .justify_end()
                .child(button(s, on, room, note, false, "ไม่จำ"))
                .child(button(s, on, room, note, true, "จำไว้")),
        )
}

fn kept(s: &Screen, on: &Ground, room: &str, note: &AgentNote, another_waits: bool) -> El {
    let end = match another_waits {
        // it would drop the one that waits
        true => text(on.lang.text("มีข้อใหม่รออยู่")).font(look::META).color(on.mute),
        false => button(s, on, room, note, false, "ลืม"),
    };
    let says = parts::told(on, format!("kept-text-{}", note.key), &note.value, false);
    row_of()
        .key(format!("kept-{}", note.key))
        .w_full()
        .py(6.)
        .gap(12.)
        .items_center()
        .child(says.grow(1.).w(0.))
        .child(end)
}

pub(super) fn page(s: &Screen, on: &Ground, room: &RoomView, will_be: &RoomItem) -> El {
    let lang = on.lang;
    let id = room.item.id.as_str();
    let (waits, held): (Vec<&AgentNote>, Vec<&AgentNote>) = room.notes.iter().partition(|note| note.waiting);
    let has = |all: &[&AgentNote], note: &AgentNote| all.iter().any(|other| other.key == note.key);
    let head = |name: &'static str| strong(lang.text(name), on.ink).role("heading");
    let to_keep = (!waits.is_empty()).then(|| {
        let all = waits.iter().map(|note| waiting(s, on, id, note, has(&held, note)));
        part().px(AROUND).child(head("รอคุณยืนยัน")).children(all)
    });
    let many = held.len();
    let all = held.iter().enumerate().flat_map(|(n, note)| {
        let rule = (n + 1 < many).then(|| el().w_full().h(1.).fill(on.soft_border()));
        [Some(kept(s, on, id, note, has(&waits, note))), rule]
            .into_iter()
            .flatten()
    });
    let nothing = held
        .is_empty()
        .then(|| lines(lang.text("ยังไม่มีข้อที่จำไว้ ข้อที่เอเจนต์จดเองจะรอคุณยืนยันที่นี่"), on.mute));
    let off = (!will_be.rules.memory).then(|| {
        let says = "ปิดอยู่ เอเจนต์ไม่อ่านและไม่จดความจำของห้อง ข้อที่มีอยู่ไม่หาย";
        lines(lang.text(says), on.wait).px(AROUND)
    });
    let empty = TextEdit::default();
    let typed = s.room.settings.memos.get(id).map_or(&empty, |memo| &memo.typed);
    let name = lang.text("เพิ่มสิ่งที่ให้จำ");
    let input = TextInput::new(typed)
        .label(name)
        .placeholder(name)
        .width(None)
        .on_edit_opt(|s: &mut Screen| s.memo())
        .on_submit(|s: &mut Screen, tx: &mut Tx| s.writes_note(tx));
    let add = parts::button(on, Kind::Plain, lang.text("เพิ่มข้อนี้"))
        .small()
        .off(typed.text.trim().is_empty() || s.shell.edits_room().is_some())
        .on_press(|s: &mut Screen, tx: &mut Tx| s.writes_note(tx))
        .build();
    let write = row_of()
        .w_full()
        .gap(8.)
        .items_center()
        .child(parts::field(on, input).key(WRITES).grow(1.).w(0.))
        .child(add);
    col()
        .w_full()
        .gap(24.)
        .children(off)
        .children(to_keep)
        .child(
            part()
                .px(AROUND)
                .child(head("จำไว้แล้ว"))
                .children(nothing)
                .children(all)
                .child(write)
                .children(wrong(on, s.room.settings.wrong(id, Place::Notes))),
        )
        .child(about(on, "ทุกตัวในห้องอ่านความจำนี้ แชทอื่นไม่เห็น อย่าใส่รหัสผ่านหรือข้อมูลลับ"))
}
