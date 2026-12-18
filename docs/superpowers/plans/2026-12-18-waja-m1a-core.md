# Waja M1a Core Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ให้ `waja` เป็นสมองที่หน้าจอใดก็ต่อได้: `pipe 2` ที่อยู่ได้หลาย turn, การขออนุญาตก่อนรันคำสั่ง, และคำสั่งสั้นที่ตอบเป็น JSON

**Architecture:** ชนิดข้อความอยู่ใน crate ใหม่ `waja-protocol` ที่ตรวจกับ `protocol/waja.schema.json` ด่านอนุญาตเป็นโมดูล `ext::gate` ที่ hook `tools::INVOKE` และไม่รู้จัก protocol ส่วน `plugins::front` แปลงเหตุการณ์ของ kernel เป็นข้อความผ่าน trait `Channel` โดย `pipe.rs` เป็นช่องทางแรก

**Tech Stack:** Rust 1.100.1 (edition 2024), serde, serde_json, tokio `current_thread`

**Spec:** `docs/superpowers/specs/2026-12-18-waja-ui-design.md` (หัวข้อ 3, 5, 8, 9, 13, 15) แผนนี้ไม่ขึ้นกับผล M0 เริ่มได้ทันที

## Global Constraints

- Gate ก่อนทุก commit: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- กฎใน `AGENTS.md` ใช้ทุกข้อ โดยเฉพาะ: dependency ที่ shipped มีแค่ใน `deps-allow.txt`, ไม่มี `unsafe` เพิ่ม, ไม่มี `print!`, ไม่มี `std::env` นอก `crates/cli`, ห้ามถือ borrow ของ `RefCell` ข้าม `.await` หรือข้ามการเรียก hook point
- แผนนี้ไม่เพิ่ม dependency ใหม่ ทั้ง shipped และ dev
- **`pipe` แบบไม่มีเลข, session ในเทอร์มินัล และชื่อ hook point เดิม ต้องทำงานเหมือนเดิม** test เดิมทุกตัวผ่านโดยไม่แก้ assertion ยกเว้นสองตัวที่ระบุ: `check_names_the_protocol` และ `the_registration_order_is_pinned`
- ด่านเปิดเฉพาะเมื่อ `pipe 2` ได้ตัวเลือก `approve` ค่านี้ห้ามลง `config.json` ของแชท
- ไม่แน่ใจว่าเป็นการอ่าน = ถาม ไม่มีช่องทางถาม = ไม่อนุญาต
- ไม่มีค่าของ key หรือ environment ในข้อความ, error หรือ log ใด
- ข้อความที่ model และโปรแกรมเห็นเป็นภาษาอังกฤษตามของเดิม ข้อความภาษาไทยเป็นงานของหน้าจอ
- Test ทั้งหมด offline ใช้ home ชั่วคราวผ่าน `support::start_with`
- Commit หนึ่งครั้งต่อ task ไม่ push ไม่ commit `alcove-re/`

## Review Focus

1. **ชื่อไฟล์ความลับที่เขียนเลี่ยง** เช่น `cat .ENV` (ดิสก์ของ Mac ไม่แยกตัวพิมพ์) หรือ `cat .e''nv` ต้องถาม (Task 3)
2. **การค้นทั้งโฟลเดอร์ที่กวาดไฟล์ความลับมาด้วย** เช่น `grep -r KEY .` ต้องถาม แม้ไม่มีชื่อ `.env` ในคำสั่ง (Task 3)
3. **หน้าจอพังขณะรออนุญาต** stdin ปิด คำสั่งต้องไม่รัน process จบ และเปิดแชทเดิมได้ทันที (Task 5, Task 8)
4. **กดหยุดขณะมีเรื่องรอหรือคำสั่งช้ากำลังตอบ** ต้องหยุดทันที ไม่รอเรื่องอื่นก่อน (Task 5)
5. **คำตอบที่มาช้า** ตอบเรื่องที่ถูกยกเลิกหรือตอบซ้ำ ต้องไม่ไปอนุญาตเรื่องอื่น (Task 5)

---

## File Structure

```
protocol/waja.schema.json             ต้นฉบับ (JSON Schema 2020-12): $defs from_waja, to_waja, query
protocol/examples/{from_waja,to_waja,query}.jsonl
crates/protocol/src/lib.rs            FromWaja, ToWaja, ชนิดย่อย, encode/decode
crates/protocol/src/query.rs          ชนิดของผล query
crates/protocol/tests/all/{main,schema,examples}.rs
crates/ext/src/tools.rs               + หมายเลขขั้น, tools::step
crates/ext/src/gate.rs                ด่านอนุญาต
crates/ext/src/{chat,session,trust}.rs  + ส่วนเล็กที่ระบุใน task
crates/plugins/src/front.rs           Channel, serve: ลำดับ turn, คิว, การถาม
crates/plugins/src/pipe.rs            + pipe 2
crates/plugins/src/app.rs             query, chat, key
```

`waja_ext::MODULES`: เพิ่ม `gate` ต่อจาก `tools` · `waja_plugins::PLUGINS`: เพิ่ม `waja/front` และ `waja/app` ต่อจาก `waja/pipe` · `RANK` ใน `structure.rs`: เพิ่ม `("waja-protocol", 0)`

