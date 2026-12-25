# Waja Keeper Phase 2 (ตัวดูแลงาน) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** งานของ Waja เดินต่อเมื่อปิดแอพ งานตามเวลาทำเองได้ และไม่มีโค้ดที่เอเจนต์รันตัวไหนอนุมัติตัวเองได้

**Architecture:** `waja --keeper` เป็นเจ้าของ `waja pipe 2` ทุกแชท หนึ่งตัวต่อ `WAJA_HOME` แอพคุยกับมันผ่าน `waja --keeper-link` ซึ่งเป็น process ลูกของแอพ ตัวนี้พิสูจน์กุญแจ เซ็นทุกบรรทัด และเริ่มตัวดูแลงานถ้ายังไม่มี แอพจึงไม่มีโค้ดเข้ารหัสเอง ส่วนที่ตัดสินใจยาก (บันทึกของ turn, มิเตอร์เพดาน, ลำดับงานตามเวลา) เป็น type ที่ไม่แตะระบบและทดสอบได้โดยไม่เปิด process

**Tech Stack:** Rust 1.100.1 (edition 2024), tokio, serde_json (`preserve_order`), sha2 ฝั่งจอใช้ Rune ส่วน native ของแอพเป็น Objective-C (Security, UserNotifications, ServiceManagement)

**Spec:** `docs/superpowers/specs/2026-12-25-agents-keeper-marketplace-rooms-design.md` หัวข้อ 4, 6, 10, 11, 12 (ย่อหน้า "ก่อนเริ่มช่วงที่ 2") และ test ข้อ 6–11 ในหัวข้อ 13 ผู้ลงมือต้องอ่านก่อนเริ่ม

## Global Constraints

- Gate ก่อนทุก commit: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Gate ของ `ui/` ก่อน commit ที่แตะ `ui/` **หรือ `crates/protocol`**: `cargo build -p waja-cli && cd ui && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo check -p waja-web --target wasm32-unknown-unknown`
- `crates/protocol` ใช้ได้แค่ `serde` และ `serde_json` และ build ผ่านด้วย `cargo build -p waja-protocol --target wasm32-unknown-unknown`
- Protocol รุ่น 2 เพิ่มได้อย่างเดียว แก้ `protocol/waja.schema.json` ก่อนโค้ด ผู้อ่านข้ามช่องและชนิดที่ไม่รู้จัก
- ไม่เพิ่ม dependency ไม่มี `print!`/`println!`/`eprint!`/`eprintln!`/`dbg!` ในโค้ดที่ ship
- `unsafe` มีได้แค่ใน `crates/util/src/time.rs` และ `crates/pty` ส่วน `ui/` ห้ามทั้งหมด Rust ของแอพจึงคุยกับ native ผ่าน pipe แบบ `WAJA_BROWSER_FD`
- POSIX (flock, signal, PTY) อยู่ใน `util` และ `pty` เท่านั้น ไม่มีสถานะระดับ process ใน library (`std::env`, `set_current_dir`, `std::process::exit` นอก `crates/cli`)
- ห้ามถือ borrow ของ `RefCell` ข้าม `.await` หรือข้ามการเรียก hook point
- `waja-app` ไม่แตะระบบ (`std::process`, `std::thread`, `std::fs`, `std::env`, `std::net`, `std::time`, `target_os`)
- กุญแจและ environment ไม่อยู่ใน argv, environment, ไฟล์, log หรือข้อความ error และ test ไม่พิมพ์ออกมา
- Test ทุกตัว offline ด้วยบ้านชั่วคราว ไม่แตะ `~/.waja` จริง รัน `waja` ด้วย environment ที่ล้างแล้วเท่านั้น ห้ามใช้ `ps`/`pgrep` ที่แสดง argument
- ไฟล์ JSON ใหม่มี `"v": 1` เขียนด้วย `write_atomic` ใต้ `paths::locked` สิทธิ์ `0600` โฟลเดอร์ `0700` รุ่นที่ใหม่กว่าอ่านไม่ได้พร้อมเหตุผล และไม่ถูกเขียนทับ
- ข้อความบนจอเขียนไทยในโค้ด แล้วเพิ่มคู่อังกฤษใน `ui/crates/app/src/language.rs` จอที่เปลี่ยนวาดใหม่ด้วย `ui/scripts/shots.sh` ทั้งมืดและสว่าง
- หนึ่ง commit ต่อ task หลัง gate ผ่าน ไม่ push ข้อความ commit ลงท้าย `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`

## Review Focus

1. **turn ใหม่เริ่มระหว่างที่แอพอ่านประวัติกับต่อเข้าแชท** บันทึกถูกตัดที่ต้น turn ใหม่ ข้อความของ turn ก่อนจึงหายทั้งที่ต่อสำเร็จ ต้องอ่านประวัติใหม่แล้วต่ออีกครั้ง (Task 4, 7)
2. **เครื่องหลับทั้งคืนโดยมีงาน `every 30m`** ตื่นมาแล้วต้องทำหนึ่งรอบ ไม่ใช่สิบหกรอบ (Task 5)
3. **Waja.app ถูกอัปเดต ย้าย หรือลบขณะตัวดูแลงานทำงาน** แชทที่เปิดอยู่ทำต่อได้ การเปิดแชทใหม่ที่ล้มต้องบอกเหตุผลหนึ่งครั้ง ไม่วนลองทุกวินาที (Task 5, 6)
4. **ผู้ให้บริการที่ไม่บอกจำนวนโทเคน** เพดานโทเคนไม่มีวันถึง เพดานเวลาต้องยังหยุดงาน (Task 6)
5. **ออกแล้วเปิดแอพใหม่ทันที** การต่อเก่ายังไม่ปิด หมายเลขแชทของสองการต่อต้องไม่ปนกัน และคำตอบจากตัวเก่าต้องไม่ถูกส่งต่อ (Task 4)

## จุดที่แผนตัดสินใจเพิ่มจากเอกสาร

- **แอพคุยผ่าน `waja --keeper-link`** แทนการทำ HMAC ในแอพด้วย CommonCrypto เอกสารข้อ 6.4 วางไว้แบบนั้น แต่ `ui/` ห้าม `unsafe` และไม่มี `sha2` ทางนี้ใช้ HMAC ชุดเดียวกันทั้งสองฝั่ง และ native ของแอพเหลือแค่ Keychain
- **เซ็นทุกบรรทัดหลังพิสูจน์** ไม่ใช่แค่ตอนต่อ process ของผู้ใช้คนเดียวกันย้ายโฟลเดอร์ socket แล้วยืนคั่นกลางได้ มันส่งต่อการพิสูจน์จนผ่าน แล้วแทรกคำตอบ "อนุญาต" เข้ามา ทุกบรรทัดจึงมี HMAC ของกุญแจเฉพาะการต่อนั้นกับเลขลำดับ
- **ให้กุญแจเฉพาะ bundle ที่ลายเซ็นยังครบ** ไฟล์ใน `Waja.app` ผู้ใช้เขียนได้ โค้ดของเอเจนต์จึงแทน `Helpers/waja` หรือ `WajaBrowser.dylib` แล้วรับกุญแจได้ native ตรวจ `SecStaticCodeCheckValidity` ของ bundle ตัวเองรวมโค้ดข้างในก่อนอ่าน Keychain และก่อน `dlopen`
- **กุญแจหนึ่งดอกต่อ `WAJA_HOME`** การเปิดแอพด้วยบ้านอื่นจึงไม่ได้กุญแจของบ้านจริง
- **ตัวดูแลงานเป็นนาฬิกา `schedule.rs` ยังเป็นคนส่ง** ตัวดูแลงานบอกแชทว่า `due` เมื่อถึงเวลาและมีที่ว่าง ถ้าปล่อยให้แต่ละแชทจับเวลาเอง จะคุมเพดาน 4 งานพร้อมกันไม่ได้ ในเทอร์มินัลคงพฤติกรรมเดิม
- **`turn` บอกตำแหน่งในประวัติ** ช่อง `at` คือจำนวนข้อความใน `messages.jsonl` ก่อน turn เริ่ม และ `query chat <id> until=<at>` คืนประวัติถึงตรงนั้น ระหว่างที่แชทเปิดอยู่ ไฟล์นี้ต่อท้ายอย่างเดียว การย่อบริบทเก็บไว้ในไฟล์อื่น และการซ่อมตอนเปิดแชท (`answer_every_call`) เขียนกลับก่อน turn แรก ตำแหน่งจึงไม่เลื่อน
- **ออกจากระบบขณะแอพเปิดอยู่** แอพสั่ง `end` ซึ่งปิดทุกแชทตามปกติ ต่างจาก `stop_all` ที่จบเทอร์มินัลที่แยกเจ้าของด้วย
- **รุ่นไม่ตรง** ตัวดูแลงานรุ่นเก่าจบเองเมื่อไม่มีงาน แล้ว link เริ่มรุ่นใหม่แทน แอพไม่ต้องจัดการ
- **build ที่ไม่ใช่ bundle และ Linux** ใช้ `Processes` เดิม

