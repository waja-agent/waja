# Waja Marketplace Phase 3 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ผู้ใช้เพิ่มแอป ทักษะ และเอเจนต์จากหน้า Marketplace โดยเห็นก่อนว่าได้อะไรมา และการเพิ่มไม่ให้สิทธิ์ใดเอง

**Architecture:** แอปคือเซิร์ฟเวอร์ MCP ใน `config.json` เดิม บวกตารางระดับใน `~/.waja/apps.json` ที่ด่านกับ `rpc::invoke` ใช้ร่วมกัน ทักษะและแพ็กเกจเอเจนต์ผ่านทางเดียวกันหมด: ดึงเข้าโฟลเดอร์พัก ตรวจ แสดง แล้วย้ายเข้าที่ด้วย rename พร้อมสมุดบันทึกที่ย้อนกลับได้ ส่วนที่ตัดสินใจ (ระดับ, การตรวจแพ็กเกจ, แผนการย้าย) เป็น type ที่ไม่แตะระบบ แอปบนจอเรียกทุกอย่างผ่านคำสั่งสั้นของ `waja`

**Tech Stack:** Rust 1.100.1 (edition 2024), tokio, serde_json (`preserve_order`), sha2, โปรแกรม `git` ของเครื่อง ฝั่งจอใช้ Rune

**Spec:** `docs/superpowers/specs/2026-12-25-agents-keeper-marketplace-rooms-design.md` หัวข้อ 4, 5.1, 5.3, 7, 10, 11 และ test ข้อ 12–15 ในหัวข้อ 13 ภาพ: `docs/design/agents/{Market,Apps,AppDetail,Skills,Install}.webp` ผู้ลงมือต้องอ่านก่อนเริ่ม

## Global Constraints

- Gate ก่อนทุก commit: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Gate ของ `ui/` ก่อน commit ที่แตะ `ui/` **หรือ `crates/protocol`**: `cargo build -p waja-cli && cd ui && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo check -p waja-web --target wasm32-unknown-unknown`
- Protocol รุ่น 2 เพิ่มได้อย่างเดียว แก้ `protocol/waja.schema.json` ก่อนโค้ด `crates/protocol` ใช้ได้แค่ `serde`, `serde_json` และ build ผ่านด้วย `cargo build -p waja-protocol --target wasm32-unknown-unknown`
- ไม่เพิ่ม dependency ไม่มี `print!`/`println!`/`eprint!`/`eprintln!`/`dbg!` ในโค้ดที่ ship ไม่เพิ่ม `unsafe`
- ไม่มีสถานะระดับ process ใน library (`std::env`, `set_current_dir`, `std::process::exit` นอก `crates/cli`) ห้ามถือ borrow ของ `RefCell` ข้าม `.await` หรือข้ามการเรียก hook point
- `waja-app` ไม่แตะระบบ (`std::process`, `std::thread`, `std::fs`, `std::env`, `std::net`, `std::time`, `target_os`)
- แก้ `assets/` ต้องขึ้นรุ่นของทั้งสอง workspace: `0.2.4` → `0.2.5` ครั้งเดียวใน Task 5 แล้วปักคู่ใหม่ใน `crates/core/tests/all/assets.rs` ทุกครั้งที่ `assets/` เปลี่ยน
- ไฟล์ JSON ใหม่มี `"v": 1` เขียนด้วย `write_atomic` ใต้ `paths::locked` สิทธิ์ `0600` โฟลเดอร์ `0700` รุ่นที่ใหม่กว่าอ่านไม่ได้พร้อมเหตุผล และไม่ถูกเขียนทับ
- โทเคนและคีย์ของแอปอยู่ใน `~/.waja/mcp-auth/` เท่านั้น ไม่อยู่ใน argv, environment, `config.json`, log, ข้อความ error หรือสิ่งที่โมเดลเห็น สิ่งที่ผู้ใช้พิมพ์เข้าทาง stdin ไม่ใช่ argument
- Test ทุกตัว offline ด้วยบ้านชั่วคราว ไม่แตะ `~/.waja` จริง รัน `waja` ด้วย environment ที่ล้างแล้วเท่านั้น
- ข้อความบนจอเขียนไทยในโค้ด (ใช้คำว่า "แอป" และ "แชท" ตามที่มีอยู่) แล้วเพิ่มคู่อังกฤษใน `ui/crates/app/src/language.rs` จอที่เปลี่ยนวาดใหม่ด้วย `ui/scripts/shots.sh` ทั้งมืดและสว่าง
- หนึ่ง commit ต่อ task หลัง gate ผ่าน ไม่ push ข้อความ commit ลงท้าย `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`

## Review Focus

1. **ผู้ใช้ที่ตั้ง MCP ไว้เองก่อนหน้า** `registry()` อ่านได้สองแบบ: `mcp.<ชื่อ>` และ `mcp.servers.<ชื่อ>` ถ้ามี `servers` แบบแรกถูกมองข้ามทั้งหมด การเชื่อมแอปใหม่จึงต้องเขียนในแบบที่ไฟล์นั้นใช้อยู่ ไม่อย่างนั้นเซิร์ฟเวอร์เดิมหายเงียบ ๆ (Task 5)
2. **ชื่อเดิมแต่ที่อยู่ใหม่** ผู้ใช้หรือโค้ดอื่นเปลี่ยน `url` ของ `notion` ระดับ `allow` ที่ตั้งไว้กับที่อยู่เก่าต้องไม่ตามไป (Task 2, 3)
3. **เปิดเบราว์เซอร์แล้วไม่เข้าสู่ระบบ** หรือกดเชื่อมสองครั้ง การบันทึกอย่างอื่นต้องไม่ค้างรอ 3 นาที และยกเลิกได้ (Task 5, 6)
4. **ชื่อไฟล์ที่ต่างกันแค่ตัวพิมพ์หรือรูปแบบ Unicode** บน macOS เป็นไฟล์เดียวกัน `SKILL.md` กับ `skill.md` ในแพ็กเกจเดียวทำให้สิ่งที่ผู้ใช้อ่านไม่ใช่สิ่งที่ติดตั้ง (Task 7)
5. **เครื่องที่ไม่มี Command Line Tools** `/usr/bin/git` มีอยู่แต่เป็นตัวหลอกที่เปิดหน้าต่างติดตั้งแล้วจบด้วย error ต้องบอกวิธีติดตั้ง ไม่ใช่บอกว่าลิงก์ผิด (Task 7)

## สิ่งที่พบก่อนเขียนแผน

ตรวจกับเซิร์ฟเวอร์จริงเมื่อ 2026-12-26 ด้วยการอ่าน `.well-known` เท่านั้น ไม่ได้ลงทะเบียนหรือเข้าสู่ระบบ

| ผล | แอป |
|---|---|
| เข้าสู่ระบบได้เองตามกฎใน `oauth.rs` วันนี้ | Notion, Linear, Sentry, Atlassian, Intercom, monday, ClickUp, Supabase, Stripe, Context7 |
| ใช้โทเคนที่ผู้ใช้สร้างเอง | GitHub (`api.githubcopilot.com/mcp`) |
| ต้องให้ Waja ลงทะเบียนกับผู้ให้บริการก่อน จึง**ไม่อยู่ในรายการแรก** | Slack, Gmail, Google Drive, Google Calendar, Asana |
| `oauth.rs` ปฏิเสธ เพราะ metadata ไม่ตรงกับที่อยู่ | Airtable (`resource`), Vercel (ที่อยู่ลงทะเบียน) |
| metadata ผ่าน แต่ผู้ให้บริการอาจรับเฉพาะโปรแกรมที่อนุมัติ ต้องลองจริงก่อนใส่ | Figma, Canva |

ภาพ `Apps.webp` แสดง Slack, Gmail, Google Drive และ Google Calendar เอกสารบอกว่ารายการในภาพเป็นตัวอย่าง ผู้ที่มี client ของตัวเองยังตั้ง `oauth.client_id` ใน `config.json` ได้ตามเดิม

การดึงโฟลเดอร์เดียวจาก GitHub ลองแล้วกับ repository นี้: `fetch --depth 1 --filter=blob:none` แล้วขอเฉพาะ blob ของโฟลเดอร์นั้น ใช้เวลา 1.7 วินาที 152 KB และไม่มีการ checkout

## จุดที่แผนตัดสินใจเพิ่มจากเอกสาร