---

### Task 1: `waja-protocol` และ schema

**Files:**
- Create: `protocol/waja.schema.json`, `protocol/examples/{from_waja,to_waja}.jsonl`
- Create: `crates/protocol/{Cargo.toml,src/lib.rs}` (dependency: `serde`, `serde_json` เท่านั้น)
- Modify: `crates/cli/tests/all/structure.rs` (`RANK`)
- Test: `crates/protocol/tests/all/{main,schema,examples}.rs`

**Interfaces:**
- Produces:

```rust
pub const VERSION: u32 = 2;

/// One message from waja; on the wire an object with one key, the kind in snake_case.
pub enum FromWaja {
    Session { id: String, protocol: u32, features: Vec<String> },
    Turn { why: Why },
    Delta { text: String },
    Assistant { text: String },
    Step(Step),
    Ask(Ask),
    Asked { id: u64, allow: Allow },
    Queued { id: u64 },
    Read { id: u64 },
    Usage(serde_json::Map<String, serde_json::Value>),
    Done {},
    Error { text: String },
    Reply { id: u64, output: String, code: i32 },
    Bad { text: String },
    /// A kind this version does not know; its name.
    Unknown(String),
}
pub enum ToWaja {
    Message { id: u64, text: String, hints: Vec<Hint> },   // hints: default empty
    Answer { id: u64, allow: Allow },
    Continue {},
    Command { id: u64, line: String },
}
pub struct Step { pub id: u64, pub state: StepState, pub tool: Option<String>, pub text: Option<String>, pub took: Option<f64>, pub output: Option<String> }
pub struct Ask { pub id: u64, pub step: Option<u64>, pub tool: String, pub args: serde_json::Map<String, serde_json::Value>, pub cwd: String, pub reason: Reason, pub member: Option<u64> }
pub struct Hint { pub said: String, pub means: String }
pub enum Why { Message, Queue, Background, Continue, Unknown }
pub enum StepState { Running, Ok, Failed, Open, Unknown }
pub enum Reason { Change, Secret, Input, Every, Unknown }
pub enum Allow { Once, Turn, No }

pub fn decode_from(line: &str) -> Result<FromWaja, String>;
pub fn decode_to(line: &str) -> Result<ToWaja, String>;
pub fn encode_from(message: &FromWaja) -> String;   // one line, no line feed
pub fn encode_to(message: &ToWaja) -> String;
```

กติกาถอดรหัส: ต้องเป็น object, key ที่รู้จักตัวแรกคือชนิด key อื่นข้ามไป, field ที่ไม่รู้จักข้ามไป, ค่า enum ที่ไม่รู้จักเป็น `Unknown` แต่ `Allow` ที่ไม่รู้จักเป็น `No`, ชนิดที่ไม่รู้จักของ `FromWaja` เป็น `Unknown(ชื่อ)` ของ `ToWaja` เป็น `Err` · field ที่เป็น `None` ไม่เขียนออก

- [ ] **Step 1: เขียน schema และตัวอย่าง** schema ใช้ได้เฉพาะ keyword `$schema` (ที่หัวไฟล์ บอกรุ่น 2020-12), `$defs`, `$ref`, `type`, `properties`, `required`, `enum`, `const`, `items`, `oneOf`, `minProperties` และไม่ใส่ `additionalProperties: false` ที่ไหน เพราะผู้รับต้องข้าม field ใหม่ได้ ตัวอย่างหนึ่งบรรทัดต่อหนึ่งข้อความ ครบทุกชนิดและทุกค่า enum ที่รู้จัก มีข้อความไทย และมี `member` หนึ่งบรรทัดใน schema สำหรับ M3 แม้ Rust ยังอ่านเป็น `Unknown`
- [ ] **Step 2: เขียน test ที่ยังไม่ผ่าน**

```rust
// schema.rs: a checker of the keywords above, `fn check(schema: &Value, part: &str, value: &Value) -> Result<(), String>`
#[test] fn the_checker_refuses_what_the_schema_refuses() { /* {"answer":{"id":1}} ขาด allow; {"step":{"id":"1","state":"ok"}} ชนิดผิด; {} ไม่มีชนิด → Err ทุกตัว */ }
#[test] fn the_schema_uses_only_keywords_the_checker_knows() {}
// examples.rs
#[test] fn every_example_matches_the_schema() {}
#[test] fn every_kind_of_the_schema_has_an_example() {}
#[test] fn every_example_is_read_and_written_back_the_same() { /* เทียบเป็น serde_json::Value; ยกเว้นชนิด member */ }
#[test] fn unknown_fields_kinds_and_values_are_passed_over() {
    assert_eq!(decode_from(r#"{"done":{"new":1},"x":2}"#), Ok(FromWaja::Done {}));
    assert_eq!(decode_from(r#"{"hologram":{"a":1}}"#), Ok(FromWaja::Unknown("hologram".into())));
    assert!(decode_to(r#"{"hologram":{}}"#).is_err());
    assert_eq!(decode_to(r#"{"answer":{"id":3,"allow":"forever"}}"#), Ok(ToWaja::Answer { id: 3, allow: Allow::No }));
}
```

