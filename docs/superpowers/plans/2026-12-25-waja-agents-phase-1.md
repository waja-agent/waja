# Waja Agents Phase 1 (เอเจนต์และสิทธิ์) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ผู้ใช้สร้าง แก้ ทำสำเนา และลบเอเจนต์ได้ แต่ละตัวมีแชท ความจำ และสิทธิ์ที่โปรแกรมบังคับจริง และ Swarm ใช้เอเจนต์ชุดเดียวกัน

**Architecture:** เอเจนต์เป็นโฟลเดอร์ใน `~/.waja/agents/<id>/` โมดูลใหม่ `ext::agents` เป็นที่เดียวที่อ่านไฟล์และตอบว่าแชทนี้ใช้อะไรได้ แล้วกรองที่ hook เดิม (`LIST_TOOLS`, `SECTIONS`, `CURRENT`, ด่าน) แชทผูกกับเอเจนต์ใน `meta.json` แอพสั่งทุกอย่างผ่านคำสั่งสั้นของ `waja` และไม่เขียน `~/.waja` เอง ลูกมือของ Swarm เปิดด้วย `agent=<id>` จึงผ่านโค้ดบังคับชุดเดียวกัน

**Tech Stack:** Rust 1.100.1 (edition 2024), tokio, serde_json (`preserve_order`), regex-lite, sha2 ฝั่งจอใช้ Rune

**Spec:** `docs/superpowers/specs/2026-12-25-agents-keeper-marketplace-rooms-design.md` หัวข้อ 4, 5, 10, 11 และ test ข้อ 1–5 ในหัวข้อ 13 ผู้ลงมือต้องอ่านก่อนเริ่ม ภาพหน้าจออยู่ใน `docs/design/agents/` (`Main`, `Create`, `Agent`)

## Global Constraints

- Gate ก่อนทุก commit: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Gate ของ `ui/` ก่อน commit ที่แตะ `ui/` **หรือ `crates/protocol`**: `cargo build -p waja-cli && cd ui && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo check -p waja-web --target wasm32-unknown-unknown`
- `crates/protocol` ใช้ได้แค่ `serde` และ `serde_json` และ build ผ่านด้วย `cargo build -p waja-protocol --target wasm32-unknown-unknown`
- Protocol รุ่น 2 เพิ่มได้อย่างเดียว แก้ `protocol/waja.schema.json` ก่อนโค้ด ผู้อ่านข้ามช่องและชนิดที่ไม่รู้จัก
- ไม่เพิ่ม dependency ไม่เพิ่ม `unsafe` ไม่มี `print!`/`println!`/`eprint!`/`eprintln!`/`dbg!` ในโค้ดที่ ship
- ไม่มีสถานะระดับ process ใน library: ไม่มี `std::env`, `set_current_dir`, `std::process::exit` นอก `crates/cli`
- ห้ามถือ borrow ของ `RefCell` ข้าม `.await` หรือข้ามการเรียก hook point
- `waja-app` ไม่แตะระบบ (`std::process`, `std::thread`, `std::fs`, `std::env`, `std::net`, `std::time`, `target_os`)
- แก้ `assets/` ต้องขึ้นรุ่นของ workspace: `0.2.3` → `0.2.4` ครั้งเดียวใน Task 2
- Test ทุกตัว offline ด้วยบ้านชั่วคราว ไม่แตะ `~/.waja` จริง ไม่พิมพ์ environment หรือคีย์
- ไฟล์ JSON ใหม่มี `"v": 1` เขียนด้วย `write_atomic` ใต้ `paths::locked` สิทธิ์ `0600` โฟลเดอร์ `0700` รุ่นที่ใหม่กว่าอ่านไม่ได้พร้อมเหตุผล และไม่ถูกเขียนทับ
- ข้อความบนจอเขียนไทยในโค้ด แล้วเพิ่มคู่อังกฤษใน `ui/crates/app/src/language.rs`
- หนึ่ง commit ต่อ task หลัง gate ผ่าน ไม่ push ข้อความ commit ลงท้าย `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`

## Review Focus

1. **`/clear` ในแชทของเอเจนต์ที่เปิดในเทอร์มินัล** วันนี้ได้แชทใหม่ที่ไม่มีเจ้าของ จะกลายเป็น Waja ที่สิทธิ์มากกว่าโดยไม่บอก ต้องได้แชทใหม่ของเอเจนต์ตัวเดิม (Task 3)
2. **`WAJA_HOME` ที่ไม่ได้ชื่อ `.waja`** ด่านรู้จักแค่ชื่อ `.waja` โฟลเดอร์เอเจนต์จึงไม่ถูกกันเลย ต้องเป็น `Critical` เหมือนกัน (Task 4)
3. **ชื่อที่ดูเหมือนกัน** เช่น เว้นวรรคหัวท้าย หรือมีอักขระมองไม่เห็น หัวหน้าทีมเรียกลูกมือด้วยชื่อ จึงต้องไม่มีสองตัวที่อ่านเหมือนกัน (Task 2)
4. **ลบเอเจนต์ตอนแชทของมันเปิดอยู่ในเทอร์มินัล** ต้องปฏิเสธโดยไม่แก้อะไรเลย ไม่ใช่ลบไปครึ่งเดียว (Task 8)
5. **บันทึกฟอร์มไม่สำเร็จ** ทั้งจากชื่อซ้ำ, hash ไม่ตรง และ `waja` ไม่ตอบ ข้อความที่พิมพ์ต้องอยู่ครบ (Task 11)

## จุดที่แผนตัดสินใจเพิ่มจากเอกสาร

- **ด่านตัดสินรอบเดียวด้วยโหมดที่เข้มกว่า** แทนการตัดสินสองรอบ เพราะ `gate::check` แก้ args และถามผู้ใช้ระหว่างตัดสิน สองรอบจะถามซ้ำ ผลเท่ากันทุกคู่ (test ใน Task 4) ต่างข้อเดียว: คำสั่งที่ Auto ข้ามให้เองพร้อมคำใบ้ จะกลายเป็นถามผู้ใช้
- **`id` ขึ้นต้นด้วยตัวอักษร** เพื่อไม่ให้ปนกับเลขบทบาทแบบเดิมใน `member=`
- **`files: read` เหลือ `read_output` ด้วย** ผลที่ยาวถูกย่อและบอกโมเดลให้เรียกเครื่องมือนี้ ซึ่งอ่านได้แค่ผลของแชทเดียวกัน
- **คำสั่งที่เอกสารพูดถึงแต่ไม่มีในตาราง 5.6:** `agent remember <id>` (ข้อที่ผู้ใช้เขียนเอง), `chat release <id>` (ปุ่ม "คุยต่อกับ Waja") และ `query skills` (ส่วนอ่านของช่วงที่ 3 ที่ฟอร์มต้องใช้)
- **โมเดลลบความจำได้เฉพาะข้อที่รอยืนยัน** ข้อที่ยืนยันแล้วลบได้โดยผู้ใช้เท่านั้น
- **คืนค่าเดิมลบแค่ `agent.json` กับ `AGENT.md`** ความจำอยู่ต่อ
- **ตัวที่มากับ Waja อ่านจากในโปรแกรม** ไม่ใช่จาก `~/.waja/app/<รุ่น>/` ซึ่งแก้ได้
- **ข้อความใหม่ `note`** จาก `waja` ใช้บอกผู้ใช้ว่าทักษะหรือโมเดลหายไป
- **ยังไม่ทำในช่วงนี้:** ปุ่ม Marketplace, ส่วนแอพ, แถว "ห้อง", คำถามตัวอย่างในภาพ `Agent`, โฟลเดอร์ `skills/` ของเอเจนต์, และ `mcp` ในแชทของเอเจนต์ทุกตัว

## File Structure

| ไฟล์ | หน้าที่ |
|---|---|
| `crates/protocol/src/agents.rs` | ใหม่: รูปร่างของเอเจนต์ที่ `waja` กับจอใช้ร่วมกัน และการตรวจค่า |
| `assets/agents/<id>/{agent.json,AGENT.md}` | ใหม่: หกตัวที่มากับ Waja |
| `crates/ext/src/agents.rs` | ใหม่: เอเจนต์ของแชท และทุก hook ที่บังคับ |
| `crates/ext/src/agents/files.rs` | ใหม่: รายการ อ่าน บันทึก ซ่อน คืนค่า ลบไฟล์ |
| `crates/ext/src/agents/notes.rs` | ใหม่: ความจำของเอเจนต์ |
| `crates/ext/src/gate.rs`, `gate/shell.rs` | แก้: โหมดที่เข้มกว่า, คำสั่ง `waja`, บ้านของ Waja |
| `crates/ext/src/{skills,chat}.rs`, `agent/steps.rs`, `tools.rs`, `tools/memory.rs` | แก้: ถามเอเจนต์ปัจจุบัน |
| `crates/plugins/src/swarm.rs`, `swarm/{plan,relay,kept}.rs`, `pipe.rs` | แก้: ลูกมือคือเอเจนต์ |
| `crates/plugins/src/app/{agents,draft}.rs` | ใหม่: คำสั่งสั้น |
| `ui/crates/app/src/shell/agents.rs` | ใหม่: สภาพของเอเจนต์ในแอพ |
| `ui/crates/app/src/views/agents.rs`, `views/agents/{form,page}.rs` | ใหม่: สามหน้า |
| `ui/crates/app/src/views/{art,studio,crew,dashboard,side,chat}.rs` | แก้: ใช้รายการจริงแทน `PEOPLE` |

