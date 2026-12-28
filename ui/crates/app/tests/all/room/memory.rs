//! What a room remembers and what comes there by itself: what the app asks for, and how the user decides.

use rune::Key;
use waja_app::port::{RoomEdit, RoomNews, RoomsIn, ScheduleOrder};
use waja_app::shell::{Action, Effect};
use waja_app::words;
use waja_protocol::keeper::ToKeeper;
use waja_protocol::{AgentNote, Missed, RoomDetail, RoomItem, RoomRoutine, encode_query};

use super::{ROOM, SETTINGS, detail, line, now, opened, orders, seen, three, two, works};
use crate::drive::{Drive, brief, call};
use crate::window::Window;

const DAILY: &str = "daily 09:30";

fn note(key: &str, value: &str, waiting: bool) -> AgentNote {
    AgentNote {
        key: key.into(),
        value: value.into(),
        waiting,
    }
}

fn routine(when: &str, text: &str, to: &[&str]) -> RoomRoutine {
    RoomRoutine {
        when: when.into(),
        text: text.into(),
        to: to.iter().map(|id| id.to_string()).collect(),
        next: 1_800_000_000,
        on: Some("2026-12-27 09:30".into()),
        missed: None,
    }
}

/// The room, whose agents remember.
fn remembers() -> RoomItem {
    let mut item = three();
    item.rules.memory = true;
    item
}

fn told(detail: &RoomDetail) -> String {
    encode_query(&waja_protocol::Query::Room(Box::new(detail.clone())))
}

fn with(notes: Vec<AgentNote>, routines: Vec<RoomRoutine>) -> RoomDetail {
    RoomDetail {
        notes,
        routines,
        ..detail(&remembers(), &[], false)
    }
}

/// The settings of a room with all that are open beside it, and nothing is asked any more.
fn beside(all: &RoomDetail) -> Window {
    let mut w = seen(&all.item, &all.lines);
    w.button(SETTINGS);
    reads_again(&mut w, all);
    w
}

/// `waja` tells anew of the room, which was asked for.
fn reads_again(w: &mut Window, all: &RoomDetail) {
    let effects = w.did();
    w.answer(call(&effects, "query room r1"), Ok(&told(all)));
    w.settle();
}

/// The one change that is on its way, with its number.
fn edits(effects: &[Effect]) -> (u64, RoomEdit) {
    let mut all = effects.iter().filter_map(|effect| match effect {
        Effect::Call {
            call,
            what: waja_app::port::Call::EditRoom { id, what },
            ..
        } => {
            assert_eq!(id, ROOM);
            Some((*call, what.clone()))
        }
        _ => None,
    });
    let one = all.next().unwrap_or_else(|| panic!("no change: {:?}", brief(effects)));
    assert!(all.next().is_none());
    one
}

// ---- the shell ----

fn reads(effects: &[Effect]) -> bool {
    brief(effects).iter().any(|what| what == "query room r1")
}

#[test]
fn a_room_is_read_again_when_an_agent_may_have_written_a_note() {
    for (item, again) in [(remembers(), true), (three(), false)] {
        let mut d = opened(item, &[]);
        d.news(RoomNews::Now(vec![now(vec![works("ann"), works("ben")])]));
        assert!(!reads(&d.news(RoomNews::Now(vec![now(vec![works("ann")])]))));
        assert_eq!(reads(&d.news(RoomNews::Now(vec![now(vec![])]))), again);
        assert!(!reads(&d.news(RoomNews::Now(vec![]))), "nobody has worked since");
    }
}

/// It comes at another time from then on, or never again.
#[test]
fn a_room_is_read_again_when_a_message_has_come_by_itself() {
    let mut d = two();
    for (seq, by_itself) in [(1, false), (2, true)] {
        let mut line = line(seq, "", &["ann"], "x");
        line.routine = by_itself;
        let room = ROOM.into();
        assert_eq!(reads(&d.news(RoomNews::Line { room, line })), by_itself);
    }
}

