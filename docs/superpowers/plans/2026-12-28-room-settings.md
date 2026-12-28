# Room Settings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ผู้ใช้เห็นและจัดการห้องได้ครบในแผงข้าง ช่องพิมพ์ของห้องแนะนำข้อความถัดไป และทีมของสมาชิกแสดงในห้อง

**Architecture:** ค่าของห้องเป็นฟิลด์ไม่บังคับใน `room.json` ที่อ่านครั้งเดียวเป็น type เดียว (`RoomRules`) แล้วส่งให้ `Talk`, `places` และ prompt ใช้ การลบและเริ่มใหม่เป็นคำสั่งถึงตัวรันห้อง เพราะเป็นผู้เขียนกระดานคนเดียว หน้าจอใช้ `RoomSave` เดิมบันทึกทีละช่อง

**Tech Stack:** Rust 1.100.1 (edition 2024), tokio, serde_json (`preserve_order`) หน้าจอใช้ Rune

**Spec:** `docs/superpowers/specs/2026-12-28-room-settings-design.md`

**วิธีลงมือ:** Native ในเซสชันนี้ ผู้ใช้อนุมัติแบบและสั่งเริ่มแล้ว (2026-12-28)

## Global Constraints

- Gate ของ root และของ `ui/` ตาม `AGENTS.md` ก่อนทุก commit ข้อที่แตะ `crates/protocol` ต้องผ่าน `cargo build -p waja-protocol --target wasm32-unknown-unknown` ด้วย
- Protocol รุ่น 2 เพิ่มได้อย่างเดียว แก้ `protocol/waja.schema.json` ก่อนโค้ด
- ไม่เพิ่ม dependency ไม่เพิ่ม `unsafe` ไม่มี `print!`/`println!`/`eprint!`/`eprintln!`/`dbg!`
- ห้ามถือ borrow ของ `RefCell` ข้าม `.await` หรือข้าม hook point · `waja-app` ไม่แตะระบบ
- ไม่แตะ `assets/` จึงไม่ขึ้นรุ่น
- ข้อความบนจอเขียนไทยในโค้ด คู่อังกฤษอยู่ใน `ui/crates/app/src/language.rs`
- ค่าเริ่มต้น: ทำพร้อมกัน 4, ส่งต่อ 12, ไม่ตอบ `go_on`, เบราว์เซอร์ `every`, ความจำปิด ห้องที่ไม่มีฟิลด์ใหม่ต้องทำงานเหมือนเดิม
- เพดาน: คำอธิบาย 80 ตัวอักษร, คำสั่งของห้อง 8 KB, โฟลเดอร์เพิ่ม 8, งานตามเวลา 20, ความจำ 8 KB
- หนึ่ง commit ต่อ task ไม่ push ใน working tree มีงานค้างของผู้ใช้ (snapshot `830ad6e2`) commit ต้องไม่มีส่วนนั้น

## Review Focus

1. **เครื่องดับระหว่างลบประวัติ** เปิดห้องอีกครั้งต้องไม่เห็นข้อความเก่า และส่วนที่ค้างถูกลบต่อ (Task 6)
2. **แอปใหม่คุยกับตัวดูแลงานรุ่นเก่า** ปุ่มที่ตัวเก่าไม่รู้จักต้องปิดพร้อมเหตุผล ไม่ใช่กดแล้วเงียบ (Task 5, 6)
3. **แก้สองช่องติดกันเร็ว ๆ** การบันทึกครั้งแรกกลับมาทีหลังต้องไม่ทับค่าที่สอง (Task 2)
4. **งานตามเวลาถึงกำหนดตอนห้องทำงานหรือรอผู้ใช้** ต้องรอแล้วส่งครั้งเดียว (Task 8)
5. **หน้าเว็บสั่งให้เอเจนต์เปิด URL หรือจดความจำ** URL ต้องถูกปฏิเสธ และโน้ตต้องรอผู้ใช้ (Task 7, 9)

## File Structure

