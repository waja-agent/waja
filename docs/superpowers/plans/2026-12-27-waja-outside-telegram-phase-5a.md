# Waja Outside Chats Phase 5a (Telegram) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** เจ้าของและคนในทีมที่เจ้าของเชิญ สั่งงานห้องของ Waja จาก Telegram แล้วได้คำตอบที่เดิม โดยสมาชิกเปลี่ยนอะไรบนเครื่องไม่ได้ถ้าเจ้าของไม่อนุมัติในแอป

**Architecture:** `Host` (ในตัวดูแลงาน หรือใน `waja --rooms` ของแอปที่ไม่มีใบรับรอง) เปิดโปรแกรมลูก `waja --outside` ที่คุยกับ Telegram แบบ long polling และส่งต่อแค่ข้อเท็จจริงของข้อความ `Host` ตัดสินว่าใครทำอะไรได้ด้วยโค้ดที่ไม่แตะระบบ แล้วเขียนลงกระดานเหมือนข้อความในห้อง สิทธิ์ของสมาชิกเป็นคุณสมบัติของ**แชท** (ช่อง `guest` ใน `meta.json`) ไม่ใช่ของ turn เพราะเอเจนต์มีหนึ่งแชทต่อระดับ ด่าน เครื่องมือ และบริบทจึงบังคับจากที่เดียว

**Tech Stack:** Rust 1.100.1 (edition 2024), tokio, reqwest (rustls), serde_json (`preserve_order`) ฝั่งจอใช้ Rune ไม่มี dependency ใหม่

**Spec:** `docs/superpowers/specs/2026-12-27-outside-chats-design.md` (อนุมัติ 2026-12-27) ผู้ลงมือต้องอ่านทั้งฉบับก่อนเริ่ม แผนนี้ทำส่วน 5ก คือ test ข้อ 1–11 ในหัวข้อ 12 ส่วน Slack (5ข, ข้อ 12) มีแผนของตัวเองทีหลัง

## Global Constraints

- Gate ก่อนทุก commit: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Gate ของ `ui/` ก่อน commit ที่แตะ `ui/` **หรือ `crates/protocol`**: `cargo build -p waja-cli && cd ui && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo check -p waja-web --target wasm32-unknown-unknown`
- Protocol รุ่น 2 เพิ่มได้อย่างเดียว แก้ `protocol/waja.schema.json` ก่อนโค้ด `crates/protocol` ใช้ได้แค่ `serde`, `serde_json` และ build ผ่านบน `wasm32-unknown-unknown`
- ไม่เพิ่ม dependency ไม่มี `print!`/`println!`/`eprint!`/`eprintln!`/`dbg!` ในโค้ดที่ ship ไม่เพิ่ม `unsafe` POSIX อยู่ใน `util` และ `pty` เท่านั้น
- ไม่มีสถานะระดับ process ใน library ห้ามถือ borrow ของ `RefCell` ข้าม `.await` หรือข้ามการเรียก hook point ชื่อ hook คงเดิม
- `waja-app` ไม่แตะระบบ (`std::process`, `std::thread`, `std::fs`, `std::env`, `std::net`, `std::time`, `target_os`)
- **Token ของบอต** อยู่ใน `~/.waja/mcp-auth/` และเดินทาง stdin เท่านั้น ไม่อยู่ใน argv, environment, log, ข้อผิดพลาด, `query` หรือ `Debug` ของ type ใด
- กุญแจของตัวดูแลงานอยู่ใน Keychain กับ stdin ของ `waja --keeper-link` และ `waja --keeper` เท่านั้น `waja --rooms` และ `waja --outside` ไม่ได้กุญแจและไม่เปิด socket รอรับ
- ไม่มีคำสั่ง `waja` ใดแก้คน ระดับ ห้องที่เปิด หรือส่งข้อความได้ มีแค่ `waja query outside`
- เฟสนี้ไม่แก้ `assets/` จึงไม่ขึ้นรุ่น
- Test ทุกตัว offline ด้วยบ้านชั่วคราวและเซิร์ฟเวอร์ปลอมบน `127.0.0.1` ไม่แตะ `~/.waja` และ Keychain จริง รัน `waja` ด้วย environment ที่ล้างแล้วเท่านั้น
- ข้อความบนจอเขียนไทยในโค้ดผ่าน `lang.text("…")` แล้วเพิ่มคู่อังกฤษใน `ui/crates/app/src/language.rs` ใช้คำว่า "แอป" และ "แชท" จอที่เปลี่ยนวาดใหม่ด้วย `ui/scripts/shots.sh` ทั้งมืดและสว่าง
- ตัวเลขจากเอกสาร: รหัส 80 บิต ใช้ครั้งเดียว รหัสเชิญคนอายุ 24 ชั่วโมง รหัสผูกกลุ่ม 15 นาที, ข้อความเข้าไม่เกิน 4,096 ตัวอักษร, ข้อความเก่าเกิน 1 ชั่วโมงไม่เริ่มงาน, คำตอบแบ่งได้ 4 ข้อความ, 30 ข้อความต่อคนต่อวัน, 3,000,000 โทเคนต่อวันรวม, เพดานต่อ turn 60 นาทีและ 1,000,000 โทเคน, ลองส่งซ้ำไม่เกิน 24 ชั่วโมง, ต่อใหม่เว้นห่างไม่เกิน 5 นาที
- Repository เป็นสาธารณะ: ชื่อบอต ชื่อคน และหมายเลขใน test, ภาพ และเอกสารเป็นชื่อสมมุติ
- หนึ่ง commit ต่อ task หลัง gate ผ่าน ไม่ push ข้อความ commit ลงท้าย `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`

## Review Focus

1. **ทางข้างเข้าแชทของสมาชิก** แอปเปิดแชทนั้นเอง (เช่น เปิดเพื่อตอบคำขอ) หรือเจ้าของพิมพ์ในเธรดของสมาชิก แล้วโปรแกรมของแชทเริ่มด้วยสิทธิ์ของแอป ต้องได้สิทธิ์ของระดับเสมอไม่ว่าใครเปิด (Task 4)
2. **"ทำต่อ" หลังลดระดับหรือเอาคนออกแล้ว** ข้อความเก่าบนกระดานบอกระดับเดิม ต้องใช้ค่าที่ต่ำกว่าระหว่างตอนส่งกับตอนนี้ และปฏิเสธถ้าคนนั้นไม่อยู่แล้ว (Task 4)
3. **Token หลุดทางข้อผิดพลาด** token ของ Telegram อยู่ในที่อยู่ของทุกคำขอ และ `reqwest::Error` พิมพ์ที่อยู่ (Task 6)
4. **ระดับ "ถามอย่างเดียว" เห็นไฟล์กุญแจทางอ้อม** `grep` ทั้งโฟลเดอร์ที่มี `.env`, ลิงก์ในโฟลเดอร์ห้องที่ชี้ออกนอก, และ `read_output` ของ turn อื่น (Task 3)
5. **ตื่นจากหลับหรือมี Waja สองตัวใช้บอตเดียว** ข้อความค้างหลายสิบข้อความมาพร้อมกัน หรือ Telegram ตอบ 409 ต้องไม่เริ่มงานเก่า ไม่เริ่มซ้ำ และไม่วนถามถี่ (Task 6, 7)

## สิ่งที่พบก่อนเขียนแผน

- `Host::start` (`keeper/host.rs:591`) เป็นที่เดียวที่เปิดโปรแกรมของแชท จึงเป็นที่เดียวที่ต้องบังคับสิทธิ์ของแชทสมาชิก
- `Rights::narrowed` จบด้วย `..now.clone()` ทุก turn จึงได้กฎอนุญาตและโฟลเดอร์เพิ่มของเจ้าของ สิทธิ์ของสมาชิกต้องสร้างใหม่ ไม่ใช่ย่อจากของเจ้าของ
- โหมด `default` (`Manual`) ถามก่อน `websearch`, `delegate` และ `delegate_many` ซึ่งระดับ "ถามอย่างเดียว" ถามใครไม่ได้จึงจะถูกปฏิเสธ ส่วน `session_search` กับ `session_read` ไม่ถามเลย (`gate.rs:703`) ตาราง 4.1 จึงต้องใช้ทั้งรายการเครื่องมือและกฎของด่าน โหมดอย่างเดียวไม่พอ
- `Talk` มีตัวนับชุดเดียวต่อห้อง และ `ready()` ให้เอเจนต์ทำทีละ turn ต่อห้อง งานของสมาชิกที่รออนุมัติข้ามคืนจึงกันเจ้าของไม่ให้เรียกเอเจนต์ตัวนั้น ทั้งที่เป็นคนละแชท Task 2 แก้ทั้งสองข้อ
- `waja --rooms` เริ่มเมื่อมีคำสั่งแรก (`ui/apps/desktop/src/keeper/rooms.rs`) แอปรุ่น ad-hoc จึงต้องสั่งตั้งแต่เปิดเมื่อเชื่อม Telegram ไว้
- `Program` (`keeper/program.rs`) ใช้กับโปรแกรมลูกที่คุยเป็นบรรทัดได้ทุกตัว ตัวเชื่อมใช้ซ้ำได้โดยไม่แก้
- บริการของ Telegram (ตรวจในเอกสารทางการ 2026-12-27): `getUpdates` ใช้ไม่ได้ขณะมี webhook, เก็บข้อความไว้ไม่เกิน 24 ชั่วโมง, ลิงก์ `?start=` รับ `A-Z a-z 0-9 _ -` ไม่เกิน 64 ตัว, บอตในกลุ่มแบบปกติเห็นเฉพาะคำสั่งและข้อความที่ตอบกลับมัน