- [ ] **Step 3: รัน** `cargo test -p waja-protocol` Expected: compile error
- [ ] **Step 4: เขียน crate** ชนิดทั้งหมด derive `Clone, Debug, PartialEq`
- [ ] **Step 5: รัน** `cargo test -p waja-protocol -p waja-cli` Expected: PASS รวม `every_crate_has_a_rank`
- [ ] **Step 6: Gate แล้ว commit** `feat(protocol): messages of a front end, with their schema and examples`

---

### Task 2: หมายเลขของขั้น

**Files:**
- Modify: `crates/ext/src/tools.rs` (`StepState`, `start`, `attempt`)
- Test: `crates/ext/tests/all/tools.rs`

**Interfaces:**
- Produces: `StepState.id: u64` เริ่มที่ 1 เพิ่มทีละหนึ่งต่อ `App`; `pub fn step() -> Option<Step>` คืนขั้นที่กำลังเรียก tool ใน task นี้ ใช้ได้ภายใน `INVOKE` และ hook ของมัน (`tokio::task_local!` ครอบ `invoke` ใน `attempt` แบบเดียวกับ `CAPTURED` ใน `session.rs`)

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test] fn steps_are_numbered_from_one() { /* สอง tool call ต่อกัน → id 1, 2 */ }
#[test] fn calls_at_the_same_time_each_know_their_own_step() {
    // before-hook บน INVOKE จด (ชื่อ tool, tools::step().unwrap().id); คำตอบเดียวมีสอง call พร้อมกัน → [("a",1),("b",2)]
}
#[test] fn there_is_no_step_outside_a_call() { assert!(tools::step().is_none()); }
```

- [ ] **Step 2: รัน** `cargo test -p waja-ext tools` Expected: compile error
- [ ] **Step 3: เขียนโค้ด** แล้วรันซ้ำ Expected: PASS
- [ ] **Step 4: Gate แล้ว commit** `feat(ext): steps have a number, and a tool call knows its step`

---

### Task 3: `ext::gate`

**Files:**
- Create: `crates/ext/src/gate.rs`
- Modify: `crates/ext/src/lib.rs` (`MODULES`), `crates/cli/tests/all/table.rs`
- Test: `crates/ext/tests/all/gate.rs`

**Interfaces:**
- Consumes: `tools::{INVOKE, ToolResult, step}`, `kernel::{MESSAGE, cancel}`
- Produces:

```rust
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Approve { Changes, All }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Reason { Change, Secret, Input, Every }
#[derive(Clone, Copy, PartialEq, Debug)] pub enum Allow { Once, Turn, No }
#[derive(Clone)] pub struct Question { pub step: Option<u64>, pub tool: String, pub args: Settings, pub cwd: PathBuf, pub reason: Reason }

/// Asks the user. Nobody here: whoever can ask hooks it. The answer without a hook is `No`.
pub const ASK: AsyncPoint<Question, Allow> = AsyncPoint::new("extensions.gate.ask");
pub const REFUSED: &str = "The user did not allow this";
/// Turns the gate on, or off with `None`, which is how an app starts.
pub fn set(app: &App, approve: Option<Approve>);
/// Why a call has to be asked for; `None`: it runs at once.
pub fn reason(approve: Approve, tool: &str, args: &Settings) -> Option<Reason>;
/// Takes back what was allowed until the end of the turn.
pub fn forget(app: &App);
```

พฤติกรรม:

- `before_async(&tools::INVOKE, 1000, ..)` ลำดับท้ายสุด จึงเห็น argument หลัง hook อื่นแก้แล้ว ถ้า `call.result` ถูกตั้งแล้วไม่ถาม
- `No` → `ToolResult { text: REFUSED, ok: Some(false), .. }` · `Turn` → จำไว้จนจบ turn ข้ามทุก `Reason` ยกเว้น `Secret` ซึ่งถามทุกครั้ง · `forget` ที่ `before(&kernel::MESSAGE, -2)`
- รอพร้อมกับ `kernel::cancel(app)` ถูกยกเลิกก่อน → `Err(Error::Interrupted { partial: None })`
- หลายเรื่องพร้อมกันถามพร้อมกันได้ ถ้าเรื่องหนึ่งได้ `Turn` เรื่องที่ค้างอยู่แล้วยังต้องตอบเอง

`reason` ของ tool `terminal`: มี `input` ที่ไม่ว่าง → `Input` · มี `command` ที่ไม่ว่าง → `Secret` ถ้าแตะความลับ, ไม่ถามถ้าเป็นการอ่านที่รู้จัก, นอกนั้น `Change` · ไม่มีทั้งสอง (รอผล, `reset`) → `None` · tool อื่นทุกตัว → `Change` · เมื่อเป็น `All` ทุกกรณีที่ไม่ใช่ `None` และการอ่านที่รู้จักกลายเป็น `Every` ยกเว้น `Secret` กับ `Input` คงเดิม

**การอ่านที่รู้จัก:** ตัดคำเอง รองรับเครื่องหมายคำพูดเดี่ยวและคู่ ปฏิเสธ (คือถาม) เมื่อมีตัวใดใน `; | & < > $ \` ( ) { } * ? [ ] \ #` หรือขึ้นบรรทัดใหม่ที่ไหนก็ตามในคำสั่ง คำแรกต้องตรงกับตารางนี้ตัวต่อตัว และคำที่ขึ้นต้นด้วย `-` ต้องอยู่ในตาราง (ตัวอักษรเดี่ยวรวมกันได้ เช่น `-la`)