| ไฟล์ | หน้าที่ |
|---|---|
| `ui/crates/app/src/views/follow_up.rs` | แก้: คำแนะนำของแชท **และห้อง** |
| `ui/crates/app/src/views/room/settings.rs` | ใหม่: แผงตั้งค่าห้อง การบันทึกทีละช่อง และรายการสมาชิก |
| `ui/crates/app/src/views/room/settings/{notes,routines,folders}.rs` | ใหม่: หน้าย่อยของแผง |
| `ui/crates/app/src/views/room/board.rs`, `views/crew.rs` | แก้: การ์ดทีมใต้สมาชิก |
| `crates/protocol/src/room.rs` | แก้: `RoomRules`, `RoomSave`, คำสั่งใหม่ |
| `crates/plugins/src/rooms/files.rs` | แก้: ฟิลด์ใหม่, `since`, `cleared` |
| `crates/plugins/src/rooms/talk.rs`, `places.rs` | แก้: เพดานต่อห้อง และผู้ที่ไม่ตอบ |
| `crates/plugins/src/keeper/host/rooms.rs` | แก้: ใช้ค่าของห้อง |
| `crates/plugins/src/keeper/host/fresh.rs` | ใหม่: บทสนทนาใหม่ ย่อบริบท ลบประวัติ |
| `crates/plugins/src/rooms/{notes,routines}.rs` | ใหม่: ความจำและงานตามเวลาของห้อง |

---

### Task 1: Follow-up ในห้อง

**Files:** Modify `views/follow_up.rs`, `views/room.rs`, `views/window.rs` (`Host::follow_up`), `ui/apps/desktop/src/overlay.rs` · Test `ui/crates/app/tests/all/room.rs`

**Interfaces — Produces:** `pub enum Place { Chat(Slot), Room(String) }` (Clone, Ord) แทน `Slot` ใน `Host::follow_up(&mut self, place: Place, number: u64, …)` และ `Screen::follow_up_received(place, number, suggestion)` สำหรับห้อง `number` คือ `seq` ของคำตอบ

- [ ] Test `a_follow_up_in_a_room_is_accepted_with_tab_and_not_sent`: บรรทัดล่าสุดเป็น `Reply` ถึงผู้ใช้ → เรียกโมเดลหนึ่งครั้งด้วยข้อความล่าสุดของผู้ใช้และคำตอบ, placeholder เป็นคำแนะนำ, Tab ใส่ช่อง, ไม่มี `RoomSay`
- [ ] Test `no_follow_up_while_a_room_works_or_failed`: มี `now`, บรรทัดมี `end`, ช่องไม่ว่าง หรือห้องอ่านได้อย่างเดียว → ไม่เรียก
- [ ] Test `tab_belongs_to_the_names_while_they_are_open`
- [ ] Test `a_busy_room_asks_for_a_follow_up`: placeholder คือ `words::MESSAGE_HINT_BUSY` เมื่อมีผู้ทำงาน
- [ ] ลงมือ รัน `cargo test -p waja-app --test all follow_up` และ `room::`

### Task 2: แผงตั้งค่าห้องกับสิ่งที่ระบบมีแล้ว

**Files:** Create `views/room/settings.rs` · Modify `views/{panel,room,window,sure}.rs`, `views/room/form.rs` (เหลือเฉพาะสร้างห้อง), `language.rs`, `window_scenes/rooms.rs` · Test `tests/all/{room,agents}.rs`

**Interfaces — Produces:** `Tab::Room` ใน `panel::Tab`; `Screen::open_room_settings(&mut self, id: &str, adds: bool, tx)` แทน `edit_room`; `Screen::changes_room(&mut self, change: impl FnOnce(&mut RoomSave), tx)` ที่บันทึกตามลำดับทีละครั้ง

- [ ] Test: `the_settings_of_a_room_open_beside_it` (จากใบหน้า `+` และเมนู; Esc ปิด; เธรดที่เปิดทีหลังอยู่บน)
- [ ] Test: `a_member_is_added_led_and_taken_out_there` (บันทึกทันทีทุกครั้ง; ตัวสุดท้ายไม่มีปุ่มนำออก; ตัวที่ 9 เพิ่มไม่ได้; ตัวหลักที่ถูกนำออกตกเป็นตัวแรก)
- [ ] Test: `a_member_at_work_is_taken_out_after_a_question`
- [ ] Test: `two_quick_changes_are_both_kept` (Review Focus 3)
- [ ] Test: `a_name_that_is_not_kept_stays_in_the_field_with_why`
- [ ] Test: `a_narrow_window_shows_the_settings_alone_with_a_way_back`
- [ ] ลงมือ ฉาก `window-room-settings`, `-720`, `-360`