- **ไม่ checkout** อ่านรายชื่อไฟล์จาก `ls-tree` ตรวจชนิดและจำนวนก่อนขอเนื้อหา แล้ว `waja` เขียนไฟล์เอง hook, LFS, filter, symlink และ submodule จึงไม่มีทางทำงาน แทนการไล่ปิดทีละอย่าง
- **git ไม่อ่านการตั้งค่าของผู้ใช้** (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `credential.helper=`, `protocol.allow=never` ยกเว้น `https`) เพราะ `url.*.insteadOf` เปลี่ยนปลายทางได้ ผลคือ repository ส่วนตัวใช้ไม่ได้ในช่วงนี้ และหน้าจอบอกตรง ๆ
- **ระดับผูกกับที่อยู่** `apps.json` เก็บ `url` ไว้กับระดับ รายชื่อเครื่องมืออ่านของ Waja ใช้เฉพาะเมื่อที่อยู่ตรงกับในรายการ ที่อยู่ไม่ตรงแปลว่า `ask` ทุกตัว
- **`apps.json` อ่านไม่ได้คือ `off` ทุกแอป** พร้อมเหตุผล ถ้าถอยไปเป็น `ask` สิ่งที่ผู้ใช้ปิดไว้จะกลับมาถามได้
- **method ที่ไม่ใช่เครื่องมือ** รายการ (`*/list`, `ping`) นับเป็นการอ่าน ส่วน `resources/read`, `prompts/get`, `skills/get` ใช้ค่า "เครื่องมือที่ยังไม่รู้จัก" ของแอปนั้น คำสั่ง `/<prompt>` ที่ผู้ใช้พิมพ์เองไม่ถาม
- **คีย์ของ GitHub เก็บที่เดียวกับโทเคน OAuth** (`mcp-auth/`) แทน `.env` แชทที่เปิดอยู่ใช้ได้ทันที และไม่หลุดไปใน environment ของคำสั่งที่เอเจนต์รัน
- **การรันสคริปต์ของทักษะ** ผ่อนเฉพาะคำสั่งเดี่ยวที่อ่านออกทั้งบรรทัด: ตัวแปลภาษาหรือตัวสคริปต์เอง โดย**ทั้งโฟลเดอร์ของทักษะ**ยังตรงกับตอนติดตั้ง เพราะสคริปต์เรียกไฟล์ข้างตัวมันได้ และไม่มี path อื่นที่เข้าไปในบ้านของ Waja รูปแบบอื่นยังเป็น `Critical` การผ่อนนี้คืนแค่ "ตัดสินแบบคำสั่งทั่วไป" ไม่ใช่อนุญาต
- **`__pycache__` และ `.DS_Store` ไม่นับว่าแก้ไว้** Python และ Finder สร้างเองหลังใช้ครั้งแรก ถ้านับ ทักษะทุกตัวที่มีสคริปต์จะขึ้นว่า "คุณแก้ไว้" ทั้งที่ผู้ใช้ไม่ได้แตะ
- **อัปเดตแพ็กเกจเอเจนต์ไม่แตะสิทธิ์** แทนเฉพาะ `AGENT.md`, `job` และ `skills/` ค่า `files`, `approve`, `apps`, `skills`, `memory` และโมเดลเป็นของผู้ใช้เสมอ
- **ของเดิมที่ผู้ใช้แก้ไว้** เมื่อเลือกใช้ของใหม่ สำเนาไปที่ `~/.waja/library/kept/<ชื่อ>-<วันที่>/` ไม่ใช่ใน `skills/` เพราะสำเนาในนั้นจะกลายเป็นทักษะอีกตัวที่โมเดลเห็น
- **คำสั่งต่างจากหัวข้อ 7.4 สองข้อ** แหล่งของแพ็กเกจมาทาง stdin เพราะ path ในเครื่องเป็นข้อมูลส่วนตัวที่ไม่ควรอยู่ใน argument และ `library update` กลายเป็น `library check` ด้วย id ตามด้วย `library add` เพื่อให้การอัปเดตผ่านหน้าตรวจเดียวกันเสมอ
- **ช่วงนี้ไม่มีหน้าเพิ่มเซิร์ฟเวอร์ในเครื่อง** (`command`) ปุ่ม "เพิ่มเอง" รับที่อยู่ `https` เท่านั้น ผู้ที่ตั้งไว้ใน `config.json` ยังเห็นและตั้งระดับได้

## File Structure

| ไฟล์ | หน้าที่ |
|---|---|
| `crates/protocol/src/{apps,library}.rs` | ใหม่: ข้อความเรื่องแอป และเรื่องของที่ติดตั้ง |
| `crates/ext/src/apps.rs` | ใหม่: `apps.json`, ระดับที่มีผล, รายการแอปที่มากับ Waja |
| `crates/ext/src/{gate,agents,tools}.rs`, `gate/modes.rs`, `tools/integrations.rs`, `integrations/{rpc,oauth}.rs` | แก้: บังคับระดับสองจุด แอปของเอเจนต์ คีย์ |
| `crates/util/src/remote.rs` | ใหม่: อ่านโฟลเดอร์หนึ่งของ repository โดยไม่ checkout |
| `crates/ext/src/library.rs`, `library/{source,check,store}.rs` | ใหม่: แหล่ง การตรวจ (ไม่แตะระบบ) และการย้ายที่ย้อนกลับได้ |
| `crates/ext/src/gate/own.rs`, `skills.rs`, `agents/files.rs` | แก้: สคริปต์ที่รู้จัก ทักษะของเอเจนต์ การเพิ่มแพ็กเกจ |
| `crates/plugins/src/app/{apps,library}.rs` | ใหม่: คำสั่ง `app`, `library`, `skill` และ `query` ที่เกี่ยวข้อง |
| `assets/library/` | ใหม่: `index.json` กับไฟล์ของทักษะและเอเจนต์ที่มากับ Waja |
| `ui/crates/app/src/shell/market.rs` | ใหม่: สภาพของ Marketplace |
| `ui/crates/app/src/views/market.rs`, `market/{apps,app,skills,agents,review}.rs` | ใหม่: หน้าและหน้าตรวจ |
| `ui/crates/app/src/views/studio.rs` | แก้: เอา `View::Abilities` ออก เหลือทีมกับ Dashboard |
| `ui/apps/desktop/src/process.rs` | แก้: การเชื่อมแอปวิ่งแยกและยกเลิกได้ |

## วิธีตรวจ

Task 3, 7 และ 8 เกี่ยวกับสิทธิ์และการเขียนทับข้อมูล ตรวจแยกทันทีที่เสร็จ ที่เหลือตรวจรวมครั้งเดียวหลัง Task 12 หลัง Task 6 และ 10 ส่งภาพหน้าจอให้ผู้ใช้ดูก่อนทำต่อ จบ Task 6 แล้วใช้แอปได้จริงโดยไม่ต้องรอส่วนที่เหลือ

## งานก่อนเริ่ม

- [ ] สร้าง branch `claude/marketplace-phase-3` จาก `main` แล้ว commit แผนนี้เป็น commit แรก: `Plan the marketplace` จากนั้นจึงแยก worktree

---

### Task 0: ลองเข้าสู่ระบบจริงกับแอปที่ผู้ใช้มีบัญชี

**ต้องมีผู้ใช้อยู่ด้วย** และไม่ขวาง Task 1–4 ต้องเสร็จก่อน Task 5 การเข้าสู่ระบบสร้างรายการ "Waja" ในบัญชีของผู้ใช้ที่ผู้ให้บริการนั้น ขออนุญาตทีละแอปก่อนเริ่ม ใช้บ้านชั่วคราว ผู้ใช้กดยอมรับในเบราว์เซอร์เอง

- [ ] **Step 1:** ถามว่าผู้ใช้มีบัญชีไหนจากแถวแรกของตาราง แล้วรัน `/mcp auth <ชื่อ>` ของ `waja` ปัจจุบันกับแอปนั้น จดเฉพาะผ่านหรือไม่ผ่านและข้อความ error
- [ ] **Step 2:** กับแอปที่ผ่าน เรียก `tools/list` เท่านั้น จดชื่อเครื่องมือและ `readOnlyHint` เทียบกับเอกสารทางการ เครื่องมือที่ทั้งสองแหล่งบอกตรงกันว่าอ่านอย่างเดียวจึงเข้า `reads`
- [ ] **Step 3:** ออกจากระบบ ลบบ้านชั่วคราว และบอกผู้ใช้ว่าลบรายการ "Waja" ที่ผู้ให้บริการได้ที่ไหน
- [ ] **Step 4: ตัดสินรายการแรก** แอปที่ไม่ได้ลองจริงเข้าได้ถ้า metadata ผ่านและมีเอกสารทางการ แต่ `reads` ต้องมาจากเอกสารเท่านั้น หาไม่พบให้เว้นว่าง ซึ่งแปลว่าถามทุกตัว เขียนผลใน `docs/superpowers/plans/2026-12-26-waja-marketplace-phase-3-results.md` แล้ว commit `Record which apps let Waja sign in`

---

### Task 1: Protocol ของแอปและของที่ติดตั้ง

**Files:**
- Create: `crates/protocol/src/{apps,library}.rs`
- Modify: `protocol/waja.schema.json`, `crates/protocol/src/{lib,query,agents}.rs`, `protocol/examples/{query,from_waja}.jsonl` และทุกที่ที่สร้าง `SkillItem`
- Test: `crates/protocol/tests/all/{market,schema}.rs`

**Interfaces — Produces:**