| คำสั่ง | ตัวเลือกที่ผ่าน |
| --- | --- |
| `pwd` | ไม่มี |
| `ls` | `a A l h t r S R F G d p 1` |
| `cat` | `n b` |
| `head`, `tail` | `n c` และ `-<ตัวเลข>` |
| `wc` | `l w c m` |
| `file` | `b` |
| `stat` | `x` |
| `du` | `s h d` |
| `grep` | `n i l v E F w o c h H A B C` |
| `rg` | `n i l v F w o c S g t A B C`, `--files` |
| `git status` | `s b`, `--short`, `--branch`, `--porcelain` |
| `git log`, `git show` | `n p`, `-<ตัวเลข>`, `--oneline`, `--stat`, `--graph`, `--all`, `--decorate`, `--name-only` |
| `git diff` | `--stat`, `--cached`, `--staged`, `--name-only` |

**ความลับ:** คำใดคำหนึ่งหลังตัดคำ หรือข้อความคำสั่งดิบ เมื่อเป็นตัวพิมพ์เล็กแล้วมี `.env`, `.ssh`, `.aws`, `.gnupg`, `keychains`, `id_rsa`, `id_ed25519`, `.netrc`, `/environ`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test] fn known_reads_run_at_once() {
    for command in ["pwd", "ls -la src", "cat \"a b.txt\" 'c'", "head -n 5 a", "tail -20 log", "grep -n foo src/a.rs",
        "rg -n foo", "git status --short", "git log --oneline -5", "git show HEAD:src/a.rs", "du -sh ."] { /* None */ }
}
#[test] fn anything_else_is_asked_for() {
    for command in ["ls; rm x", "ls && rm x", "cat a | sh", "cat $(x)", "cat `x`", "echo hi", "echo hi > f", "ls\nrm x", "FOO=1 ls",
        "/bin/ls", "\\ls", "tail -f log", "find . -delete", "git log --output=x", "git diff --ext-diff", "git -C /x status", "git push",
        "rg --pre sh x", "rg --hidden x", "rg -uu x", "grep -r KEY .", "grep -R KEY .", "cat a*", "ls #x", "cat 'a"] { /* Some(Change) */ }
}
#[test] fn secrets_are_asked_for_however_they_are_written() {
    for command in ["cat .env", "cat .ENV", "cat .e''nv", "cat ~/.waja/config/.waja/.env", "ls ~/.ssh", "head id_rsa", "cp .env x", "cat /proc/self/environ"] { /* Some(Secret) */ }
}
#[test] fn input_is_asked_for_and_waiting_is_not() { /* {"input":"y"} → Input; {"input":""}, {}, {"reset":true}, {"session":1} → None */ }
#[test] fn every_call_is_asked_for_with_all() { /* All: "ls" → Every; "cat .env" → Secret; {} → None */ }
#[test] fn without_the_gate_nothing_is_asked() { /* ไม่เรียก set; คำสั่ง "touch made" รันจริง ไฟล์เกิด; ASK ไม่ถูกเรียก */ }
#[test] fn without_anybody_to_ask_the_call_does_not_run() { /* set(Changes), "touch made" → ไฟล์ไม่เกิด; ผลที่ model ได้ == REFUSED */ }
#[test] fn allowed_until_the_end_of_the_turn() {
    // hook ASK ตอบ Turn ครั้งแรก: call 1 "touch a" ถาม, call 2 "touch b" ไม่ถาม, call 3 "cat .env" ถามอีก; turn ถัดไป "touch c" ถามอีก
}
#[test] fn forget_takes_the_permission_back_within_a_turn() {}
#[test] fn stop_ends_a_question() { /* hook ASK ที่ไม่ตอบ; kernel::interrupt → turn จบเป็น Interrupted, ไฟล์ไม่เกิด */ }
#[test] fn the_gate_sees_what_other_hooks_made_of_the_arguments() { /* before-hook ลำดับ 0 เปลี่ยน "ls" เป็น "touch made" → ถาม */ }
```

- [ ] **Step 2: รัน** `cargo test -p waja-ext gate` Expected: compile error
- [ ] **Step 3: เขียน `gate.rs`** เพิ่มใน `MODULES` ต่อจาก `tools` และแก้ลำดับใน `the_registration_order_is_pinned`
- [ ] **Step 4: รัน** `cargo test --workspace` Expected: PASS
- [ ] **Step 5: Gate แล้ว commit** `feat(ext): a gate that asks before a command that is not a known read`

---

### Task 4: `front` — turn, ขั้น และข้อความต่อเนื่อง

**Files:**
- Create: `crates/plugins/src/front.rs`
- Modify: `crates/plugins/src/{lib,pipe}.rs`, `crates/plugins/Cargo.toml` (+ `waja-protocol`, feature `sync` ของ `tokio`), `crates/ext/src/chat.rs` (`entered` เป็น `pub`)
- Test: `crates/plugins/tests/all/{main,front}.rs`, `crates/plugins/tests/all/pipe.rs` (`check_names_the_protocol`)

**Interfaces:**
- Consumes: Task 1 ถึง 3, `kernel::{ANSWER, ANSWERED, answer, interrupt, turn}`, `agent::{STREAM, SAY, COUNT, MORE, attach}`, `tools::{START, FINISH}`, `chat::{entered, Recorder, meta}`, `session::receive`
- Produces:

```rust
/// Carries messages between a front end and this program. It knows nothing of turns.
pub trait Channel {
    fn send(&self, line: &str);
    /// The next line; `None` once the front end is gone.
    fn recv(&self) -> LocalBoxFuture<'_, Result<Option<String>>>;
}
#[derive(Default)] pub struct Open { pub approve: Option<gate::Approve> }
/// Serves one chat until the front end is gone.
pub async fn serve(app: &App, channel: Rc<dyn Channel>, open: Open) -> Result<()>;
pub const FEATURES: &[&str] = &[];                      // Task 5 fills it
```

พฤติกรรมของ task นี้ (คิวและการถามอยู่ใน Task 5):

- ลำดับเริ่ม: ตั้ง stdout ของ app เป็น `chat::Recorder` บน sink ที่ทิ้งข้อความ (ชนิด `out`) → `kernel::start` → ส่ง `session` · `progress` ทำงานตามปกติ ผลของมันจึงลง `scrollback.jsonl` เหมือนในเทอร์มินัล ข้อความ protocol ออกทาง `app.terminal()` ของช่องทางเท่านั้น
- `message` ขณะว่าง: `chat::entered(app, Some(text))`, ใส่ประวัติ input, แนบ `hints` ด้วย `agent::attach` เป็น text part `Words in this message, as the user defines them: <said> = <means>; ...` แล้ว `kernel::answer(app, text, true)` ข้อความของผู้ใช้จึงไม่ถูกแก้
- `turn` ส่งที่ `before(&kernel::ANSWERED)` และ `done`/`error` ส่งเมื่อ `Turn::wait` จบ สำหรับ **ทุก** turn รวมที่ `background` เริ่มเอง `why` ตั้งไว้ก่อนเรียก `kernel::answer` ไม่ได้ตั้ง = `Background` · `Interrupted` → `error` ข้อความ `Interrupted`
- `step` ตอน `START` และ `FINISH`: `ok: None` → `open`, `took` เป็นวินาที, `output` ตัดด้วย `shorten(.., tools::LIMIT)`
- `continue` → `kernel::answer(app, "", false)` ด้วย `why: continue` แชทที่ยังไม่มีบทสนทนา → `bad`
- `command` ทำทีละคำสั่งใน task แยก ผลเป็น `reply` ที่มี `id` เดิม `stop` หรือ `/stop` ทำทันทีไม่เข้าคิวนั้น
- คำสั่งที่เริ่ม process ใหม่ (`cwd`, `reload`, `restart`, `clear`, `new`, `resume`) ถูกปฏิเสธจากชื่อ **ก่อน** เรียก `session::receive` ด้วย `This needs a new program, which a front end starts itself` เพราะ `cwd` เปลี่ยนโฟลเดอร์ของ app ก่อนจะเริ่มใหม่ และมี `before(&commands::RESTART)` ปฏิเสธซ้ำอีกชั้นสำหรับทางอื่น
- บรรทัดที่ถอดไม่ได้ หรือยาวเกิน `session::LIMIT` → `bad` แล้วทำต่อ
- `recv` คืน `None`: `kernel::interrupt`, รอ turn จบ, คืน `Ok(())`
- `pipe 2 [approve=changes|all]` ใน `pipe.rs`: เงื่อนไข `--isolated` และ input แบบ pipe เหมือนเดิม ตัวเลือกที่ไม่รู้จักเป็น error ก่อน `kernel::start` · `pipe --check` ตอบ `waja pipe 2`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** test ใช้ช่องทางในหน่วยความจำ `struct Wire { sent: RefCell<Vec<FromWaja>>, .. }` ทุกบรรทัดที่ส่งผ่าน `waja_protocol::decode_from` และห้ามเป็น `Unknown`

```rust
#[test] fn two_turns_in_one_program() {
    // message 1 "หนึ่ง" → reply "a"; รอ done; message 2 "สอง" → reply "b"
    // sent == [session{protocol:2}, turn{message}, delta "a", usage, assistant "a", done, turn{message}, delta "b", usage, assistant "b", done]
}
#[test] fn the_shell_is_kept_between_turns() { /* turn 1 "cd src", turn 2 "pwd" → output ลงท้ายด้วย /src */ }
#[test] fn steps_say_how_they_ended() { /* tool ผ่าน, ล้ม, และ background: state ok, failed, open; running มี tool กับ text; ตอนจบมี took กับ output */ }
#[test] fn a_failed_turn_ends_with_error_and_the_next_one_runs() {}
#[test] fn stop_is_heard_while_another_command_is_answered() { /* command ช้า (tool ทดสอบ) แล้ว stop → error Interrupted มาก่อน reply ของคำสั่งช้า */ }
#[test] fn a_bad_line_is_told_and_the_chat_goes_on() { /* "{", "[]", {"hologram":{}} → bad สามครั้ง; message หลังจากนั้นได้ done */ }
#[test] fn commands_that_start_a_new_program_are_refused() { /* cwd /tmp, /reload, clear, new, resume <id อื่น> → reply code 1; app.cwd() เดิม; message หลังจากนั้นยังทำงาน */ }
#[test] fn a_turn_waja_starts_itself_is_told() { /* คำสั่ง background จบหลัง done → turn{background} .. done */ }
#[test] fn hints_reach_the_model_beside_the_text() { /* request ของ model: part แรก == ข้อความเดิม; part ถัดไปมี "ชีต = Google Sheets" */ }
#[test] fn the_end_of_the_front_end_stops_the_turn() { /* tool ที่รอ cancel; recv คืน None → serve คืน Ok ใน 5 วินาที */ }
#[test] fn the_terminal_shows_what_the_front_end_did() { /* หลังจบ: scrollback.jsonl มี {"kind":"in","text":"หนึ่ง"} และ "out" ที่มี "a"; inputs.json == ["หนึ่ง","สอง"] */ }
#[test] fn options_are_not_kept_in_the_chat() { /* pipe 2 approve=all → config.json ของแชทไม่มี "approve"; เปิดใหม่ด้วย "resume <id>" ไม่ถาม */ }
// pipe.rs
#[test] fn check_names_the_protocol() { /* "waja pipe 2\n" */ }
#[test] fn pipe_two_refuses_an_option_it_does_not_know() { /* pipe 2 approve=maybe → code 1, ไม่มีบรรทัดใน stdout */ }
```

- [ ] **Step 2: รัน** `cargo test -p waja-plugins` Expected: compile error
- [ ] **Step 3: เขียน `front.rs` และต่อ `pipe 2`** hook ทุกตัวของ `front` ไม่ทำอะไรเมื่อไม่มี `serve` เปิดอยู่
- [ ] **Step 4: รัน** `cargo test --workspace` Expected: PASS รวม test เดิมของ `pipe` ทุกตัว
- [ ] **Step 5: Gate แล้ว commit** `feat: pipe 2, many turns of one chat for a front end`

---

### Task 5: `front` — คิว และการขออนุญาต

**Files:**
- Modify: `crates/plugins/src/front.rs`
- Test: `crates/plugins/tests/all/front.rs`

**Interfaces:**
- Consumes: `gate::{ASK, Allow, Question, forget, set}`, `agent::MORE`
- Produces: `FEATURES = &["approve", "queue"]` และข้อความ `ask`, `asked`, `queued`, `read` ตาม Task 1 หมายเลขของ `ask` เริ่มที่ 1 และไม่ใช้ซ้ำใน process

พฤติกรรม:

- `message` ขณะ turn เดิน: `chat::entered`, เข้าคิว, ส่ง `queued` · ที่ `after(&agent::MORE)` ใส่ทั้งคิวตามลำดับ, ส่ง `read` ของแต่ละตัว, เรียก `gate::forget` · turn จบแล้วคิวยังมีของ: เริ่ม turn ใหม่ `why: queue` ด้วยทุกข้อความต่อกันด้วยบรรทัดว่าง · `stop` ไม่ล้างคิว
- `ASK`: ส่ง `ask` แล้วรอ `answer` หมายเลขเดียวกัน · `asked` ส่งหนึ่งครั้งเสมอเมื่อเรื่องจบ ไม่ว่าด้วยคำตอบ, การหยุด หรือช่องทางปิด (สองกรณีหลัง `allow: no`)
- `answer` ที่ไม่มีเรื่องรอ → `bad` ข้อความ `No question <id> is open` และไม่มีผลอื่น
- ช่องทางปิด: เรื่องที่รอทั้งหมดและที่มาใหม่ได้ `No` ก่อน `kernel::interrupt`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test] fn a_question_waits_for_its_answer() { /* "touch made": ask มี args.command == "touch made", cwd, step, reason change; ไฟล์ยังไม่เกิด; answer once → asked{once}, ไฟล์เกิด, step ok */ }
#[test] fn no_means_the_command_does_not_run() { /* ไฟล์ไม่เกิด; step failed; turn ไปต่อจน done */ }
#[test] fn two_questions_at_once_are_answered_in_any_order() { /* สอง call พร้อมกัน ตอบเรื่อง 2 ก่อน 1 → คำสั่งของ 2 รันก่อน */ }
#[test] fn a_late_or_repeated_answer_allows_nothing() { /* ตอบเรื่อง 1 ซ้ำขณะเรื่อง 2 รอ → bad; เรื่อง 2 ยังรอ ไฟล์ไม่เกิด */ }
#[test] fn stop_closes_the_question() { /* asked{no} แล้ว error Interrupted; ไฟล์ไม่เกิด */ }
#[test] fn the_front_end_leaves_while_a_question_waits() { /* recv None → serve จบ, ไฟล์ไม่เกิด, เปิดแชทเดิมใหม่ได้ทันที (lock ปล่อยแล้ว) */ }
#[test] fn a_message_while_it_works_joins_the_next_step() { /* ส่งระหว่าง tool: queued → read ก่อน delta ถัดไป; request ที่สองมีข้อความนั้นต่อจากผล tool */ }
#[test] fn messages_left_over_make_one_turn() { /* ส่งสองข้อความหลัง MORE ตัวสุดท้าย → done, turn{queue}, read x2; ข้อความเดียว "ก\n\nข" */ }
#[test] fn a_message_that_was_read_ends_the_permission_of_the_turn() { /* answer turn, แล้วข้อความเข้าคิวถูกอ่าน, คำสั่งถัดไปถามอีก */ }
```