### Task 3: ทีมในห้อง

**Files:** Modify `views/crew.rs`, `views/room/board.rs` · Test `tests/all/room.rs`

**Interfaces — Produces:** `crew::of_member(s, on, chat, wide, touch) -> Option<El>` · `Crew.floors` มีกุญแจ `(Slot, u64)`

- [ ] Test: `the_team_of_a_member_stands_in_the_room` (2 ลูกทีมขึ้นไป; ลูกทีมเดียวไม่มีการ์ด)
- [ ] Test: `two_members_have_a_team_each` · `a_team_that_is_done_stands_below_its_answer` · `as_a_list_a_team_is_one_line_that_leads_to_the_dashboard`
- [ ] ลงมือ ฉาก `window-room-team` แล้ว **ส่งภาพ Task 1–3 ให้ผู้ใช้**

### Task 4: ค่าของห้องใน protocol และไฟล์

**Files:** Modify `protocol/waja.schema.json`, `crates/protocol/src/room.rs`, `crates/plugins/src/rooms/files.rs`, `crates/plugins/src/app/rooms.rs`, `rooms/tool.rs` · Test `crates/protocol/tests`, `crates/plugins/tests/all/rooms.rs`

**Interfaces — Produces:** `RoomRules { title, instructions, look: Option<Look>, no_reply: NoReply, at_once: u8, handoffs: u8, browser: RoomBrowser, memory: bool, folders: Vec<String> }` พร้อม `Default`; `NoReply::{GoOn, Retry, Wait}` = `go_on|retry|wait`; `RoomBrowser::{Every, Lead, None}` = `every|lead|none`; `RoomItem.rules`, `RoomItem.since: u64`; `RoomSave.rules: RoomChange` (ทุกฟิลด์เป็น `Option`)

- [ ] Test: ห้องเดิมอ่านได้ค่าเริ่มต้น; ค่าที่ไม่รู้จักทำให้ `broken`; ฟิลด์ที่ไม่ส่งไม่เปลี่ยน; ค่าว่างกลับไปค่าเริ่มต้น; เกินเพดานถูกปฏิเสธ; `at_once` นอก 1–4 และ `handoffs` นอก 4, 8, 12, 16, 24 ถูกปฏิเสธ
- [ ] Test: คำสั่งของห้องอยู่ใน prompt ของสมาชิกและเธรด; คำอธิบายกับโฟลเดอร์เป็นข้อมูล ปิด tag ไม่ได้
- [ ] Test ที่ด่าน: `waja room save` และคำสั่งใหม่ใต้ `waja room` เป็น `Critical`

### Task 5: เพดานและการไม่ตอบ

**Files:** Modify `rooms/{talk,places}.rs`, `keeper/host/rooms.rs`, `keeper/{link,wire}.rs`, แผงในจอ · Test `crates/plugins/tests/all/{rooms,keeper}`

**Interfaces — Consumes:** `RoomRules` · **Produces:** `Talk::rules(&mut self, handoffs: usize, no_reply: NoReply)`, `Talk::silent() -> Vec<(Task, String)>`, `Talk::answer(task, again: bool)`; `ToKeeper::RoomAnswer { room, agent, again }`; `RoomNow.silent: Vec<String>`; `welcome.room_settings`

- [ ] Test ของ `Talk`: ครบ 4 turn แล้วสรุป; `Wait` ให้ผู้ถามหลับต่อและสายอื่นไปต่อ; `Retry` ลองหนึ่งครั้ง นับใน handoffs แล้วรอ; หยุดเองไม่ลองซ้ำ; turn สรุปไม่ลองซ้ำ; `GoOn` ให้ผลเดิมทุก test ที่มีอยู่
- [ ] Test ของ `places`: `at_once` 1 ให้ทีละตัว ห้องอื่นไม่ถูกนับ
- [ ] Test ของจอ: แถบ "ไม่ได้ตอบ" กับสองปุ่ม; ช่องของแผงบันทึกค่า; ตัวดูแลงานเก่าปิดช่องใหม่พร้อมเหตุผล (Review Focus 2)