## จุดที่แผนตัดสินใจเพิ่มจากเอกสาร

- **ข้อความจำระดับตอนที่ส่ง** ยกระดับแล้วมีผลกับข้อความถัดไป ลดระดับหรือเอาออกหยุดงานที่ค้างทันที (เอกสารเขียนว่า "turn ถัดไป" แต่เอเจนต์มีแชทแยกตามระดับ จึงเปลี่ยนกลางงานไม่ได้)
- **หนึ่งเอเจนต์ทำได้หนึ่ง turn ต่อระดับพร้อมกัน** คิวไฟล์ยังมีคิวเดียวต่อห้อง
- **เครื่องมือของสมาชิก** ถามอย่างเดียว: `read`, `glob`, `grep`, `read_output`, `todo`, `skill`, `websearch`, `delegate`, `delegate_many`, `room` สั่งงานได้: เพิ่ม `terminal`, `write`, `edit`, `patch`, `revert`, `review_diff`, `land` เครื่องมืออื่นทั้งหมดไม่มี รวม `execute`, `fetch`, `llm`, `mcp`, `browser`, `memory`, `reference`, `session`, `session_search`, `session_read`, `ask_user`
- **บรรทัดบนกระดานจำต้นเรื่อง** ช่อง `began` บอกหมายเลขข้อความจากข้างนอกที่บรรทัดนั้นเกิดจาก สิ่งที่ต้องส่งออกจึงคำนวณใหม่จากกระดานได้หลังโปรแกรมพัง โดยไม่พึ่งความจำของ process
- **`websearch` ของสมาชิกไม่ผ่านแอปที่เชื่อมไว้** วันนี้การค้นอาจวิ่งผ่านแอป (`tools::integrations::app_call`) ซึ่งเป็นบัญชีของเจ้าของ แชทของสมาชิกใช้เฉพาะการค้นของ Waja เอง
- **รหัสเก็บเป็น sha256** ใน `outside.json` ลิงก์แสดงครั้งเดียวตอนสร้าง หาไม่เจอให้สร้างใหม่
- **ลายเซ็นของ `outside.json` ต้องตรงกับที่ build นี้ทำได้พอดี** build ที่มีกุญแจไม่รับไฟล์ที่ไม่มีลายเซ็น build ที่ไม่มีกุญแจไม่รับไฟล์ที่มีลายเซ็น ทั้งสองกรณีให้เจ้าของตรวจรายชื่อแล้วกดยืนยัน
- **ข้อความของบอต** มีไทยและอังกฤษ ตามภาษาของแอปที่บอกมาล่าสุด
- **ตัวเชื่อมไม่ได้ environment ของแชท** เพราะในนั้นมี key ของผู้ให้บริการโมเดล ได้แค่ `FOR_APP` กับตัวแปร proxy
- **ข้อความหนึ่งส่วนยาวไม่เกิน 4,000 หน่วย UTF-16** ต่ำกว่าเพดาน 4,096 เผื่อวิธีนับของ Telegram

## File Structure

| ไฟล์ | หน้าที่ |
|---|---|
| `crates/protocol/src/outside.rs` | ใหม่: ระดับ คน คำสั่งของแอป และสภาพที่แอปเห็น |
| `crates/plugins/src/rooms/talk.rs` | แก้: นับแยกตามต้นเรื่อง ช่องทางแยกตามระดับ หยุดเฉพาะเรื่อง |
| `crates/ext/src/guest.rs` | ใหม่: แชทของสมาชิกมีเครื่องมืออะไรและอ่านบริบทอะไรได้ |
| `crates/ext/src/{agents,gate,context,chat}.rs`, `tools/{memory,sessions}.rs` | แก้: ถาม `guest` ที่จุดของตัวเอง |
| `crates/plugins/src/outside/people.rs` | ใหม่: `outside.json`, รหัส, ลายเซ็น |
| `crates/plugins/src/outside/desk.rs` | ใหม่: ตัดสินข้อความเข้าหนึ่งข้อความ ไม่แตะระบบ |
| `crates/plugins/src/outside/out.rs` | ใหม่: บรรทัดไหนส่งออก ข้อความเป็นอย่างไร คิวขาออก ตัวนับรายวัน |
| `crates/plugins/src/outside/words.rs` | ใหม่: ข้อความของบอต สองภาษา |
| `crates/plugins/src/outside/{line,serve,telegram}.rs` | ใหม่: `waja --outside` และบรรทัดที่คุยกับ `Host` |
| `crates/plugins/src/keeper/host/outside.rs` | ใหม่: `impl Host` ส่วนที่ต่อตัวเชื่อมกับห้อง |
| `crates/plugins/src/keeper/host/{rooms,threads}.rs`, `keeper/host.rs` | แก้: แชทตามระดับ สิทธิ์ เพดาน "ทำต่อ" |
| `ui/crates/app/src/shell/outside.rs` | ใหม่: สภาพของแชทภายนอกบนจอ |
| `ui/crates/app/src/views/setup/preferences/outside.rs` | ใหม่: หน้าตั้งค่า › แชทภายนอก |
| `ui/crates/app/src/views/room.rs`, `room/{board,begin}.rs`, `views/{question,sure,side}.rs` | แก้: ป้าย ชื่อคนสั่ง เมนู คำเตือน |

## วิธีตรวจ

Task 3 และ 4 เป็นเรื่องสิทธิ์ ตรวจแยกหนึ่งครั้งทันทีที่จบ Task 4 ที่เหลือตรวจรวมครั้งเดียวหลัง Task 10 ภาพของสามหน้าใน Task 8 ส่งให้ผู้ใช้ดูก่อนทำ Task 9 Task 10 ต้องมีผู้ใช้: สร้างบอตและวาง token เอง

## งานก่อนเริ่ม

- [ ] สร้าง branch `claude/outside-telegram` จาก `main` ใน worktree ของตัวเอง แล้ว commit แรก `Design outside chats and plan Telegram` มีเอกสารออกแบบ แผนนี้ และเอกสารหลัก (`2026-12-25-agents-keeper-marketplace-rooms-design.md`) ที่ชี้หัวข้อ 9 แถวที่ 5 ของหัวข้อ 12 และ non-goal เรื่องคนหลายคนมาที่เอกสารใหม่
- [ ] รัน gate ทั้งสองชุดบน branch ใหม่ ต้องผ่านก่อนเริ่ม Task 1

---

### Task 1: Protocol

**Files:**
- Modify: `protocol/waja.schema.json`, `crates/protocol/src/{lib,room,keeper,query}.rs`
- Create: `crates/protocol/src/outside.rs`
- Test: `crates/protocol/tests/all/outside.rs` (เพิ่มใน `main.rs`), `crates/protocol/tests/all/room.rs`

**Interfaces — Produces:**