- [ ] **Step 2: รัน** `cargo test -p waja-plugins front` Expected: FAIL
- [ ] **Step 3: เขียนโค้ด** แล้วรันซ้ำ Expected: PASS
- [ ] **Step 4: Gate แล้ว commit** `feat: a front end answers questions and queues messages`

---

### Task 6: `query`

**Files:**
- Create: `crates/plugins/src/app.rs`, `crates/protocol/src/query.rs`, `protocol/examples/query.jsonl`
- Modify: `protocol/waja.schema.json` (`$defs.query`), `crates/ext/src/session.rs` (`held` เป็น `pub`), `crates/plugins/src/lib.rs`
- Test: `crates/plugins/tests/all/app.rs`, `crates/protocol/tests/all/examples.rs`

**Interfaces:**
- Produces: คำสั่ง `query <what>` พิมพ์ JSON หนึ่งบรรทัดทาง stdout และชนิดข้อมูล:

```rust
pub enum Query { Chats(Vec<ChatItem>), Chat(Transcript), Models(Vec<String>), Providers(Vec<ProviderItem>), Setup(Setup), Folder(Vec<FolderItem>) }
pub struct ChatItem { pub id: String, pub title: String, pub cwd: String, pub updated: i64, pub open: bool }   // title: meta.title หรือ input ล่าสุด
pub struct Transcript { pub id: String, pub title: String, pub cwd: String, pub items: Vec<Item> }
pub enum Item { User { text: String }, Assistant { text: String }, Step { tool: String, text: String, output: String } }
pub struct ProviderItem { pub name: String, pub title: String, pub description: String, pub url: String, pub key: KeyState, pub ask_url: bool }
pub enum KeyState { Set, Missing, NotNeeded }
pub struct Setup { pub provider: String, pub model: String, pub url: String, pub key: KeyState, pub ready: bool }
pub struct FolderItem { pub path: String, pub trust: Option<bool> }
```