### Task 6: บทสนทนาใหม่ ย่อบริบท ลบประวัติ · ตรวจแยก

**Files:** Create `keeper/host/fresh.rs` · Modify `rooms/{files,told}.rs`, `sure.rs`, `board.rs` ของจอ · Test `crates/plugins/tests/all/`

**Interfaces — Produces:** `ToKeeper::{RoomNewTalk{room}, RoomCompact{room, rights}, RoomClear{room}}`; `RoomNow.compacts: Option<(u64, u64)>`; `files::renew(app, id) -> Result<Room>`, `files::clear(app, id) -> Result<()>` ที่ทำต่อจากจุดที่ค้างได้

- [ ] Test: ห้องหรือเธรดทำงานอยู่ → ปฏิเสธทั้งสามและไม่มีอะไรเปลี่ยน
- [ ] Test: หลังเริ่มใหม่ `told` และ `read` ของเครื่องมือไม่ให้บรรทัดที่ไม่เกิน `since` ผู้ใช้ยังเห็น
- [ ] Test: หยุด `clear` หลังแต่ละขั้น เปิดใหม่แล้วกระดานว่าง แชทและเธรดของห้องหมด เลขบรรทัดนับต่อ (Review Focus 1)
- [ ] Test: ไฟล์งาน ค่าของห้อง ความจำ และงานตามเวลาอยู่ครบหลังลบ
- [ ] Test ของจอ: ลบต้องยืนยัน บอกว่ากู้คืนไม่ได้และจำนวนเธรด; เส้นคั่นอยู่หลัง `since`

### Task 7: ความจำของห้อง · ตรวจแยกรวมกับ 8, 9

**Files:** Create `crates/plugins/src/rooms/notes.rs` · Modify `crates/ext/src/agents/notes.rs` (แยกส่วนที่ใช้ร่วม), `crates/ext/src/tools/memory.rs`, แผงในจอ

**Interfaces — Produces:** `waja room keep|forget|note <id> …`, `query room` ให้ `notes: Vec<AgentNote>`; เครื่องมือ `memory` มี `scope: "room"` เฉพาะสมาชิกของห้องที่เปิดความจำ

- [ ] Test: โน้ตที่เสนอไม่อยู่ใน prompt จนกดเก็บ; แชทอื่นไม่เห็น; ปิดแล้วไม่อ่านไม่จด; ความลับถูกปฏิเสธ; เกิน 8 KB ถูกปฏิเสธ (Review Focus 5)

### Task 8: งานตามเวลาของห้อง

**Files:** Create `crates/plugins/src/rooms/routines.rs` · Modify `keeper/{host,clock}.rs`, `views/schedule.rs`

**Interfaces — Consumes:** `schedule::{Entry, add, LATE}` · **Produces:** `Routine { entry, to: Vec<String> }`, `waja room schedule <id>`, `BoardLine.routine: bool`

- [ ] Test: ถึงเวลาแล้วลงกระดานครั้งเดียว; ห้องที่ทำงานหรือรอผู้ใช้ให้รอก่อน; สายเกิน 12 ชั่วโมงข้ามและบอก; สิทธิ์ไม่เกินที่อนุญาตตอนนี้ และไม่รู้สิทธิ์คือ Manual; ผู้รับที่ออกจากห้องแล้วเปลี่ยนเป็นตัวหลัก (Review Focus 4)

### Task 9: เบราว์เซอร์ในห้อง

**Files:** Modify `views/panel.rs`, `views/panel/preview.rs`, `crates/plugins/src/turns.rs`

- [ ] Test: สมาชิกของห้องที่เปิดอยู่เปิด URL ในข้อความของผู้ใช้ที่ turn เริ่มจากได้; URL จากเอเจนต์อื่นหรือหน้าเว็บถูกปฏิเสธ; ห้องที่ไม่ได้เปิดอยู่ถูกปฏิเสธ; `lead` กับ `none` ซ่อนเครื่องมือและคำแนะนำ; เธรดไม่มีเครื่องมือ (Review Focus 5)

### Task 10: ปิดงาน

- [ ] `docs/waja-harness.md`, `README.md`, `ui/scripts/shots.sh` ทั้งหมด, ลองในแอปจริงด้วยบ้านชั่วคราว, รีวิวรวมครั้งเดียว, gate ทั้งสอง
