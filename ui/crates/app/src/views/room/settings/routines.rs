//! What comes to the board of a room by itself, at a time that the user has set.

use std::hash::{DefaultHasher, Hash, Hasher};

use rune::{El, Tx, col, el, row as row_of, text};
use waja_protocol::{RoomItem, RoomRoutine};

use super::fields::{about, leads};
use super::{AROUND, Place, Sub, part, wrong};
use crate::look::{self, Ground};
use crate::port::RoomsIn;
use crate::shell::RoomView;
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::views::window::Screen;
use crate::views::{agents, schedule};
use crate::words;

/// The row that leads here.
pub(super) const ROW: &str = "room-settings-to-routines";
const SETS: &str = "room-routine-new";

pub(super) fn row(on: &Ground, room: &RoomView) -> El {
    let says = match room.routines.len() {
        0 => on.lang.text("ยังไม่มี").to_owned(),
        many => many.to_string(),
    };
    leads(on, ROW, words::SCHEDULED_WORK, says, Sub::Routines)
}

impl Screen {
    /// A message was not taken away.
    pub(in crate::views) fn routine_stays(&mut self, room: String, why: &str, tx: &mut Tx) {
        self.not_kept(room, Place::Routines, why, tx);
    }

    fn takes_routine_out(&mut self, room: String, routine: &RoomRoutine, tx: &mut Tx) {
        self.room.settings.right_again(Place::Routines);
        self.unschedules_room(room, routine, tx);
        if tx.by_keys() {
            tx.focus_when_shown(SETS, true); // the button goes with its message
        }
    }
}

/// Another one than that of any other message, so that no press meant for one goes to the next.
fn key_of(routine: &RoomRoutine) -> String {
    let mut hash = DefaultHasher::new();
    (&routine.when, &routine.text, &routine.to).hash(&mut hash);
    format!("routine-out-{:x}", hash.finish())
}

/// One message: when it comes, what it says, whom it calls and what became of the last one.
fn line(s: &Screen, on: &Ground, room: &RoomItem, routine: &RoomRoutine) -> El {
    let lang = on.lang;
    let when = lang.sent_when(&routine.when);
    let there = routine.to.iter().filter(|id| room.agents.contains(id));
    let mut to: Vec<String> = there.map(|id| agents::who(s, Some(id), id).0.to_string()).collect();
    if to.is_empty() {
        let lead = room.lead.as_deref().unwrap_or_default();
        to.push(agents::who(s, Some(lead), lead).0.to_string());
    }
    let missed = routine.missed.as_ref();
    // one that comes once and was missed has no next time
    let is_over = missed.is_some_and(|missed| missed.at == routine.next);
    let next = schedule::next_time(lang, routine.on.as_deref()).filter(|_| !is_over);
    let about = [Some(lang.to_these(&to)), next];
    let about = about.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let small_line = |says: String, ink| text(says).font(look::META).color(ink).wrap().wrap_anywhere().w_full();
    let words = col()
        .grow(1.)
        .w(0.)
        .gap(2.)
        .child(strong(when.clone(), on.ink))
        .child(small(schedule::first_line(&routine.text), on.ink).truncate().w_full())
        .child(small_line(about, on.mute))
        .children(missed.map(|missed| small_line(schedule::missed(lang, missed), on.bad)));
    let key = key_of(routine);
    let (id, own, pressed) = (room.id.clone(), routine.clone(), key.clone());
    let out = parts::button(on, Kind::Plain, format!("{} {when}", lang.text("เอาออก")))
        .small()
        .ghost()
        .round(&icons::CLOSE)
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            if s.is_meant(&pressed, tx) {
                s.takes_routine_out(id.clone(), &own, tx);
            }
        })
        .build();
    let out = if s.shell.edits_room().is_some() {
        out.opacity(0.6)
    } else {
        out
    };
    row_of()
        .key(format!("of-{key}"))
        .w_full()
        .py(8.)
        .gap(8.)
        .items_center()
        .child(words)
        .child(s.careful(out, &key, None))
}

pub(super) fn page(s: &Screen, on: &Ground, room: &RoomView) -> El {
    let lang = on.lang;
    let item = room.item;
    let many = room.routines.len();
    let all = room.routines.iter().enumerate().flat_map(|(n, routine)| {
        let rule = (n + 1 < many).then(|| el().w_full().h(1.).fill(on.soft_border()));
        [Some(line(s, on, item, routine)), rule].into_iter().flatten()
    });
    let nothing = (many == 0).then(|| lines(lang.text(words::NOTHING_SCHEDULED), on.mute));
    let id = item.id.clone();
    let set = parts::button(on, Kind::Plain, lang.text(words::SCHEDULE_WORK))
        .small()
        .icon(&icons::CLOCK)
        .off(room.is_only_read())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.schedules_room(id.clone(), tx))
        .build()
        .key(SETS);
    let note = |says: &'static str| lines(lang.text(says), on.wait).px(AROUND);
    let where_ = match s.shell.rooms_in() {
        RoomsIn::OldKeeper => Some(note("ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า งานของห้องเริ่มหลังเปิด Waja ใหม่")),
        RoomsIn::App => Some(note(words::ONLY_WHILE_OPEN)),
        RoomsIn::Keeper | RoomsIn::Nowhere(_) => None,
    };
    col()
        .w_full()
        .gap(20.)
        .children(where_)
        .child(
            part()
                .px(AROUND)
                .children(nothing)
                .children(all)
                .child(row_of().child(set))
                .children(wrong(on, s.room.settings.wrong(&item.id, Place::Routines))),
        )
        .child(about(
            on,
            "ถึงเวลาแล้วข้อความมาที่ห้องเหมือนคุณพิมพ์เอง ถ้าในห้องยังทำงานอยู่จะรอให้จบก่อน",
        ))
}