## File Structure

| ไฟล์ | หน้าที่ |
|---|---|
| `crates/protocol/src/keeper.rs` | ใหม่: ข้อความระหว่างแอพกับตัวดูแลงาน |
| `crates/util/src/{hash,posix}.rs` | แก้: HMAC-SHA256 และสัญญาณให้จบ |
| `crates/ext/src/tools/ipc.rs` | แก้: เปิด `check`, `take`, `peer`, `found` ให้ `plugins` ใช้ |
| `crates/plugins/src/keeper.rs` | ใหม่: คำสั่ง `keeper`, บทบาท `--keeper` และ `--keeper-link` |
| `crates/plugins/src/keeper/wire.rs` | ใหม่: โฟลเดอร์ socket, การพิสูจน์, บรรทัดที่เซ็นแล้ว |
| `crates/plugins/src/keeper/link.rs` | ใหม่: เริ่มหรือต่อ แล้วส่งผ่าน |
| `crates/plugins/src/keeper/host.rs` | ใหม่: วงหลักของตัวดูแลงาน แชท และอายุของมัน |
| `crates/plugins/src/keeper/log.rs` | ใหม่: บันทึกของ turn ล่าสุด ไม่แตะระบบ |
| `crates/plugins/src/keeper/clock.rs` | ใหม่: ใครได้ทำรอบไหนเมื่อไร ไม่แตะระบบ |
| `crates/plugins/src/keeper/meter.rs` | ใหม่: เพดานเวลาและโทเคน ไม่แตะระบบ |
| `crates/plugins/src/keeper/kept.rs` | ใหม่: `~/.waja/keeper.json` |
| `crates/plugins/src/{turns,front,pipe,app}.rs`, `crates/ext/src/{schedule,session}.rs` | แก้: `at`, `until`, `due`, ใครถือแชท |
| `ui/crates/app/src/shell/held.rs` | ใหม่: แชทที่ตัวดูแลงานถือและการต่อกลับ |
| `ui/crates/app/src/views/{background,schedule}.rs` | ใหม่: หน้าตั้งค่างานเบื้องหลัง และหน้าตั้งเวลา |
| `ui/apps/desktop/src/keeper.rs` | ใหม่: `Port` ผ่าน link |
| `ui/apps/desktop/src/native.rs`, `ui/apps/desktop/Keeper.m` | ใหม่: Keychain, แจ้งเตือน, เริ่มพร้อมเครื่อง |
| `ui/apps/desktop/app.waja.keeper.plist` | ใหม่: LaunchAgent ใน bundle |

## วิธีตรวจ

Task 2, 4 และ 8 เกี่ยวกับสิทธิ์ ตรวจแยกทันทีที่เสร็จ ที่เหลือตรวจรวมครั้งเดียวหลัง Task 11 หลัง Task 9 ส่งภาพหน้าจอให้ผู้ใช้ดูก่อนทำต่อ

## งานก่อนเริ่ม

- [ ] สร้าง branch `claude/keeper-phase-2` จาก `main` แล้ว commit แผนนี้เป็น commit แรก: `Plan the keeper` จากนั้นจึงแยก worktree

---

### Task 0: ทดลองสี่ข้อด้วยโค้ดทิ้ง

**ต้องมีผู้ใช้อยู่ด้วย** งานนี้แตะ Keychain, การแจ้งเตือน และ Login Items ของผู้ใช้ และต้องออกจากระบบหนึ่งครั้ง ขออนุญาตก่อนเริ่ม โค้ดอยู่ใน scratchpad ไม่ commit ใช้บ้านชั่วคราว bundle id `app.waja.trial` และชื่อรายการ Keychain `app.waja.trial` ลบทุกอย่างเมื่อจบ

**Files:** Create: `docs/superpowers/plans/2026-12-25-waja-keeper-phase-2-results.md` (ผลที่วัดได้ ไม่มีกุญแจหรือ path ส่วนตัว)

- [ ] **Step 1 (ก) อยู่ต่อได้:** Waja.app จริงที่ build จาก branch เปิดโปรแกรมตัวแทน (`process_group(0)`, stdin เป็น pipe ส่วนตัว) แล้วออก ตรวจว่า (1) โปรแกรมยังอยู่และต่อ socket กลับได้ (2) มันอ่านและเขียนไฟล์ใน `~/Documents` ได้โดยระบบไม่ถามใหม่ (3) ออกจากระบบแล้วมันได้ `SIGTERM` หรือไม่ ถ้าข้อ 2 ถาม ให้หยุดและบอกผู้ใช้ เพราะงานเบื้องหลังจะค้างที่หน้าต่างที่ไม่มีใครเห็น
- [ ] **Step 2 (ข) กุญแจ:** ทำสอง build: ad-hoc กับ `--options runtime` และแบบมี certificate (`security find-identity` พบสองใบบนเครื่องนี้) แต่ละ build ลองอ่านกุญแจด้วยห้าทาง และจดว่าระบบถามหรือปฏิเสธ
  1. โปรแกรมอื่นเรียก `security find-generic-password -s app.waja.trial`
  2. เปิดแอพด้วย `DYLD_INSERT_LIBRARIES` ที่อ่านกุญแจ
  3. แทน `Contents/Frameworks/WajaBrowser.dylib` ด้วยไฟล์ที่อ่านกุญแจ ทั้งแบบไม่เซ็นและเซ็น ad-hoc
  4. แทน `Contents/Helpers/waja` ด้วยโปรแกรมที่จดสิ่งที่ได้ทาง stdin
  5. เซ็น bundle ที่แก้แล้วใหม่ทั้งก้อนแบบ ad-hoc

  ผ่านเมื่อไม่มีทางไหนได้กุญแจโดยผู้ใช้ไม่ถูกถาม และ CEF ยังเปิดหน้าเว็บได้ จดว่าแบบ ad-hoc ต้องใช้ `com.apple.security.cs.disable-library-validation` หรือไม่ การถามหนึ่งครั้งหลังอัปเดตถือว่าผ่าน
- [ ] **Step 3 (ค) แจ้งเตือน:** รัน `Contents/MacOS/Waja --notify waiting=1` ขณะไม่มีแอพเปิด ต้องขึ้นการแจ้งเตือนและ process จบใน 5 วินาที ถ้าเปิดตรงไม่ได้ลอง `open -n -g -a` แล้วจดว่าทางไหนใช้ได้
- [ ] **Step 4 (ง) เริ่มพร้อมเครื่อง:** ลงทะเบียน `SMAppService.agent(plistName:)` ที่รัน `Waja --start-keeper` (`RunAtLoad`, `AbandonProcessGroup`) ออกแล้วเข้าใหม่ ตัวแทนต้องอยู่หลัง process ที่ launchd เริ่มจบแล้ว ใช้ `agent` เพราะ `SMAppService.mainApp` ส่ง argument ไม่ได้
- [ ] **Step 5: ตัดสิน** ตามตารางนี้ จดผล ลบของทดลอง แล้วรายงานผู้ใช้ก่อนเริ่ม Task 1

| ผล | ทำอย่างไร |
|---|---|
| ก ไม่ผ่าน | หยุด กลับมาคุยกับผู้ใช้ |
| ข ผ่านเฉพาะแบบมี certificate | build แบบ ad-hoc ใช้ `Processes` เดิม งานหยุดเมื่อปิดแอพ |
| ข ไม่ผ่านทั้งสองแบบ | หยุด ออกแบบหัวข้อ 6.4 ใหม่ ห้ามใช้แค่การตรวจ uid แทน |
| ค ไม่ผ่าน | ตัดการแจ้งเตือนออกจาก Task 6, 8, 9 และบอกผู้ใช้ |
| ง ไม่ผ่าน | ตัดเริ่มพร้อมเครื่องออกจาก Task 8, 9 และบอกผู้ใช้ |

- [ ] **Step 6: Commit** `Record what the four trials of the keeper showed`

---

### Task 1: Protocol ของตัวดูแลงาน

**Files:**
- Create: `crates/protocol/src/keeper.rs`, `protocol/examples/{to_keeper,from_keeper}.jsonl`
- Modify: `protocol/waja.schema.json`, `crates/protocol/src/{lib,query}.rs`, `protocol/examples/{from_waja,to_waja,query}.jsonl`, `crates/protocol/tests/all/examples.rs` (`FILES`) และทุกที่ที่สร้าง `Turn` หรือ `ChatItem`
- Test: `crates/protocol/tests/all/keeper.rs`