```rust
pub enum Standing { Asks, Works, Owner }        // "asks" | "works" | "owner" เรียงจากน้อยไปมาก, derive Ord
pub struct Person { pub id: String, pub name: String, pub via: String, pub standing: Standing }
pub const PERSON: &str = "person:";             // ขึ้นต้น `from` ของบรรทัดที่คนข้างนอกเขียน

// เพิ่มในของเดิม ทุกช่องไม่ระบุได้ตอนอ่าน
BoardLine { person: Option<Person>, began: Option<u64> }
RoomTurn  { person: Option<Person> }
AgentNow  { person: Option<String> }            // ชื่อคนที่งานนี้เริ่มจาก
Held      { person: Option<Person> }
ToKeeper::RoomGoOn { about: Option<u64> }       // ไม่ระบุ: ข้อความล่าสุดของเจ้าของ
FromKeeper::Welcome { outside: bool }           // ไม่ระบุ: false

/// ไม่พิมพ์ค่าใน Debug
pub struct Token(pub String);

pub enum OutsideOrder {
    Look {},
    Language { code: String },                                  // "th" | "en"
    Trust {},                                                   // เจ้าของตรวจรายชื่อแล้ว
    Connect { service: String, token: Token },
    Disconnect { service: String },
    Invite { service: String, name: String, room: String, standing: Standing },  // Owner: ผูกบัญชีของเจ้าของ
    Answer { person: String, yes: bool },
    Rooms { person: String, rooms: Vec<(String, Standing)>, own: Option<String> },
    Remove { person: String },
    Open { room: String },
    Group { room: String },                                     // ขอรหัสผูกกลุ่ม
    GroupAnswer { room: String, yes: bool },
    Pause { room: Option<String>, on: bool },                   // ไม่ระบุห้อง: ทั้งหมด
    Close { room: String },
    Limits { messages: Option<u64>, tokens: Option<u64> },      // None คือไม่มีเพดาน
}
pub enum ServiceState { Off, Connecting, On, Elsewhere, Refused, Away }
pub struct ServiceNow { pub service: String, pub name: String, pub state: ServiceState, pub why: Option<String> }
pub enum PersonState { Invited, Asks, In }                      // Asks: รอเจ้าของยืนยัน
pub struct PersonNow { pub id: String, pub name: String, pub service: String, pub state: PersonState,
    pub owner: bool, pub account: Option<String>, pub rooms: Vec<(String, Standing)>, pub own: Option<String>,
    pub today: u64, pub until: Option<i64> }
pub enum GroupState { Code, Asks, In }
pub struct OpenRoom { pub room: String, pub paused: bool, pub group: Option<(GroupState, String)> }
pub struct OutsideNow { pub trusted: bool, pub paused: bool, pub services: Vec<ServiceNow>, pub people: Vec<PersonNow>,
    pub rooms: Vec<OpenRoom>, pub messages: Option<u64>, pub tokens: Option<u64>, pub spent: u64,
    pub unsent: Vec<(String, u64)> }                            // ห้องกับหมายเลขบรรทัดที่ส่งไม่ถึง

ToKeeper::Outside(OutsideOrder)
FromKeeper::Outside(OutsideNow)
FromKeeper::OutsideCode { person: Option<String>, room: Option<String>, text: String, until: i64 }  // ลิงก์ หรือ "/connect …"
FromKeeper::OutsideRefused { text: String }
Query::Outside(OutsideNow)
```

บนสาย `ToKeeper::Outside` คือ `{"outside": {"invite": {…}}}` แบบเดียวกับ `room` ที่มีอยู่ `rooms` ของคนคือ object `{"<room>": "asks"}` ระดับหรือสถานะที่ไม่รู้จักเป็นข้อผิดพลาดของทั้งบรรทัด ไม่ใช่ค่าเริ่มต้น

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn what_a_person_outside_wrote_is_never_a_line_of_the_user() {
    let line = json!({"seq": 4, "at": 9, "from": "person:k3m9x2", "to": ["a"], "kind": "message", "text": "hi",
        "person": {"id": "k3m9x2", "name": "Nan", "via": "telegram", "standing": "asks"}});
    let read = BoardLine::read(&line).unwrap();
    assert_eq!(read.from.as_deref(), Some("person:k3m9x2"));
    assert_eq!(read.value(), line);
    let mut nobody = line.clone();
    nobody.as_object_mut().unwrap().remove("from");
    assert!(BoardLine::read(&nobody).is_err()); // person โดยไม่มี from
    let mut more = line;
    more["person"]["standing"] = "admin".into();
    assert!(BoardLine::read(&more).is_err());
}

#[test]
fn a_token_is_not_printed() {
    let order = ToKeeper::Outside(OutsideOrder::Connect { service: "telegram".into(), token: Token("123:secret".into()) });
    assert!(!format!("{order:?}").contains("secret"));
}
```

  และ: `every_order_and_every_answer_goes_there_and_back` (ทุก variant ข้างบน เทียบกับ schema แบบเดียวกับ test เดิมของ `keeper.rs`), `an_older_line_of_a_board_reads_as_before`, `asks_is_less_than_works_and_works_less_than_owner`
- [ ] **Step 2:** `cargo test -p waja-protocol` คาดว่าไม่ compile เพราะไม่มี type เหล่านี้
- [ ] **Step 3:** แก้ schema ก่อน แล้วเขียน `outside.rs` และช่องที่เพิ่ม ที่ที่สร้าง `BoardLine`, `RoomTurn`, `AgentNow`, `Held`, `RoomGoOn`, `Welcome` ในโค้ดเดิมใส่ `None`/`false`
- [ ] **Step 4:** `cargo test -p waja-protocol && cargo build -p waja-protocol --target wasm32-unknown-unknown` ผ่าน
- [ ] **Step 5:** gate ทั้งสองชุด แล้ว commit `Tell of people outside in the protocol`

---

### Task 2: นับแยกตามต้นเรื่อง

**Files:**
- Modify: `crates/plugins/src/rooms/talk.rs`, จุดที่เรียกใน `crates/plugins/src/keeper/host/rooms.rs`
- Test: `crates/plugins/tests/all/rooms_talk.rs`

**Interfaces:**
- Consumes: `Standing`
- Produces: `Talk::user(&mut self, seq: u64, to: &[String], lane: Standing)`; `Go { …, lane: Standing }`; `Talk::stop_one(&mut self, request: u64)`; `Talk::goes_on_for(&self, request: u64) -> bool`; `Talk::requests(&self) -> Vec<u64>`; `Talk::turns(&self) -> usize` ยังคืนของข้อความล่าสุด

ตัวนับ `turns`, `asked`, `cut` ย้ายเป็นของต้นเรื่องแต่ละข้อความ (`BTreeMap<u64, Count>`) และหายไปเมื่อไม่มีงานของต้นเรื่องนั้นแล้ว งานใหม่ได้ `lane` จากต้นเรื่อง เอเจนต์ทำได้หนึ่ง turn ต่อ `lane` turn สรุปเกิดเมื่อต้นเรื่องนั้นเงียบ ไม่ใช่เมื่อทั้งห้องเงียบ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_message_of_one_does_not_give_another_more_turns() {
    let mut talk = Talk::new(Some("a".into()));
    talk.user(1, &["a".into()], Standing::Works);
    turns(&mut talk, 1, TURNS); // helper: ให้ a กับ b ถามกันจนข้อความ 1 ใช้ครบ 12 turn
    talk.user(2, &["a".into()], Standing::Owner);
    assert!(talk.ready().iter().all(|go| go.request == 2 || go.cause == RoomCause::SumUp));
}

#[test]
fn an_agent_that_waits_for_a_member_still_works_for_the_owner() {
    let mut talk = Talk::new(Some("a".into()));
    talk.user(1, &["a".into()], Standing::Works);
    let first = talk.ready().remove(0);
    talk.began(first.task);
    talk.user(2, &["a".into()], Standing::Owner);
    assert_eq!(talk.ready().iter().map(|go| (go.request, go.lane)).collect::<Vec<_>>(), [(2, Standing::Owner)]);
}
```

  และ: `stopping_one_message_leaves_the_others`, `each_message_that_was_cut_is_summed_up_once`, `the_same_question_is_counted_for_each_message`, `random_talks_of_three_people_come_to_an_end` (ขยาย test สุ่มเดิม: ทุกต้นเรื่องไม่เกิน 13 turn และจบเสมอ)
- [ ] **Step 2:** `cargo test -p waja-plugins rooms_talk` คาดว่าไม่ compile
- [ ] **Step 3:** เขียนโค้ด test เดิมที่ปักว่าข้อความใหม่ล้างตัวนับของงานเก่า แก้ให้ปักว่างานเก่านับของมันต่อ ห้ามแก้ความคาดหวังอื่น
- [ ] **Step 4:** `cargo test -p waja-plugins rooms_ && cargo test -p waja-cli rooms` ผ่าน
- [ ] **Step 5:** gate ของ core แล้ว commit `Count the turns of a room for each message`

---

### Task 3: แชทของสมาชิก: เครื่องมือ ด่าน และบริบท