#[test]
fn whoever_runs_the_rooms_hears_of_a_time_and_not_of_a_note() {
    let change = |d: &mut Drive, what: RoomEdit| {
        let effects = d.act(Action::EditRoom {
            room: ROOM.into(),
            what,
        });
        edits(&effects).0
    };
    let sets = || RoomEdit::Schedule {
        order: ScheduleOrder::Add {
            when: DAILY.into(),
            text: "x".into(),
        },
        to: vec![],
    };
    let all = with(vec![note("k", "x", false)], vec![routine(DAILY, "x", &[])]);
    let mut d = opened(remembers(), &[]);
    let number = change(&mut d, RoomEdit::Remember("x".into()));
    let second = d.act(Action::EditRoom {
        room: ROOM.into(),
        what: sets(),
    });
    assert!(second.is_empty(), "one at a time");
    let effects = d.answer(number, Ok(&told(&all)));
    assert!(orders(&effects).is_empty() && !reads(&effects), "{:?}", brief(&effects));
    let room = d.shell.room(ROOM).unwrap();
    assert_eq!((room.notes.len(), room.routines.len()), (1, 1));

    let number = change(&mut d, sets());
    let effects = d.answer(number, Ok(&told(&all)));
    assert!(matches!(orders(&effects)[..], [ToKeeper::RoomsChanged {}]));
    // one that is refused may be written all the same, and what is there is read
    let number = change(&mut d, sets());
    let effects = d.answer(number, Err("The disk is full"));
    assert!(matches!(orders(&effects)[..], [ToKeeper::RoomsChanged {}]) && reads(&effects));
    assert!(d.shell.take_room_refusal(false).is_none());
    assert_eq!(d.shell.take_room_refusal(true).unwrap().why, "The disk is full");
    assert!(d.shell.take_room_refusal(true).is_none(), "it is told once");
}

/// Nobody else looks at the clock. The same is told again when that program has ended, which must not begin it
/// again and again.
#[test]
fn a_program_of_the_app_looks_at_the_clock_from_the_start_and_once() {
    let begins = |d: &mut Drive, rooms: &[RoomItem]| {
        let effects = d.news(RoomNews::In(RoomsIn::App));
        let effects = d.answer(call(&effects, "query rooms"), Ok(&super::rooms(rooms)));
        orders(&effects).len()
    };
    let mut d = Drive::new();
    d.on(waja_app::shell::Event::Started);
    assert_eq!(begins(&mut d, &[three()]), 1);
    assert_eq!(begins(&mut d, &[three()]), 0, "it has ended");
    d.news(RoomNews::In(RoomsIn::Keeper));
    assert_eq!(begins(&mut d, &[three()]), 1, "the keeper is gone");
    let mut d = Drive::new();
    d.on(waja_app::shell::Event::Started);
    assert_eq!(begins(&mut d, &[]), 0, "there is no room");
}

/// The answer to a change may be older than something else that has happened.
#[test]
fn a_room_that_has_changed_meanwhile_is_read_again() {
    let all = with(vec![note("k", "x", false)], vec![]);
    let mut d = opened(remembers(), &[line(1, "", &["ann"], "x")]);
    let what = RoomEdit::Remember("x".into());
    let (number, _) = edits(&d.act(Action::EditRoom {
        room: ROOM.into(),
        what,
    }));
    d.news(RoomNews::Changed { room: ROOM.into() });
    let effects = d.answer(number, Ok(&told(&all)));
    assert!(d.shell.room(ROOM).unwrap().notes.is_empty());
    d.answer(call(&effects, "query room r1"), Ok(&told(&all)));
    assert_eq!(d.shell.room(ROOM).unwrap().notes.len(), 1);
}

// ---- the pages ----

#[test]
fn a_note_of_an_agent_waits_until_the_user_keeps_it() {
    let mut all = with(
        vec![
            note("returns", "ยอดสุทธิหักรายการคืน", true),
            note("units", "ตัวเลขเป็นพันบาท", false),
        ],
        vec![],
    );
    let mut w = beside(&all);
    w.button(SETTINGS);
    assert!(
        w.rt.accessibility_json().to_string().contains("ความจำ · รอยืนยัน 1"),
        "it is told of while the settings are closed"
    );
    w.button(SETTINGS);
    w.button("ความจำ");
    assert!(w.has("heading", "รอคุณยืนยัน") && w.says_it("returns"), "{:?}", w.texts());
    reads_again(&mut w, &all);
    w.button("จำไว้ · ยอดสุทธิหักรายการคืน");
    let (number, what) = edits(&w.did());
    assert_eq!(what, RoomEdit::Keep(all.notes[0].clone()));
    w.button("ลืม · ตัวเลขเป็นพันบาท");
    assert!(w.did().is_empty(), "one at a time");
    all.notes[0].waiting = false;
    w.answer(number, Ok(&told(&all)));
    w.settle();
    assert!(!w.has("heading", "รอคุณยืนยัน"), "{:?}", w.texts());
    w.button("ลืม · ตัวเลขเป็นพันบาท");
    let (number, what) = edits(&w.did());
    assert_eq!(what, RoomEdit::Forget(all.notes[1].clone()));
    all.notes.remove(1);
    w.answer(number, Ok(&told(&all)));
    w.settle();
    assert!(!w.says_it("ตัวเลขเป็นพันบาท") && w.says_it("ยอดสุทธิหักรายการคืน"));
}