```rust
// apps.rs
pub enum Level { Allow, Ask, Off }                       // "allow" | "ask" | "off"; Ord: เข้มกว่ามากกว่า
pub enum SignIn { Browser, Key, None }                   // "browser" | "key" | "none"
pub enum AppState { Off, Ready, SignIn, Broken }         // "off" | "ready" | "sign_in" | "broken"
pub struct AppItem { pub id: String, pub title: String, pub says: String, pub host: String, pub group: String,
    pub builtin: bool, pub sign_in: SignIn, pub state: AppState, pub why: Option<String>, pub agents: Vec<String> }
pub struct AppTool { pub name: String, pub title: String, pub says: String, pub reads: bool, pub level: Level }
pub struct AppDetail { pub item: AppItem, pub tools: Vec<AppTool>, pub other: Level, pub seen: Option<i64>, pub help: Option<String> }
pub struct AppSet { pub tools: BTreeMap<String, Level>, pub other: Option<Level>, pub agents: BTreeMap<String, bool> }
// library.rs
pub enum Kind { Skill, Agent }                           // "skill" | "agent"
pub enum Source { Waja { id: String }, Git { url: String, folder: String, commit: String }, Folder { path: String } }
pub struct FoundFile { pub path: String, pub size: u64, pub runs: bool, pub text: Option<String> }   // text ไม่เกิน 64 KB
pub struct Change { pub path: String, pub how: How }     // How: "added" | "changed" | "removed"
pub struct Checked { pub number: String, pub hash: String, pub kind: Kind, pub name: String, pub title: String, pub says: String,
    pub version: String, pub source: Source, pub files: Vec<FoundFile>, pub apps: Vec<String>, pub settings: Option<AgentSettings>,
    pub replaces: Option<String>, pub changes: Vec<Change>, pub edited: bool, pub same: Option<String> }
pub struct LibraryItem { pub id: String, pub kind: Kind, pub name: String, pub title: String, pub says: String, pub group: String,
    pub version: String, pub source: Source, pub installed: bool, pub edited: bool, pub newer: Option<String> }
pub struct Add { pub hash: String, pub agents: Vec<String>, pub files: Option<Files>, pub keep: bool }
pub struct SkillDetail { pub item: SkillItem, pub text: String, pub hash: String, pub files: Vec<String>, pub folder: String }
pub struct SkillSave { pub title: String, pub says: String, pub text: String, pub hash: Option<String> }
// agents.rs: SkillItem เพิ่ม
pub yours: bool,                                         // อยู่ใน config root ส่วนตัว จึงแก้และลบได้; ไม่มีช่อง = false
// query.rs
Query::{Apps(Vec<AppItem>), App(Box<AppDetail>), Library(Vec<LibraryItem>), Checked(Box<Checked>), Skill(Box<SkillDetail>), Visit { url: String }}
// lib.rs
Reason::App                                              // "app"
```

- ระดับและชนิดที่อ่านไม่ออกเป็น error ไม่ใช่ค่าเริ่มต้น เพราะเป็นเรื่องสิทธิ์
- `Visit` ไม่ใช่คำตอบสุดท้าย เป็นบรรทัดแรกของ `app connect` ก่อนคำตอบจริง

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `every_answer_of_the_market_is_read_back_as_it_was_written` (วนตัวอย่างทุกบรรทัด), `the_stricter_level_is_the_greater_one` (`Allow < Ask && Ask < Off`), `an_unknown_level_is_refused`, `a_skill_of_an_older_waja_is_not_yours`, `an_older_app_reads_the_new_reason_as_unknown` (`"reason":"app"` ผ่าน decoder ที่ไม่รู้จักได้ `Unknown` ทดสอบด้วยคำที่ไม่มีจริง)
- [ ] **Step 2:** `cargo test -p waja-protocol` คาดว่า compile ไม่ผ่านเพราะยังไม่มี `apps`
- [ ] **Step 3: แก้ schema ก่อน** แล้วเขียนโค้ดและตัวอย่างให้ครบทุกชนิด
- [ ] **Step 4:** `cargo test -p waja-protocol && cargo build -p waja-protocol --target wasm32-unknown-unknown` คาดว่าผ่าน
- [ ] **Step 5:** รัน gate ทั้งสองชุด แล้ว commit `Tell of apps and of what is installed in the protocol`

---

### Task 2: ระดับของแอป

**Files:**
- Create: `crates/ext/src/apps.rs`
- Modify: `crates/ext/src/lib.rs`, `crates/ext/src/tools/integrations.rs` (`registry` กับที่อยู่ของเซิร์ฟเวอร์เป็น `pub(crate)`)
- Test: `crates/ext/tests/all/apps.rs`

**Interfaces — Produces:**

```rust
/// apps.json: {"v":1,"apps":{"notion":{"at":"https://mcp.notion.com/mcp","levels":{"notion-move-pages":"off"},"other":"ask",
///   "seen":{"at":1766700000,"tools":[{"name":"notion-search","title":"Search","says":"…"}]}}}}
pub struct Apps { /* … */ }
pub struct Shipped { pub id: &'static str, pub url: &'static str, pub reads: Vec<&'static str>, /* title, says, group, sign_in, docs */ }
pub fn address(spec: &Value) -> String;                              // url ที่ตัด / ท้าย; ของในเครื่องคือ "local:" + sha256 ของ command
impl Apps {
    pub fn read(app: &App) -> Result<Apps>;                          // ไม่มีไฟล์ = ว่าง; อ่านไม่ได้ = Error::Runtime พร้อมเหตุผล
    pub fn level(&self, server: &str, address: &str, tool: &str) -> Level;
    pub fn other(&self, server: &str, address: &str) -> Level;
    pub fn reads(&self, server: &str, address: &str, tool: &str) -> bool;   // จากรายการของ Waja เท่านั้น
}
pub fn change(app: &App, server: &str, edit: impl FnOnce(&mut Entry) -> Result<()>) -> Result<()>;
pub fn shipped() -> &'static [Shipped];                              // Task นี้คืนว่าง; Task 5 อ่านจาก assets/library/index.json
```