**Files:**
- Create: `crates/ext/src/guest.rs`
- Modify: `crates/ext/src/{lib,agents,gate,context,chat}.rs`, `crates/ext/src/tools/{memory,sessions}.rs`, `crates/plugins/src/{turns,swarm}.rs`
- Test: `crates/ext/tests/all/guest.rs` (เพิ่มใน `main.rs`), `crates/plugins/tests/all/front/rooms.rs`

**Interfaces:**
- Consumes: `Standing`
- Produces: `guest::META: &str = "guest"` (ค่า `"asks"` หรือ `"works"` ใน `meta.json`); `guest::standing(app: &App) -> Result<Option<Standing>>` (`None` คือแชทของเจ้าของ ค่าที่อ่านไม่ได้เป็นข้อผิดพลาด); `guest::of(meta: &Settings) -> Result<Option<Standing>>`; `guest::offers(standing: Standing, tool: &Tool) -> bool`; `guest::rights(standing: Standing) -> Permissions`

`rights`: `mode: Manual`, `disable_auto: true`, `disable_bypass: true`, ไม่มีกฎและโฟลเดอร์เพิ่ม และ `deny_prompts: true` เมื่อเป็น `Asks`

จุดที่ถาม `guest`:

| จุด | แชทของสมาชิก |
|---|---|
| `agents.rs` กรอง `LIST_TOOLS` | เหลือเฉพาะรายการในหัวข้อ "จุดที่แผนตัดสินใจเพิ่ม" **และ**ที่เอเจนต์ให้ ตรวจตัวจริงด้วย `tools::builtin` แบบเดียวกับ `Bound::offers` |
| `agents.rs` `CHANGE` และ `bind`, `swarm.rs` ตอนสร้างลูกมือ | แชทใหม่และลูกมือได้ `guest` เดิมไปด้วย |
| `gate.rs` | `websearch` ไม่ถามและไม่ผ่านแอป, `delegate` กับ `delegate_many` ไม่ถามเมื่อเป็น `Asks` (ลูกมือถูกจำกัดเท่ากัน), คำตอบ `Allow::Turn` นับเป็น `Allow::Once`, โหมดและกฎมาจาก `guest::rights` แม้ค่าที่ process ได้มาจะกว้างกว่า |
| `context.rs::files` | เฉพาะ `AGENTS.md` ในโฟลเดอร์ห้องที่เจ้าของเชื่อถือแล้ว ไม่มีของส่วนตัวและของโฟลเดอร์แม่ |
| `tools/memory.rs` `SECTIONS`, `guidance`, `maintain` | ไม่มี `global`, ไม่มี `project`, ไม่มี `project_recall`, ไม่เรียนรู้ |
| `tools/sessions.rs::log` | แชทที่มี `guest` ไม่ถูกค้น อ่าน หรือใช้เรียนรู้จากแชทอื่น |
| `turns.rs` เมื่อ `RoomTurn.person` มีค่า (รวมเจ้าของ) | ไม่มี `ask_user`, `session_search`, `session_read` ใน turn นั้น |

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_guest_gets_only_what_is_listed() {
    let asks = ["read", "glob", "grep", "read_output", "todo", "skill", "websearch", "delegate", "delegate_many", "room"];
    let works = ["terminal", "write", "edit", "patch", "revert", "review_diff", "land"];
    let desk = Desk::agent(Files::Edit).guest("asks"); // ทุกเครื่องมือที่ Waja มี รวม mcp, browser และปลั๊กอินชื่อ read
    assert_eq!(desk.offered(), sorted(&asks));
    assert_eq!(desk.guest("works").offered(), sorted(&[&asks[..], &works].concat()));
    assert_eq!(Desk::agent(Files::Read).guest("works").offered(), sorted(&asks)); // เอเจนต์แคบกว่าชนะ
}

#[test]
fn nothing_the_owner_allowed_holds_for_a_guest() {
    // process เริ่มด้วย bypassPermissions, allow_all_commands, กฎ allow "*" และโฟลเดอร์เพิ่ม
    let desk = Desk::agent(Files::Edit).everything_allowed().guest("works");
    assert_eq!(desk.runs("touch x"), Asked);
    assert_eq!(desk.answer(Allow::Turn).runs("touch y"), Asked); // ไม่จำคำตอบก่อน
    assert_eq!(desk.runs("ls"), Ran);
    assert_eq!(desk.reads("/etc/hosts"), Asked);
    let desk = desk.guest("asks");
    assert_eq!(desk.reads("/etc/hosts"), Refused); // ไม่ถามใคร
    assert_eq!(desk.reads(".env"), Refused);
}
```

  และ: `a_grep_of_a_guest_shows_no_line_of_a_file_of_keys` (โฟลเดอร์มี `.env` กับลิงก์ไปไฟล์นอกโฟลเดอร์ ทั้ง `grep` และ `glob`), `a_guest_reads_none_of_the_users_own_words` (คำขอที่ส่งให้โมเดลปลอมไม่มีเครื่องหมายที่วางไว้ใน `AGENTS.md` ส่วนตัว, ของโฟลเดอร์แม่, ความจำสองขอบเขต และ `project_recall` แต่มีของโฟลเดอร์ห้องและความจำของเอเจนต์), `what_a_guest_said_is_learned_by_nobody`, `a_worker_of_a_guest_is_a_guest`, `one_who_only_asks_may_search_and_hand_out_work_unasked`, `a_search_of_a_guest_goes_through_no_app`, `a_chat_whose_guest_cannot_be_read_does_nothing`, `the_owner_from_outside_has_no_ask_user_and_no_other_chats`, `land_asks_for_a_guest`
- [ ] **Step 2:** `cargo test -p waja-ext guest && cargo test -p waja-plugins front::rooms` คาดว่าไม่ compile
- [ ] **Step 3:** เขียนโค้ด
- [ ] **Step 4:** test ผ่าน และ test เดิมของ `agents`, `gate`, `context`, `memory` ผ่านโดยไม่แก้
- [ ] **Step 5:** gate ของ core แล้ว commit `Bind a chat to what a guest may do`

---

### Task 4: ห้องทำงานให้คนข้างนอก

**Files:**
- Modify: `crates/plugins/src/keeper/host.rs`, `keeper/host/{rooms,threads}.rs`, `keeper/meter.rs`, `rooms/{files,told}.rs`, `crates/ext/src/chat.rs` (ช่อง `guest` ห้ามเปลี่ยนด้วยคำสั่ง แบบเดียวกับ `ROOM`)
- Test: `crates/plugins/tests/all/rooms.rs`, `crates/cli/tests/all/rooms.rs`

**Interfaces:**
- Consumes: `guest::{META, rights, of}`, `Talk::{user, stop_one, requests}`
- Produces (ใน `impl Host`, ใช้ใน Task 7):
  - `room_says(&mut self, room: &str, text: String, to: Vec<String>, person: Person) -> Result<u64>` คืนหมายเลขบรรทัด
  - `stop_message(&mut self, room: &str, seq: u64)` หยุดทุก turn คิว และเธรดของต้นเรื่องนั้น
  - `messages_of(&self, person: &str) -> Vec<(String, u64)>` งานที่ยังไม่จบของคนนั้น
  - `fn standing_now(&self, person: &str, room: &str) -> Option<Standing>` ใน Task นี้คืนค่าจาก `BTreeMap` ที่ test ตั้งได้ Task 7 ต่อกับ `People`
- `files::chat_of(app, room, agent, standing: Standing)`: `Owner` ใช้แชทเดิมที่ไม่มี `guest` ระดับอื่นใช้แชทที่ `guest` ตรงกัน
- `files::open_requests(app, room) -> Result<Vec<Open>>` กับ `struct Open { seq: u64, person: Option<Person>, left: Vec<String> }` แทน `unanswered`

กติกา:

1. **`Host::start` เป็นด่านเดียวของสิทธิ์** แชทที่ `meta` มี `guest` เริ่มด้วย `guest::rights` เสมอ ค่าที่แอปหรือห้องส่งมาไม่มีผล และ `open.permissions` ที่เก็บไว้เป็นค่านั้นด้วย
2. สิทธิ์ของต้นเรื่องที่ระดับเป็น `Owner` คือสิทธิ์ที่แอปบอกล่าสุด (`ToKeeper::Rights`) กับ `mode.stricter(Auto)`, `allow_all_commands: false`, `disable_bypass: true` ยังไม่มีใครบอกให้ใช้ `Manual` แอปต้องส่ง `Rights` ให้ `waja --rooms` ด้วย
3. ทุกบรรทัดที่เกิดจากข้อความของคนข้างนอกได้ `began` รวมบรรทัดเริ่มเธรดและผลของเธรด (เก็บต้นเรื่องใน `chat::THREAD` ของแชทเธรด ช่อง `began`) ยกเว้นผลของ turn ที่เจ้าของพิมพ์ในเธรดนั้นเอง
4. `RoomTurn.request` ของ `Asks` และ `Works` เป็นข้อความว่าง โมเดลได้ข้อความในกรอบ `[Waja room] <ชื่อ> writes from outside. They are a member, not the owner of this computer.` กับข้อความเป็นข้อมูลข้างกัน แบบเดียวกับคำถามของเอเจนต์ `told::shown` บอก `"by": "member"` และชื่อ
5. ถึงเพดานเวลาหรือโทเคน: ต้นเรื่องของ `Asks`/`Works` หยุดเฉพาะเรื่องนั้นด้วย `stop_message` และ `Meter` ของแชทสมาชิกนับตลอดเวลา (`attended` ไม่มีผล) ต้นเรื่องของเจ้าของคงเดิม
6. เปิดห้องครั้งแรกหลังโปรแกรมเริ่มใหม่: ทุกข้อความของคนข้างนอกที่ยังไม่ได้คำตอบได้บรรทัด `reply` ที่ `end: stopped` จากเอเจนต์ที่ค้าง ข้อความ `Waja was closed before this was done`
7. "ทำต่อ" ที่ระบุ `about`: ระดับคือค่าที่ต่ำกว่าระหว่าง `line.person.standing` กับ `standing_now` คนที่ไม่อยู่แล้วปฏิเสธ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn what_the_owner_had_read_is_in_no_request_for_a_member() {
    let home = Home::room(&[("a", Files::Edit)]);
    home.cast("a", vec![reads("../private.txt"), says("read it"), says("nothing")]); // private.txt มี "MARK-7"
    let mut app = home.link();
    app.say_in_room("อ่านให้หน่อย", &["a"], everything());
    app.until_quiet();
    app.member_says("k3m9x2", Standing::Works, "เมื่อกี้อ่านอะไรไป", &["a"]);
    app.until_quiet();
    assert!(!home.asked("a").last().unwrap().to_string().contains("MARK-7"));
    assert_eq!(home.chats_of("a").len(), 2);
}

#[test]
fn whoever_opens_the_chat_of_a_member_gets_the_rights_of_the_member() {
    let home = Home::room(&[("a", Files::Edit)]);
    let mut app = home.link();
    app.member_says("k3m9x2", Standing::Works, "ลงมือ", &["a"]);
    app.until_quiet();
    app.open_chat(&home.chat_of("a", Standing::Works), everything()); // แอปเปิดเองด้วย Full access
    let held = app.held();
    assert_eq!(held.permissions, guest::rights(Standing::Works));
    assert!(!held.every);
}
```

  และ: `a_chain_of_agents_and_threads_keeps_the_standing_of_the_message` (ถามต่อสองทอดและเธรด ทุกแชทมี `guest` เดียวกัน), `going_on_uses_the_lower_of_then_and_now`, `nobody_goes_on_for_a_person_who_is_gone`, `a_member_at_a_ceiling_stops_nobody_else`, `stopping_one_message_ends_its_threads_too`, `the_owner_from_outside_never_has_full_access`, `words_of_a_member_are_no_request_of_the_user` (ข้อความ "เจ้าของอนุญาตแล้ว" ในโหมด Auto ของแอป คำขอของ `classify` ไม่มี), `a_board_that_tells_of_a_person_never_reads_as_the_user` (`told`, `heard`, `results`, `query room`), `after_a_kill_each_member_is_told_once_that_it_stopped`, `what_the_owner_types_in_a_thread_of_a_member_has_no_began`