/// An agent may write while the page is open, and what nobody has read must not be kept.
#[test]
fn a_note_that_was_changed_is_read_before_it_can_be_kept() {
    const CHANGED: &str = "ข้อนี้เปลี่ยนไปแล้ว อ่านใหม่ก่อนเลือก";
    let mut all = with(vec![note("day", "ปิดวันที่ 28", true)], vec![]);
    let mut w = beside(&all);
    w.button("ความจำ");
    w.did();
    w.button("จำไว้ · ปิดวันที่ 28");
    let (number, _) = edits(&w.did());
    w.announced();
    w.answer(number, Err("The note was changed since it was read; read it again"));
    all.notes[0].value = "ปิดวันที่ 30".into();
    reads_again(&mut w, &all);
    assert!(w.says_it(CHANGED) && w.says_it("ปิดวันที่ 30"), "{:?}", w.texts());
    assert!(w.announced().iter().any(|said| said == CHANGED));
    w.button("จำไว้ · ปิดวันที่ 30");
    assert!(!w.says_it(CHANGED), "it was read");
    assert_eq!(edits(&w.did()).1, RoomEdit::Keep(all.notes[0].clone()));
}

#[test]
fn what_the_user_writes_stays_until_it_is_kept() {
    const FIELD: &str = "เพิ่มสิ่งที่ให้จำ";
    let mut all = with(vec![], vec![]);
    let mut w = beside(&all);
    w.button("ความจำ");
    w.did();
    w.button("เพิ่มข้อนี้");
    assert!(w.did().is_empty(), "there is nothing to keep");
    w.fills(FIELD, "  สาขาบางนาปิดวันที่ 28 ");
    w.button("เพิ่มข้อนี้");
    let (number, what) = edits(&w.did());
    assert_eq!(what, RoomEdit::Remember("สาขาบางนาปิดวันที่ 28".into()));
    w.answer(number, Err("The disk is full"));
    reads_again(&mut w, &all);
    assert!(w.says_it("The disk is full"), "{:?}", w.texts());
    w.button("เพิ่มข้อนี้");
    let (number, _) = edits(&w.did());
    all.notes.push(note("n1", "สาขาบางนาปิดวันที่ 28", false));
    w.answer(number, Ok(&told(&all)));
    w.settle();
    assert!(w.has_button("ลืม · สาขาบางนาปิดวันที่ 28") && !w.says_it("The disk is full"));
    w.button("เพิ่มข้อนี้");
    assert!(w.did().is_empty(), "the field is empty again");
    // on the way to a longer one the same words are typed
    w.fills(FIELD, "สาขาบางนาปิดวันที่ 28");
    w.rooms(RoomNews::Now(vec![]));
    assert_eq!(w.typed_in(FIELD), "สาขาบางนาปิดวันที่ 28");
}

#[test]
fn the_memory_is_turned_on_and_off_and_its_notes_stay() {
    const OFF: &str = "ปิดอยู่ เอเจนต์ไม่อ่านและไม่จดความจำของห้อง ข้อที่มีอยู่ไม่หาย";
    let mut all = with(vec![note("units", "ตัวเลขเป็นพันบาท", false)], vec![]);
    let mut w = beside(&all);
    w.press("switch", "เก็บความจำ");
    let (number, save) = w.saves().expect("it is kept at once");
    assert_eq!(save.rules.memory, Some(false));
    all.item.rules.memory = false;
    w.answer(number, Ok(&told(&all)));
    w.settle();
    w.button("ความจำ");
    assert!(w.says_it(OFF) && w.has_button("ลืม · ตัวเลขเป็นพันบาท"), "{:?}", w.texts());
}

#[test]
fn a_message_is_set_for_a_room_with_whom_it_calls() {
    let mut all = with(vec![], vec![]);
    let mut w = beside(&all);
    w.button(words::SCHEDULED_WORK);
    assert!(w.says_it(words::NOTHING_SCHEDULED), "{:?}", w.texts());
    w.button(words::SCHEDULE_WORK);
    assert!(w.has("dialog", words::SCHEDULE_WORK) && w.says_it(words::SCHEDULE_ROOM_MODE));
    assert!(!w.has_button(words::CHOOSE_FOLDER), "it has its folder");
    assert!(w.says_it("ไม่เลือกใคร แอน เป็นคนรับ"), "{:?}", w.texts());
    w.press("checkbox", "เบน");
    assert!(!w.says_it("ไม่เลือกใคร แอน เป็นคนรับ"));
    w.fills(words::SCHEDULE_TEXT, "สรุปยอดเมื่อวาน");
    w.fills("เวลา", "9:30");
    w.did();
    w.button(words::SCHEDULE_IT);
    let (number, what) = edits(&w.did());
    let sets = |to: &[&str], text: &str| RoomEdit::Schedule {
        order: ScheduleOrder::Add {
            when: DAILY.into(),
            text: text.into(),
        },
        to: to.iter().map(|id| id.to_string()).collect(),
    };
    assert_eq!(what, sets(&["ben"], "สรุปยอดเมื่อวาน"));
    w.answer(number, Err("The disk is full"));
    reads_again(&mut w, &all);
    assert!(w.has("dialog", words::SCHEDULE_WORK) && w.says_it("The disk is full"));
    // whom the message itself calls is called as well when nobody is chosen
    w.press("checkbox", "เบน");
    w.fills(words::SCHEDULE_TEXT, "@นักแปล แปลสรุป");
    w.button(words::SCHEDULE_IT);
    let (number, what) = edits(&w.did());
    assert_eq!(what, sets(&["t1"], "@นักแปล แปลสรุป"));
    all.routines.push(routine(DAILY, "@นักแปล แปลสรุป", &["t1"]));
    w.answer(number, Ok(&told(&all)));
    w.settle();
    assert!(!w.has("dialog", words::SCHEDULE_WORK));
    assert!(w.says_it("ถึง @นักแปล · รอบถัดไป 27 ธ.ค. 09:30"), "{:?}", w.texts());
}

