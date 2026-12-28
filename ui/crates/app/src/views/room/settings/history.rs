//! What the user does with all that was said in a room: a new conversation, a shorter one, or none any more.

use rune::{El, Tx, col, row as row_of};

use super::{AROUND, part};
use crate::look::Ground;
use crate::shell::{Action, RoomView};
use crate::views::parts::{self, Kind, lines, small, strong};
use crate::views::side;
use crate::views::sure::Sure;
use crate::views::window::Screen;

/// One of them: what it is called, what comes of it, and the button that does it or how far it is.
fn row(on: &Ground, name: &'static str, says: &'static str, does: El) -> El {
    let words = col()
        .grow(1.)
        .w(0.)
        .gap(2.)
        .child(strong(on.lang.text(name), on.ink))
        .child(lines(on.lang.text(says), on.mute));
    row_of().w_full().gap(12.).items_start().child(words).child(does)
}

pub(super) fn history(s: &Screen, on: &Ground, room: &RoomView) -> El {
    let lang = on.lang;
    let follows = s.shell.rooms_follow();
    let ready = follows && room.is_quiet() && !room.is_only_read();
    let is_new = room.item.last <= room.item.since;
    let is_empty = room.lines.is_empty() && !room.earlier && room.item.threads.is_empty();
    let button =
        |kind: Kind, shown: &'static str, off: bool| parts::button(on, kind, lang.text(shown)).small().off(off);
    let (renews, compacts, clears) = (room.item.id.clone(), room.item.id.clone(), room.item.id.clone());
    let renew = button(Kind::Plain, lang.text("เริ่ม"), !ready || is_new)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::RenewRoom { room: renews.clone() }, tx))
        .build()
        .label(lang.text("เริ่มบทสนทนาใหม่"));
    let compact = match room.compacts() {
        Some((done, all)) => row_of()
            .h(36.)
            .gap(8.)
            .items_center()
            .child(small(lang.compacted(done, all), on.mute))
            .child(side::working(on)),
        None => button(Kind::Plain, lang.text("ย่อ"), !ready || is_new)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::CompactRoom { room: compacts.clone() }, tx))
            .build()
            .label(lang.text("ย่อบริบท")),
    };
    let clear = button(Kind::Danger, lang.deletes(), !ready || is_empty)
        .on_press(move |s: &mut Screen| s.sure = Some(Sure::ClearRoom { id: clears.clone() }))
        .build()
        .label(lang.text("ลบประวัติ"));
    // why nothing can be pressed
    let works = room
        .now
        .is_some_and(|now| !now.agents.is_empty() || !now.silent.is_empty());
    let why = match () {
        () if !follows => Some("ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า เปิด Waja ใหม่ก่อนจึงจะใช้ปุ่มเหล่านี้ได้"),
        () if works && room.compacts().is_none() => Some("ห้องกำลังทำงาน หยุดห้องก่อนจึงจะใช้ปุ่มเหล่านี้ได้"),
        () => None,
    };
    part()
        .px(AROUND)
        .gap(16.)
        .child(strong(lang.text("บทสนทนา"), on.ink).role("heading"))
        .children(why.map(|why| lines(lang.text(why), on.mute)))
        .child(row(
            on,
            "เริ่มบทสนทนาใหม่",
            "เอเจนต์ไม่รู้เรื่องที่คุยมาก่อนหน้า คุณยังเห็นข้อความเดิม คำสั่งที่ค้างในเทอร์มินัลของเอเจนต์หยุด",
            renew,
        ))
        .child(row(
            on,
            "ย่อบริบท",
            "แต่ละตัวเก็บสรุปสั้น ๆ แทนบทสนทนายาว ใช้โทเคนเพื่อสรุป",
            compact,
        ))
        .child(row(on, "ลบประวัติ", "ลบข้อความ บทสนทนาของเอเจนต์ และเธรดของห้องนี้", clear))
}