- `chat <id>` อ่าน `messages.jsonl` โดยไม่จอง lock ไม่มี system prompt, ข้อความผู้ใช้ที่เป็นหลาย part เอาเฉพาะ part แรก, ขั้นของ tool ใช้ `tools::title` เป็น `text` ไม่มีสถานะสำเร็จเพราะไฟล์ไม่ได้เก็บไว้
- `url` ผ่าน `llm::shown_url` ก่อนเสมอ ไม่มีค่าของ key
- error เขียนทาง stderr รหัส 1 ไม่มีอะไรใน stdout

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test] fn chats_are_listed_newest_first() { /* สองแชท; แชทที่ app อีกตัวเปิดอยู่ open == true; title จาก meta ชนะ input ล่าสุด */ }
#[test] fn a_chat_is_told_as_it_went() { /* turn ที่มี tool: [User "ทำ", Step{terminal,"echo one","one"}, Assistant "done"]; ไม่มีคำว่า "Waja on user's machine" */ }
#[test] fn a_chat_can_be_read_while_it_is_open() {}
#[test] fn setup_says_what_is_missing_and_never_the_key() { /* config ที่ key = "$TEST_API_KEY" ค่า "s3cret": Setup.key == Set; ผลทั้งบรรทัดไม่มี "s3cret" */ }
#[test] fn folders_are_listed_with_their_trust() { /* โปรเจคซ้อนสองชั้น ชั้นในเชื่อแล้ว ชั้นนอกยังไม่ตัดสินใจ → [Some(true), None] */ }
#[test] fn an_unknown_question_is_an_error() { /* query hologram → code 1, stdout ว่าง */ }
#[test] fn every_answer_matches_the_schema() {}
```

- [ ] **Step 2: รัน** `cargo test -p waja-plugins app` Expected: compile error
- [ ] **Step 3: เขียนโค้ด** แล้วรัน `cargo test --workspace` Expected: PASS
- [ ] **Step 4: Gate แล้ว commit** `feat: query, what a front end shows as json`

---

### Task 7: คำสั่งที่เปลี่ยนของ: ชื่อแชท, ลบแชท, key, trust ทีละโฟลเดอร์

**Files:**
- Modify: `crates/plugins/src/app.rs`, `crates/ext/src/trust.rs`
- Test: `crates/plugins/tests/all/app.rs`, `crates/ext/tests/all/trust.rs`

**Interfaces:**
- Produces: คำสั่ง `chat rename <id>`, `chat delete <id>`, `key set <provider>` ค่ามาทาง stdin หนึ่งบรรทัด สำเร็จพิมพ์ `{"ok":{}}`; `trust only <folder>` และ `trust off only <folder>`

- `chat rename`: ตัดช่องว่างหัวท้าย ยาวไม่เกิน 80 ตัวอักษร ห้ามว่าง เก็บที่ `title` ใน `meta.json` · ใน process ที่เปิดแชทนั้นอยู่ใช้ `chat::update` และชื่อมาต่อท้ายคำสั่งแทน stdin: `chat rename <id> <ชื่อ>` · แชทที่ process อื่นเปิดอยู่เป็น error ของ `session::claim`
- `chat delete`: `session::claim` ก่อน แล้วลบโฟลเดอร์ของแชทเท่านั้น
- `key set`: provider ต้องมี `key` แบบ `$NAME` · input ที่เป็นเทอร์มินัลถูกปฏิเสธ (`Give the key on piped input`) เพราะจะแสดงบนจอ · ค่าว่างหรือมีช่องว่างถูกปฏิเสธโดยไม่พูดค่านั้นซ้ำ · เก็บด้วย `config::set_env`
- `trust only`: โฟลเดอร์ต้องอยู่ใน `paths::projects` ของ cwd ไม่อย่างนั้นเป็น error

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test] fn a_chat_is_renamed_also_while_it_is_open() { /* one-shot; และผ่าน command ของ front ในแชทที่เปิดอยู่ ชื่อยังอยู่หลัง turn ถัดไป */ }
#[test] fn a_chat_open_elsewhere_is_neither_renamed_nor_deleted() { /* code 1; meta.json เดิม; โฟลเดอร์ยังอยู่ */ }
#[test] fn delete_removes_one_chat_only() {}
#[test] fn a_key_is_kept_private() { /* ไฟล์ .env mode 0600, มีบรรทัด LITELLM_API_KEY=abc, บรรทัดอื่นเดิมคงอยู่; out และ err ไม่มี "abc" */ }
#[test] fn a_key_is_refused_without_being_repeated() { /* "a b", "" → code 1, err ไม่มี "a b" */ }
// ext trust.rs
#[test] fn one_folder_is_decided_alone() { /* โปรเจคซ้อน: trust only ชั้นใน → ชั้นนอกยัง None; trust off only ชั้นใน → Some(false) ชั้นนอกที่เคยเชื่อยัง Some(true) */ }
#[test] fn a_folder_that_is_no_project_here_is_refused() {}
```