#[test]
fn a_message_of_a_room_is_taken_away_and_one_that_was_missed_says_why() {
    let late = Missed {
        at: 1_799_000_000,
        why: "late".into(),
        on: Some("2026-12-25 18:00".into()),
    };
    let mut all = with(
        vec![],
        vec![
            routine(DAILY, "สรุปยอดเมื่อวาน", &["gone"]),
            RoomRoutine {
                missed: Some(late),
                ..routine("daily 18:00", "ตรวจไฟล์", &["ben"])
            },
        ],
    );
    let mut w = beside(&all);
    w.button(words::SCHEDULED_WORK);
    assert!(
        w.says_it("ถึง @แอน · รอบถัดไป 27 ธ.ค. 09:30"),
        "the lead stands in: {:?}",
        w.texts()
    );
    assert!(
        w.says_it("ข้ามรอบ 25 ธ.ค. 18:00: เลยเวลาเกิน 12 ชั่วโมง"),
        "{:?}",
        w.texts()
    );
    w.did();
    w.button("เอาออก ทุกวัน 18:00");
    let (number, what) = edits(&w.did());
    let order = ScheduleOrder::Remove {
        when: "daily 18:00".into(),
        text: "ตรวจไฟล์".into(),
    };
    let to = vec!["ben".to_string()];
    assert_eq!(what, RoomEdit::Schedule { order, to });
    w.answer(number, Err("The disk is full"));
    reads_again(&mut w, &all);
    assert!(
        w.says_it("The disk is full") && w.says_it("ทุกวัน 18:00"),
        "{:?}",
        w.texts()
    );
    w.button("เอาออก ทุกวัน 18:00");
    let (number, _) = edits(&w.did());
    all.routines.pop();
    w.answer(number, Ok(&told(&all)));
    w.settle();
    assert!(!w.says_it("The disk is full") && !w.says_it("ทุกวัน 18:00"));
}

#[test]
fn where_a_time_does_not_count_the_page_says_so() {
    let mut w = beside(&with(vec![], vec![]));
    w.button(words::SCHEDULED_WORK);
    let old = "ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า งานของห้องเริ่มหลังเปิด Waja ใหม่";
    assert!(!w.says_it(words::ONLY_WHILE_OPEN) && !w.says_it(old));
    w.rooms(RoomNews::In(RoomsIn::App));
    assert!(w.says_it(words::ONLY_WHILE_OPEN), "{:?}", w.texts());
    w.rooms(RoomNews::In(RoomsIn::OldKeeper));
    assert!(w.says_it(old), "{:?}", w.texts());
}

#[test]
fn a_message_that_came_by_itself_has_a_tag_on_the_board() {
    let mut lines = [line(1, "", &["ann"], "หนึ่ง"), line(2, "", &["ann"], "สอง")];
    assert!(!seen(&three(), &lines).says_it(words::BY_TIME));
    lines[1].routine = true;
    let w = seen(&three(), &lines);
    assert!(w.says_it(words::BY_TIME), "{:?}", w.texts());
    let tag = w.place(words::BY_TIME)[1];
    assert!(w.place("หนึ่ง")[1] < tag && tag < w.place("สอง")[1]);
}

#[test]
fn escape_leads_from_a_page_to_its_row() {
    let mut w = beside(&with(vec![], vec![]));
    for (row, name, key) in [
        ("ความจำ", "ความจำของห้อง", "room-settings-to-notes"),
        (words::SCHEDULED_WORK, "งานตามเวลาของห้อง", "room-settings-to-routines"),
    ] {
        w.button(row);
        assert!(w.says_it(name), "{:?}", w.texts());
        w.key(Key::Escape);
        w.settle();
        assert!(w.sees_settings() && !w.says_it(name));
        assert!(w.focused().ends_with(key), "{}", w.focused());
    }
}