ลำดับของ `level`: ค่าที่ผู้ใช้ตั้งไว้กับที่อยู่นี้ → `allow` ถ้า `reads` → `other` ที่ตั้งไว้กับที่อยู่นี้ → `ask`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_level_counts_only_for_the_address_it_was_set_for() {
    let apps = apps(r#"{"v":1,"apps":{"notion":{"at":"https://a.test/mcp","levels":{"find":"allow","drop":"off"},"other":"allow"}}}"#);
    assert_eq!(apps.level("notion", "https://a.test/mcp", "find"), Level::Allow);
    assert_eq!(apps.level("notion", "https://a.test/mcp", "drop"), Level::Off);
    assert_eq!(apps.level("notion", "https://a.test/mcp", "new-one"), Level::Allow);
    for tool in ["find", "drop", "new-one"] {
        assert_eq!(apps.level("notion", "https://b.test/mcp", tool), Level::Ask, "{tool}");
    }
}
```

Test ที่เหลือ: `without_a_file_every_tool_is_asked_for`, `what_waja_knows_to_read_is_allowed_at_its_own_address_only`, `a_choice_of_the_user_wins_over_what_waja_knows`, `a_file_that_cannot_be_read_or_is_newer_is_an_error_and_is_kept` (เนื้อหาเสีย, `"v":2`, ระดับที่ไม่รู้จัก), `the_file_is_private_and_changed_under_the_lock`, `a_local_server_is_known_by_its_command`
- [ ] **Step 2:** `cargo test -p waja-ext apps` คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน
- [ ] **Step 5:** รัน gate แล้ว commit `Keep for each tool of an app whether it is asked for`

---

### Task 3: บังคับระดับสองจุด

**Files:**
- Modify: `crates/ext/src/gate.rs`, `gate/modes.rs`, `crates/ext/src/tools/integrations.rs`, `integrations/rpc.rs`, `crates/plugins/src/questions.rs`, `ui/crates/app/src/{card,words,language}.rs`
- Test: `crates/ext/tests/all/{gate,apps}.rs`, `crates/ext/tests/all/workspace.rs` (test เดิมของ MCP), `ui/crates/app/tests/all/card.rs`

**Interfaces:**
- Consumes: `Apps`, `Level` (Task 1, 2)
- Produces:

```rust
// integrations.rs
pub(crate) struct AppCall { pub server: String, pub method: String, pub tool: Option<String>, pub level: Level, pub reads: bool }
/// None: ไม่ใช่การเรียกแอป websearch ที่ชี้ไป MCP นับเป็นการเรียกเครื่องมือของเซิร์ฟเวอร์นั้น
pub(crate) fn app_call(app: &App, tool: &str, args: &Settings) -> Result<Option<AppCall>>;
pub(crate) enum Who { Model, User }                      // พารามิเตอร์ใหม่ของ rpc::invoke
// gate.rs
Reason::App
```

พฤติกรรมที่ตรึงไว้

| ระดับ | ด่านเปิด | ด่านปิด (เทอร์มินัล) |
|---|---|---|
| `off` | ปฏิเสธ ไม่ถาม | `invoke` ปฏิเสธ |
| `ask` | `Reason::App` ถามในทุกโหมด รวม Auto และ "อนุญาตทุกคำสั่ง" คำตอบ "จนจบงานนี้" นับเป็นครั้งเดียว `dontAsk`, `deny_prompts` และ `plan` คือไม่อนุญาต | ผ่าน |
| `allow` | ไม่ถาม ยกเว้น `always_ask` (`Reason::Every`) โหมด `plan` ผ่านเฉพาะ `reads` | ผ่าน |

- ด่านตรวจแอปก่อนบรรทัด `if unrestricted { return Ok(()) }` และก่อนการให้โมเดลตัดสินของ Auto (`modes::opaque`) การเรียกแอปจึงไม่ไปถึง `classify` อีก
- เมื่อด่านให้ผ่าน เขียน `step.extras["gate.app"] = "<server>\n<method>\n<tool>"` แบบเดียวกับ `pin` ส่วน `invoke` เมื่อด่านเปิดและระดับเป็น `ask` ต้องพบค่านี้ตรงทั้งสามส่วน ไม่พบคือปฏิเสธ `Who::User` (คำสั่ง `/mcp` และ prompt ที่ผู้ใช้พิมพ์) ข้ามข้อนี้ แต่ไม่ข้าม `off`
- `invoke` เอาเครื่องมือที่ `off` ออกจากผลของ `tools/list` ก่อนคืน และอ่าน `apps.json` ใหม่ทุกครั้ง
- `allowed_tools` เดิมยังกรองก่อนทุกอย่าง
- การ์ดคำขอ: `แอป <ชื่อ> ขอใช้ <เครื่องมือ>` และแสดง argument แบบเดิม

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน** กับเซิร์ฟเวอร์จำลองใน `workspace.rs` ที่จดทุกคำขอที่ได้รับ

```rust
#[test]
fn a_tool_that_is_off_never_reaches_the_server() {
    // สี่ทาง: เครื่องมือ mcp, tools[server][name] ใน JavaScript, งาน JavaScript เบื้องหลัง และ websearch ที่ชี้ไป MCP
    for way in [Way::Tool, Way::Script, Way::Job, Way::Search] {
        for gate in [Gate::Closed, Gate::Mode("auto"), Gate::Mode("bypassPermissions")] {
            let server = Recorder::start(&["drop"]);
            let answer = call(way, gate, &server, "drop", Level::Off);
            assert!(answer.is_refused(), "{way:?} {gate:?}");
            assert_eq!(server.calls("tools/call"), 0, "{way:?} {gate:?}");
        }
    }
}

#[test]
fn a_tool_that_is_asked_for_is_asked_for_in_every_mode() {
    for mode in ["auto", "acceptEdits", "default", "bypassPermissions"] {
        let (server, asked) = one_call(mode, Level::Ask, Answer::No);
        assert_eq!((asked, server.calls("tools/call")), (1, 0), "{mode}");
    }
    for mode in ["dontAsk", "plan"] {
        let (server, asked) = one_call(mode, Level::Ask, Answer::Once);
        assert_eq!((asked, server.calls("tools/call")), (0, 0), "{mode}");
    }
}
```

Test ที่เหลือ: `an_answer_for_the_whole_turn_counts_once_for_an_app`, `an_allowed_tool_is_not_asked_for_and_not_judged` (ไม่มีคำขอ `classify`), `planning_uses_only_what_waja_knows_to_read`, `always_ask_asks_for_an_allowed_tool_too`, `a_call_that_the_gate_did_not_see_is_refused` (เรียก `invoke` ตรงขณะด่านเปิด), `a_pass_is_good_for_one_tool_only` (ผ่าน `find` แล้วเรียก `drop` ใน step เดียวกัน), `a_list_leaves_out_what_is_off`, `another_kind_of_request_follows_the_rule_for_unknown_tools`, `a_prompt_that_the_user_types_is_not_asked_for`, `a_changed_address_asks_again`, `in_a_terminal_nothing_is_asked`
- [ ] **Step 2:** `cargo test -p waja-ext apps gate` คาดว่าไม่ผ่านเพราะวันนี้ Auto ให้โมเดลตัดสิน **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน และแก้ความคาดหวังของ test เดิมเฉพาะตัวที่ Auto เคยเรียก MCP โดยไม่ถาม พร้อมจดชื่อไว้ในข้อความ commit
- [ ] **Step 5:** รัน gate ทั้งสองชุด แล้ว commit `Ask for each tool of an app as the user has set it` จากนั้น**ตรวจแยก**

---

### Task 4: แอปของเอเจนต์และของลูกมือ

**Files:**
- Modify: `crates/ext/src/agents.rs`, `crates/ext/src/tools.rs`, `tools/integrations.rs`
- Test: `crates/ext/tests/all/{agents,apps}.rs`, `crates/cli/tests/all/e2e.rs`

**Interfaces:**
- Consumes: `app_call`, `Apps` (Task 3)
- Produces:

```rust
// agents.rs
/// ระดับหลังผ่านเอเจนต์ของแชทและทุกตัวที่เรียกมันมา Waja เองคืนค่าเดิม แอปที่ตัวใดตัวหนึ่งไม่มีคือ Off
pub(crate) fn app_level(app: &App, server: &str, tool: Option<&str>, base: Level) -> Result<Level>;
pub(crate) fn has_app(app: &App, server: &str) -> Result<bool>;
```

- การกรองรายชื่ออยู่ใน `integrations::servers()` จุดเดียว `enum` ของเครื่องมือ `mcp`, คำอธิบายของ `execute`, ผู้ให้บริการ `websearch` และรายชื่อใน JavaScript จึงได้ชุดเดียวกัน
- `Bound::offers("mcp")` เป็นจริงเมื่อเอเจนต์มีแอปอย่างน้อยหนึ่งตัวที่เชื่อมอยู่ รวมตัวที่ `files: read` เงื่อนไข `!worker` ของ `mcp` ใน `tools::setup` เปลี่ยนเป็น "ไม่ใช่ลูกมือ หรือเอเจนต์ของลูกมือมีแอป" ส่วน `websearch` ของลูกมือยังปิดตามเดิม
- เอเจนต์ที่ระบุแอปซึ่งไม่ได้เชื่อมไว้ บอกในแชทหนึ่งครั้งด้วย `tell_once` แบบเดียวกับทักษะที่หายไป
- เปลี่ยน test `an_agent_has_no_mcp_server_and_is_told_of_none` เป็นพฤติกรรมใหม่: เอเจนต์ที่ `apps` ว่างไม่มีแอป

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `an_agent_uses_only_the_apps_it_names`, `an_agent_makes_a_level_stricter_and_never_looser` (วนทุกคู่ของ `allow|ask|off` กับไม่ระบุ, `ask`, `off` ผลคือค่าที่มากกว่า), `an_agent_that_only_reads_may_have_an_app`, `a_worker_gets_no_app_that_its_caller_lacks`, `a_request_of_a_worker_for_an_app_reaches_the_user` (e2e), `an_app_that_is_gone_is_told_once`, `the_script_of_an_agent_sees_its_own_servers_only`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน รวม test เดิมของ Swarm โดยไม่แก้ความคาดหวัง
- [ ] **Step 5:** รัน gate แล้ว commit `Give an agent the apps that it names`

---

### Task 5: รายการแอป การเชื่อม และคำสั่ง

**Files:**
- Create: `assets/library/index.json`, `crates/plugins/src/app/apps.rs`
- Modify: `crates/core/src/assets.rs`, `Cargo.toml`, `ui/Cargo.toml` และ lock ทั้งสอง (`0.2.5`), `crates/ext/src/apps.rs`, `integrations/{rpc,oauth}.rs`, `crates/plugins/src/app.rs`
- Test: `crates/core/tests/all/assets.rs`, `crates/ext/tests/all/apps.rs`, `crates/plugins/tests/all/app.rs`, `crates/cli/tests/all/e2e.rs`

**Interfaces — Produces:**

```rust
// apps.rs
pub async fn connect(app: &App, id: Option<&str>, input: &Connect, visit: &dyn Fn(&str) -> Result<()>) -> Result<String>;   // คืน id
pub struct Connect { pub key: Option<String>, pub url: Option<String>, pub title: Option<String> }   // ไม่ derive Debug
pub async fn refresh(app: &App, id: &str) -> Result<()>;             // tools/list ใหม่ ไม่เปิดเบราว์เซอร์เด็ดขาด
pub fn disconnect(app: &App, id: &str) -> Result<()>;
pub fn all(app: &App) -> Result<Vec<AppItem>>;    pub fn detail(app: &App, id: &str) -> Result<AppDetail>;
pub fn set(app: &App, id: &str, set: &AppSet) -> Result<()>;
```

| คำสั่ง | stdin | ผล |
|---|---|---|
| `query apps`, `query app <id>` | — | `apps`, `app` จากไฟล์เท่านั้น ไม่ต่อเน็ต |
| `app connect <id>` | `{}` หรือ `{"key":"…"}` | บรรทัด `visit` ถ้าต้องเข้าสู่ระบบ แล้ว `app` |
| `app connect` | `{"url":"https://…","title":"…"}` | สร้าง id จากชื่อโฮสต์ (`mcp.example.com` → `example`, ซ้ำเติม `-2`) |
| `app refresh <id>` | — | `app` ใหม่ หรือสภาพ `sign_in` |
| `app disconnect <id>` | — | ลบโทเคน เอาเซิร์ฟเวอร์ออกจาก `config.json` เก็บระดับไว้ |
| `app set <id>` | `AppSet` | `app` ใหม่ |

- `index.json` หนึ่งรายการของแอป: `{"id","title","says":{"th","en"},"group":"work|code","url","sign_in","docs","reads":[…]}` รายการมาจาก Task 0
- **เชื่อม:** เขียน `config.json` ส่วนตัวใต้ `paths::locked` ในแบบที่ไฟล์ใช้อยู่ (`mcp.servers` ถ้าเป็น object ไม่อย่างนั้น `mcp.<id>`) รักษาทุกช่องและลำดับเดิม ลำดับงานคือเข้าสู่ระบบและ `tools/list` ให้ผ่านก่อน แล้วจึงเขียน `config.json` ล้มเหลวหรือยกเลิกจึงไม่เหลือแอปครึ่งตัว `oauth::login` รับ spec อยู่แล้ว ส่วน `tools/list` ของแอปที่ยังไม่อยู่ในไฟล์ต้องแยกจาก `rpc::invoke` ให้รับ spec ได้ โทเคนที่ได้มาแล้วถูกลบถ้า `tools/list` ไม่ผ่าน
- ชื่อ `servers` และ `timeout` ใช้เป็น id ไม่ได้ `url` ที่ผู้ใช้เพิ่มเองต้องเป็น `https` หรือ loopback ตาม `endpoint()`
- **คีย์:** เก็บด้วยไฟล์รูปแบบเดียวกับโทเคน OAuth ไม่มี `refresh_token` และ `expires` ไกลสุด `oauth::access` จึงใช้ได้โดยไม่แก้
- **เชื่อมใหม่:** `connect` กับแอปที่เชื่อมอยู่ลอง `tools/list` ก่อน เปิดเบราว์เซอร์เฉพาะเมื่อได้ 401 หรือโทเคนต่ออายุไม่ได้
- `why` ของ `broken` มาจาก error ที่ไม่มีคีย์ โทเคน หรือ query ของ URL
- เปิดให้เอเจนต์ใช้แอปด้วย `AppSet.agents`: `true` ใส่ `apps[id] = {}` ถ้ายังไม่มี `false` ลบทั้งช่อง เขียนผ่าน `agents::files` ใต้ lock เดิม
- `waja app …` ทุกแบบเป็น `Critical` อยู่แล้วตาม `own::reads` เพิ่มเฉพาะ test

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `connecting_keeps_every_server_that_was_there` (สามไฟล์: `mcp.servers`, `mcp.<ชื่อ>` แบบเก่า, ไม่มี `mcp`; เทียบทั้งไฟล์ยกเว้นช่องใหม่), `a_sign_in_that_fails_leaves_no_app`, `the_address_to_visit_comes_before_the_answer`, `connecting_again_does_not_open_a_browser_while_the_token_is_good`, `refreshing_never_opens_a_browser`, `a_key_is_in_no_file_but_its_own` (ค้นทั้งบ้านชั่วคราวและผลลัพธ์ทุกบรรทัด), `a_chat_that_is_open_uses_an_app_connected_meanwhile`, `disconnecting_drops_the_token_and_keeps_the_levels`, `an_app_is_given_to_an_agent_and_taken_back`, `every_app_of_waja_has_an_https_address_and_a_page_of_its_maker` (ตรวจ `index.json`), `a_command_that_changes_an_app_is_critical`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด ขึ้นรุ่น และปักคู่ใหม่ของ assets **Step 4:** test ผ่าน
- [ ] **Step 5:** รัน gate ทั้งสองชุด แล้ว commit `Connect apps and list those that come with Waja`

---

### Task 6: หน้า Marketplace แท็บแอป

**Files:**
- Create: `ui/crates/app/src/shell/market.rs`, `ui/crates/app/src/views/market.rs`, `views/market/{apps,app}.rs`
- Modify: `ui/crates/app/src/{port,event}.rs`, `shell.rs`, `shell/commands.rs`, `views/{studio,side,composer,window,window_scenes,chat}.rs`, `views/setup/preferences.rs`, `views/agents/{form,page}.rs`, `words.rs`, `language.rs`, `ui/apps/desktop/src/{process,keeper}.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/market.rs`, `tests/all/{agents,window}.rs`, `ui/apps/desktop/tests/all/process.rs`

**Interfaces — Produces:**

```rust
// port.rs
Call::{SetApp { id: String, set: AppSet }, DisconnectApp { id: String }, RefreshApp { id: String }}
pub struct ConnectApp { pub id: Option<String>, pub url: Option<String>, pub title: Option<String>, pub key: Option<Secret> }
/// วิ่งแยกจากคิวของการเปลี่ยนแปลง ทิ้งค่าที่คืนมาคือยกเลิก visit ถูกเรียกไม่เกินหนึ่งครั้ง
/// ค่าเริ่มต้นของ trait คือ None: หน้าจอที่เชื่อมไม่ได้ เช่น demo ไม่มีปุ่ม
fn connect_app(&self, order: ConnectApp, cwd: &str, visit: Box<dyn FnOnce(String) + Send>, done: Done) -> Option<Box<dyn Send>>;
// studio.rs
View::Market                      // แทน View::Abilities
// views/market.rs
pub enum Tab { Apps, Agents, Skills }   pub enum From { All, Waja, Outside }
```

ข้อความที่ตรึงไว้

| ที่ | ข้อความ |
|---|---|
| แถบข้าง หัวหน้า | `Marketplace` |
| ใต้หัว แท็บแอป | `เชื่อมบริการที่เอเจนต์ใช้ทำงาน` |
| กลุ่ม | `เชื่อมแล้ว` `งานประจำ` `ข้อมูลและโค้ด` |
| แถวที่เชื่อมแล้ว | สรุประดับ `ถามก่อนทุกอย่าง` `ถามก่อนเขียน` `อ่านอย่างเดียว` `ไม่ถาม` และ `<n> ตัวใช้อยู่` |
| ปุ่ม | `เชื่อมต่อ` `เชื่อมใหม่` `เลิกเชื่อม` `เพิ่มเอง` |
| รอเบราว์เซอร์ | `เข้าสู่ระบบในเบราว์เซอร์ แล้วกลับมาที่นี่` ปุ่ม `ยกเลิก` และ `เปิดเบราว์เซอร์อีกครั้ง` |
| สภาพ | `เข้าสู่ระบบหมดอายุ` |
| หน้าแอป | `อ่าน` / `ไม่เปลี่ยนข้อมูลใน <แอป>`, `เขียน` / `เครื่องมือที่ Waja ไม่รู้ว่าอ่านอย่างเดียว นับเป็นเขียนเสมอ`, ตัวเลือก `อนุญาต` `ถามก่อน` `ปิด`, แถว `เครื่องมือที่เพิ่มมาทีหลัง`, `ใครใช้ได้` |
| ท้ายหน้าแอป | `กุญแจเข้าระบบเก็บในเครื่องนี้ โมเดลและเอเจนต์ไม่เห็น` |
| ครั้งแรกที่มีแอปซึ่งตั้งไว้ก่อนรุ่นนี้ | `Waja ถามก่อนใช้เครื่องมือของแอปทุกครั้งแล้ว เลือกตัวที่ไม่ต้องถามได้ในหน้าของแอป` ปิดแล้วไม่ขึ้นอีก |

- แถวและหน้าของแอปไม่ใช้คำว่า MCP หน้า "เพิ่มเอง" มีสองช่อง: ชื่อ และ `ที่อยู่ (https)` ผิดแล้วบอกใต้ช่องนั้น
- เปิดหน้าแอปแล้วเรียก `RefreshApp` หนึ่งครั้ง ระหว่างนั้นแสดงรายการที่รู้จักอยู่ เปลี่ยนระดับแล้วเห็นผลทันที และกลับค่าเดิมพร้อมเหตุผลถ้าบันทึกไม่สำเร็จ
- `เลิกเชื่อม` ถามก่อน และบอกชื่อเอเจนต์ที่ใช้อยู่
- ฟอร์มเอเจนต์ได้ส่วน `แอป` ถัดจากทักษะ: สวิตช์ต่อแอปที่เชื่อมแล้ว และ `ตั้งให้เข้มกว่า` ที่เปิดรายการเครื่องมือให้เลือก `ตามแอป` `ถามก่อน` `ปิด` ระดับที่ผ่อนกว่าไม่มีให้เลือก
- `TASKS` แปดข้อย้ายไปเป็นตัวอย่างในแชทใหม่ และยังอยู่ในเมนู `+` ของช่องพิมพ์ ช่องค้นหา รายการโปรด และการ์ดเด่นของหน้าเดิมหายไป

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `the_market_takes_the_place_of_the_tools`, `an_app_is_connected_in_the_browser_and_shown_with_its_tools`, `a_connection_can_be_given_up` (ทิ้ง handle แล้วปุ่มกลับมา), `connecting_twice_keeps_one`, `a_level_goes_back_when_it_is_not_saved`, `nothing_offers_a_looser_level_in_the_form_of_an_agent`, `the_note_about_older_servers_comes_once`, `the_eight_examples_are_in_a_new_chat`, `all_of_it_works_with_the_keyboard_alone`, ฝั่ง desktop: `a_change_is_saved_while_an_app_waits_for_the_browser`, `giving_up_ends_the_program`
- [ ] **Step 2:** `cd ui && cargo test -p waja-app market` คาดว่าไม่ผ่าน **Step 3:** เขียนหน้าจอ ส่วน `Port` ของ keeper ส่งต่อให้ `Processes`
- [ ] **Step 4: เพิ่มฉาก** `window-market-apps`, `window-market-apps-360`, `window-market-app`, `window-market-connecting`, `window-market-add-app`, `window-agent-form-apps`, `window-ask-app`, `window-new-chat-examples` แล้วรัน `ui/scripts/shots.sh` **ส่งภาพให้ผู้ใช้ดูก่อนทำต่อ**
- [ ] **Step 5:** รัน gate ของ `ui/` แล้ว commit `Show the apps in the marketplace`

---

### Task 7: ดึงและตรวจแพ็กเกจ

**Files:**
- Create: `crates/util/src/remote.rs`, `crates/ext/src/library.rs`, `crates/ext/src/library/{source,check}.rs`
- Modify: `crates/util/src/{lib,worktree}.rs` (ใช้ตัวเรียก git ร่วมกัน), `crates/ext/src/tools/store.rs` (รูปแบบคีย์เพิ่ม)
- Test: `crates/util/tests/all/remote.rs`, `crates/ext/tests/all/library.rs`

**Interfaces — Produces:**

```rust
// util/remote.rs
pub enum Mode { Plain, Runs, Link, Module }
pub struct Entry { pub path: String, pub mode: Mode, pub id: String }
pub struct Remote { /* bare repository ในโฟลเดอร์พัก */ }
impl Remote {
    pub async fn open(store: &Path, url: &str, protocol: &str, env: &[(String, String)]) -> Result<Remote>;
    pub async fn names(&self) -> Result<Vec<(String, String)>>;                         // ชื่อ branch/tag กับ commit; "HEAD" มาก่อน
    pub async fn tree(&self, commit: &str, folder: &str) -> Result<Vec<Entry>>;        // ยังไม่มีเนื้อหา
    pub async fn read(&self, entries: &[Entry], limit: u64) -> Result<Vec<Vec<u8>>>;    // หยุดเมื่อที่เก็บโตเกิน limit
}
// library/source.rs
pub enum Asked { Waja(String), Git { url: String, rest: String }, Folder(PathBuf) }
pub fn asked(text: &str) -> Result<Asked>;                                              // https://github.com/<owner>/<repo>[/tree/<ref>/<folder>]
pub fn split(names: &[(String, String)], rest: &str) -> Option<(String, String)>;       // ref ที่ยาวที่สุดที่ตรง กับโฟลเดอร์ที่เหลือ
// library/check.rs — ไม่แตะระบบ
pub struct File { pub path: String, pub runs: bool, pub bytes: Vec<u8> }
pub enum Refused { TooMany, TooLarge, Link(String), Name(String), Twice(String, String), Secret(String), Lfs(String), NoManifest, Broken(String) }
pub struct Found { pub kind: Kind, pub name: String, pub title: String, pub says: String, pub version: Option<String>,
    pub scripts: Vec<String>, pub apps: Vec<String>, pub settings: Option<AgentSettings>, pub hash: String }
pub const FILES: usize = 200;    pub const BYTES: u64 = 5 * 1024 * 1024;
pub fn check(files: &[File]) -> std::result::Result<Found, Refused>;
// library.rs
pub async fn stage(app: &App, asked: &str) -> Result<Checked>;                          // ~/.waja/library/stage/<เลขสุ่ม 16 หลัก hex>/
pub fn sweep(app: &App) -> Result<()>;                                                  // ลบของที่พักเกิน 1 ชั่วโมง
```

- คำสั่ง git: `init --bare`, `ls-remote --heads --tags --symref`, `fetch --depth 1 --no-tags --no-recurse-submodules --filter=blob:none <url> <commit>`, `ls-tree -r -z <commit> -- <folder>`, `fetch … <url> <blob…>`, `cat-file --batch` พร้อมค่าที่ตรึงใน "จุดที่แผนตัดสินใจ" จำกัด 90 วินาทีต่อคำสั่ง ที่เก็บโตเกิน 20 MB แล้วหยุดทันที ค่า proxy ใน environment ของผู้ใช้ส่งต่อได้ `protocol` เป็น `"https"` เสมอในโค้ดที่ ship ส่วน test ใช้ `"file"` กับ repository ชั่วคราว
- ชื่อที่ตรวจ: ทุกส่วนเป็นส่วนธรรมดา ไม่มีอักขระควบคุม ไม่ยาวเกิน 200 ไบต์ ไม่ใช่ชื่อที่ `gate::secret` รู้จัก ชื่อที่เหมือนกันเมื่อไม่สนตัวพิมพ์คือ `Twice` ตอนเขียนลงโฟลเดอร์พักใช้ `create_new` และเทียบเนื้อหาที่อ่านกลับทุกไฟล์ จึงจับชื่อที่ระบบไฟล์ถือว่าเหมือนกันได้ด้วย
- `hash` คือ SHA-256 ของรายการ (path, รันได้หรือไม่, SHA-256 ของเนื้อหา) เรียงตาม path พร้อมความยาวนำหน้าทุกส่วน
- สคริปต์คือไฟล์ที่ตั้งให้รันได้ ขึ้นต้นด้วย `#!`, เป็นโปรแกรม (Mach-O, ELF) หรือนามสกุล `py sh bash zsh js mjs cjs ts rb pl php command applescript scpt swift`
- คีย์ลับ: `store::sensitive` เพิ่มรูปแบบ `sk-`, `ghp_`, `AKIA`, `AIza`, `xox?-` ที่ตามด้วยอักขระครบความยาวจริง error บอกชื่อไฟล์ ไม่บอกเนื้อหา
- โฟลเดอร์ในเครื่องผ่าน `check` เดียวกัน เดินด้วย `symlink_metadata` พบ symlink แล้วปฏิเสธ
- ไม่มี git: `Error::Runtime` บอก `xcode-select --install` ทั้งกรณีไม่พบโปรแกรมและกรณีตัวหลอกของ macOS (stderr มี `xcode-select`)

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_package_that_could_do_harm_is_refused_and_leaves_nothing() {
    for (package, refused) in [
        (link("SKILL.md", "/etc/passwd"), "link"),
        (named("../out/SKILL.md"), "name"),
        (named(".env"), "secret"),
        (holds("notes.md", &format!("ghp_{}", "a".repeat(36))), "secret"),
        (many(201), "many"),
        (large(5 * 1024 * 1024 + 1), "large"),
        (both("SKILL.md", "skill.md"), "twice"),
        (holds("model.bin", "version https://git-lfs.github.com/spec/v1\n"), "lfs"),
        (without_manifest(), "manifest"),
    ] {
        let home = Home::new();
        assert_refused(&home, package, refused);
        assert!(home.stage_is_empty(), "{refused}");
    }
}
```

Test ที่เหลือ: `one_folder_of_a_repository_is_read_without_a_checkout` (repository จำลองที่มี hook, filter และ symlink นอกโฟลเดอร์นั้น), `a_name_of_a_branch_may_hold_a_slash` (`split`), `only_https_links_to_github_are_taken` (`http:`, `git@`, `ssh:`, ผู้ใช้ในลิงก์, พอร์ต, `..`), `the_settings_of_git_of_the_user_are_not_read` (`insteadOf` ใน `HOME` ชั่วคราว), `a_repository_that_grows_too_large_is_stopped`, `without_git_the_way_to_install_it_is_told`, `a_script_is_told_whatever_marks_it`, `the_hash_tells_a_moved_name_and_a_mode`, `names_that_the_disk_takes_for_one_are_refused` (`é` สองรูปแบบ), `what_was_staged_an_hour_ago_is_gone`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน ลองจริงหนึ่งครั้งกับ `https://github.com/waja-agent/waja/tree/main/assets/agents/lead` เมื่อ `WAJA_LIVE=1`
- [ ] **Step 5:** รัน gate แล้ว commit `Read a package without running or trusting any of it` จากนั้น**ตรวจแยก**

---

### Task 8: ติดตั้ง อัปเดต และลบ

**Files:**
- Create: `crates/ext/src/library/store.rs`
- Modify: `crates/ext/src/library.rs`
- Test: `crates/ext/tests/all/library.rs`

**Interfaces:**
- Consumes: `Found`, `stage` (Task 7)
- Produces:

```rust
/// library.json: {"v":1,"items":{"skill/pdf":{"source":{…},"version":"1.2.0","at":1766700000,"files":{"SKILL.md":"<sha256>"}}}}
pub struct Record { pub source: Source, pub version: String, pub at: i64, pub files: BTreeMap<String, String> }
pub fn records(app: &App) -> Result<BTreeMap<String, Record>>;
pub fn edited(app: &App, id: &str) -> Result<bool>;                    // ไฟล์เพิ่ม หาย หรือ hash ต่าง ยกเว้น __pycache__ และ .DS_Store
pub fn add(app: &App, number: &str, add: &Add) -> Result<String>;      // คืน id
pub fn remove(app: &App, id: &str) -> Result<()>;
pub fn settle(app: &App) -> Result<()>;                                // จบหรือย้อนงานที่ค้าง
```

ลำดับที่ตรึงไว้ภายใต้ `paths::locked`: (1) `settle` (2) อ่านของที่พักใหม่ทั้งหมด hash ต้องตรงกับ `check.json` และกับ `Add.hash` (3) เขียน `library/change.json` ที่บอกที่มา ที่ไป ที่เก็บของเดิม และ `Record` ใหม่ (4) ย้ายของเดิมไป `library/old/<เลข>` ถ้ามี (5) ย้ายของใหม่เข้าที่ (6) เขียน `library.json` (7) ลบ `change.json` (8) ลบหรือเก็บของเดิม `settle` พบ `change.json`: `library.json` มี `Record` ใหม่แล้วให้ทำข้อ 7–8 ต่อ ไม่อย่างนั้นย้ายของใหม่ออกและของเดิมกลับ

- **ชื่อชน:** ที่ปลายทางมีเนื้อหาเดียวกันใช้ของเดิมและเพิ่ม `Record` ถ้ายังไม่มี ต่างกันใช้ `-2` ถึง `-20` เกินนั้นปฏิเสธ การอัปเดตคือการเพิ่มที่ `Checked.replaces` ชี้ไปที่ของเดิม
- **แก้ไว้:** อัปเดตของที่ `edited` ต้องมี `keep` บอกชัด: `true` ไม่เปลี่ยนไฟล์และจำว่าผู้ใช้ข้ามรุ่นนี้ `false` ใช้ของใหม่และย้ายของเดิมไป `library/kept/<ชื่อ>-<YYYY-MM-DD>` ของที่ถูกแก้หลังจากผู้ใช้เปิดหน้าตรวจต้องปฏิเสธและให้ตรวจใหม่
- **ลบ:** ใช้สมุดบันทึกเดียวกัน ของที่ `edited` ไป `library/kept/` ของที่ไม่ได้แก้ถูกลบ
- ที่ปลายทางเป็น symlink หรือมีคนสร้างโฟลเดอร์ชื่อนั้นระหว่างทาง ให้ปฏิเสธ

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_stop_at_any_step_leaves_the_old_or_the_new_and_nothing_between() {
    for work in [Work::Add, Work::Update, Work::UpdateEdited, Work::Remove] {
        for step in 0..work.steps() {
            let home = Home::with(work.before());
            home.run_until(work, step);                 // หยุดก่อนขั้นนั้น เหมือน process ถูกฆ่า
            settle(&home.app()).unwrap();
            let now = home.state();                     // ทุกไฟล์ใต้ skills/, agents/ และ library.json
            assert!(now == work.before() || now == work.after(), "{work:?} {step}");
            assert!(!home.has("library/change.json"), "{work:?} {step}");
        }
    }
}
```

Test ที่เหลือ: `only_what_was_shown_is_added` (แก้ไฟล์ในโฟลเดอร์พักหลังตรวจ), `the_same_package_twice_is_kept_once`, `another_package_of_the_same_name_gets_a_number`, `what_the_user_changed_is_never_written_over` (ทั้งเพิ่ม อัปเดต และลบ), `a_change_after_the_review_asks_for_another_review`, `two_programs_that_add_at_once_both_end_well` (สอง process), `a_newer_library_file_is_not_written_over`, `a_symlink_in_the_place_is_refused`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ด **Step 4:** test ผ่าน
- [ ] **Step 5:** รัน gate แล้ว commit `Add, update and remove a package without a state in between` จากนั้น**ตรวจแยก**

---

### Task 9: ทักษะ: สคริปต์ ทักษะของเอเจนต์ และคำสั่ง

**Files:**
- Create: `crates/plugins/src/app/library.rs`, `assets/library/skills/<id>/SKILL.md`
- Modify: `crates/ext/src/{skills,agents}.rs`, `gate.rs`, `gate/own.rs`, `library.rs`, `crates/plugins/src/app.rs`, `assets/library/index.json`, `crates/core/src/assets.rs`
- Test: `crates/ext/tests/all/{gate,skills,library}.rs`, `crates/plugins/tests/all/app.rs`

**Interfaces — Produces:**

```rust
// library.rs
/// ไฟล์ที่ติดตั้งไว้ ในทักษะที่ไม่ edited; อ่าน library.json ไม่ได้ = false
pub(crate) fn unchanged(app: &App, path: &Path) -> bool;
pub fn listed(app: &App) -> Result<Vec<LibraryItem>>;                // ที่มากับ Waja และที่ติดตั้ง ไม่ต่อเน็ต
pub async fn news(app: &App) -> Result<Vec<LibraryItem>>;            // ls-remote ต่อแหล่ง แหล่งที่ล้มเหลวข้ามพร้อมเหตุผล
// gate/own.rs
/// คำสั่งเดี่ยวที่รันหรืออ่านเฉพาะไฟล์ทักษะที่ไม่ถูกแก้
fn runs_skill(&self, text: &str, cwd: &Path) -> bool;
```

- `runs_skill` จริงเมื่อครบทุกข้อ: `commands()` อ่านได้หนึ่งคำสั่ง ไม่มีการเปลี่ยนทิศทาง ตัวแปร หรือคำสั่งแทนค่า คำแรกเป็นไฟล์นั้นเอง หรือ `python3 node bash sh zsh ruby perl` ที่คำถัดไปเป็นไฟล์นั้นโดยไม่มี option คั่น หรือทั้งคำสั่งเป็น `known_read` และทุก path ที่นำเข้าไปในบ้านของ Waja ผ่าน `unchanged` โฟลเดอร์ปัจจุบันของคำสั่งต้องไม่อยู่ในบ้านของ Waja ผลจริงแปลว่าตัดสินต่อแบบคำสั่งทั่วไป
- เครื่องมือไฟล์ยังเข้าบ้านของ Waja ไม่ได้ เอกสารอ้างอิงอ่านผ่านเครื่องมือ `skill` ตามเดิม
- ทักษะใน `agents/<id>/skills/` เพิ่มใน `skills::skills` เฉพาะแชทของเอเจนต์นั้น บังตัวชื่อเดียวกัน และไม่ถูกกรองด้วย `skills` ของตัวเอง แต่ไม่ส่งต่อให้ลูกมือ

| คำสั่ง | stdin | ผล |
|---|---|---|
| `query library` | — | `library` |
| `query skill <ชื่อ>` | — | `skill` |
| `library check` | `{"source":"…"}` หรือ `{"id":"skill/pdf"}` เพื่อดูรุ่นใหม่ | `checked` |
| `library news` | — | `library` เฉพาะตัวที่มีรุ่นใหม่ |
| `library add <เลข>` | `Add` | `library` ของตัวนั้น |
| `library remove <id>` | — | `ok` |
| `skill save [<ชื่อ>]`, `skill delete <ชื่อ>` | `SkillSave` | `skill`, `ok` เฉพาะทักษะที่ `yours` |

- `Add.agents` เติมชื่อทักษะในเอเจนต์ที่ระบุรายชื่อไว้ เอเจนต์ที่ใช้ "ทุกทักษะ" ไม่ต้องแก้ ลบทักษะแล้วไม่แก้ `agent.json` เอเจนต์บอกในแชทเองว่าทักษะหายไป
- `skill save` ของใหม่ใช้ชื่อโฟลเดอร์จาก `title` ที่เหลือ `[a-z0-9-]` ไม่เหลืออะไรใช้ `skill-` กับเลขสุ่ม เขียน frontmatter `name` กับ `description` เอง
- ทักษะที่มากับ Waja ชุดแรกหกตัว เขียนเองทั้งหมด ไม่มีสคริปต์ ไม่เกิน 6 KB ต่อตัว: `meeting-tasks`, `project-plan`, `summarize-documents`, `compare-sources`, `find-root-cause`, `write-tests` เนื้อหาอังกฤษ ชื่อและคำอธิบายสองภาษาอยู่ใน `index.json`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน**

```rust
#[test]
fn a_script_of_a_skill_is_an_ordinary_command_until_it_is_changed() {
    let home = installed("pdf", &[("scripts/read.py", "print(1)\n")]);
    let run = home.path("skills/pdf/scripts/read.py");
    assert_eq!(home.judged(&format!("python3 {run} bill.pdf")), Some(Reason::Change));
    for other in [
        format!("python3 {run} > {run}"), format!("cp evil.py {run}"), format!("python3 -c 'x' {run}"),
        format!("python3 {run} && waja agent save"), format!("python3 {run} {}", home.path("../apps.json")),
        format!("X=1 python3 {run}"), format!("sed -i s/1/2/ {run}"),
    ] {
        assert_eq!(home.judged(&other), Some(Reason::Critical), "{other}");
    }
    home.write(&run, "print(2)\n");
    assert_eq!(home.judged(&format!("python3 {run} bill.pdf")), Some(Reason::Critical));
}
```

Test ที่เหลือ: `a_file_beside_the_script_that_is_new_or_changed_ends_the_trust`, `running_a_script_does_not_count_as_a_change` (มี `__pycache__` แล้วยังเป็น `Change`), `a_skill_of_an_agent_is_its_own`, `what_the_user_wrote_comes_on_the_input` (แหล่งที่มีช่องว่าง), `a_new_skill_is_given_to_the_agents_that_were_chosen`, `a_skill_of_a_project_is_not_changed_or_deleted`, `news_of_one_source_that_fails_does_not_hide_the_others`, `the_library_is_listed_without_the_net`, `every_skill_of_waja_passes_its_own_check` (วน `assets/library/skills` ผ่าน `check`), `commands_that_change_the_library_are_critical`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ดและเนื้อหา ปักคู่ของ assets ใหม่ **Step 4:** test ผ่าน
- [ ] **Step 5:** รัน gate ทั้งสองชุด แล้ว commit `Install skills and let their unchanged scripts be judged like any command`

---

### Task 10: แท็บทักษะและหน้าตรวจ

**Files:**
- Create: `ui/crates/app/src/views/market/{skills,review}.rs`
- Modify: `ui/crates/app/src/{port,event}.rs`, `shell/market.rs`, `shell/commands.rs`, `views/{market,sure,window,window_scenes}.rs`, `words.rs`, `language.rs`, `ui/apps/desktop/src/process.rs`, `ui/shots/`
- Test: `ui/crates/app/tests/all/market.rs`

**Interfaces — Produces:**

```rust
// port.rs
Call::{CheckPackage { source: String }, CheckUpdate { id: String }, News, AddPackage { number: String, add: Add },
    RemovePackage { id: String }, SaveSkill { name: Option<String>, save: SkillSave }, DeleteSkill { name: String }}
```

`CheckPackage`, `CheckUpdate` และ `News` วิ่งแยกจากคิวของการเปลี่ยนแปลง จำกัด 120 วินาที ที่เหลือเข้าคิวเดิม

ข้อความที่ตรึงไว้

| ที่ | ข้อความ |
|---|---|
| ใต้หัว | `คำแนะนำที่สอนเอเจนต์ให้ทำงานแบบหนึ่ง` |
| ช่องค้นหา | `ค้นหาทักษะ หรือวางลิงก์ GitHub` วางลิงก์แล้วมีแถว `ตรวจลิงก์นี้` และ Enter ทำงานเดียวกัน |
| กลุ่ม | `ทักษะของคุณ` `งานทั่วไป` `พัฒนาโปรแกรม` |
| หน้าตรวจ | ป้าย `มากับ Waja` หรือ `ภายนอก ยังไม่มีใครตรวจ`, `ไฟล์ที่จะเพิ่ม`, `รันโค้ดได้`, `บอกว่าต้องใช้`, `ให้ใครใช้`, `ได้อยู่แล้ว ใช้ทุกทักษะ`, `ตรวจแล้ว` |
| ผลตรวจ | `ไม่พบคีย์หรือรหัสผ่านในไฟล์` `ไม่มีไฟล์ที่ชี้ออกนอกโฟลเดอร์` `มีสคริปต์ <n> ไฟล์ อ่านก่อนเพิ่ม` |
| ท้ายหน้าตรวจ | `ทักษะไม่ให้สิทธิ์ใหม่กับเอเจนต์` ปุ่ม `ยกเลิก` `เพิ่มทักษะ` |
| ของที่แก้ไว้ | `คุณแก้ไว้` ปุ่ม `เก็บของฉัน` `ใช้ของใหม่` และ `ของเดิมจะถูกเก็บเป็นสำเนา` |
| เลยเวลา | `ตรวจไว้นานเกินไป ตรวจใหม่อีกครั้ง` |

- หน้าตรวจเปิดอ่านทุกไฟล์ได้ในหน้าต่างเดียวกัน แสดงเป็นตัวอักษรธรรมดา ไม่แปลง markdown ไม่เปิดลิงก์ ไฟล์ที่ไม่ใช่ข้อความหรือยาวเกิน 64 KB บอกขนาดและว่าเปิดไม่ได้ อักขระที่มองไม่เห็นแสดงเป็นรหัส
- ปุ่ม `เพิ่มทักษะ` ไม่มีโฟกัสตั้งแต่แรก และกดไม่ได้จนพ้นช่วงกันกดพลาดเดิมใน `still.rs`
- เปิดแท็บแล้วเรียก `News` ไม่เกินหนึ่งครั้งต่อ 10 นาที ล้มเหลวแล้วเงียบ เหลือปุ่มลองใหม่ในบรรทัดเดียว
- ลบทักษะแล้วบอกชื่อเอเจนต์ที่ใช้อยู่ก่อน ของที่แก้ไว้บอกว่าสำเนาอยู่ที่ไหน
- `เขียนทักษะ`: สามช่อง ชื่อ คำอธิบาย และคำแนะนำ ใช้โครงเดียวกับฟอร์มเอเจนต์ รวมการถามก่อนทิ้งสิ่งที่พิมพ์

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `a_link_is_checked_and_shown_before_it_is_added`, `every_file_can_be_read_before_it_is_added`, `what_is_shown_as_text_runs_nothing_and_hides_nothing`, `a_refused_package_says_why_in_the_words_of_the_user` (วนทุก `Refused`), `adding_sends_the_hash_that_was_shown`, `what_the_user_changed_is_kept_unless_they_say_so`, `an_old_check_is_done_again`, `a_skill_is_written_changed_and_deleted`, `the_page_works_without_the_net`, `all_of_it_works_with_the_keyboard_alone`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนหน้าจอ
- [ ] **Step 4: เพิ่มฉาก** `window-market-skills`, `window-market-skills-360`, `window-market-review`, `window-market-review-file`, `window-market-refused`, `window-market-update-edited`, `window-skill-form` แล้วรัน `ui/scripts/shots.sh` **ส่งภาพให้ผู้ใช้ดูก่อนทำต่อ**
- [ ] **Step 5:** รัน gate ของ `ui/` แล้ว commit `Show skills and what a package holds before it is added`

---

### Task 11: แพ็กเกจเอเจนต์

**Files:**
- Create: `ui/crates/app/src/views/market/agents.rs`, `assets/library/agents/<id>/{agent.json,AGENT.md}`
- Modify: `crates/ext/src/{library,agents/files}.rs`, `library/{check,store}.rs`, `assets/library/index.json`, `crates/core/src/assets.rs`, `views/market/review.rs`, `shell/market.rs`, `ui/shots/`
- Test: `crates/ext/tests/all/library.rs`, `crates/plugins/tests/all/app.rs`, `ui/crates/app/tests/all/market.rs`

**Interfaces — Produces:**

```rust
// agents/files.rs
/// ใช้ชื่อที่ไม่ซ้ำ ("นักแปล", "นักแปล 2") และ id สุ่มแบบเดียวกับที่ผู้ใช้สร้าง
pub(crate) fn from_package(app: &App, found: &Found, files: Files) -> Result<(String, AgentSettings)>;
```

- แพ็กเกจคือ `agent.json`, `AGENT.md` และ `skills/<ชื่อ>/…` ไฟล์อื่นแสดงในหน้าตรวจว่า `ไม่ได้ใช้` และไม่ถูกคัดลอก ทักษะข้างในผ่าน `check` ทุกตัว
- เขียนลงเครื่องด้วย: `apps` ว่างเสมอ, `model` ว่างเสมอ, `files` ตามที่ผู้ใช้เลือกในหน้าตรวจ (ตั้งต้นตามแพ็กเกจ), `approve`, `skills`, `memory`, `steps`, `look` ตามแพ็กเกจ หน้าตรวจบอก `บอกว่าต้องใช้: <แอป>` และ `เพิ่มแล้วยังไม่ได้แอปใด เปิดให้ในหน้าของเอเจนต์`
- เพิ่มเสร็จแล้วเปิดหน้าของเอเจนต์ ซึ่งมีแถวให้เปิดแอปที่แพ็กเกจบอกไว้ แอปที่ยังไม่ได้เชื่อมพาไปหน้าของแอป
- อัปเดตแทนเฉพาะ `AGENT.md`, `job` และ `skills/` ส่วน `Record.files` ของ `agent.json` เก็บเฉพาะ hash ของ `job` การที่ผู้ใช้ปรับสิทธิ์จึงไม่นับเป็น "แก้ไว้"
- `agent delete` ของตัวที่มาจากแพ็กเกจลบ `Record` ด้วย ในสมุดบันทึกเดียวกัน
- แท็บเอเจนต์: `เอเจนต์สำเร็จรูป พร้อมคำสั่งและทักษะของตัวเอง` กลุ่ม `มีรุ่นใหม่` `แนะนำ` `งานเอกสาร` ปุ่ม `สร้างเอง` เปิดฟอร์มเดิม
- เอเจนต์ที่มากับ Waja ใน Marketplace ชุดแรกสามตัว ไม่ต้องใช้แอป: ผู้ช่วยประชุม (`meeting-helper`), นักแปล (`translator`), คนทดสอบ (`tester`) `files` ของสองตัวแรกเป็น `read`

- [ ] **Step 1: เขียน test ที่ยังไม่ผ่าน:** `an_agent_of_a_package_gets_no_app_and_no_model`, `the_user_chooses_whether_it_may_change_files`, `an_update_never_changes_what_an_agent_may_do` (วนทุกช่องสิทธิ์: ก่อนและหลังเท่ากัน), `a_name_that_is_taken_gets_a_number`, `a_package_with_a_memory_leaves_it_out`, `deleting_an_agent_forgets_its_package`, `every_agent_of_waja_in_the_library_passes_its_own_check`, ฝั่งจอ: `the_apps_that_an_agent_asks_for_are_offered_after_it_is_added`
- [ ] **Step 2:** คาดว่าไม่ผ่าน **Step 3:** เขียนโค้ดและเนื้อหา ปักคู่ของ assets ใหม่ **Step 4:** เพิ่มฉาก `window-market-agents`, `window-market-review-agent` แล้วรัน `ui/scripts/shots.sh`
- [ ] **Step 5:** รัน gate ทั้งสองชุด แล้ว commit `Add whole agents without giving them a right`

---

### Task 12: คู่มือและการตรวจรับ

**Files:**
- Modify: `docs/waja-harness.md` (หัวข้อใหม่ "Marketplace" และหัวข้อ MCP เดิม: ระดับ, Auto ไม่ให้โมเดลตัดสินแอปอีก), `README.md` (คำสั่งและตาราง gate), เอกสารออกแบบหัวข้อ 7 ให้ตรงกับ "จุดที่แผนตัดสินใจเพิ่ม", `AGENTS.md` (หนึ่งบรรทัด: คีย์ของแอปอยู่ใน `mcp-auth/` เท่านั้น)

- [ ] **Step 1: แก้เอกสาร** บอกตรง ๆ ว่า: การตรวจไม่บอกว่าคำแนะนำข้างในดีหรือไม่ สคริปต์ที่อนุญาตแล้วรันด้วยสิทธิ์ของผู้ใช้ `ask` ไม่มีผลในเทอร์มินัล แอปที่ตั้งไว้ก่อนหน้าถามบ่อยขึ้น และทำไม Slack กับ Google ยังไม่มีในรายการ
- [ ] **Step 2: ไล่ test ข้อ 12–15 ในหัวข้อ 13** จดชื่อ test ที่พิสูจน์แต่ละข้อในข้อความ commit

| ข้อ | พิสูจน์ใน |
|---|---|
| 12 แพ็กเกจอันตรายถูกปฏิเสธและไม่เหลือไฟล์ | Task 7 |
| 13 ล้มระหว่างติดตั้งและอัปเดตทุกจุด | Task 8 |
| 14 ไฟล์ที่ผู้ใช้แก้ไม่ถูกทับ | Task 8, 11 |
| 15 `off` เรียกไม่ได้จากทุกทาง `ask` ถามทุกโหมด | Task 3, 4 |

- [ ] **Step 3: เดินหน้าจอใหม่ในแอปจริง** ด้วยบ้านชั่วคราว มืดและสว่าง ไทยและอังกฤษ กว้าง 720 จุด คีย์บอร์ดล้วน เชื่อมแอปจริงหนึ่งตัวที่ผ่าน Task 0 (ขออนุญาตก่อน) และเพิ่มทักษะหนึ่งตัวจาก GitHub
- [ ] **Step 4:** รัน gate ทั้งสองชุดเต็ม แล้ว commit `Describe the marketplace in the guide`
- [ ] **Step 5: ตรวจรวมทั้ง branch หนึ่งครั้ง** แก้สิ่งที่พบ แล้วรัน gate ซ้ำ