- [ ] **Step 2: รัน** `cargo test -p waja-plugins -p waja-ext` Expected: FAIL
- [ ] **Step 3: เขียนโค้ด** แล้วรันซ้ำ Expected: PASS
- [ ] **Step 4: Gate แล้ว commit** `feat: rename and delete chats, set a key, trust one folder`

---

### Task 8: Binary จริง และเอกสาร

**Files:**
- Modify: `crates/cli/tests/all/binary.rs`, `README.md`, `AGENTS.md`, `docs/superpowers/specs/2026-12-18-architecture-and-roadmap.md`

**Interfaces:**
- Consumes: ทุก task ก่อนหน้า
- Produces: binary `waja` ที่แผน M1b ฝังในแอพ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** รัน binary ที่ build แล้วด้วย environment ว่างและ home ชั่วคราว แบบเดียวกับ test ที่มีใน `binary.rs`

```rust
#[test] fn pipe_two_talks_over_real_pipes() { /* ส่ง message โดยยังไม่ตั้ง model → session, turn, error "No model is set. Run /model to choose one."; process ยังอยู่; ปิด stdin → จบด้วย 0 ใน 5 วินาที */ }
#[test] fn a_closed_input_leaves_no_lock_and_no_program() { /* ปิด stdin แล้ว `waja --isolated resume <id> pipe 2` เปิดได้ทันที */ }
#[test] fn stdout_holds_only_the_protocol() { /* cwd ที่มี AGENTS.md ยังไม่ตัดสินใจ trust: ทุกบรรทัดของ stdout ถอดด้วย decode_from ได้; คำเตือนอยู่ใน stderr */ }
#[test] fn query_works_on_an_empty_home() { /* query chats → {"chats":[]} ; query setup → ready false */ }
```