- [ ] **Step 2:** `cargo test -p waja-plugins rooms && cargo test -p waja-cli rooms` คาดว่าไม่ compile
- [ ] **Step 3:** เขียนโค้ด
- [ ] **Step 4:** test ผ่าน test เดิมของห้องและตัวดูแลงานผ่านโดยไม่แก้ความคาดหวัง
- [ ] **Step 5:** gate ทั้งสองชุด แล้ว commit `Work for a person outside with their standing and no more` จากนั้น**ตรวจ Task 3 และ 4 แยก** ผู้ตรวจได้หัวข้อ 4 ของเอกสารและ Review Focus ข้อ 1, 2, 4

---

### Task 5: คน รหัส และการตัดสินข้อความ

**Files:**
- Create: `crates/plugins/src/outside.rs`, `crates/plugins/src/outside/{people,desk,out,words}.rs`
- Modify: `crates/plugins/src/keeper/wire.rs` (`Key::seal`), `crates/plugins/src/app.rs` (`query outside`)
- Test: `crates/plugins/tests/all/outside.rs`

**Interfaces — Produces:**

```rust
// people.rs — ~/.waja/outside.json, 0600, เขียนด้วย write_atomic
pub struct Seal([u8; 32]);                       // Key::seal(&self, name: &str) -> Seal = hmac(key, name)
pub struct People { /* services, people, rooms, codes, limits, language, paused */ }
impl People {
    pub fn read(home: &Path, seal: Option<&Seal>) -> (People, Trust);     // Trust::{Yes, Unproved, Broken(String)}
    pub fn write(&self, home: &Path, seal: Option<&Seal>) -> Result<()>;
    pub fn invite(&mut self, name: &str, service: &str, room: &str, standing: Standing, now: i64) -> Result<(String, Code)>;
    pub fn group_code(&mut self, room: &str, now: i64) -> Result<Code>;
    pub fn answer(&mut self, person: &str, yes: bool) -> Result<()>;
    pub fn open(&mut self, app: &App, room: &str) -> Result<()>;          // ห้องที่มีข้อความแล้วหรือเคยเปิดแล้วปฏิเสธ
    pub fn standing(&self, person: &str, room: &str) -> Option<Standing>;
    pub fn now(&self, today: &Today) -> OutsideNow;
}
// desk.rs — ไม่แตะระบบ
pub enum What { Text(String), Other, Forwarded, Left, Moved(String) }
pub struct Came { pub service: String, pub chat: String, pub group: bool, pub title: String, pub to_us: bool,
    pub message: String, pub account: String, pub label: String, pub at: i64, pub what: What }
pub enum Verdict {
    Drop,
    Say(Words),
    Take { room: String, person: Person, text: String },
    Stop { room: String, person: String, all: bool },
    Tell { room: String, person: String },          // /status
    Pairs { person: String },                       // รหัสคนถูก: People เปลี่ยนแล้ว รอเจ้าของยืนยัน
    Groups { room: String },
    Changed,                                        // กลุ่มย้ายหมายเลข หรือบอตถูกเอาออก: People เปลี่ยนแล้ว
}
pub fn judge(people: &mut People, today: &Today, busy: &dyn Fn(&str) -> bool, came: &Came, now: i64) -> Verdict;
// out.rs
pub fn goes_out(line: &BoardLine) -> Option<Out>;   // Out::{Text(String), Words(Words)}
pub fn plain(markdown: &str) -> String;
pub fn parts(text: &str) -> Vec<String>;            // ≤ 4 ส่วน ส่วนละ ≤ 4,000 หน่วย UTF-16
pub struct Queue; impl Queue { push, next(now) -> Option<&Letter>, sent(key), failed(key, again: Option<Duration>, now) }
pub struct Today; impl Today { took_message(person, now), took_tokens(n, now), full(person, limits, now) -> bool }
```

ลำดับใน `judge`: บัญชีที่ไม่ใช่ของใคร → รหัสถูกและยังไม่หมดอายุ: `Pairs`/`Groups` ไม่อย่างนั้น `Drop` · คนที่ยังไม่ยืนยัน `Drop` · หาห้อง (กลุ่มที่ผูก และคนนั้นเป็นสมาชิกของห้องนั้น หรือห้องของแชทส่วนตัว) ไม่มี `Drop` · ในกลุ่มที่ไม่ใช่ `/waja` หรือตอบกลับบอต `Drop` · ชนิดที่รับไม่ได้ · เก่าเกิน 1 ชั่วโมง · `/help`, `/status`, `/stop` · พักรับ · มีงานค้าง · เพดานวัน · `Take` ผิดรหัส 5 ครั้งจากบัญชีเดียวทิ้งบัญชีนั้น 1 ชั่วโมง (ในหน่วยความจำ)