## งานก่อนเริ่ม

- [ ] สร้าง branch `claude/agents-phase-1` จาก `main` แล้ว commit เอกสารออกแบบ แผนนี้ และ `docs/design/agents/` เป็น commit แรก: `Design agents, the keeper, the marketplace and rooms` จากนั้นจึงแยก worktree จาก branch นี้ (ไฟล์เหล่านี้ยังไม่อยู่ใน git worktree จึงจะไม่เห็นถ้าไม่ commit ก่อน)

---

### Task 1: Protocol ของเอเจนต์

**Files:**
- Create: `crates/protocol/src/agents.rs`
- Modify: `protocol/waja.schema.json`, `protocol/examples/{from_waja,query}.jsonl`, `crates/protocol/src/{lib,query,team,permissions}.rs`
- Modify (ช่องใหม่ในตัวสร้าง): `crates/plugins/src/{front,app}.rs`, `crates/plugins/src/swarm.rs`, `swarm/kept.rs`, `ui/crates/app/src/chat.rs`, `ui/crates/app/src/views/window_scenes.rs`, test ที่สร้าง `Session`, `ChatItem`, `Agent`, `Member`
- Test: `crates/protocol/tests/all/agents.rs` (เพิ่มใน `main.rs`), `examples.rs` เดิม

**Interfaces — Produces:**

```rust
pub enum Files { Edit, Read }                      // Default = Edit; คำบนสาย "edit" | "read"
pub struct Look { pub face: String, pub color: String }
pub struct ModelChoice { pub id: String, pub effort: String }
pub struct AgentSettings {
    pub name: String, pub job: String, pub look: Look, pub model: ModelChoice,
    pub approve: Option<PermissionMode>,           // None เขียนเป็น ""
    pub files: Files,
    pub skills: Option<Vec<String>>,               // None = ทุกทักษะ เขียนเป็น null
    pub apps: Map<String, Value>, pub memory: bool, pub steps: Option<u64>,
}
pub struct Wrong { pub field: String, pub why: String }        // Display: "name: ..."
impl AgentSettings {
    pub fn read(value: &Value) -> Result<Self, String>;        // ข้ามช่องที่ไม่รู้จัก ใช้กับคำตอบ
    pub fn checked(value: &Value) -> Result<Self, Wrong>;      // ใช้กับไฟล์และฟอร์ม
    pub fn value(&self) -> Value;                              // ทุกช่อง เรียงตามเอกสาร 5.1 ขึ้นต้น "v": 1
}
pub struct AgentItem { pub id: String, pub settings: AgentSettings, pub builtin: bool, pub edited: bool,
    pub hidden: bool, pub waiting: u64, pub broken: Option<String> }
pub struct AgentNote { pub key: String, pub value: String, pub waiting: bool }
pub struct AgentDetail { pub item: AgentItem, pub instructions: String, pub hash: String,
    pub notes: Vec<AgentNote>, pub chats: u64, pub schedules: u64, pub folder: String }
pub struct AgentSave { pub settings: AgentSettings, pub instructions: String, pub hash: Option<String> }
    // read(&Value) -> Result<Self, String>, value(&self) -> Value
pub struct SkillItem { pub name: String, pub title: String, pub description: String }
impl PermissionMode { pub fn stricter(self, other: Self) -> Self }
```

`Query::{Agents(Vec<AgentItem>), Agent(Box<AgentDetail>), Skills(Vec<SkillItem>)}` ในคำว่า `agents`, `agent`, `skills` ช่องของ `AgentItem` กับ `AgentDetail` อยู่ระดับเดียวกันบนสาย (`{"agent":{"id":…,"settings":{…},"builtin":…,"instructions":…}}`) ช่องที่เพิ่ม: `FromWaja::Session.agent`, `FromWaja::Agent.agent`, `Member.agent`, `ChatItem.agent` เป็น `Option<String>` และ `FromWaja::Note { text: String }` ในคำว่า `note`

ขอบเขตที่ `checked` ตรวจ: `v` เป็น 1; ช่องที่ไม่รู้จัก → `Wrong { field: <ชื่อช่อง> }`; `name` ตัดเว้นวรรคหัวท้ายแล้ว 1–40 ตัวอักษร ไม่มี `@`, อักขระควบคุม หรืออักขระมองไม่เห็น; `job` บรรทัดเดียวไม่เกิน 200; `look.*` เป็น `[a-z0-9-]` ไม่เกิน 32; `model.id` ไม่เกิน 200, `effort` ไม่เกิน 32; `approve` เป็น `""`, `acceptEdits`, `default`, `plan` เท่านั้น; `skills` ไม่เกิน 100 ชื่อ แต่ละชื่อไม่มี `/`; `apps` เป็น object ของ object ที่ค่าเป็น `"ask"` หรือ `"off"`; `steps` ตั้งแต่ 1

ลำดับความเข้มของโหมด: `Bypass < Auto < AcceptEdits < Manual < DontAsk < Plan`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** ใน `agents.rs`

```rust
#[test]
fn settings_are_written_whole_and_read_back() {
    let short = AgentSettings::checked(&json!({"v":1,"name":" เลขายอดขาย "})).unwrap();
    assert_eq!(short.name, "เลขายอดขาย");
    assert_eq!((short.files, short.memory, &short.skills, short.approve), (Files::Edit, true, &None, None));
    let whole = short.value();
    let fields: Vec<_> = whole.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(fields, ["v","name","job","look","model","approve","files","skills","apps","memory","steps"]);
    assert_eq!(AgentSettings::checked(&whole).unwrap(), short);
}

#[test]
fn a_wrong_field_is_named() {
    for (field, value) in [
        ("name", json!("")), ("name", json!("ก@ข")), ("name", json!("ก\u{200b}ข")), ("name", json!("ก".repeat(41))),
        ("job", json!("a\nb")), ("approve", json!("auto")), ("approve", json!("bypassPermissions")),
        ("files", json!("all")), ("steps", json!(0)), ("provider", json!("x")), ("v", json!(2)),
        ("apps", json!({"notion":{"move":"allow"}})),
    ] {
        let mut settings = json!({"v":1,"name":"ก"});
        settings[field] = value;
        assert_eq!(AgentSettings::checked(&settings).unwrap_err().field, field, "{settings}");
    }
}

#[test]
fn the_stricter_mode_wins() {
    use PermissionMode::*;
    let order = [Bypass, Auto, AcceptEdits, Manual, DontAsk, Plan];
    for (i, a) in order.into_iter().enumerate() {
        for (j, b) in order.into_iter().enumerate() {
            assert_eq!(a.stricter(b), order[i.max(j)]);
        }
    }
}
```

และ `an_answer_with_a_later_field_is_still_read`: `decode_query` ของ `agents` ที่ `settings` มีช่อง `"later": 1` อ่านได้

- [ ] **Step 2:** `cargo test -p waja-protocol` คาดว่า compile ไม่ผ่านเพราะไม่มี `AgentSettings`
- [ ] **Step 3: แก้ schema แล้วเพิ่มตัวอย่าง** `$defs` ใหม่ `agent_settings`, `agent_item`, `agent_note`, `draft_agent_input`, `draft_agent_output` ตัวอย่างอย่างน้อยหนึ่งบรรทัดต่อคำใหม่ รวม `agents` ที่มีตัวหนึ่งใช้ไม่ได้พร้อมเหตุผล และ `chats` ที่มี `agent`
- [ ] **Step 4: เขียน `agents.rs` และแก้ `decode`/`encode`** ช่อง `Option` ที่เป็น `None` ไม่ถูกเขียน แล้วเติม `agent: None` ในตัวสร้างทุกแห่งของทั้งสอง workspace
- [ ] **Step 5:** รัน gate ทั้งสองชุดและ `cargo build -p waja-protocol --target wasm32-unknown-unknown` คาดว่าผ่าน
- [ ] **Step 6: Commit** `Tell of agents in the protocol`

---

### Task 2: ไฟล์ของเอเจนต์และหกตัวที่มากับ Waja

**Files:**
- Create: `crates/ext/src/agents.rs` (แค่ `pub mod files;`), `crates/ext/src/agents/files.rs`, `assets/agents/{analyst,lead,reviewer,developer,researcher,designer}/{agent.json,AGENT.md}`
- Modify: `crates/ext/src/lib.rs`, `crates/core/src/assets.rs`, `crates/core/tests/all/assets.rs`, รุ่นใน `Cargo.toml`, `ui/Cargo.toml`, lock ทั้งสอง, `docs/waja-harness.md:1`
- Test: `crates/ext/tests/all/agents.rs` (เพิ่มใน `main.rs`)

**Interfaces — Consumes:** `AgentSettings::checked`, `AgentSave` (Task 1) **Produces** (`waja_ext::agents::files`):