- [ ] **Step 2: รัน** `cargo test -p waja-cli binary` แก้จนผ่าน
- [ ] **Step 3: แก้เอกสาร**
  - `README.md`: หัวข้อใหม่ `## For a front end` (`pipe 2`, `approve`, `query`, `key set`, ที่อยู่ของ schema) และใน `## What the model can reach` เพิ่มว่า `approve` เป็นการถามของหน้าจอ ไม่ใช่ sandbox และเทอร์มินัลยังไม่ถาม
  - `AGENTS.md`: ข้อจำกัดใหม่สองบรรทัด: ข้อความของหน้าจอเปลี่ยนที่ `protocol/waja.schema.json` ก่อนและเพิ่มได้อย่างเดียวในรุ่น 2; `crates/protocol` มีแค่ `serde` กับ `serde_json` และต้อง build เป็น wasm32 ได้
  - ผังรวม: หัวข้อ 6 ตาม "ผลต่อผังรวม" ใน spec หัวข้อ 14 และหัวข้อ 7 ตัดข้อภาษาของ client บน macOS ออกโดยระบุว่าเป็น Rune
- [ ] **Step 4: วัด** ขนาด binary แบบ release และเวลาเริ่ม `pipe 2` จนได้ `session` เทียบกับตัวเลขใน `docs/p1-results.md` แล้วเขียนต่อท้ายไฟล์นั้น
- [ ] **Step 5: Gate แล้ว commit** `docs: pipe 2 and query for front ends`