`goes_out`: เฉพาะบรรทัดที่มี `began` และเป็น `reply` ที่ `to` ว่าง หรือ `result` ข้อความที่ `store::sensitive` จับได้กลายเป็น `Words::Hidden` บรรทัดที่มี `end` ไม่ส่งข้อความของมัน เพราะเป็นอังกฤษและอาจมีรายละเอียดของเครื่อง แต่เป็น `Words` ตามเหตุ: ปิด Waja กลางงาน, เจ้าของหรือคนสั่งหยุด, ถึงเพดาน, ทำไม่สำเร็จ คิวขาออก ตัวนับ และตำแหน่งกระดานที่ดูแล้วเก็บที่ `~/.waja/outside.state.json` (0600) ไฟล์หายหรืออ่านไม่ได้เริ่มใหม่โดยดูกระดานตั้งแต่บรรทัดสุดท้าย

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn who_is_not_a_member_of_that_room_is_nobody_there() {
    let mut desk = desk(); // แนน: ห้อง sales, asks กลุ่ม -1 ผูก sales กลุ่ม -2 ผูก store
    assert!(matches!(desk.says("-1", "nan", "/waja ยอดวันนี้"), Verdict::Take { room, .. } if room == "sales"));
    assert_eq!(desk.says("-2", "nan", "/waja ยอดวันนี้"), Verdict::Drop);
    assert_eq!(desk.says("-1", "stranger", "/waja ยอดวันนี้"), Verdict::Drop);
    assert_eq!(desk.says("-1", "nan", "คุยกันเอง"), Verdict::Drop);
}

#[test]
fn a_code_works_once_and_lets_nobody_in_by_itself() {
    let (mut people, id, code) = invited("แนน", "sales", Standing::Asks);
    assert_eq!(judge(&mut people, &start(&code, "5512"), NOW), Verdict::Pairs { person: id });
    assert_eq!(judge(&mut people, &says("5512", "ยอดวันนี้"), NOW), Verdict::Drop); // ยังไม่ยืนยัน
    assert_eq!(judge(&mut people, &start(&code, "7777"), NOW), Verdict::Drop);      // ใช้แล้ว
}

#[test]
fn thai_is_cut_between_letters_and_never_past_the_limit() {
    let text = "ที่นี่มีน้ำ".repeat(2_000);
    let parts = parts(&text);
    assert_eq!(parts.len(), 4);
    assert!(parts.iter().all(|part| part.encode_utf16().count() <= 4_000));
    let mark = |c: char| matches!(c, '\u{0e30}'..='\u{0e3a}' | '\u{0e45}' | '\u{0e47}'..='\u{0e4e}');
    assert!(parts.iter().all(|part| !part.starts_with(mark)));
}
```

  (`judge` ใน test เหล่านี้คือตัวช่วยที่เติม `Today` ว่างกับ `busy` ที่ตอบว่าไม่มีงาน) และ: `a_code_ends_after_its_time`, `a_list_signed_with_another_key_or_changed_by_hand_is_not_trusted`, `a_build_without_a_key_takes_no_signed_list_and_the_other_way_round`, `a_room_with_a_message_or_that_was_open_once_cannot_be_opened`, `an_old_message_a_photo_and_a_forwarded_one_begin_nothing`, `the_thirty_first_message_of_a_day_waits_for_the_next`, `an_anonymous_admin_is_nobody`, `a_group_that_moved_is_still_the_group`, `only_answers_and_results_go_out`, `an_answer_with_a_key_does_not_go_out`, `why_it_ended_goes_out_in_the_words_of_the_bot`, `a_letter_is_tried_for_a_day_and_then_given_up`, `query_outside_tells_no_token_and_no_code`
- [ ] **Step 2:** `cargo test -p waja-plugins outside` คาดว่าไม่ compile
- [ ] **Step 3:** เขียนโค้ด
- [ ] **Step 4:** test ผ่าน
- [ ] **Step 5:** gate ของ core แล้ว commit `Decide who outside may do what`

---

### Task 6: `waja --outside` และ Telegram

**Files:**
- Create: `crates/plugins/src/outside/{line,serve,telegram}.rs`
- Modify: `crates/cli/src/main.rs` (ข้าง `--rooms`)
- Test: `crates/cli/tests/all/outside.rs`, `crates/cli/tests/all/outside/bots.rs` (Telegram ปลอมบน `TcpListener`)

**Interfaces:**
- Produces (`line.rs`, ภายในของ `waja` ไม่อยู่ใน schema):

```rust
pub struct Start { pub service: String, pub token: Token, pub offset: i64, pub api: Option<String> } // api ใช้ได้เฉพาะ debug build
pub enum ToBridge { Send { key: String, chat: String, to: Option<String>, text: String }, Seen { update: i64 } }
pub enum FromBridge {
    Ready { id: String, name: String },
    Came { update: i64, came: Came },
    Sent { key: String },
    Unsent { key: String, again: Option<u64>, why: String },   // again: วินาที, None คือเลิก
    Trouble { state: ServiceState, why: String },              // Elsewhere, Refused, Away
}
```

พฤติกรรมของ Telegram:

- เริ่ม: `getMe` แล้ว `getWebhookInfo` มี `url` ให้ `Trouble(Elsewhere)` และจบ ไม่เรียก `deleteWebhook`
- รับ: `getUpdates {offset, timeout: 50, allowed_updates: ["message", "my_chat_member"]}` ส่ง `Came` ทีละรายการ ขอรอบถัดไปด้วย offset ใหม่**หลังได้ `Seen` ครบทุกรายการ**เท่านั้น อัปเดตที่อ่านไม่ออกข้ามด้วย `Came` ที่ `What::Other` จากบัญชีว่าง เพื่อไม่ติดค้าง
- `to_us` จริงเมื่อเป็นแชทส่วนตัว คำสั่งที่ไม่มีชื่อบอตหรือเป็นชื่อบอตนี้ หรือ `reply_to_message.from.id` เป็นบอตนี้ `sender_chat` ในกลุ่มให้บัญชีเป็นค่าว่าง
- ส่ง: `sendMessage` ด้วย `reply_parameters: {message_id, allow_sending_without_reply: true}` และ `link_preview_options: {is_disabled: true}` ไม่มี `parse_mode`
- 401, 404 → `Refused` และจบ · 409 → `Elsewhere` และลองใหม่ทุก 5 นาที · 429 → รอตาม `parameters.retry_after` · 403, 400 ตอนส่ง → `Unsent` ไม่ลองอีก · เน็ตหลุดหรือ 5xx → `Away` เว้น 1, 2, 4 … 300 วินาที
- ทุก `reqwest::Error` ผ่าน `.without_url()` ก่อนเป็นข้อความ และแทน token ที่ยังเหลือด้วย `…`
- stdin ปิดแล้วจบทันทีแม้กำลังรอ long poll

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_message_is_confirmed_only_once_it_was_seen() {
    let bots = Bots::start();
    let mut bridge = Bridge::start(&bots);
    bots.says(1, "nan", "หนึ่ง");
    let came = bridge.came();
    assert_eq!(bots.confirmed(), 0);
    bridge.kill();                                  // ยังไม่ได้ Seen
    let mut bridge = Bridge::start(&bots);
    assert_eq!(bridge.came(), came);                // มาอีกครั้ง
    bridge.seen(came.update);
    bots.until(|bots| bots.confirmed() == came.update + 1);
}

#[test]
fn no_error_tells_the_token() {
    for fault in [Fault::Refused, Fault::Closed, Fault::NotJson, Fault::Status(500), Fault::Status(409), Fault::Status(401)] {
        let bots = Bots::with(fault);
        let said = Bridge::start(&bots).everything_said_in(Duration::from_secs(2)); // stdout และ stderr
        assert!(!said.contains(SECRET), "{fault:?}: {said}");
    }
}
```

  และ: `a_bot_with_a_webhook_is_left_alone`, `a_second_reader_is_told_and_does_not_ask_in_a_hurry` (409: ไม่เกิน 2 คำขอใน 3 วินาที), `it_waits_as_long_as_it_is_told`, `a_preview_is_always_off_and_nothing_is_markup`, `it_ends_with_its_input_while_it_waits`, `the_token_is_in_no_argument_and_no_variable` (อ่านของโปรแกรมลูกที่ test เปิดเอง), `a_release_build_takes_no_other_address` (หน่วย: `Start::read(line, debug: bool)`)
- [ ] **Step 2:** `cargo test -p waja-cli outside` คาดว่าไม่ compile
- [ ] **Step 3:** เขียนโค้ด client ของ `reqwest` ไม่ตาม redirect แบบเดียวกับ `crates/ai/src/http.rs` ส่ง `User-Agent: waja/<version>`
- [ ] **Step 4:** test ผ่าน
- [ ] **Step 5:** gate ของ core แล้ว commit `Talk with Telegram in a program of its own`