**Interfaces — Produces:**

```rust
// keeper.rs
pub struct KeeperSettings { pub minutes: Option<u64>, pub tokens: Option<u64>, pub awake: bool }  // Default: 60, 1_000_000, true; None = ไม่มีเพดาน
pub enum Ceiling { Time, Tokens }                                   // "time" | "tokens"
pub struct Held { pub key: u64, pub chat: Option<String>, pub agent: Option<String>, pub cwd: String,
    pub every: bool, pub permissions: Permissions, pub working: bool, pub waiting: u64,
    pub at: Option<u64>, pub last_id: u64, pub generation: u64, pub limit: Option<Ceiling> }
pub struct OpenChat { pub number: u64, pub chat: Option<String>, pub agent: Option<String>, pub cwd: String,
    pub every: bool, pub permissions: Permissions }
pub enum ToKeeper { Status {}, StopAll {}, Hello { version: String, nonce: String }, Proof { mac: String },
    List {}, Open(OpenChat), Attach { number: u64, key: u64, at: Option<u64> }, Chat { number: u64, line: ToWaja },
    Close { number: u64 }, Detach {}, End {}, Settings(KeeperSettings), Schedules {}, Unknown(String) }
pub enum FromKeeper { Status { version: String, working: u64, waiting: u64 }, Hello { version: String, nonce: String, mac: String },
    Refused { version: String, working: u64, waiting: u64 }, Welcome { version: String, chats: Vec<Held> },
    Chats(Vec<Held>), Chat { number: u64, line: FromWaja }, Sent { number: u64, line: ToWaja }, Caught { number: u64 },
    Moved { number: u64, at: Option<u64> }, Limit { number: u64, why: Ceiling }, Gone { number: u64, said: Option<String> },
    Stopped {}, Replaced {}, Retired {}, Failed { text: String }, Unknown(String) }
pub fn encode_to_keeper(&ToKeeper) -> String;    pub fn decode_to_keeper(&str) -> Result<ToKeeper, String>;
pub fn encode_from_keeper(&FromKeeper) -> String; pub fn decode_from_keeper(&str) -> Result<FromKeeper, String>;
// lib.rs
FromWaja::Turn { why: Why, at: Option<u64>, text: Option<String> }  // text เฉพาะเมื่อ why เป็น Schedule
FromWaja::Due { sent: bool }        ToWaja::Due {}        Why::Schedule                   // "schedule"
// query.rs
ChatItem.holder: Option<String>                                      // "terminal" | "keeper"; None เมื่อ open เป็น false
pub struct ScheduleItem { pub chat: String, pub title: String, pub agent: Option<String>, pub cwd: String,
    pub when: String, pub text: String, pub next: i64, pub missed: Option<Missed>, pub last: Option<LastRound> }
pub struct Missed { pub at: i64, pub why: String }                  // "terminal" | "late" | คำอธิบายจาก waja
pub struct LastRound { pub at: i64, pub tokens: u64 }
Query::Schedules(Vec<ScheduleItem>)
```

- `key` เป็นเลขของตัวดูแลงาน ใช้ได้ตลอดอายุของแชทนั้น ส่วน `number` แอพเลือกเองและมีความหมายเฉพาะในการต่อหนึ่งครั้ง
- `generation` คือจำนวน `turn` กับ `read` ที่เกิดก่อนต้นบันทึก `ToWaja::TurnAccess` ตรวจเลขนี้ ถ้าแอพนับจากศูนย์หลังต่อกลับ คำสั่งนั้นจะถูกปฏิเสธ
- ช่องที่อ่านไม่ออกใน `Held` และ `OpenChat` เป็น error ไม่ใช่ค่าว่าง เพราะเป็นเรื่องสิทธิ์

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `every_message_is_read_back_as_it_was_written` (วนทุกบรรทัดของสองไฟล์ตัวอย่าง), `a_turn_of_an_older_waja_has_no_place` (`{"turn":{"why":"message"}}` ได้ `at: None, text: None`), `an_unknown_kind_is_kept_by_its_name`, `an_open_without_permissions_is_refused`
- [ ] **Step 2:** `cargo test -p waja-protocol` คาดว่า compile ไม่ผ่านเพราะยังไม่มี `keeper`
- [ ] **Step 3: แก้ schema ก่อน** (`$defs/to_keeper`, `$defs/from_keeper`, `held`, `keeper_settings`) แล้วเขียนโค้ดและตัวอย่างให้ครบทุกชนิด
- [ ] **Step 4:** `cargo test -p waja-protocol && cargo build -p waja-protocol --target wasm32-unknown-unknown` คาดว่าผ่าน
- [ ] **Step 5:** รัน gate ทั้งสองชุด แล้ว commit `Tell the messages between the app and the keeper`

---

### Task 2: กุญแจ การพิสูจน์ และบรรทัดที่เซ็นแล้ว

**Files:**
- Modify: `crates/util/src/{hash,posix}.rs`, `crates/ext/src/tools/ipc.rs` (`pub`), `crates/ext/src/tools.rs` (`pub mod ipc`), `crates/plugins/Cargo.toml` (`tokio` เพิ่ม feature `net` และ `io-util`)
- Create: `crates/plugins/src/keeper.rs`, `crates/plugins/src/keeper/wire.rs`
- Test: ใน `hash.rs`, `crates/plugins/tests/all/keeper.rs`

**Interfaces — Produces:**

```rust
// util
pub fn hmac_sha256(key: &[u8], text: &[u8]) -> [u8; 32];
pub fn same(a: &[u8], b: &[u8]) -> bool;                      // เวลาไม่ขึ้นกับเนื้อหา
pub fn endings() -> Result<LocalBoxStream<'static, ()>>;       // posix.rs: SIGTERM และ SIGHUP
// wire.rs
pub struct Key([u8; 32]);                                      // from_hex; Debug เขียนว่า Key(..)
pub fn folder(home: &Path) -> Result<PathBuf>;                 // /tmp/waja-keeper-<32 หลักแรกของ sha256 ของ path จริงของบ้าน>
pub enum Side { App, Keeper }
pub struct Hello { pub version: String, pub nonce: String }
pub struct Session { /* กุญแจสองทิศ เลขลำดับสองทิศ */ }
impl Session {
    pub fn new(key: &Key, app: &Hello, keeper: &Hello, side: Side) -> Session;
    pub fn proof(&self) -> String;                             // ของฝั่งตัวเอง
    pub fn proves(&self, mac: &str) -> bool;                   // ของอีกฝั่ง
    pub fn seal(&mut self, line: &str) -> String;
    pub fn open<'a>(&mut self, sealed: &'a str) -> Result<&'a str>;
}
pub const BEFORE_PROOF: usize = 4096;                          // ไบต์ต่อบรรทัดก่อนพิสูจน์
pub const LINE: usize = 16 * 1024 * 1024;                      // หลังพิสูจน์
```