```rust
pub const BUILTIN: [&str; 6] = ["analyst", "lead", "reviewer", "developer", "researcher", "designer"];
pub enum Origin { Own, Builtin, Edited }
pub struct Agent { pub id: String, pub settings: AgentSettings, pub instructions: String, pub origin: Origin, pub hash: String }
pub fn valid_id(id: &str) -> bool;                              // [a-z][a-z0-9-]{1,31}
pub fn folder(app: &App, id: &str) -> Result<PathBuf>;          // ผิดรูปแบบ id = Err
pub fn load(app: &App, id: &str) -> Result<Agent>;              // ไม่มี = Error::Lookup, เสีย = Error::Runtime พร้อมเหตุผล
pub fn all(app: &App) -> Vec<(String, Result<Agent>)>;          // BUILTIN ตามลำดับ แล้วของผู้ใช้เรียงตามชื่อ
pub fn hidden(app: &App) -> Result<BTreeSet<String>>;
pub fn set_hidden(app: &App, id: &str, hidden: bool) -> Result<()>;
pub fn save(app: &App, id: Option<&str>, save: &AgentSave) -> Result<Agent>;
pub fn reset(app: &App, id: &str) -> Result<()>;
pub fn remove(app: &App, id: &str) -> Result<()>;
```

กติกาที่ต้องยึด:

- ลำดับของ `BUILTIN` ตรงกับ `ROLES` เดิม เพราะเลขใน `member=` แบบเก่าชี้ตามลำดับนี้
- `AGENT.md` ของหกตัวคือประโยคภาษาอังกฤษใน `ROLES` เดิมคำต่อคำ `name` คือชื่อไทยเดิม `job` คือข้อความใน `studio::PEOPLE` ค่าอื่นเป็นค่า "ไม่ระบุ" ทั้งหมด `look` ตามลำดับ: `rabbit/brick`, `rabbit/blue`, `fox/slate`, `cat/sky`, `bear/violet`, `fox/teal`
- ตัวที่มากับ Waja อ่านจาก `assets::FILES` ไฟล์ใดไฟล์หนึ่งใน `~/.waja/agents/<id>/` บังไฟล์ชื่อเดียวกันทีละไฟล์ มีไฟล์บังอย่างน้อยหนึ่งไฟล์ = `Edited` โฟลเดอร์ที่มีแค่ `memory.json` ยังเป็น `Builtin`
- `hash` คือ sha256 ของ `agent.json` กับ `AGENT.md` ที่มีผลจริง ใส่ความยาวนำหน้าแต่ละส่วน ไม่รวมความจำ เพราะเอเจนต์จดระหว่างที่ฟอร์มเปิดอยู่ได้
- `AGENT.md` ไม่เกิน 32 KB `agent.json` ไม่เกิน 64 KB โฟลเดอร์หรือไฟล์ที่เป็น symlink = ใช้ไม่ได้พร้อมเหตุผล ข้ามชื่อที่ขึ้นต้นด้วย `.`
- id ใหม่: ตัวอักษรหนึ่งตัวตามด้วย `[a-z0-9]` ห้าตัว มีตัวเลขอย่างน้อยหนึ่งตัว สุ่มใหม่เมื่อชน
- ชื่อซ้ำกับตัวอื่นโดยไม่สนตัวพิมพ์ รวมตัวที่ซ่อนอยู่ → `Err("name: another agent has this name")`
- ที่ซ่อนอยู่เก็บใน `~/.waja/agents/hidden.json` เป็น `{"v":1,"ids":[…]}`
- `remove` ย้ายโฟลเดอร์ไป `.gone-<hex>` ก่อนแล้วจึงลบ ตัวที่มากับ Waja ลบไม่ได้

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn the_six_agents_of_waja_are_what_the_roles_were() {
    let t = start(vec![], json!({}), None);
    let all = files::all(&t.app);
    let names: Vec<_> = all.iter().map(|(id, a)| (id.as_str(), a.as_ref().unwrap().settings.name.as_str())).collect();
    assert_eq!(names, [("analyst","นักวิเคราะห์"),("lead","หัวหน้าทีม"),("reviewer","ผู้ตรวจสอบ"),
        ("developer","นักพัฒนา"),("researcher","นักวิจัย"),("designer","นักออกแบบ")]);
    let reviewer = files::load(&t.app, "reviewer").unwrap();
    assert_eq!(reviewer.instructions, "Independently review correctness, risks and tests. Do not modify files.");
    assert!(all.iter().all(|(_, a)| { let s = &a.as_ref().unwrap().settings;
        s.files == Files::Edit && s.skills.is_none() && s.apps.is_empty() && s.approve.is_none() }));
}
```

Test ที่เหลือ (ชื่อบอกสิ่งที่ยืนยัน): `an_agent_needs_only_a_name`, `an_edited_agent_of_waja_hides_the_one_in_the_program_until_it_is_reset` (ความจำอยู่ต่อหลัง `reset`), `a_save_with_an_old_hash_is_refused_and_changes_nothing`, `two_agents_cannot_have_names_that_read_the_same` (ลอง `"Sales"` กับ `" sales "`), `a_broken_file_is_listed_with_its_reason` (JSON เสีย, ช่องไม่รู้จัก, `"v": 2`, symlink, ไม่มี `agent.json`), `a_file_of_a_later_version_is_not_written_over`, `files_are_private` (โหมด `0600`/`0700`), `an_agent_of_waja_cannot_be_deleted_but_hidden`

- [ ] **Step 2:** `cargo test -p waja-ext agents` คาดว่า compile ไม่ผ่าน
- [ ] **Step 3: เขียน `files.rs` และ assets** เพิ่มสิบสองไฟล์ใน `assets::FILES` และให้ `FILES.len()` ใน test เป็น 37
- [ ] **Step 4: ขึ้นรุ่นเป็น `0.2.4`** ตามไฟล์ที่ commit `b98fb63` แตะ ยกเว้น `README.md` ซึ่งพูดถึงรุ่นที่ปล่อยแล้ว แล้วตรึงคู่ใหม่ใน `a_change_of_the_assets_raises_the_version`
- [ ] **Step 5:** รัน gate ทั้งสองชุด คาดว่าผ่าน
- [ ] **Step 6: Commit** `Keep agents as files, and bring the six roles along as agents`

---

### Task 3: แชทที่ผูกกับเอเจนต์ และสิ่งที่มันใช้ได้

**Files:**
- Modify: `crates/ext/src/agents.rs`, `lib.rs` (`agents::PLUGIN` ต่อจาก `context::PLUGIN`), `skills.rs` (`skills()`), `chat.rs`, `agent/steps.rs`, `tools.rs:288`, `tools/javascript/jobs.rs`
- Modify: `crates/plugins/src/pipe.rs` (`front_options`), `front.rs` (`Session.agent`)
- Test: `crates/ext/tests/all/agents.rs`, `crates/plugins/tests/all/pipe.rs`

**Interfaces — Consumes:** `files::{load, Agent}` **Produces** (`waja_ext::agents`):

```rust
pub const PLUGIN: Plugin;                                       // id "agents"
pub fn bind(app: &App, id: &str, within: &[String]) -> Result<()>;
pub fn current(app: &App) -> Result<Option<Rc<Agent>>>;         // None = Waja เอง, Err = ถูกลบหรือไฟล์เสีย
pub fn within(app: &App) -> Result<Vec<Rc<Agent>>>;             // ผู้ที่เรียกลูกมือตัวนี้ จากหัวหน้าลงมา
pub fn reads_only(app: &App) -> Result<bool>;                   // ตัวเองหรือผู้เรียกคนใดเป็น Files::Read
// chat.rs
pub fn make(app: &App, more: Settings) -> Result<String>;       // แชทว่างใหม่บนดิสก์ที่มีช่องเหล่านี้ใน meta
```

- ช่องใน `meta.json`: `"agent": "<id>"` และ `"within": ["<id>", …]` ตัวเลือกของ `pipe 2`: `agent=<id>` กับ `within=<id>,<id>` ซึ่งต้องมากับ `agent=`
- `bind` ปฏิเสธเมื่อแชทมีข้อความแล้วหรือมี `agent` อยู่แล้ว และเมื่อ `load` ไม่สำเร็จ
- อ่านไฟล์ครั้งเดียวต่อ turn: hook `before_async(&agent::TURN, -1000)` ทิ้งค่าเก่าแล้วอ่านใหม่ ถ้า `Err` ให้คืน error นั้น turn จึงไม่เริ่มและข้อความไม่เข้าบทสนทนา (ไม่เรียก `agent::hear` แบบ `swarm::setup` เพราะมันสร้าง `SECTIONS` ซึ่งล้มด้วยเหตุเดียวกัน) hook ของ `LIST_TOOLS` และ `SECTIONS` ส่ง `Err` ต่อเช่นกัน **ห้ามถอยไปใช้สิทธิ์ของ Waja** นอก turn `current` อ่านเองถ้ายังไม่มีค่า
- Error: `The agent <id> of this chat is gone. Run waja chat release <แชท> to go on with Waja` และ `The agent <id> cannot be used: <เหตุผล>`
- ส่วน `agent` ใน `SECTIONS`: `You are "<name>", an agent of Waja. Your job: <job>\n\n<AGENT.md>` ไม่มี `job` ให้ตัดประโยคที่สอง
- กรอง `LIST_TOOLS` ที่ลำดับ `i32::MAX`: มีเอเจนต์ → ไม่มี `mcp`; `reads_only` → เหลือเฉพาะ `tools::plan_reader`, ของแท้ตาม `tools::builtin` ในชื่อ `read_output`, `todo`, `skill`, `reference`, `websearch`, `memory` และชื่อ `ask_user`, `delegate`, `delegate_many` คำอธิบายของ `execute` ไม่บอกชื่อเซิร์ฟเวอร์ MCP เมื่อมีเอเจนต์
- `skills::skills(app)` คืนเฉพาะที่เอเจนต์ใช้ได้ ดัชนีใน prompt กับเครื่องมือ `skill` จึงตรงกัน
- จำนวนขั้น: บทบาทจาก `/role` > `steps` ของเอเจนต์ > config
- งาน JavaScript ที่ค้าง: `policy` ใน `tools/javascript/jobs.rs` ทั้งสี่แห่งใช้ `gate::argument` ต่อด้วย hash ของเอเจนต์และของ `within` งานที่เริ่มก่อนสิทธิ์ถูกแก้จึงทำต่อไม่ได้ แชทที่ไม่มีเอเจนต์ได้ข้อความเดิมทุกตัวอักษร
- `before(&chat::CHANGE)`: `id` ว่างและแชทนี้มี `agent` → สร้างด้วย `chat::make` ที่ถือ `agent` เดิม แล้วใส่ `id` นั้น

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** เพิ่ม helper `agent(t, id, json!({…}))` ใน `support.rs` ที่เขียน `agent.json` ลงบ้านของ test

```rust
#[test]
fn an_agent_that_reads_has_no_way_to_change_anything() {
    let t = start(vec![chat_tool_calls(&[("c", "terminal", r#"{"command":"touch made"}"#)]), chat_text("ok")], json!({}), None);
    agent(&t, "reads", json!({"v":1,"name":"อ่าน","files":"read"}));
    run(async {
        agents::bind(&t.app, "reads", &[]).unwrap();
        let names: BTreeSet<_> = tools::list_tools(&t.app).unwrap().into_iter().map(|t| t.name).collect();
        for gone in ["terminal","write","edit","patch","execute","revert","session","mcp","fetch","wait"] {
            assert!(!names.contains(gone), "{gone}");
        }
        assert!(names.is_superset(&["read","glob","grep","read_output","memory"].map(String::from).into()));
        agent::turn(&t.app, "ทำไฟล์").await.unwrap();
    });
    let sent = t.model.requests()[1].body.clone().unwrap()["messages"].to_string();
    assert!(sent.contains("Unknown tool") && !t.app.cwd().join("made").exists());
}
```

Test ที่เหลือ: `a_worker_gets_no_more_than_those_who_called_it` (`bind(app, "edits", &["reads".into()])` แล้วไม่มี `write`), `an_agent_sees_only_its_skills_in_the_prompt_and_in_the_tool`, `the_instructions_stand_in_the_prompt_and_a_change_is_told_with_the_next_message`, `a_turn_keeps_what_it_began_with` (แก้ไฟล์กลาง turn ผ่านเครื่องมือของ test), `a_chat_whose_agent_is_gone_or_broken_begins_no_turn` (ไม่มีคำขอถึงโมเดล และแชทยังอ่านได้), `a_chat_with_messages_takes_no_agent`, `a_cleared_chat_stays_with_its_agent`, `a_script_from_before_a_change_of_the_agent_does_not_go_on`, `steps_of_an_agent_count_ahead_of_the_config` และใน `pipe.rs`: `pipe_opens_a_chat_of_an_agent_and_says_so` (`Session.agent == Some("reads")` และ `meta.json` มี `agent`)

- [ ] **Step 2:** `cargo test -p waja-ext agents && cargo test -p waja-plugins pipe` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนตามกติกาข้างบน** ลำดับ `MODULES` ถูกตรึงใน `crates/cli/tests/all/table.rs` ให้เพิ่ม `agents` ก่อน `skills`
- [ ] **Step 4:** รัน gate คาดว่าผ่าน
- [ ] **Step 5: Commit** `Bind a chat to an agent and give it only what the agent may use`

---

### Task 4: ด่านกับเอเจนต์

**Files:**
- Modify: `crates/ext/src/gate.rs`, `gate/shell.rs`, `agents.rs`
- Test: `crates/ext/tests/all/gate/agents.rs` (เพิ่มใน `gate.rs`)

**Interfaces — Consumes:** `PermissionMode::stricter`, `agents::{current, within}` **Produces:** `pub(crate) fn gate::narrow(app: &App, modes: &[PermissionMode])`; `gate::argument` คืนนโยบายที่เข้มแล้ว

- `gate::State` เก็บนโยบายที่ host ให้มาแยกไว้ `narrow` คำนวณ `permissions` ใหม่จากค่านั้นทุกครั้ง: โหมด = ที่เข้มที่สุดของ host กับ `modes` ช่องอื่นคงเดิม `modes` ว่าง = คืนค่าของ host hook ของ Task 3 เรียก `narrow` ด้วย `approve` ของเอเจนต์และของทุกตัวใน `within` ก่อน turn เริ่ม
- host แบบเก่าที่มีแค่ `Approve` (ไม่มี `Permissions`) และ `modes` ไม่ว่าง: ใช้ `Permissions { mode: Manual.stricter(…), always_ask: approve == All, ..Default::default() }`
- ด่านที่ปิดอยู่ (`approve` เป็น `None` คือเทอร์มินัล) ยังปิดต่อ
- `set_turn_access` ทำงานตามโหมดที่เข้มแล้ว จึงเปิด Full access ให้เอเจนต์ที่ตั้ง `approve` ไม่ได้
- `shell::critical`: ชื่อ `waja` เป็น `Critical` เว้นแต่คำแรกหลังชื่อคือ `query` หรือสองคำแรกคือ `keeper status` `gate::reason` คืน `Critical` ด้วยเงื่อนไขเดียวกัน เพื่อให้ host แบบเก่าที่ตอบ "จนจบงานนี้" ไม่ข้าม
- ส่ง `app.home()` เข้า `shell::inspect`, `shell::beyond`, `path_check`: path ที่อยู่ใต้บ้านของ Waja และไม่ได้อยู่ใต้โฟลเดอร์งานที่อยู่ในบ้านนั้นเอง (สำเนาของลูกมือ) เป็น `Critical`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
/// 0 รันเลย, 1 ถาม, 2 ไม่ให้
fn outcome(mode: PermissionMode, approve: Option<PermissionMode>, tool: &str, args: Value) -> u8 { … }

#[test]
fn the_stricter_of_chat_and_agent_decides_for_every_pair() {
    let calls = [("write", json!({"path":"a.txt","content":"x"})), ("read", json!({"path":"have.txt"})),
        ("terminal", json!({"command":"mkdir made"})), ("terminal", json!({"command":"make test"})),
        ("terminal", json!({"command":"rm have.txt"})), ("terminal", json!({"command":"git status"}))];
    for mode in PermissionMode::ALL {
        for approve in [PermissionMode::AcceptEdits, PermissionMode::Manual, PermissionMode::Plan] {
            for (tool, args) in &calls {
                let (chat, own) = (outcome(mode, None, tool, args.clone()), outcome(approve, None, tool, args.clone()));
                assert_eq!(outcome(mode, Some(approve), tool, args.clone()), chat.max(own), "{mode:?} {approve:?} {args}");
            }
        }
    }
}
```

`outcome` เปิด `World` ใหม่ทุกครั้ง ผูกเอเจนต์ที่มี `approve` นั้น นับว่า `ASK` ถูกเรียกหรือไม่ และดู `ToolResult.prevented`

Test ที่เหลือ: `a_command_of_waja_is_critical_but_for_what_it_only_reads` (ตาราง: `waja agent save`, `/usr/local/bin/waja agent save`, `waja --isolated agent save`, `waja resume k3j9x0a1bc schedule daily 09:00 x`, `cd . && waja chat release x` เป็น `Critical`; `waja query agents`, `waja keeper status` ไม่เป็น), `an_allowance_for_the_task_does_not_cover_a_command_of_waja` (ทั้ง host ใหม่และเก่า), `the_agents_folder_is_critical_in_a_home_of_any_name` (`Boot.home` = `<tmp>/data/w` ลองทั้ง `write` และ `echo x > <บ้าน>/agents/a/agent.json`), `a_worker_in_its_copy_below_the_home_still_edits`, `a_terminal_session_is_not_asked_whatever_the_agent_says`, `full_access_for_a_task_is_not_given_to_a_stricter_agent`

- [ ] **Step 2:** `cargo test -p waja-ext gate` คาดว่าไม่ผ่านเฉพาะ test ใหม่
- [ ] **Step 3: เขียนตามกติกาข้างบน**
- [ ] **Step 4:** รัน gate คาดว่าผ่าน รวม test เดิมของด่านทุกตัวโดยไม่แก้ความคาดหวัง
- [ ] **Step 5: Commit** `Let the stricter of the chat and its agent decide, and guard the commands of Waja`

---

### Task 5: โมเดลของเอเจนต์ และการบอกว่าอะไรหายไป

**Files:**
- Modify: `crates/ext/src/agents.rs`, `crates/ext/src/llm/discovery.rs`, `crates/plugins/src/front.rs`
- Test: `crates/ext/tests/all/agents.rs`, `crates/plugins/tests/all/front.rs`

**Interfaces — Produces:**

```rust
pub const TOLD: Point<String, ()>;                              // "extensions.agents.told" ค่าเดิมเขียนด้วย ui::write
pub fn tell_once(app: &App, key: &str, text: &str) -> Result<()>;   // จำใน meta "agent_told"
pub(crate) async fn llm::discovery::lacks(app: &App, p: &Provider, model: &str) -> bool;
```

- `after(&llm::CURRENT, 0)`: ใส่ `model.id` และ `reasoning_effort` (เฉพาะ `provider.api == "chat"`) ตัวเลือกในช่องพิมพ์ของ `turns.rs` อยู่ลำดับ `LAST` จึงชนะอยู่แล้ว ไม่ต้องแก้
- `lacks` เรียก `resolve` แล้วเป็นจริงเฉพาะเมื่อรู้รายชื่อโมเดลและไม่มีชื่อนี้ ผู้ให้บริการที่ไม่บอกรายชื่อ = ใช้ตามที่ตั้ง แล้วให้ error ของผู้ให้บริการบอกเอง ตรวจใน hook ก่อน turn
- `front` hook `before(&agents::TOLD)` ส่ง `FromWaja::Note` เมื่อมีหน้าจอ
- ข้อความ: `The model <id> of this agent is not there any more. The main model answers.` และ `The skill <name> of this agent is not there any more.` บอกครั้งเดียวต่อแชทต่อชื่อ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `the_model_of_an_agent_is_asked_and_the_one_picked_for_the_chat_wins` (ดู `body["model"]` และ `reasoning_effort` ของคำขอ), `a_model_that_is_gone_gives_way_to_the_main_one_and_is_told_once` (LiteLLM ที่ตอบ `/model/info` โดยไม่มีชื่อนั้น สอง turn มี `Note` เดียว), `an_unknown_list_of_models_changes_nothing`, `a_skill_that_is_gone_is_told_once_and_the_turn_goes_on`
- [ ] **Step 2:** รัน test ใหม่ คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนตามกติกาข้างบน**
- [ ] **Step 4:** รัน gate คาดว่าผ่าน
- [ ] **Step 5: Commit** `Answer with the model of the agent, and tell once what it lacks`

---

### Task 6: ความจำของเอเจนต์

**Files:**
- Create: `crates/ext/src/agents/notes.rs`
- Modify: `crates/ext/src/agents.rs`, `tools/memory.rs`, `tools.rs` (schema ของ `memory`), `gate.rs` (แขนของ `"memory"`)
- Test: `crates/ext/tests/all/agents.rs`

**Interfaces — Produces** (`waja_ext::agents::notes`):

```rust
pub fn all(app: &App, id: &str) -> Result<Vec<AgentNote>>;       // รอยืนยันก่อน แล้วเรียงตาม key
pub fn propose(app: &App, id: &str, key: &str, value: &str) -> Result<()>;   // รอยืนยัน
pub fn write(app: &App, id: &str, key: Option<&str>, value: &str) -> Result<()>;  // ของผู้ใช้ ยืนยันทันที
pub fn keep(app: &App, id: &str, key: &str) -> Result<()>;
pub fn forget(app: &App, id: &str, key: &str, kept: bool) -> Result<()>;    // kept = ลบข้อที่ยืนยันแล้วได้
```

- `memory.json`: `{"v":1,"kept":{key:value},"waiting":{key:value}}` ทั้งไฟล์ไม่เกิน 8,192 ไบต์ `waiting` ไม่เกิน 20 ข้อ เกินแล้วตอบ `The memory of this agent has 20 notes that wait for the user. Do not add more.` ข้อที่รอมี key ซ้ำกับข้อที่ยืนยันแล้วได้ และแทนที่เมื่อผู้ใช้ยืนยัน
- กฎของ key ค่า และคำต้องห้ามใช้ชุดเดียวกับ `memory::run` เดิม (แยกเป็นฟังก์ชันร่วม) `write` ที่ไม่มี key ใช้ `note-<สุ่ม 6 ตัว>`
- เครื่องมือ `memory` มีค่า `agent` ใน `scope` เฉพาะเมื่อแชทมีเอเจนต์ที่ `memory: true` เรียกด้วย `scope: agent` ตอนอื่นเป็น error `set` = `propose` แล้วตอบว่า `Noted. The user decides whether it is kept.` `forget` ได้เฉพาะข้อที่รอ
- ด่าน: `memory` ที่ `scope` เป็น `agent` ไม่ถาม ขอบเขตอื่นใช้กติกาเดิม
- ส่วน `agent_memory` ใน `SECTIONS` มีเฉพาะข้อที่ยืนยันแล้ว ใช้คำนำและการ escape เดียวกับ `project_memory` ลูกมือของทีมเห็นส่วนนี้ด้วย แต่ไม่มีเครื่องมือ `memory` ตามเดิม

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_note_of_the_agent_waits_until_the_user_keeps_it() {
    let t = start(vec![], json!({}), None);
    agent(&t, "sales", json!({"v":1,"name":"ขาย"}));
    agent(&t, "other", json!({"v":1,"name":"อื่น"}));
    agents::bind(&t.app, "sales", &[]).unwrap();
    notes::propose(&t.app, "sales", "closing", "สาขาบางนาปิดยอดวันที่ 28").unwrap();
    let told = || agent::sections(&t.app).unwrap().into_iter().find(|(n, _)| n == "agent_memory");
    assert_eq!(told(), None);
    notes::keep(&t.app, "sales", "closing").unwrap();
    assert!(told().unwrap().1.contains("สาขาบางนา"));
    assert!(notes::all(&t.app, "other").unwrap().is_empty());
    assert!(notes::forget(&t.app, "sales", "closing", false).is_err(), "only the user takes back what they kept");
}
```

Test ที่เหลือ: `the_tool_proposes_without_a_question` (โหมด `default` ไม่เรียก `ASK`), `the_twenty_first_note_is_refused`, `an_agent_without_memory_neither_sees_nor_writes_it`, `a_worker_reads_the_kept_notes_and_has_no_tool`, `a_secret_is_no_note`, `notes_of_the_project_ask_as_before`

- [ ] **Step 2:** `cargo test -p waja-ext agents` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียน `notes.rs` และต่อกับเครื่องมือ**
- [ ] **Step 4:** รัน gate คาดว่าผ่าน
- [ ] **Step 5: Commit** `Give each agent a memory that waits for the user`

---

### Task 7: Swarm ใช้เอเจนต์

**Files:**
- Modify: `crates/plugins/src/swarm.rs`, `swarm/{plan,relay,kept,land}.rs`, `pipe.rs`
- Test: test ใน `swarm/plan.rs`, `crates/cli/tests/all/binary.rs`

**Interfaces — Consumes:** `files::{all, BUILTIN}`, `agents::{bind, current}`, `gate::argument` **Produces:**

```rust
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Hand { pub id: String, pub name: String, pub job: String, pub model: ModelChoice }
pub(crate) fn hands(app: &App) -> Vec<Hand>;                     // เอเจนต์ที่ใช้ได้ทุกตัว รวมตัวที่ซ่อน
pub fn plan::parse<'a>(text: &'a str, hands: &[Hand]) -> Result<Option<Plan<'a>>>;   // Plan.roles: Vec<Hand>
pub(crate) fn mark_worker(app: &App, given: &str) -> Result<()>;  // "<แชท>[:<เลขเดิม>|:<id>,<id>]"
```

- คำในหัวข้อความ: ชื่อไทยเดิมหกคำ → id ตามตาราง, นอกนั้นแปลงเป็นตัวพิมพ์เล็กแล้วต้องเป็น id ที่ใช้ได้ (`Analyst` จึงตรงกับ `analyst`) ข้อความ error เดิม กฎ "มีมากกว่าหนึ่งคนแล้วตัดหัวหน้าทีมออก" ใช้ id `lead`
- ท้าย `member=` ที่เป็นตัวเลขล้วน = เลขแบบเดิมตามลำดับ `BUILTIN` นอกนั้นเป็น id คั่นด้วยจุลภาค
- `enum` ของช่อง `agent` ในเครื่องมือ `delegate` ยังเป็น**ชื่อ** คำอธิบายเครื่องมือต่อท้ายด้วยบรรทัด `<name>: <job>` ของแต่ละคน
- ลูกมือเปิดด้วย `--isolated pipe 2 member=<แชท>[:<id,…>] agent=<id> [within=<id,…>] <นโยบาย>` `within` = เอเจนต์ของแชทหัวหน้า (ถ้ามี) ต่อด้วยทุกตัวที่เรียกต่อกันมา ไม่ซ้ำ
- ประโยคแรกของงานเหลือ `You are the team's <name>. Work independently…` ประโยคหน้าที่เดิมมาจากส่วน `agent` แทน
- เอเจนต์ที่ตั้ง `model.id` หรือ `effort` เอง: ตัด `compose.inference.model` และ `effort` ของหัวหน้าทีมออกก่อนส่ง
- `FromWaja::Agent.agent` (เฉพาะ `phase: start`) และ `Member.agent` คือ id `role` ยังเป็นชื่อ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** ใน `plan.rs`: test เดิมสองตัวใช้ `hands` ของหกตัวเดิมและเทียบชื่อเดิม (ค่าที่คาดหวังไม่เปลี่ยน) เพิ่ม `an_id_of_any_agent_joins_a_team` และ `the_old_digits_of_a_member_are_the_six_roles` (`"abc:03"` → `analyst`, `developer`) ใน `binary.rs` เพิ่ม:

```rust
#[test]
fn a_worker_is_held_to_its_agent_and_to_the_one_that_called_it() {
    // เอเจนต์ "reads" (files: read) เป็นเจ้าของแชทหัวหน้าทีม ทีมคือ developer (files: edit)
    // โมเดลของลูกมือเรียก write แล้วตอบ
    // ยืนยัน: ผลของ write คือ "Unknown tool", ไม่มีไฟล์, meta ของลูกมือมี agent "developer" และ within ["reads"]
}
```

และ `the_model_of_a_worker_wins_over_the_one_of_the_leader` (ดู `model` ในคำขอที่ `scripted` ได้รับ), `a_kept_team_of_an_old_chat_goes_on` (`meta.team` = `@ทีม อัตโนมัติ นักวิจัย agents=1 depth=3 budget=4 worktree=shared`)

- [ ] **Step 2:** `cargo test -p waja-plugins plan && cargo test -p waja-cli worker` คาดว่าไม่ผ่าน
- [ ] **Step 3: เอา `ROLES` ออกแล้วเขียนตามกติกาข้างบน**
- [ ] **Step 4:** รัน gate คาดว่าผ่าน **test เดิมของ Swarm ใน `binary.rs` ผ่านโดยไม่แก้บรรทัดใด** (`git diff` ของไฟล์มีแต่บรรทัดเพิ่ม)
- [ ] **Step 5: Commit** `Send out agents as the workers of a team`

---

### Task 8: คำสั่งสั้น

**Files:**
- Create: `crates/plugins/src/app/agents.rs`, `crates/plugins/src/app/draft.rs`
- Modify: `crates/plugins/src/app.rs`
- Test: `crates/plugins/tests/all/app.rs`

**Interfaces — Consumes:** `files::*`, `notes::*`, `skills::discover`, `session::lock`, `chat::{stored, write_meta}` **Produces** (บรรทัดคำสั่งที่จอใช้):

| คำสั่ง | stdin | ตอบ |
|---|---|---|
| `query agents` / `query agent <id>` / `query skills` | — | `agents` / `agent` / `skills` |
| `query draft-agent` | `{"name":…,"job":…}` | `{"instructions":"…"}` |
| `agent save [<id>]` | `AgentSave` หนึ่งบรรทัด | `agent` ที่บันทึกแล้ว |
| `agent delete\|reset\|hide\|show <id>` | — | `ok` |
| `agent keep\|forget <id> <key>` | — | `ok` |
| `agent remember <id>` | `{"key"?:…,"value":…}` | `ok` |
| `chat release <id>` | — | `ok` |

- คำสั่งที่อ่าน stdin ปฏิเสธเมื่อเป็นเทอร์มินัลหรือช่องถูกใช้อยู่ แบบเดียวกับ `query title`
- `query agents` ไม่ล้มเพราะไฟล์เสียหนึ่งตัว: ตัวนั้นได้ `broken` และ `settings` ที่มีแค่ชื่อเท่ากับ id `query agent` ของตัวที่เสียก็ตอบได้ พร้อมคำสั่งเท่าที่อ่านได้
- `query skills` ใช้ `allowed_skills` ของ config และไม่กรองด้วยเอเจนต์ `query chats` ใส่ `agent` จาก meta
- `chats` และ `schedules` ใน `AgentDetail` นับจาก meta ของแชทที่ไม่มี `parent_chat`
- `agent delete`: ล็อกแชททุกใบของเอเจนต์ให้ได้ก่อน ใบใดเปิดอยู่ → `Err("The chat <id> of this agent is open. Close it first")` โดยยังไม่แก้อะไร จากนั้นเอา `schedules` ออกจาก meta ทุกใบ แล้วจึง `files::remove`
- `chat release`: ทำได้เฉพาะแชทที่เอเจนต์ถูกลบหรือไฟล์ใช้ไม่ได้ เอา `agent`, `within`, `agent_told` ออก ส่วนข้อความเดิมไม่แตะ `agent::renew` จะบอกโมเดลเองว่าส่วน `agent` หายไป
- `draft.rs` ทำแบบ `title.rs`: ไม่มีเครื่องมือ ไม่สร้างแชท ตัดผลที่ 32 KB กฎใน prompt: เขียนคำสั่งให้เอเจนต์ในภาษาของหน้าที่ที่ได้มา 3–8 ประโยค บอกว่าทำอะไร ส่งผลแบบไหน และเมื่อข้อมูลขาดให้บอก ห้ามอ้างเครื่องมือหรือสิทธิ์

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn deleting_an_agent_leaves_its_chats_to_be_read_and_nothing_to_run() {
    let world = World::new();
    // บันทึกเอเจนต์ผ่าน `agent save`, แชท "a1" มี agent นี้และ schedules หนึ่งข้อ
    // ลบ แล้ว: `query chat a1` ยังตอบ, meta ไม่มี "schedules" แต่ยังมี "agent", โฟลเดอร์เอเจนต์ไม่อยู่
    // ส่งข้อความเข้า a1: turn ล้มด้วย "is gone" และไม่มีคำขอถึงโมเดล
    // `chat release a1` แล้วส่งใหม่: โมเดลตอบ
}
```

Test ที่เหลือ: `an_agent_is_saved_read_and_saved_again` (hash เก่าถูกปฏิเสธ), `a_broken_agent_does_not_hide_the_others`, `an_open_chat_keeps_its_agent_from_being_deleted` (ถือล็อกไว้: `schedules` และโฟลเดอร์อยู่ครบ), `a_chat_whose_agent_is_there_is_not_released`, `notes_are_kept_forgotten_and_written_by_commands`, `skills_are_listed_for_the_form`, `a_draft_is_one_request_without_tools_and_saves_nothing`, `chats_say_whose_they_are` ทุกคำตอบผ่าน `check(&schema, …)`

- [ ] **Step 2:** `cargo test -p waja-plugins app` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนสองโมดูลและต่อเข้า `app.rs`** (`USAGE`, `CHAT_USAGE` และคำอธิบายคำสั่งด้วย)
- [ ] **Step 4:** รัน gate คาดว่าผ่าน
- [ ] **Step 5: Commit** `Read, keep and delete agents with short commands`

---

### Task 9: สภาพของเอเจนต์ในแอพ

**Files:**
- Create: `ui/crates/app/src/shell/agents.rs`
- Modify: `ui/crates/app/src/{port,event,shell,chat}.rs`, `shell/{commands,fields}.rs`, `ui/apps/desktop/src/process.rs`, `ui/apps/web/src/` เท่าที่ compiler บอก
- Test: `ui/crates/app/tests/all/agents.rs` (เพิ่มใน `main.rs`), `ui/apps/desktop/tests/all/process.rs`

**Interfaces — Consumes:** คำสั่งใน Task 8 **Produces:**

```rust
// port.rs
pub struct Open { …, pub agent: Option<String> }                 // ส่งเฉพาะแชทใหม่: "agent=<id>" ก่อนนโยบาย
pub enum AgentOrder { Delete, Reset, Hide, Show, Keep(String), Forget(String), Remember(String) }
Call::SaveAgent { id: Option<String>, save: AgentSave }
Call::Agent { id: String, what: AgentOrder }
Call::Release { chat: String }
// event.rs
Action::{LoadAgents, LoadAgent { id: String }, SaveAgent { id: Option<String>, save: AgentSave },
    OrderAgent { id: String, what: AgentOrder }, Release { chat: String }, NewAgentChat { agent: String }}
// shell/agents.rs, impl Shell
pub fn agents(&self) -> Option<&[AgentItem]>;                    // None จนกว่า waja ตอบครั้งแรก
pub fn agent(&self, id: &str) -> Option<&AgentItem>;
pub fn agent_detail(&self, id: &str) -> Option<&AgentDetail>;
pub fn saving_agent(&self) -> bool;
pub fn agent_note(&self) -> Option<&str>;                        // เหตุผลที่คำสั่งล่าสุดไม่สำเร็จ
pub fn skills(&self) -> &[SkillItem];
// shell.rs
Closed::{AgentGone, AgentBroken}
// chat.rs
pub agent: Option<String>
```

- ถาม `query agents` ตอน `Event::Started` และหลังทุกคำสั่งที่เปลี่ยนเอเจนต์ ถาม `query agent` และ `query skills` เมื่อ `LoadAgent` คำตอบเก่าไม่นับ แบบ `Calls::ask`
- `Chat.agent` มาจาก `NewAgentChat`, `Session.agent` หรือ `ChatItem.agent` `begin` ใช้แชทว่างเดิมได้เฉพาะเมื่อเอเจนต์ตรงกัน
- `closed()`: รายการมาแล้วและไม่มี id นี้ = `AgentGone`, มีแต่ `broken` = `AgentBroken` รายการยังไม่มา = ไม่ปิด
- `Delete` ของเอเจนต์ที่มีแชทกำลังทำงาน: ไม่ทำ และ `agent_note` = `หยุดงานของเอเจนต์นี้ก่อนลบ` แชทที่ว่างถูกปิดก่อน รอ `Gone` ครบแล้วจึงเรียก `agent delete` แบบ `advance_move`
- `FromWaja::Note` ตั้ง `chat.note`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `the_app_asks_for_the_agents_when_it_starts`, `a_chat_of_an_agent_opens_with_it_once` (`Open.agent` เป็น `Some` สำหรับแชทใหม่ เป็น `None` เมื่อ `chat` เป็น `Some`), `an_empty_chat_of_another_agent_is_not_taken`, `a_chat_whose_agent_is_gone_takes_no_text_until_released`, `deleting_waits_for_the_programs_of_its_chats`, `deleting_is_refused_while_a_chat_works`, `a_failed_save_leaves_a_note` และใน `process.rs`: `an_agent_is_saved_over_the_input` (args เป็น `agent save x1y2z3` และ JSON อยู่ใน stdin เท่านั้น), เพิ่มแถว `agent=x1y2z3` ใน `a_chat_is_opened_with_its_options_in_its_folder`
- [ ] **Step 2:** `cd ui && cargo test -p waja-app agents` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนตามกติกาข้างบน**
- [ ] **Step 4:** รัน gate ทั้งสองชุด คาดว่าผ่าน
- [ ] **Step 5: Commit** `Know the agents in the app, and open chats with them`

---

### Task 10: หน้า "เอเจนต์" และรูปของเอเจนต์ทุกที่

**Files:**
- Create: `ui/crates/app/src/views/agents.rs`
- Modify: `views/{mod,art,studio,crew,dashboard,side,chat,composer,window,window_scenes}.rs`, `crew/office.rs` (ให้ `heads()` ใช้ร่วม), `swarm.rs`, `items.rs`, `language.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/agents.rs`

**Interfaces — Produces:**

```rust
// art.rs
pub const FACES_OF: [&str; 4] = ["rabbit", "cat", "bear", "fox"];          // ลำดับใน heads.webp ช่องละ 96×96
pub const TINTS: [(&str, u32); 8] = [("brick",0xc4574f),("orange",0xd9823b),("leaf",0x4f9a5b),("teal",0x2f9c95),
    ("sky",0x3f8fd0),("blue",0x4a6fd6),("violet",0x7d63c9),("slate",0x6f7a88)];
pub fn agent(s: &Screen, id: &str, look: &Look, size: f32) -> El;           // ค่าที่ไม่รู้จัก: เลือกจาก id เสมอเหมือนเดิม
// agents.rs
pub fn page(s: &Screen, on: &Ground, width: f32) -> El;                     // View::Agents
pub(super) fn who<'a>(s: &'a Screen, agent: Option<&str>, role: &'a str) -> (&'a str, Look);   // ชื่อที่แสดง กับ look
// swarm.rs
Worker.agent: Option<String>
```

- หน้าเป็นไปตามภาพ `Main` ยกเว้นปุ่ม Marketplace จำนวนแอพและห้อง: แถว "Waja ตัวหลัก" (กดแล้วแชทใหม่), "เอเจนต์ของคุณ" ทุกตัวที่ไม่ซ่อน (กดแถวไปหน้าของตัวนั้น ปุ่ม "แชท" เรียก `NewAgentChat`), บรรทัดสาม `<n> ทักษะ` หรือ `ทุกทักษะ` ต่อด้วย `อ่านอย่างเดียว`, สภาพจากแชทที่เปิดอยู่ (`กำลังทำงาน`, `รอคุณอนุมัติ <n> เรื่อง`, `ว่าง`), "ทีม" สองชุดเดิม และ "ที่ซ่อนไว้ <n>" พับอยู่ท้ายหน้า ตัวที่ `broken` แสดงเหตุผลและไม่มีปุ่มแชท รายการยังไม่มา = โครงว่าง ถามไม่สำเร็จ = เหตุผลกับปุ่มลองใหม่
- `studio`: `members: Vec<String>` เป็น id หน้าจัดทีมแสดงทุกตัวที่ใช้ได้ ข้อความในช่องพิมพ์เขียน id (`@ทีม อัตโนมัติ developer reviewer agents=…`) `TEAMS` ใช้ id แถวสมาชิกเหนือช่องพิมพ์รู้จักทั้ง id และชื่อเดิม
- `crew`, `dashboard`: รูปและชื่อมาจาก `who` แชทเก่าที่ไม่มี `agent` ใช้ชื่อเดิมหาตัวที่มากับ Waja `PEOPLE` เหลือใช้แค่เป็นตารางนี้
- เมนูข้างแสดงรูป 16 จุดหน้าแชทของเอเจนต์ หัวแชทแสดงชื่อกับหน้าที่ ช่องเลือกโมเดลแสดงโมเดลของเอเจนต์เมื่อผู้ใช้ยังไม่เลือก เมนูโหมดบอก `เอเจนต์นี้ตั้งไว้เข้มกว่า: <โหมด>` เมื่อ `approve` เข้มกว่าโหมดของแชท
- `Closed::AgentGone` แทนช่องพิมพ์ด้วย `เอเจนต์ของแชทนี้ถูกลบแล้ว` และปุ่ม `คุยต่อกับ Waja` พร้อมบรรทัด `Waja อาจทำได้มากกว่าเอเจนต์ตัวเดิม` `AgentBroken` แสดงเหตุผลและปุ่มไปแก้ไข

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `the_page_lists_the_agents_that_waja_told`, `the_button_of_an_agent_begins_a_chat_with_it`, `a_team_is_written_with_ids_and_shown_with_faces`, `an_old_team_keeps_its_faces` (สมาชิกไม่มี `agent`, `role` เป็น `นักวิจัย`), `a_chat_of_an_agent_shows_its_name_and_its_model`, `a_chat_without_its_agent_offers_to_go_on_with_waja`, `a_broken_agent_says_why_and_cannot_be_chatted_with`, `the_page_is_used_with_the_keyboard_alone`
- [ ] **Step 2:** `cd ui && cargo test -p waja-app agents` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนหน้าและเปลี่ยนที่ใช้ `PEOPLE`** test เดิมที่คาดชื่อบทบาทในข้อความร่างของทีมเปลี่ยนเป็น id ได้ นอกนั้นคงเดิม
- [ ] **Step 4: เพิ่มฉาก** `window-agents` (แทนของเดิม), `window-agents-360`, `window-agents-none`, `window-agent-gone` แล้วรัน `ui/scripts/shots.sh` ดูภาพมืดและสว่างเทียบกับ `docs/design/agents/Main.webp`
- [ ] **Step 5:** รัน gate ของ `ui/` คาดว่าผ่าน
- [ ] **Step 6: Commit** `Show the agents of the user with their faces`

---

### Task 11: ฟอร์มสร้างและแก้ไข

**Files:**
- Create: `ui/crates/app/src/views/agents/form.rs`
- Modify: `ui/crates/app/src/port.rs` (`draft_agent`), `views/{studio,window,window_scenes,sure}.rs`, `ui/apps/desktop/src/{process,overlay}.rs` (ข้าง `title`), `language.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/agents.rs`, `ui/apps/desktop/tests/all/process.rs`

**Interfaces — Produces:**

```rust
pub struct Form { /* id, hash, settings: AgentSettings, ช่องพิมพ์, wrong: Option<Wrong>, saving, drafting, before */ }
impl Screen {
    pub(super) fn begin_agent(&mut self, like: Option<&str>, tx: &mut Tx);  // สร้าง หรือทำสำเนาของตัวนั้น
    pub(super) fn edit_agent(&mut self, id: &str, tx: &mut Tx);
    pub(super) fn leave_agent_form(&mut self, tx: &mut Tx);
    pub fn agent_drafted(&mut self, result: Result<String, String>);
}
// port.rs และ Host: fn draft_agent(&self, cwd: &str, name: &str, job: &str, done: Done) -> bool { false }
```

- หน้าเป็นไปตามภาพ `Create` ยกเว้นส่วนแอพ หัวข้อ `สร้างเอเจนต์` / `แก้ไข <ชื่อ>` แถบ "เริ่มจาก" มีเฉพาะตอนสร้าง กดแล้วเติมค่าจาก `query agent` ของตัวนั้นโดยเว้นชื่อ ไม่เอา hash และความจำ
- ขวา: โมเดล (`ค่าหลัก` หรือรายการจาก `query models` กับ effort), ทักษะ (`ทุกทักษะ` หรือเลือกทีละข้อ), `แก้ไฟล์และรันคำสั่ง` พร้อมข้อความใต้สวิตช์ `เมื่อคุณเลือกอนุญาตทุกคำสั่ง ตัวนี้รันได้ทุกอย่างที่บัญชีของคุณทำได้`, `ความจำของตัวเอง`, การอนุมัติ: `ตามแชท`, `แก้ไฟล์ได้ ถามเรื่องอื่น` (`acceptEdits`), `ถามก่อนแก้` (`default`), `วางแผนอย่างเดียว` (`plan`)
- ฟอร์มแก้บนสำเนาของ `AgentSettings` ทั้งก้อน `apps` และ `steps` ที่ไม่มีบนจอจึงไม่หายตอนบันทึก
- ปุ่มบันทึกกดได้เสมอ ตรวจด้วย `AgentSettings::checked` และชื่อซ้ำจาก `shell.agents()` ก่อนส่ง ข้อความแสดงใต้ช่องนั้น โฟกัสไปที่ช่อง และประกาศให้โปรแกรมอ่านหน้าจอ error จาก `waja` แสดงเหนือปุ่ม ทุกกรณีข้อความที่พิมพ์อยู่ครบ hash ไม่ตรง → `มีการแก้เอเจนต์นี้จากที่อื่น` กับปุ่ม `อ่านค่าล่าสุด`
- ออกโดยมีของที่ยังไม่บันทึก (ปุ่มกลับ, Esc, เมนูข้าง, ปิดหน้าต่าง) → ถาม `ทิ้งสิ่งที่แก้ไว้ไหม` ด้วยแบบของ `sure.rs`
- `ให้ Waja ช่วยร่าง` ต้องมีชื่อหรือหน้าที่ก่อน มีคำสั่งอยู่แล้วให้ถามก่อนแทนที่ ร่างที่มาหลังผู้ใช้พิมพ์ต่อหรือออกจากฟอร์มแล้วถูกทิ้ง

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** helper ใหม่ข้าง `Window` ใน `window.rs`: `with_agents()`, `fills(name, text)` (โฟกัสช่องที่ชื่อนี้ ล้าง แล้วพิมพ์) และ `last_call(&[Effect]) -> u64` (เลขของ `Effect::Call` ตัวสุดท้าย)

```rust
#[test]
fn a_save_that_fails_keeps_what_was_typed() {
    for why in ["name: another agent has this name", "The agent was changed since it was read", words::WAJA_TOO_SLOW] {
        let mut w = Window::with_agents();                       // ตอบ query agents ด้วยหกตัวเดิม
        w.button("สร้างเอเจนต์");
        w.fills("ชื่อ", "เลขายอดขาย");
        w.fills("คำสั่ง", "สรุปยอดของแต่ละสาขา");
        w.button("สร้างเอเจนต์");
        let effects = w.did();
        w.answer(last_call(&effects), Err(why));
        assert!(w.says_it("เลขายอดขาย") && w.says_it("สรุปยอดของแต่ละสาขา"), "{why}");
        assert!(w.has_button("สร้างเอเจนต์"));
    }
}
```

Test ที่เหลือ: `only_a_name_is_needed` (`Call::SaveAgent` มีค่า "ไม่ระบุ" ครบทุกช่อง), `a_wrong_field_is_told_at_the_field`, `a_copy_begins_without_name_hash_or_notes`, `what_the_form_does_not_show_is_kept` (`apps`, `steps`), `leaving_with_changes_asks_first`, `a_draft_never_replaces_what_was_typed_meanwhile`, `a_change_from_elsewhere_can_be_read_again`

- [ ] **Step 2:** `cd ui && cargo test -p waja-app agents` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนฟอร์มและ `draft_agent`** (desktop ใช้ `predict("draft-agent", …)`)
- [ ] **Step 4: เพิ่มฉาก** `window-agent-new`, `window-agent-new-360`, `window-agent-wrong` แล้วรัน `ui/scripts/shots.sh` เทียบกับ `Create.webp`
- [ ] **Step 5:** รัน gate ของ `ui/` คาดว่าผ่าน
- [ ] **Step 6: Commit** `Make and change agents in a form`

---

### Task 12: หน้าของเอเจนต์ ความจำ และการลบ

**Files:**
- Create: `ui/crates/app/src/views/agents/page.rs`
- Modify: `views/{studio,sure,window_scenes}.rs`, `language.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/agents.rs`

**Interfaces — Consumes:** `AgentDetail`, `OrderAgent`, `edit_agent`, `begin_agent` **Produces:** `View::Agent` กับ `Studio.agent: Option<String>`; `Sure::DeleteAgent { id: String }`

- หน้าเป็นไปตามภาพ `Agent` ยกเว้นคำถามตัวอย่าง แถวแอพ และแถวห้อง แถว คำสั่ง/โมเดล/ทักษะ/ไฟล์/การอนุมัติ/ความจำ แสดงค่าปัจจุบัน กดแล้วเปิดฟอร์มที่ช่องนั้น ยกเว้นความจำซึ่งกางออกในหน้า ท้ายหน้าบอก `folder`
- ความจำ: ข้อที่รออยู่บนสุดพร้อมปุ่ม `จำไว้` กับ `ไม่จำ` ข้อที่จำแล้วมีปุ่ม `ลืม` ช่อง `เพิ่มสิ่งที่ให้จำ` เรียก `Remember` เอเจนต์ที่ปิดความจำแสดงว่าปิดอยู่
- "งานล่าสุด": แชทของตัวนี้จากรายการแชท ใหม่ก่อน ไม่เกินห้า กดแล้วเปิด
- เมนู `···`: `ทำสำเนา`, `ซ่อน`/`แสดง`, `คืนค่าเดิม` (เฉพาะ `edited`), `ลบ` (เฉพาะที่ผู้ใช้สร้าง)
- ยืนยันการลบ: `ลบ <ชื่อ>?` ตามด้วย `คำสั่งและความจำถูกลบถาวร`, `แชท <n> ใบยังอ่านได้ แต่คุยต่อไม่ได้จนกว่าคุณเลือกคุยต่อกับ Waja`, `งานตามเวลา <n> งานถูกลบ` (บรรทัดที่เป็นศูนย์ไม่แสดง) ปุ่ม `ลบเอเจนต์` โฟกัสเริ่มที่ `ยกเลิก` `คืนค่าเดิม` ถามยืนยันเช่นกันและบอกว่าความจำอยู่ต่อ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `a_row_opens_the_form_at_its_field`, `a_waiting_note_is_kept_or_dropped_here`, `the_last_chats_of_the_agent_open_from_here`, `deleting_tells_what_goes_and_what_stays` (ตัวเลขจาก `AgentDetail`), `an_agent_of_waja_can_be_reset_and_hidden_but_not_deleted`, `a_deletion_that_fails_says_why_and_the_agent_stays`
- [ ] **Step 2:** `cd ui && cargo test -p waja-app agents` คาดว่าไม่ผ่าน
- [ ] **Step 3: เขียนหน้า** หน้านี้ถามค่าใหม่ทุกครั้งที่เปิดและหลังทุกคำสั่ง
- [ ] **Step 4: เพิ่มฉาก** `window-agent`, `window-agent-360`, `window-agent-memory`, `window-agent-delete` แล้วรัน `ui/scripts/shots.sh` เทียบกับ `Agent.webp`
- [ ] **Step 5:** รัน gate ของ `ui/` คาดว่าผ่าน
- [ ] **Step 6: Commit** `Show an agent with its settings, notes and chats`

---

### Task 13: คู่มือและการตรวจรับ

**Files:**
- Modify: `docs/waja-harness.md` (หัวข้อใหม่ "เอเจนต์": ไฟล์ ช่องของ `agent.json` คำสั่ง และขอบเขตของด่าน), `docs/superpowers/specs/2026-12-18-waja-ui-design.md` (หมายเหตุที่ 5.2 และ 11 ว่าถูกแทนด้วยเอกสารใหม่), เอกสารออกแบบ หัวข้อ 5.3 ข้อ 3 และ 5.6 ให้ตรงกับ "จุดที่แผนตัดสินใจเพิ่ม"
- Test: `ui/apps/desktop/tests/all/real.rs`

- [ ] **Step 1: เขียน test กับ `waja` ตัวจริงใน `real.rs`:** `an_agent_made_in_the_app_is_held_to_its_rights` สร้างด้วย `Call::SaveAgent` (`files: read`) เปิดแชทด้วย `Open.agent` ให้โมเดลจำลอง (`model` ในไฟล์นี้) เรียก `write` แล้วยืนยันว่าไม่มีไฟล์และ step ล้ม จากนั้นลบ แล้วเปิดแชทเดิมส่งข้อความต้องล้มด้วย `is gone`
- [ ] **Step 2:** `cargo build -p waja-cli && cd ui && cargo test -p waja-desktop real` คาดว่าผ่าน ถ้าไม่ผ่านให้แก้ที่ task เจ้าของโค้ด ไม่ใช่ที่ test
- [ ] **Step 3: แก้เอกสาร** ตามรายการข้างบน
- [ ] **Step 4: ไล่ test ข้อ 1–5 ในหัวข้อ 13 ของเอกสารออกแบบ** จดชื่อ test ที่พิสูจน์แต่ละข้อไว้ในข้อความ commit
- [ ] **Step 5: เปิดแอพจริงด้วยบ้านชั่วคราว** (`env -i` กับ `WAJA_HOME` ใหม่ ไม่ใส่คีย์) เดินสามหน้า มืดและสว่าง ไทยและอังกฤษ หน้าต่างกว้าง 720 จุด และคีย์บอร์ดล้วน ส่วนที่ต้องคุยกับโมเดลจริงให้ผู้ใช้ลองเองเพราะคีย์อยู่กับผู้ใช้
- [ ] **Step 6:** รัน gate ทั้งสองชุดเต็ม คาดว่าผ่าน
- [ ] **Step 7: Commit** `Describe agents in the guide and prove their rights with the real program`