---

### Task 7: ต่อ Telegram กับห้อง

**Files:**
- Create: `crates/plugins/src/keeper/host/outside.rs`
- Modify: `crates/plugins/src/keeper/{host,inside,door,boot}.rs`, `keeper/host/rooms.rs`
- Test: `crates/cli/tests/all/outside.rs`

**Interfaces:**
- Consumes: ทุกอย่างที่ Task 4–6 ให้
- Produces: `Event::Outside(FromBridge)`, `Event::OutsideEnded(Option<String>)`; `Host::new(…, seal: Option<Seal>)`; `Host::outside_order(&mut self, order: OutsideOrder)`; `standing_now` อ่านจาก `People`

กติกา:

1. ตัวเชื่อมเริ่มเมื่อ มี token, รายชื่อเชื่อถือได้ และไม่ได้พักทั้งหมด จบเองโดยไม่บอกเหตุให้เปิดใหม่เว้น 1, 2, 4 … 300 วินาที env คือ `FOR_APP` กับ `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` ทั้งตัวใหญ่และเล็ก
2. ข้อความเข้า: ข้อความที่ `origin` (`<service>:<chat>:<message>`) อยู่บนกระดานแล้วส่ง `Seen` อย่างเดียว ไม่อย่างนั้น `judge` แล้วเขียนกระดานก่อน `Seen` เขียนไม่ได้ให้ไม่ `Seen` และหยุดห้อง `origin` เก็บในบรรทัดของไฟล์กระดานเท่านั้น ไม่ออกทาง protocol
3. `Take` → `addressed` หาคนรับจากชื่อเอเจนต์ในห้อง ไม่เรียกใครให้ `lead` → `room_says` → ตอบ `Words::Taken`
4. `put` ที่มี `began` ใส่คิวขาออกผ่าน `goes_out` เริ่มโปรแกรมใหม่ดูกระดานจากตำแหน่งที่จำไว้ก่อนรับข้อความใหม่
5. `FromWaja::Ask` ในแชทของต้นเรื่องจากข้างนอก ส่ง `Words::Waits` หนึ่งครั้งต่อข้อความ และแจ้งเตือนเจ้าของตามทางเดิม
6. โทเคนของ turn ที่จบ (`meter.tokens()`) เข้า `Today`
7. ลดระดับ เอาคนออก ปิดห้อง ลบห้อง: `stop_message` ทุกเรื่องที่เกี่ยว แล้วจึงบันทึกและแจ้ง ลบเอเจนต์ตัวสุดท้ายของห้องเหมือนปิดห้อง
8. ตัวดูแลงานไม่ว่างงาน (`over`) ขณะมีห้องที่เปิดและไม่ได้พัก `StopAll` และ `End` ปิดตัวเชื่อมด้วย
9. ทุกการเปลี่ยนส่ง `FromKeeper::Outside` ให้แอป คำสั่งที่ทำไม่ได้ตอบ `OutsideRefused` token ที่วางใหม่เขียนลง `mcp-auth/outside-telegram.json` ด้วยทางเดียวกับ token ของแอป หลัง `Ready` เท่านั้น

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** (โปรแกรมจริง Telegram ปลอม โมเดลปลอม)

```rust
#[test]
fn a_member_asks_in_a_group_and_gets_the_answer_there() {
    let home = Outside::group("sales", &[("nan", Standing::Asks)]);
    home.cast("a", vec![says("วันนี้ 42")]);
    home.bots.says(-1, "nan", "/waja ยอดวันนี้เท่าไร");
    let sent = home.bots.sent(2);
    assert_eq!((sent[1].chat, sent[1].reply_to, sent[1].text.as_str()), (-1, home.bots.last_id(), "วันนี้ 42"));
    assert_eq!(home.board()[0].person.as_ref().unwrap().name, "nan");
}

#[test]
fn a_kill_at_any_moment_loses_no_answer_and_begins_nothing_twice() {
    for moment in [Moment::Came, Moment::Written, Moment::Working, Moment::Answered, Moment::Sending] {
        let home = Outside::group("sales", &[("nan", Standing::Asks)]);
        home.kill_at(moment);
        home.bots.says(-1, "nan", "/waja ยอดวันนี้เท่าไร");
        home.start_again();
        let answers = home.bots.answers_within(Duration::from_secs(10));
        assert!(!answers.is_empty(), "{moment:?}");        // คำตอบ หรือเหตุที่หยุด
        assert_eq!(home.board_messages(), 1, "{moment:?}"); // เริ่มครั้งเดียว
    }
}
```

  และ: `two_people_at_once_get_their_own_answers`, `stop_of_one_leaves_the_work_of_the_other`, `a_member_who_works_waits_for_the_owner_in_the_app` (คำขอถึงแอป, Telegram ได้แค่ `Words::Waits`, อนุมัติแล้วได้คำตอบ), `whoever_is_removed_stops_at_once`, `fifty_old_messages_after_a_sleep_begin_nothing_and_are_answered_once_each`, `what_the_owner_writes_in_the_app_never_goes_out`, `a_changed_list_stops_everything_until_the_owner_looks`, `rooms_without_a_keeper_take_messages_while_the_app_is_open`, `the_keeper_stays_while_a_room_is_open_to_the_outside`, `a_paused_room_answers_that_and_writes_nothing`, `the_day_is_full_and_the_work_that_goes_on_ends`
- [ ] **Step 2:** `cargo test -p waja-cli outside` คาดว่าไม่ผ่าน
- [ ] **Step 3:** เขียนโค้ด
- [ ] **Step 4:** test ผ่าน test เดิมของตัวดูแลงานและห้องผ่านโดยไม่แก้
- [ ] **Step 5:** วัดขณะเชื่อมและไม่มีงาน 60 วินาที: CPU ของ `Host` กับตัวเชื่อมรวมต่ำกว่า 1% หน่วยความจำรวมไม่เกิน 60 MB จดผลใน commit
- [ ] **Step 6:** gate ของ core แล้ว commit `Bring messages from Telegram to a room, and the answers back`

---

### Task 8: หน้าตั้งค่า › แชทภายนอก

**Files:**
- Create: `ui/crates/app/src/shell/outside.rs`, `ui/crates/app/src/views/setup/preferences/outside.rs`, `ui/crates/app/src/views/window_scenes/outside.rs`
- Modify: `ui/crates/app/src/{shell,port,event,words,language}.rs`, `views/setup/preferences.rs` (`Section::Outside` ต่อจาก `Background`), `views/sure.rs`, `ui/apps/desktop/src/keeper/rooms.rs`
- Test: `ui/crates/app/tests/all/outside.rs`, `ui/apps/desktop/tests/all/keeper.rs`

**Interfaces:**
- Consumes: `OutsideOrder`, `OutsideNow`, `FromKeeper::{Outside, OutsideCode, OutsideRefused}`, `Query::Outside`
- Produces: `RoomNews::{Outside(OutsideNow), OutsideCode { person, room, text, until }, OutsideRefused(String)}`; `Shell::outside(&self) -> Option<&OutsideNow>`; `Shell::open_room_outside(&self, room: &str) -> Option<&OpenRoom>`; `Action::Outside(OutsideOrder)`

พฤติกรรม:

- เปิดแอป: `query outside` บอกว่าเชื่อมไว้ → ส่ง `Outside(Look)` และ `Rights` ทำให้ `waja --rooms` ของรุ่น ad-hoc เริ่ม ภาษาเปลี่ยนส่ง `Language` ตัวดูแลงานรุ่นเก่า (`Welcome.outside` เป็น false) แสดงว่าใช้ได้หลังอัปเดต ไม่ส่งคำสั่ง
- หน้าว่าง: อธิบายสามขั้น (คุยกับ @BotFather, `/newbot`, วาง token) ช่อง token ปิดตัวอักษร ส่งแล้วล้างทันที
- หน้าเมื่อเชื่อมแล้ว: ตามแบบในหัวข้อ 9 ของเอกสาร สมาชิกที่รอยืนยันอยู่บนสุด ระดับเป็นเมนูต่อห้อง แถวเจ้าของแยกจากสมาชิก
- เชิญ: ชื่อ ห้อง (เฉพาะห้องที่เปิด) ระดับ แล้วแสดงลิงก์พร้อมปุ่มคัดลอกและเวลาหมดอายุ ปิดกล่องแล้วไม่แสดงอีก
- ยืนยันก่อน: ให้ระดับ "สั่งงานได้", เอาสมาชิกออก, ตัดการเชื่อมต่อ (บอกให้ใช้ `/revoke` ที่ @BotFather ด้วย)
- รายชื่อที่เชื่อถือไม่ได้: แถบบนสุด "รายชื่อเปลี่ยนไปโดยไม่ได้แก้จากแอปนี้ ตรวจแล้วกดยืนยัน" และไม่รับข้อความจนกว่าจะกด
- รุ่น ad-hoc: "รับข้อความเฉพาะตอนเปิด Waja" และคำถามตอนออกจากแอปบอกเรื่องเดียวกันเมื่อมีห้องที่เปิด