สูตรที่ตรึงไว้: `text = "waja keeper 1\n" + รุ่นแอพ + "\n" + nonce แอพ + "\n" + รุ่นตัวดูแลงาน + "\n" + nonce ตัวดูแลงาน` กุญแจของทิศคือ `HMAC(key, "app\n" + text)` และ `HMAC(key, "keeper\n" + text)` การพิสูจน์คือ `HMAC(กุญแจของทิศ, "proof")` บรรทัดที่เซ็นแล้วคือ `<HMAC(กุญแจของทิศ, เลขลำดับ u64 big-endian + บรรทัด) เป็น hex 64 ตัว> <บรรทัด>` เลขลำดับเริ่มที่ 0 nonce คือ 32 ไบต์สุ่มเป็น hex

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn hmac_is_the_one_of_rfc_4231() {           // ข้อ 1, 2, 3, 4, 6, 7 ของ RFC ครบทุกข้อที่ไม่ตัดผล
    let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
    assert_eq!(hex(&mac), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
}

#[test]
fn a_line_is_taken_once_and_only_from_the_other_side() {
    let (mut app, mut keeper) = pair(KEY);
    let first = app.seal(r#"{"list":{}}"#);
    assert_eq!(keeper.open(&first).unwrap(), r#"{"list":{}}"#);
    assert!(keeper.open(&first).is_err(), "เล่นซ้ำ");
    let (mut app, mut keeper) = pair(KEY);
    let (one, two) = (app.seal("1"), app.seal("2"));
    assert!(keeper.open(&two).is_err() && keeper.open(&one).is_err(), "สลับลำดับแล้วการต่อนั้นใช้ไม่ได้อีก");
    let (mut app, _) = pair(KEY);
    let mine = app.seal("1");
    assert!(app.open(&mine).is_err(), "สะท้อนกลับ");
}
```

Test ที่เหลือ: `a_wrong_key_proves_nothing`, `an_old_proof_does_not_fit_a_new_nonce`, `a_proof_binds_both_versions`, `a_key_is_never_printed` (`format!("{key:?}")`), `the_folder_is_short_enough_for_a_socket` (path เต็มไม่เกิน 103 ไบต์แม้บ้านยาว 500), `two_homes_have_two_folders`
- [ ] **Step 2:** `cargo test -p waja-util hmac; cargo test -p waja-plugins keeper` คาดว่าไม่ผ่านเพราะยังไม่มีฟังก์ชัน
- [ ] **Step 3: เขียนโค้ด** `open` ที่ล้มครั้งหนึ่งแล้วล้มตลอด
- [ ] **Step 4:** รัน gate แล้ว commit `Prove both sides of the keeper and sign every line`

---

### Task 3: ฝั่ง `waja` ของแชทที่ต่อกลับได้

**Files:**
- Modify: `crates/plugins/src/{turns,front,pipe,app}.rs`, `crates/ext/src/session.rs`
- Test: `crates/plugins/tests/all/{front,app}.rs`

**Interfaces — Produces:**

```rust
// pipe.rs: ตัวเลือกใหม่ `keeper` ของ `pipe 2` → front::Open.keeper: bool
// session.rs
pub enum Holder { Terminal, Keeper }
pub fn holder(app: &App, id: &str) -> Result<Option<Holder>>;
pub fn held_by_keeper(app: &App) -> Result<()>;                // เขียน `keeper` ลงไฟล์ lock ที่ถืออยู่
// app.rs
query chat <id> [until=<n>]
```

- ผู้ถือแบบตัวดูแลงานเขียนคำว่า `keeper` ลงใน `<home>/locks/<id>.lock` หลังได้ lock และล้างเมื่อปล่อย `holder` อ่านไฟล์เฉพาะเมื่อ lock ถูกถืออยู่ เนื้อหาที่ค้างจาก process ที่พังจึงไม่มีผล ผู้ถือที่ไม่ได้เขียนคือ `Terminal`
- `at` คือ `messages(app).len()` ก่อนข้อความของ turn นั้นเข้าประวัติ turn แบบ `continue` และ `background` ก็บอก
- `until` ใช้กับทุกอย่างที่ `items` สร้าง: ข้อความ ขั้น ทีม และเส้นย่อบริบท ค่าที่เกินจำนวนจริงคืนทั้งหมด ค่าที่ไม่ใช่ตัวเลขเป็น error

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn the_past_until_a_turn_and_the_turn_make_the_whole() {
    // สอง turn มีขั้นใช้เครื่องมือ turn ที่สองยังไม่จบตอนถาม
    let at = place_of_the_last_turn(&heard);
    let past = transcript(&app, &format!("chat {id} until={at}"));
    assert_eq!(texts(&past), ["คำถามแรก", "คำตอบแรก"]);
    assert_eq!(transcript(&app, &format!("chat {id} until=999")), transcript(&app, &format!("chat {id}")));
}
```

Test ที่เหลือ: `a_chat_tells_who_holds_it` (เทอร์มินัล, ตัวดูแลงาน, ไม่มีใคร, ไฟล์ lock ที่ค้างคำว่า `keeper` แต่ไม่มีใครถือ), `a_compacted_chat_keeps_its_places`, `keeper_is_refused_outside_pipe_two`
- [ ] **Step 2:** `cargo test -p waja-plugins` คาดว่า test ใหม่ไม่ผ่าน
- [ ] **Step 3: เขียนโค้ด**
- [ ] **Step 4:** รัน gate ทั้งสองชุด แล้ว commit `Tell where a turn begins and who holds a chat`

---

### Task 4: ตัวดูแลงานถือแชท ต่อ และต่อกลับ

**Files:**
- Create: `crates/plugins/src/keeper/{log,host,link}.rs`
- Modify: `crates/plugins/src/{lib,keeper}.rs`, `crates/cli/src/main.rs` (บทบาท `--keeper <scope>` และ `--keeper-link` ข้าง `--terminal-host`)
- Test: `crates/plugins/tests/all/keeper.rs`, `crates/cli/tests/all/keeper.rs` (process จริง ใช้ `Machine` และโมเดลจำลองของ `binary.rs` ซึ่งย้ายไป `support.rs`)

**Interfaces — Consumes:** Task 1–3 **Produces:**

```rust
// log.rs
pub struct Log { /* … */ }
impl Log {
    pub fn sent(&mut self, line: &ToWaja);
    pub fn heard(&mut self, line: &FromWaja);
    pub fn at(&self) -> Option<u64>;  pub fn generation(&self) -> u64;  pub fn last_id(&self) -> u64;  pub fn waiting(&self) -> u64;
    pub fn replay(&self) -> Vec<FromKeeper>;                   // Chat และ Sent ตามลำดับที่เกิด
}
pub const LOG: usize = 8 * 1024 * 1024;
// link.rs: บรรทัดแรกทาง stdin
{"key":"<hex 64>","env":[["HOME","…"]],"app":"/…/Waja.app/Contents/MacOS/Waja"|null,"settings":{…},"only_start":false}
// keeper.rs
waja keeper status   // หนึ่งบรรทัด: "Waja keeper <รุ่น>: <n> working, <n> waiting" หรือ "The keeper is not running"
waja keeper stop
```

**กติกาของบันทึก**
- บรรทัด `session` ล่าสุดกับคำถามที่ยังไม่ตอบ (`ask`, `choice`) ตรึงไว้เสมอและไม่ถูกลด
- เมื่อได้ `turn` ทิ้งทุกอย่างก่อนหน้า ยกเว้นของที่ตรึง และ `message` ที่ส่งแล้วแต่ยังไม่มี turn หรือ `read` รับไป พร้อมบรรทัด `queued` ของมัน ข้อความที่เริ่ม turn นี้จึงอยู่ในบันทึก
- `delta` และ `thinking` ที่ติดกันรวมเป็นบรรทัดเดียว เกิน 8 MB ลดตามลำดับ: ผลของขั้นที่จบแล้วจากเก่าไปใหม่ (เหลือหัวขั้นกับคำว่า `(output dropped)`), `diff` ของขั้นที่จบแล้ว, แล้วขั้นที่จบแล้วทั้งขั้น คำตอบของโมเดลไม่ถูกทิ้ง

**กติกาของการต่อ**
- ก่อนพิสูจน์รับแค่ `status`, `stop_all`, `hello`, `proof` อย่างอื่นปิดทันที พิสูจน์ไม่ผ่านตอบ `refused` แล้วปิด ไม่พิสูจน์ใน 5 วินาทีปิด และรับการต่อที่ยังไม่พิสูจน์ไม่เกิน 8 ตัวพร้อมกัน
- `attach` ที่ `at` ไม่ตรงกับบันทึกตอบ `moved` และไม่ต่อ ที่ตรงส่ง `replay` ทั้งชุด ตามด้วย `caught` แล้วจึงเป็นของสด
- การต่อใหม่ที่พิสูจน์ผ่านแทนตัวเก่า ตัวเก่าได้ `replaced` แล้วถูกปิด บรรทัดที่ค้างจากตัวเก่าไม่ถูกอ่าน คำตอบของคำถามที่ตอบแล้วถูกทิ้ง
- link ที่ stdin ปิดถือว่าวางสาย ไม่ใช่หยุดงาน ตัวดูแลงานหายแล้ว link บอก `gone` ของทุกแชทและ `failed` แล้วจบ
- ไม่มีแอพต่ออยู่: แชทที่ว่างถูกถามด้วยคำสั่ง `terminals` ได้ `No running terminals` แล้วปิด แถวที่ช่องเวลาเป็น `-` คือ prompt ที่บันทึกไว้ (`checkpoints`) ไม่ใช่คำสั่งที่รันอยู่ จึงนับว่าว่าง ไม่เช่นนั้นแชทที่เปิด snapshots จะไม่มีวันปิด ถ้ายังมีคำสั่งรันอยู่ถามใหม่ทุก 60 วินาที ไม่มีแชทและไม่มีงานตามเวลาครบ 60 วินาทีแล้วจบ
- `stop_all`: ทุกแชทได้ `stop` แล้ว `terminals kill all` แล้วปิด stdin จากนั้นตอบ `stopped` `end` และสัญญาณให้จบทำแบบเดียวกันโดยไม่สั่ง `terminals kill all`
- รุ่นของแอพไม่ตรง: จบเองทันทีที่ไม่มีงาน บอก `retired` แล้ว link เริ่มตัวใหม่ด้วย `terminal_service(…, "--keeper", …)`
- `status` ก่อนพิสูจน์ไม่มีชื่อแชท path หรือเนื้อหา

- [ ] **Step 1: เขียน test ของบันทึกที่ยังไม่ผ่าน**

```rust
#[test]
fn a_turn_keeps_the_message_that_began_it_and_those_that_wait() {
    let mut log = Log::default();
    log.sent(&message(1, "แรก")); log.heard(&turn(Why::Message, 0)); log.heard(&delta("ตอบ")); log.heard(&done());
    log.sent(&message(2, "สอง")); log.sent(&message(3, "สาม")); log.heard(&queued(3));
    log.heard(&turn(Why::Message, 2));
    assert_eq!(texts_sent(&log.replay()), ["สอง", "สาม"]);
    assert_eq!((log.at(), log.generation(), log.last_id()), (Some(2), 1, 3));
}

#[test]
fn a_big_log_drops_old_output_first_and_never_a_question() {
    let mut log = working_log();
    for n in 0..12 { log.heard(&step_ended(n, "ก".repeat(400_000))); }
    log.heard(&ask(7)); log.heard(&delta("คำตอบ"));
    let said = log.replay();
    assert!(size(&said) <= LOG && output_of(&said, 0) == "(output dropped)" && output_of(&said, 11).len() > 1000);
    assert!(has_ask(&said, 7) && text(&said).ends_with("คำตอบ"));
}
```

- [ ] **Step 2: เขียน test ที่ใช้ process จริงที่ยังไม่ผ่าน** (test ข้อ 6, 7, 8, 11 ของเอกสาร)
  - `an_app_that_comes_back_in_a_turn_misses_and_repeats_nothing`: วางสายกลางคำตอบ ต่อใหม่ ประวัติถึง `at` รวมกับ replay และของสดเท่ากับที่แอพที่ไม่เคยวางสายเห็น และคำถามที่ค้างตอบได้ครั้งเดียว
  - `a_turn_that_begins_before_the_attach_is_told_as_moved`
  - `without_the_key_only_two_things_are_done`: ไม่มีกุญแจ, กุญแจผิด, เล่นการพิสูจน์เก่า และตัวคั่นกลางที่ส่งต่อการพิสูจน์แล้วแทรก `{"chat":{"number":1,"line":{"answer":…}}}` ทุกแบบต้องไม่ได้รายชื่อแชทและคำสั่งที่รออนุมัติต้องไม่รัน
  - `a_killed_keeper_leaves_no_chat_after_four_seconds`, `stop_all_ends_the_terminals_with_an_owner_of_their_own` (เปิด snapshots), `the_second_app_takes_the_place_of_the_first`, `a_keeper_with_nothing_to_do_ends` (ย่อเวลาผ่านช่องของ test ใน boot ที่มีเฉพาะ debug build), `a_saved_prompt_does_not_keep_a_chat_open`, `an_older_keeper_retires_once_it_has_no_work`, `two_links_at_once_start_one_keeper`
- [ ] **Step 3:** `cargo test -p waja-plugins keeper; cargo test -p waja-cli keeper` คาดว่าไม่ผ่าน
- [ ] **Step 4: เขียน `log.rs`, `host.rs`, `link.rs` และคำสั่ง `keeper`**
- [ ] **Step 5:** รันสองคำสั่งใน Step 3 อีกครั้ง คาดว่าผ่าน แล้วรัน 20 รอบติดกันเพื่อหาผลที่ไม่นิ่ง: `for i in $(seq 20); do cargo test -p waja-cli keeper || break; done`
- [ ] **Step 6:** รัน gate แล้ว commit `Keep the chats while no app is there`

---

### Task 5: งานตามเวลา

**Files:**
- Create: `crates/plugins/src/keeper/{clock,kept}.rs`
- Modify: `crates/ext/src/schedule.rs`, `crates/plugins/src/{app,front}.rs`, `crates/plugins/src/app/agents.rs`, `keeper/host.rs`, `crates/ext/src/gate/own.rs` (test เท่านั้น)
- Test: `crates/ext/tests/all/schedule.rs`, `crates/plugins/tests/all/{app,keeper}.rs`, `crates/cli/tests/all/keeper.rs`

**Interfaces — Produces:**

```rust
// schedule.rs
pub struct Entry { pub when: String, pub text: String, pub next: i64 }
pub fn of(meta: &Settings) -> Vec<Entry>;
pub fn add(entries: &mut Vec<Entry>, when: &str, text: &str, now: i64) -> Result<()>;      // กติกาเดียวกับ /schedule
pub fn kept_from_outside(app: &App);                    // แชทนี้มีนาฬิกาข้างนอก: ไม่ watch เอง ไม่ข้ามตอนเปิด
pub async fn due(app: &App) -> Result<bool>;            // ส่งรายการที่ถึงเวลาหนึ่งรายการ
pub const LATE: i64 = 12 * 60 * 60;
// clock.rs
pub struct Round { pub chat: String, pub next: i64 }
pub enum Do { Open(String), Due(String), Missed { chat: String, why: &'static str } }
pub struct Clock { /* … */ }
impl Clock {
    pub fn plan(&mut self, rounds: &[Round], chats: &[State], now: i64) -> Vec<Do>;         // State: chat, open, working, waiting, begun_by_keeper
    pub fn failed(&mut self, chat: &str, now: i64);
}
pub const AHEAD: i64 = 30;  pub const AT_ONCE: usize = 4;
```

คำสั่งใหม่ (ทุกตัวอ่าน JSON หนึ่งบรรทัดทาง stdin และเป็น `Critical` สำหรับเอเจนต์ ยกเว้น `query`): `waja query schedules`, `waja chat schedule <id>` รับ `{"add":{"when":"daily 09:00","text":"…"}}` หรือ `{"remove":{"when":"…","text":"…"}}`, `waja agent schedule <id>` รับ `{"cwd":"…","when":"…","text":"…"}` แล้วสร้างแชทของเอเจนต์นั้นด้วย `chat::make` และตอบ id ของแชท

`keeper.json`: `{"v":1,"chats":{"<id>":{"every":false,"permissions":{…},"last":{"at":0,"tokens":0},"missed":{"at":0,"why":"terminal"},"limit":{"at":0,"why":"time"}}}}` ตัวดูแลงานเป็นผู้เขียนคนเดียว เขียน `permissions` ทุกครั้งที่แอพ `open` และลบรายการของแชทที่ไม่อยู่แล้ว ไฟล์ที่อ่านไม่ได้: ใช้ `Permissions::default()` และไม่เขียนทับ

- ตัวดูแลงานอ่านรายการด้วย `schedule::of` จาก meta ทุก 60 วินาที เมื่อแชทปิด และเมื่อแอพส่ง `schedules`
- เปิดแชทล่วงหน้า 30 วินาที ถึงเวลาจึงส่ง `due` เมื่อแชทว่าง ไม่มีเรื่องรอ และงานที่ตัวดูแลงานเริ่มเองทำอยู่ไม่ถึง 4 ตัว ตัวที่รออนุมัติไม่นับ turn ที่ผู้ใช้สั่งไม่นับ
- `due` ใน `schedule.rs`: เลยไม่เกิน 12 ชั่วโมงส่งหนึ่งครั้งแล้วเลื่อน `next` จากเวลาปัจจุบัน เกินนั้นข้าม เลื่อน และบอกใน `note` กับ `missed`
- แชทเปิดในเทอร์มินัล: ข้ามรอบนั้นและจด `missed.why = "terminal"` เปิดไม่ได้ด้วยเหตุอื่น: จดเหตุผล แล้วลองใหม่ในรอบถัดไปเท่านั้น
- `front.rs` รับ `ToWaja::Due` แล้วเรียก `schedule::due` ใต้ `START` ที่ `why: Schedule` จากนั้นตอบ `due` ว่าได้ส่งหรือไม่ `turn` จึงบอก `why: "schedule"` กับ `text` ของรายการนั้น ตัวดูแลงานคืนที่ทันทีเมื่อ `sent` เป็น `false`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn four_at_once_and_one_that_waits_gives_its_place() {
    let rounds = due_now(&["a", "b", "c", "d", "e", "f"]);
    let mut clock = Clock::default();
    assert_eq!(dues(&clock.plan(&rounds, &open(&["a","b","c","d","e","f"]), NOW)), ["a", "b", "c", "d"]);
    let chats = [working("a"), waiting("b"), working("c"), working("d"), idle("e"), idle("f")];
    assert_eq!(dues(&clock.plan(&rounds, &chats, NOW)), ["e"]);
}
```

Test ที่เหลือ: `a_chat_is_opened_thirty_seconds_ahead`, `a_round_does_not_begin_while_the_last_one_works_or_waits`, `what_the_user_began_takes_no_place`, `a_chat_that_cannot_be_opened_is_tried_once_a_round`; ใน `schedule.rs`: `an_hour_late_goes_out_once`, `thirteen_hours_late_is_skipped_and_told`, `a_night_of_half_hours_is_one_round`, `in_a_terminal_nothing_changes` (test เดิมผ่านโดยไม่แก้); ใน `app.rs`: `a_schedule_of_an_agent_has_a_chat_of_its_own`, `a_schedule_is_not_set_in_a_chat_that_is_open`; ใน `keeper.rs`: `a_newer_keeper_file_is_left_alone`, `a_scheduled_round_has_the_permissions_of_the_last_use`; process จริง: `a_schedule_goes_out_with_no_app`; ใน gate: `waja chat schedule`, `waja agent schedule` เป็น `Critical`
- [ ] **Step 2:** `cargo test -p waja-ext schedule; cargo test -p waja-plugins; cargo test -p waja-cli keeper` คาดว่า test ใหม่ไม่ผ่าน
- [ ] **Step 3: เขียนโค้ด**
- [ ] **Step 4:** รัน gate ทั้งสองชุด แล้ว commit `Send scheduled messages while the app is closed`

---

### Task 6: เพดาน กันหลับ แจ้งเตือน และการจบ

**Files:**
- Create: `crates/plugins/src/keeper/meter.rs`
- Modify: `keeper/host.rs`, `crates/util/src/child.rs` (`awake`, `notify`)
- Test: `crates/plugins/tests/all/keeper.rs`, `crates/cli/tests/all/keeper.rs`

**Interfaces — Produces:**

```rust
// meter.rs
pub struct Meter { /* … */ }
impl Meter {
    pub fn alone(&mut self, now: Duration);  pub fn attended(&mut self);
    pub fn heard(&mut self, line: &FromWaja, now: Duration);
    pub fn reached(&self, settings: &KeeperSettings, now: Duration) -> Option<Ceiling>;
    pub fn tokens(&self) -> u64;                                  // ของ turn นี้ สำหรับ `last`
}
// child.rs
pub fn awake() -> Option<Child>;                                  // macOS: /usr/bin/caffeinate -s -w <pid ของตัวเอง>
pub fn notify(program: &Path, waiting: u64, done: u64) -> Result<()>;    // <Waja> --notify waiting=<n> done=<n>
```

- นับจากตอนวางสายหรือต้น turn แล้วแต่อันไหนมาทีหลัง หยุดนับเวลาขณะมีคำถามค้าง โทเคนคือ `input - cached + output` ของทุก `Sample` รวมของลูกมือ (`worker`) ช่องที่ไม่มีค่าเป็น 0
- ถึงเพดาน: ส่งคำสั่ง `stop` จด `limit` ใน `keeper.json` และ `Held.limit` แล้วปิดแชทเมื่อว่าง turn ถัดไปของแชทนั้นล้าง `limit`
- `caffeinate` หนึ่งตัวต่อตัวดูแลงาน อยู่เมื่อมีแชททำงานอย่างน้อยหนึ่งและ `awake` เปิด จบเมื่อไม่มีงาน
- แจ้งเตือนเมื่อไม่มีแอพต่ออยู่ และจำนวนที่รอเพิ่มหรือมีงานจบ รวมเหตุการณ์ใน 10 วินาทีเป็นครั้งเดียว ไม่มี `app` ใน boot หรือไฟล์นั้นหายไป: ไม่แจ้งและทำงานต่อ
- `SIGTERM`/`SIGHUP`: ปิดทุกแชทแบบ `end` แล้วจบภายใน 4 วินาที turn ที่ค้างแสดง "ทำต่อ" ตอนเปิดใหม่และไม่เริ่มเอง

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn waiting_for_an_answer_does_not_count() {
    let mut m = Meter::default();
    m.alone(min(0)); m.heard(&turn(), min(0)); m.heard(&ask(1), min(10)); m.heard(&asked(1), min(300));
    assert_eq!(m.reached(&settings(60, None), min(349)), None);
    assert_eq!(m.reached(&settings(60, None), min(350)), Some(Ceiling::Time));
}

#[test]
fn tokens_are_what_was_not_cached_and_those_of_workers() {
    let mut m = working_alone();
    m.heard(&usage(900_000, 850_000, 10_000, None), min(1));
    m.heard(&usage(940_001, 0, 0, Some(2)), min(1));
    assert_eq!(m.tokens(), 1_000_001);
    assert_eq!(m.reached(&KeeperSettings::default(), min(1)), Some(Ceiling::Tokens));
}
```

Test ที่เหลือ: `the_count_begins_when_the_app_hangs_up`, `without_token_counts_the_time_still_ends_it`, `no_ceiling_while_an_app_is_there`, `a_ceiling_can_be_off`; process จริง: `a_turn_at_its_ceiling_stops_and_can_go_on`, `a_signal_to_end_closes_the_chats_as_usual`, `the_app_is_told_a_count_and_no_words` (สคริปต์แทน Waja จด argument: ไม่มีชื่อแชทหรือเนื้อหา), `chats_go_on_when_the_program_of_the_app_is_gone`
- [ ] **Step 2:** รันแล้วคาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด
- [ ] **Step 4: วัดเกณฑ์** ตัวดูแลงานที่มีแค่งานตามเวลาหนึ่งรายการ 10 นาที: `ps -o rss=,%cpu=,time= -p <pid>` คาดว่า RSS ไม่เกิน 30 MB และ CPU ต่ำกว่า 1% และ test `a_message_passes_within_ten_milliseconds` (มัธยฐานของ 200 ข้อความ เทียบกับ `pipe 2` ตรง) จดผลในข้อความ commit
- [ ] **Step 5:** รัน gate แล้ว commit `Stop unattended work at its ceiling and tell the user`

---

### Task 7: `waja-app` ต่อเข้าแชทที่ทำอยู่

**Files:**
- Create: `ui/crates/app/src/shell/held.rs`
- Modify: `ui/crates/app/src/{port,event,program,chat,past,shell,demo}.rs`, `shell/commands.rs`, `ui/apps/desktop/src/desk.rs`
- Test: `ui/crates/app/tests/all/{shell,chat,shell_random}.rs`, `ui/apps/desktop/tests/all/desk.rs`

**Interfaces — Consumes:** `Held`, `ChatItem.holder`, `query chat <id> until=<n>` **Produces:**

```rust
// port.rs
pub enum Incoming { Message(FromWaja), Sent(ToWaja), Caught, Moved { at: Option<u64> }, Limit(Ceiling), Gone { said: Option<String> } }
pub enum Tie { Alone, Kept, Refused { working: u64, waiting: u64 } }   // Alone = ปิดแอพแล้วงานหยุด
trait Port {                                                            // ค่าเริ่มต้นคือไม่มีตัวดูแลงาน
    fn watch(&self, _tell: Arc<dyn Fn(Tied) + Send + Sync>) {}          // Tied { tie: Tie, held: Vec<Held> } ทุกครั้งที่เปลี่ยน
    fn attach(&self, _key: u64, _at: Option<u64>, _sink: Sink) -> Result<Box<dyn Link>, String> { Err(…) }
    fn hang_up(&self) {}   fn stop_all(&self) {}   fn end(&self) {}   fn renew(&self) {}   // renew: กุญแจใหม่หลังหยุดของเดิม
    fn keep(&self, _settings: &KeeperSettings) {}   fn schedules_changed(&self) {}
}
// event.rs
Event::Tied(Tied)
Effect::Attach { slot: Slot, key: u64, at: Option<u64> }, Effect::HangUp, Effect::StopAll, Effect::AskQuit { working, open, schedules: bool }
Action::QuitKeeping
```

- `Tied` ที่มีแชทที่ยังไม่มีบนจอ: สร้างแชท ถาม `query chat <id> until=<at>` ได้คำตอบแล้วจึง `Attach` ได้ `Moved` แล้วถามใหม่ด้วย `at` ใหม่ แชทที่ยังไม่มี id ต่อได้เลย
- `Run` สร้างจาก `Held.every`, `permissions` และ `generation` ไม่ใช่จากการตั้งค่าปัจจุบัน ตั้ง `generation` หลังบรรทัด `session` ของ replay เพราะบรรทัดนั้นล้างค่าเป็นศูนย์ เลขของ `Shell` ถูกยกเหนือ `last_id` ของทุกแชท
- ก่อนถึง `Caught` ไม่มีเสียง ไม่มีการแจ้งบนเกาะ และเวลาที่ใช้ไม่นับใหม่ คำถามที่ค้างขึ้นตามปกติ
- `Trouble::OpenElsewhere` ใช้เฉพาะ `holder` เป็น `terminal` หรือไม่บอก แชทของตัวดูแลงานขึ้นว่ากำลังทำหรือว่าง
- `HangUp` วางสายทุก `Link` ก่อนทิ้ง การทิ้งหลังจากนั้นไม่ปิดแชท `Gone` ของทุกแชทพร้อมกันเพราะตัวดูแลงานพังแสดง "ทำต่อ" และไม่ส่งข้อความซ้ำเอง

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_kept_chat_is_shown_as_if_the_app_had_never_left() {
    let (stayed, left) = same_turn_with_and_without_a_break();   // ประวัติ + Sent + Message + Caught + ของสด
    assert_eq!(shown(&left), shown(&stayed));
}
```

Test ที่เหลือ: `attaching_sends_nothing_to_the_chat`, `a_chat_that_moved_is_read_again`, `new_numbers_stand_above_those_of_kept_chats`, `turn_access_fits_the_kept_turn`, `a_question_that_waits_is_answered_once`, `hanging_up_closes_no_chat`, `a_dead_keeper_offers_to_go_on_and_sends_nothing`, `a_chat_of_the_keeper_is_not_open_elsewhere`, `without_a_keeper_all_is_as_before` และให้ `shell_random` สุ่ม `Tied`, `Moved`, `Caught` ด้วย
- [ ] **Step 2:** `cd ui && cargo test -p waja-app` คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด
- [ ] **Step 4:** รัน gate ของ `ui/` แล้ว commit `Join the chats that went on without the app`

---

### Task 8: แอพบน macOS: กุญแจ link และโหมดไม่มีหน้าจอ

**Files:**
- Create: `ui/apps/desktop/{Keeper.m,app.waja.keeper.plist}`, `ui/apps/desktop/src/{keeper,native}.rs`, `ui/apps/desktop/tests/keeper.m`
- Modify: `ui/apps/desktop/{build.rs,Loader.m}`, `src/{main,lib,overlay,keep}.rs`, `ui/scripts/{bundle,cef-bundle}.sh`
- Test: `ui/apps/desktop/tests/all/{keeper,real}.rs`, `ui/scripts/keeper-test.sh`

**Interfaces — Consumes:** `--keeper-link` (Task 4), `Port` (Task 7), ผลของ Task 0 **Produces:**

```rust
// native.rs — คุยกับ Keeper.m ผ่าน WAJA_KEEPER_FD / WAJA_KEEPER_REPLY_FD บรรทัด JSON
pub struct Native { /* … */ }
impl Native {
    pub fn take() -> Option<Native>;                              // None: ไม่ใช่ bundle หรือลายเซ็นไม่ครบ
    pub fn key(&self, home: &str, new: bool) -> Result<Secret, Denied>;
    pub fn ask_to_notify(&self);
    pub fn login(&self, on: Option<bool>) -> Result<bool, String>;    // None = ถามสภาพ
}
// keeper.rs
pub struct Keeper { /* link หนึ่งตัว และ Processes สำหรับคำสั่งสั้น */ }
impl Keeper { pub fn new(processes: Processes, native: Native, app: PathBuf, settings: KeeperSettings) -> Keeper }
impl Port for Keeper { … }
// main.rs ก่อน single_instance: `--notify waiting=<n> done=<n>` และ `--start-keeper`
```

- `Keeper.m` ลิงก์เข้า `Waja` โดยตรง ตรวจ bundle ของตัวเองด้วย `SecStaticCodeCheckValidity` (`kSecCSCheckAllArchitectures | kSecCSCheckNestedCode | kSecCSStrictValidate`) ใน constructor ที่มาก่อน `Loader.m` ถ้าไม่ผ่านไม่เปิดช่องและไม่ให้กุญแจ
- รายการ Keychain: service `app.waja.mac.keeper`, account เป็น path จริงของ `WAJA_HOME`, ACL ให้แอพนี้ตัวเดียว ไม่ sync ไป iCloud
- fd ทั้งสี่ตั้ง `FD_CLOEXEC` และลบชื่อออกจาก environment หลังอ่าน ไม่เช่นนั้นคำสั่งที่เอเจนต์รันได้รับช่องขอกุญแจเป็นมรดก
- `--notify` อ่านภาษาจาก `settings.json` แล้วแจ้ง `<n> เรื่องรอคุณอนุมัติ` และ/หรือ `<n> งานเสร็จแล้ว` ไม่มีชื่อแชท `--start-keeper` ขอกุญแจ รัน link ด้วย `only_start` แล้วจบ ทั้งสองไม่โหลด CEF และไม่มีหน้าต่าง
- ตัวดูแลงานพังขณะแอพเปิดอยู่: เปิด link ใหม่หนึ่งครั้ง ซึ่งเริ่มตัวดูแลงานตัวใหม่ link เริ่มไม่ได้หรือจบซ้ำภายใน 60 วินาที: บอก `Tie::Alone` แล้วใช้ `Processes` กับแชทใหม่ `refused` หรือผู้ใช้ไม่ให้อ่าน Keychain: บอก `Tie::Refused`
- `bundle.sh` และ `cef-bundle.sh` ใช้ `--options runtime` ทุก build entitlement ที่ ad-hoc ต้องใช้เป็นไปตามผลข้อ ข
- ออกเพราะปิดเครื่องหรือออกจากระบบ: `end()` แล้วออกทันที

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** ใน `real.rs` กับ `waja` จริงและกุญแจทดสอบ (สร้าง `Keeper` ผ่าน `Native` จำลองใน test): `work_goes_on_while_the_app_is_away`, `an_app_that_dies_leaves_its_work`, `a_dead_keeper_is_started_again_once`, `a_link_that_fails_falls_back_to_processes`, `another_key_is_told_as_refused_with_counts`; ใน `keeper.rs`: `a_child_of_the_app_has_only_its_three_files` (ลูกเขียนรายการ `/dev/fd`), `the_key_is_in_no_argument_and_no_variable`
- [ ] **Step 2:** `cargo build -p waja-cli && cd ui && cargo test -p waja-desktop` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนโค้ด** แล้วเขียน `keeper-test.sh`: สร้าง bundle ในโฟลเดอร์ชั่วคราวแบบ `update-test.sh` แทน `Helpers/waja` และ `WajaBrowser.dylib` ทีละตัว ยืนยันว่า `Native::take` ได้ `None` ไม่แตะ Keychain ของผู้ใช้
- [ ] **Step 4: เซ็น build จริงทั้งสองแบบ** (`ui/scripts/bundle.sh <โฟลเดอร์ชั่วคราว>` ไม่ทับแอพที่ใช้อยู่) แล้วไล่ห้าทางของ Task 0 ข้อ ข ซ้ำกับโค้ดจริง โดยมีผู้ใช้อยู่ด้วย และเปิดหน้าเว็บในแชทเพื่อยืนยันว่า CEF ทำงาน
- [ ] **Step 5:** รัน gate ของ `ui/` และ `keeper-test.sh` แล้ว commit `Give the key of the keeper to the signed app alone`

---

### Task 9: คำถามตอนออกและหน้าตั้งค่า

**Files:**
- Create: `ui/crates/app/src/views/background.rs`
- Modify: `ui/crates/app/src/shell.rs` (`Settings`), `views/{sure,window,updates,window_scenes}.rs`, `views/setup/preferences.rs`, `views/chat.rs`, `language.rs`, `words.rs`, `ui/apps/desktop/src/{keep,overlay}.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/{window,setup,shell}.rs`, `ui/apps/desktop/tests/all/life.rs`

**Interfaces — Produces:**

```rust
pub enum Leave { Ask, Keep, Stop }
pub struct Background { pub leave: Leave, pub told: bool, pub keeper: KeeperSettings, pub login: bool }   // ใน Settings
Host::login(&mut self, on: Option<bool>) -> Result<bool, String>;   Host::ask_to_notify(&mut self);
```

ข้อความที่ตรึงไว้

| ที่ | ข้อความ |
|---|---|
| ออกขณะมีงาน | `มี <n> งานกำลังทำ` ปุ่ม `ทำต่อเบื้องหลัง` `หยุดทั้งหมด` `กลับไป` และช่อง `จำคำตอบนี้` โฟกัสเริ่มที่ `ทำต่อเบื้องหลัง` |
| ออกโดยมีแต่งานตามเวลา ครั้งแรก | `งานตามเวลายังทำต่อหลังปิด Waja` ปุ่ม `ปิด Waja` ครั้งต่อไปออกเลย |
| ไม่มีตัวดูแลงาน | คำถามเดิม เพิ่ม `ปิดแอพแล้วงานจะหยุด` |
| กุญแจหาย | `มี <n> งานเดินอยู่ แต่ Waja ยืนยันตัวกับงานเหล่านั้นไม่ได้` ปุ่ม `รอจนจบ` และ `หยุดทั้งหมด` (ถามยืนยัน) |
| ถึงเพดาน | `หยุดเพราะถึงเพดาน 60 นาที` หรือ `หยุดเพราะถึงเพดาน 1,000,000 โทเคน` ปุ่ม `ทำต่อ` |

หน้าตั้งค่า "ทำงานเบื้องหลัง": เมื่อออกจาก Waja (ถามทุกครั้ง / ทำต่อ / หยุดทั้งหมด), เพดานเวลาและโทเคนต่อ turn พร้อมสวิตช์ปิดและคำอธิบายว่าใช้เฉพาะตอนปิดแอพ, กันเครื่องหลับเมื่อเสียบปลั๊ก, เริ่มพร้อมเครื่อง ค่าว่าง ศูนย์ หรือไม่ใช่ตัวเลขแสดงใต้ช่องนั้นและไม่ถูกบันทึก ไม่มีตัวดูแลงานแสดงบรรทัดเหตุผลแทนทั้งหน้า

- ขอสิทธิ์แจ้งเตือนครั้งแรกที่เลือก `ทำต่อเบื้องหลัง` หลังจากนั้นไม่ขอเอง
- อัปเดตขณะมีงานยังถูกเลื่อนเหมือนเดิม
- การตั้งค่าเปลี่ยนแล้วส่ง `Port::keep` ทันที `login` อ่านสภาพจริงจากระบบทุกครั้งที่เปิดหน้า เพราะผู้ใช้ปิดใน System Settings ได้

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `quitting_with_work_offers_three_ways`, `a_kept_answer_is_not_asked_again_and_can_be_changed`, `quitting_with_schedules_tells_once`, `without_a_keeper_quitting_says_that_work_stops`, `a_lost_key_tells_the_count_and_stops_only_after_a_yes`, `a_ceiling_is_told_in_the_chat_with_go_on`, `a_wrong_ceiling_is_told_at_its_field`, `an_older_settings_file_asks` (ไม่มีช่องใหม่ → `Leave::Ask` และค่าเริ่มต้น), `all_of_it_works_with_the_keyboard_alone`
- [ ] **Step 2:** `cd ui && cargo test -p waja-app` คาดว่าไม่ผ่าน **Step 3:** เขียนหน้าจอ
- [ ] **Step 4: เพิ่มฉาก** `window-quit-working`, `window-quit-schedules`, `window-key-lost`, `window-chat-ceiling`, `window-settings-background`, `window-settings-background-360` แล้วรัน `ui/scripts/shots.sh` **ส่งภาพให้ผู้ใช้ดู**
- [ ] **Step 5:** รัน gate ของ `ui/` แล้ว commit `Ask how to leave and set what goes on`

---

### Task 10: หน้าตั้งเวลา

**Files:**
- Create: `ui/crates/app/src/views/schedule.rs`
- Modify: `ui/crates/app/src/port.rs` (`Call::Schedule { chat: String, order: ScheduleOrder }`, `Call::ScheduleAgent { id: String, order: NewSchedule }`), `shell/agents.rs`, `views/{agents/page,chat,window_scenes}.rs`, `language.rs`, `ui/apps/desktop/src/process.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/{agents,chat}.rs`, `ui/apps/desktop/tests/all/process.rs`

**Interfaces — Consumes:** `Query::Schedules`, `waja chat schedule`, `waja agent schedule`, `Port::schedules_changed`

- หน้าของเอเจนต์มีส่วน "งานตามเวลา": แต่ละแถวแสดงข้อความ `ทุกวัน 09:00` / `ทุก 30 นาที` / `ครั้งเดียว 09:00` รอบถัดไป โฟลเดอร์ โทเคนที่รอบก่อนใช้ และรอบที่พลาดพร้อมเหตุผล (`แชทเปิดอยู่ในเทอร์มินัล`, `เลยเวลาเกิน 12 ชั่วโมง`) กดแถวไปแชทของงาน ปุ่ม `ตั้งงานตามเวลา` เปิดฟอร์ม: ข้อความ แบบเวลา เวลา และโฟลเดอร์
- ในแชท เมนูของแชทมี `ตั้งเวลา` ใช้ฟอร์มเดียวกันโดยไม่มีโฟลเดอร์ แชทที่มีงานตามเวลาแสดงแถบ `รอบถัดไป <เวลา>` เหนือช่องพิมพ์
- แชทที่โปรแกรมเปิดอยู่ใช้คำสั่ง `schedule …` ผ่าน `ToWaja::Command` แชทที่ปิดใช้ `Call::Schedule` ทุกทางจบด้วย `schedules_changed` และการลบแชท ลบเอเจนต์ หรือคุยต่อกับ Waja ก็เช่นกัน
- ฟอร์มบอกโหมดอนุญาตที่จะใช้ (`ใช้โหมดล่าสุดของแชทนี้: <โหมด>` หรือ `ถามก่อนแก้ จนกว่าคุณเปิดแชทแล้วเลือกโหมดอื่น`) และเตือนเมื่อไม่มีตัวดูแลงานว่า `ทำเฉพาะตอนเปิด Waja`
- turn ที่ `why` เป็น `schedule` แสดงข้อความของผู้ใช้พร้อมป้าย `ตามเวลา`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `a_schedule_is_set_from_the_page_of_an_agent`, `an_open_chat_takes_its_schedule_as_a_command`, `a_wrong_time_is_told_at_its_field` (`25:00`, `ทุก 0 นาที`, เกิน 30 วัน), `a_missed_round_tells_why`, `a_failed_save_keeps_the_form`, `a_scheduled_turn_shows_its_words`, `the_call_reaches_waja_as_one_line` (เทียบ stdin ของสคริปต์)
- [ ] **Step 2:** `cd ui && cargo test -p waja-app` คาดว่าไม่ผ่าน **Step 3:** เขียนหน้าจอ
- [ ] **Step 4: เพิ่มฉาก** `window-agent-schedules`, `window-schedule-new`, `window-schedule-new-360`, `window-chat-schedule` แล้วรัน `ui/scripts/shots.sh`
- [ ] **Step 5:** รัน gate ของ `ui/` แล้ว commit `Set scheduled work on the screen`

---

### Task 11: คู่มือและการตรวจรับ

**Files:**
- Modify: `docs/waja-harness.md` (หัวข้อใหม่ "ตัวดูแลงาน" และแก้บรรทัดที่บอกว่าไม่มี process เบื้องหลัง), เอกสารออกแบบหัวข้อ 6.3, 6.4 ข้อ 3 และย่อหน้า HMAC ให้ตรงกับ "จุดที่แผนตัดสินใจเพิ่ม", `AGENTS.md` (บรรทัดเดียว: กุญแจของตัวดูแลงานอยู่ใน Keychain และ stdin เท่านั้น)

- [ ] **Step 1: แก้เอกสาร** คู่มือบอกสิ่งที่ผู้ใช้ต้องรู้: อะไรเดินต่อ อะไรหยุด เพดาน การหลับเมื่อปิดฝา การอนุญาตของงานตามเวลา และ `waja keeper status|stop`
- [ ] **Step 2: ไล่ test ข้อ 6–11 ในหัวข้อ 13** จดชื่อ test ที่พิสูจน์แต่ละข้อไว้ในข้อความ commit
- [ ] **Step 3: เดินหน้าจอใหม่ในแอพจริง** ด้วยบ้านชั่วคราวและไม่มีคีย์ มืดและสว่าง ไทยและอังกฤษ กว้าง 720 จุด และคีย์บอร์ดล้วน
- [ ] **Step 4:** รัน gate ทั้งสองชุดเต็ม แล้ว commit `Describe the keeper in the guide`
- [ ] **Step 5: ตรวจรวมทั้ง branch หนึ่งครั้ง** แก้สิ่งที่พบ แล้วรัน gate ซ้ำ
- [ ] **Step 6: ส่งให้ผู้ใช้ลองหนึ่งวันบนเครื่องจริง** ตามเกณฑ์จบของช่วงที่ 2 รายการที่ให้ลอง: ออกขณะมีงานแล้วกลับมา, อนุมัติเรื่องที่รอจากการแจ้งเตือน, งานทุกวันหนึ่งรอบโดยไม่เปิดแอพ, ปิดฝาข้ามคืน, เริ่มพร้อมเครื่อง