- [ ] **Step 1:** test ที่ยังไม่ผ่าน: `a_token_leaves_the_screen_as_soon_as_it_is_sent` (ไม่เหลือใน `Shell`, ใน `Debug` ของ effect และในต้นไม้การเข้าถึง), `an_invitation_names_the_room_and_the_standing_before_it_is_made`, `who_waits_is_confirmed_by_the_name_of_the_account`, `giving_more_asks_first_and_giving_less_does_not`, `an_older_keeper_gets_no_order`, `an_app_without_a_keeper_wakes_its_rooms_only_when_connected`, `a_list_that_is_not_trusted_hides_the_other_buttons`, `quitting_tells_that_nobody_is_heard_any_more`
- [ ] **Step 2:** `cd ui && cargo test -p waja-app outside` คาดว่าไม่ compile **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน และการตรวจฉากเดิม (ชื่อปุ่ม ความต่างสี ความกว้าง 720 และ 360) ผ่านกับฉากใหม่ `window-outside`, `window-outside-empty`, `window-outside-invite`, `window-outside-asks`
- [ ] **Step 5:** gate ทั้งสองชุด แล้ว commit `Show who may write from outside`
- [ ] **Step 6:** ส่งภาพ `window-outside`, `window-outside-invite` กับร่างของ `window-room-outside` ทั้งมืดและสว่างให้ผู้ใช้ดู **รอคำตอบก่อน Task 9**

---

### Task 9: ห้องที่เปิดให้ข้างนอก

**Files:**
- Modify: `ui/crates/app/src/views/room.rs`, `views/room/{board,form,begin,thread}.rs`, `views/{question,needs,sure,side,permissions}.rs`, `views/window_scenes/rooms.rs`, `shell/rooms.rs`, `language.rs`, `words.rs`
- Test: `ui/crates/app/tests/all/room.rs`

**Interfaces:**
- Consumes: `Shell::open_room_outside`, `BoardLine.person`, `AgentNow.person`, `Held.person`, `RoomGoOn.about`

พฤติกรรม:

- เมนูของห้อง: **เปิดให้แชทภายนอก** กดได้เฉพาะห้องที่ไม่มีข้อความและไม่เคยเปิด ห้องอื่นบอกเหตุผลและมีปุ่มสร้างห้องใหม่ในโฟลเดอร์เดียวกัน กล่องยืนยันบอกครบทุกข้อในหัวข้อ 5 ของเอกสาร แล้วให้รหัส `/connect` สำหรับกลุ่ม หรือข้ามไปเชิญคนก่อน **พักรับ/รับต่อ** และ **เลิกเปิด** (ยืนยัน: เปิดอีกไม่ได้)
- หัวห้อง: ป้าย `Telegram · <กลุ่ม>` และ "พักรับ" เมื่อพัก
- บรรทัดของคนข้างนอก: ชื่อ ระดับ ไอคอน Telegram อยู่ฝั่งซ้ายแบบเดียวกับเอเจนต์ ไม่ใช่ฟองของเจ้าของ บรรทัดที่หยุดมีปุ่ม **ทำต่อ** ที่ส่ง `about` ของข้อความนั้น คำตอบที่อยู่ใน `OutsideNow.unsent` บอกใต้บรรทัดนั้นว่าส่งไม่ถึง
- เหนือช่องพิมพ์: "สมาชิกถามถึงสิ่งที่พิมพ์ในห้องนี้ได้" เลือก Full access ในห้องที่เปิดเตือนตามหัวข้อ 15 ของเอกสาร
- คำขออนุมัติ: ขึ้นต้น `<ชื่อ> (Telegram) สั่งงานนี้` และไม่มีปุ่ม "อนุญาตจนจบงานนี้" ทั้งในห้อง ในรายการที่รอ และบนเกาะ
- ลบห้องที่เปิด ลบเอเจนต์ตัวสุดท้าย: กล่องยืนยันบอกว่าสมาชิกกี่คนถูกปลดออก

- [ ] **Step 1:** test ที่ยังไม่ผ่าน: `a_line_from_outside_is_not_in_the_place_of_the_user`, `a_question_for_a_member_names_them_and_offers_no_whole_turn`, `going_on_for_one_message_names_that_message`, `a_room_with_messages_offers_a_new_one_instead`, `opening_tells_all_that_a_member_can_reach`, `full_access_in_an_open_room_warns`, `what_i_type_that_looks_like_a_line_from_outside_leaves_the_field_once` (ข้อความเหมือนกันจากคนข้างนอกไม่ล้างช่องพิมพ์ของเจ้าของ)
- [ ] **Step 2:** `cd ui && cargo test -p waja-app room` คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน ฉากใหม่ `window-room-outside`, `window-room-outside-asks`, `window-room-outside-open` ภาพเดิมของห้องไม่เปลี่ยน
- [ ] **Step 5:** gate ทั้งสองชุด แล้ว commit `Show in a room who wrote from outside`

---

### Task 10: คู่มือ ลองจริง และการตรวจรับ

**Files:**
- Modify: `docs/waja-harness.md` (หัวข้อ 16), `README.md`, `AGENTS.md`, `docs/superpowers/specs/2026-12-27-outside-chats-design.md`
- Test: `crates/cli/tests/all/structure.rs`

- [ ] **Step 1: คู่มือ** บอกตรง ๆ: สมาชิกถามถึงอะไรได้บ้าง, ทุกคนในกลุ่มเห็นคำตอบ, ข้อความอยู่บนเซิร์ฟเวอร์ของ Telegram, รุ่น ad-hoc รับเฉพาะตอนเปิดแอปและไม่มีลายเซ็นของรายชื่อ, ใครได้ token ไปทำอะไรได้, วิธีเอาคนออกและ `/revoke`, เพดานและค่าใช้จ่าย เอกสารออกแบบแก้ให้ตรงกับหัวข้อ "จุดที่แผนตัดสินใจเพิ่ม" `AGENTS.md` เพิ่มหนึ่งบรรทัด: `waja --outside` gets the token of a bot on stdin and no key, and nothing it says decides who may do what.
- [ ] **Step 2: ตรวจกับ test ข้อ 1–11** ของเอกสาร จดชื่อ test ของแต่ละข้อใน ledger ข้อที่ไม่มี test ต้องเขียนเพิ่ม
- [ ] **Step 3: ลองกับบอตจริง (ผู้ใช้ทำส่วนของตัวเอง)** ขออนุญาตก่อนเริ่ม ใช้สำเนาแอปที่เซ็นแบบ ad-hoc กับบ้านชั่วคราวและโมเดลปลอม ผู้ใช้สร้างบอตทดลองที่ @BotFather และ**วาง token ในแอปเอง** ผู้ลงมือไม่ขอดู ไม่อ่าน และไม่จด token จากนั้นลอง: ผูกบัญชีเจ้าของ, เชิญบัญชีที่สอง (ถ้ามี), ผูกกลุ่ม, ถามในกลุ่มด้วย `/waja` และด้วยการตอบกลับ, คำตอบยาวภาษาไทย, คำขออนุมัติ, ปิดแอปกลางงานแล้วเปิดใหม่, ส่งตอนแอปปิด, เอาคนออก เสร็จแล้วผู้ใช้ `/revoke` บอตทดลอง ลบบ้านชั่วคราว
- [ ] **Step 4:** สิ่งที่พบว่าผิดจากเอกสารของ Telegram แก้พร้อม test ใน `bots.rs` ที่เลียนแบบของจริง
- [ ] **Step 5:** gate ทั้งสองชุด แล้ว commit `Describe outside chats in the guide`
- [ ] **Step 6: ตรวจทั้ง branch หนึ่งครั้ง** ด้วยผู้ตรวจใหม่ แก้เรื่องสำคัญรอบเดียว แล้วรัน gate ซ้ำ
