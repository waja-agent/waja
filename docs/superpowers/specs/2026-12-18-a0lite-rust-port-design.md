# Waja P1 — Kernel ขั้นต่ำ (port จาก a0lite): เอกสารออกแบบ

วันที่ 2026-12-18 · สถานะ: รออนุมัติ

เอกสารนี้เป็นโปรเจคแรกของ [ผังรวม](2026-12-18-architecture-and-roadmap.md) หัวข้อ 5 บรรยายสถาปัตยกรรมของ kernel ทั้งตัว หัวข้อ 6 บอกว่า P1 สร้างส่วนไหน ส่วนที่เหลือเป็นของ P2 และ P6

แหล่งอ้างอิง (อ่านอย่างเดียว ไม่เคย build หรือรัน):

- a0lite `agent0ai/a0lite` commit `601a7d3` (v0.14.0, MIT) — **สเปกพฤติกรรม** ของส่วนที่ port
- opencode `anomalyco/opencode` commit `ce27919` (MIT) — รูปแบบ workspace, LLM library และ test harness

---

## 1. เจตนาและเหตุผล

สร้าง kernel ภาษา Rust ของ voice + screen agent โดย port แกนของ a0lite 0.14.0 เท่าที่โปรเจคถัดไป (protocol, จอ, เสียง) ต้องใช้

**เหตุผล (ผู้ใช้ระบุ 2026-12-18):** ต้องการแกน Rust ที่ขยายด้วยภาษาอื่นได้ เชื่อมต่อระบบอื่นได้ และรันได้ถึง Raspberry Pi ผู้ใช้เลือกลำดับแบบตัดแนวตั้ง คือทำ kernel เท่าที่จำเป็นก่อน

**ทำไมเริ่มจาก a0lite:** kernel ของ a0lite เล็ก (Python 7,010 บรรทัด ไม่มี dependency) และทุกฟีเจอร์เป็นส่วนขยายผ่าน hook งานจอและเสียงในโปรเจคถัดไปจึงเพิ่มเข้ามาเป็นโมดูลได้โดยไม่แก้ kernel การทำตามพฤติกรรมของ a0lite เป็น**วิธี**ให้ได้ kernel ที่ถูกต้องเร็ว ไม่ใช่เป้าหมายของผลิตภัณฑ์

**ข้อเท็จจริงที่กำหนดรูปงาน:**

- a0lite มี `@extensible` 201 จุด ถูก hook จริง 62 เป้าหมาย และ `@wrap` ไม่ถูกใช้เลยในโค้ดจริง
- `packages/cli-rs` ของ opencode เป็น client ของ server TypeScript ไม่มี agent loop ภาษา Rust ให้ลอก พฤติกรรม loop จึงมาจาก Python ของ a0lite
- Rust โหลดไฟล์โค้ดตอนรันไม่ได้ Plugin ภาษา Python ของ a0lite ใช้ไม่ได้

## 2. Goals, Non-goals, Anti-goals

**Goals ของ P1**

1. Agent บนเทอร์มินัลที่ใช้งานได้ผ่าน stdin และ pipe: รับข้อความ, เรียก model, รัน tool `terminal`, ตอบ, เก็บและเปิด chat เดิมได้
2. ส่วนที่ port ทำงานเหมือน a0lite 0.14.0: ลำดับ turn, schema ของ tool, รูปแบบไฟล์บนดิสก์
3. ระบบ hook แบบ typed ที่โมดูลของโปรเจคถัดไปเพิ่มเข้ามาได้โดยไม่แก้ kernel
4. Test แบบ offline ที่ทำซ้ำได้ ไม่แตะเครือข่าย
5. Build และรันได้บน macOS arm64 และ Linux (x86_64, aarch64) วัดและบันทึก peak RSS, เวลาเริ่มต้น, ขนาด binary
6. ใช้กับ LiteLLM proxy ของผู้ใช้ได้ (ผู้ใช้ระบุ 2026-12-18) และรองรับ provider พื้นฐาน: OpenAI, Anthropic, Google Gemini, OpenRouter, model ในเครื่อง และ endpoint แบบ chat-completions ใด ๆ

**Non-goals ของ P1** (อยู่ในโปรเจคอื่น ดูหัวข้อ 6)

- จอ, เสียง, protocol ของอุปกรณ์, MCP
- UI scrollback เต็มรูป (กล่อง input, markdown, status line), steer/queue, compaction
- Plugin ภายนอก, การติดตั้ง plugin, การ login ด้วยบัญชี ChatGPT (`codex`), ACP
- Windows, ตัวติดตั้ง, self-update
- ใช้ home หรือ config ร่วมกับ a0lite ที่ติดตั้งอยู่

**Anti-goals**

- Dependency หนัก: tree-sitter, WASM runtime, JS VM, `regex` ตัวเต็ม, clap
- โค้ดเฉพาะ OS หรืองานสื่อหนักใน crate ของ core (กฎข้อ 1 ของผังรวม)
- อ้างตัวเป็น Agent Zero ใน prompt, header หรือชื่อ

## 3. ข้อจำกัด

- **แพลตฟอร์ม:** macOS และ Linux โค้ด POSIX อยู่ได้เฉพาะใน crate `pty` และ `util`
- **Toolchain:** pin ใน `rust-toolchain.toml` ที่ 1.100.1 (ขยับจาก 1.98.0 เมื่อ 2026-12-18 หลังงาน P1), edition 2024, resolver 3
- **License:** MIT คงข้อความ copyright ของ Agent Zero, s.r.o. ไว้ใน `LICENSE` เพราะ prompt, `config.json` และตรรกะมาจากงานของเขา
- **Dependency ที่ shipped (direct):** `tokio`, `reqwest` (rustls), `serde`, `serde_json` (`preserve_order`), `rustix`, `libc` (ใช้เฉพาะ `localtime_r`) เพิ่มได้โดยไม่ต้องถาม: `futures-util`, `unicode-width`, `regex-lite`, ตัวให้ SHA-256 หนึ่งตัว, `getrandom` ตัวอื่นต้องขออนุมัติผู้ใช้ก่อน
- **โค้ดอ้างอิง:** ห้ามรันหรือ build โค้ดจาก repo ต้นทาง ใช้อ่านเท่านั้น
- **Git:** โฟลเดอร์ยังไม่ใช่ git repo การ `git init` และ commit ทำเมื่อผู้ใช้สั่ง

## 4. แนวทางที่พิจารณา

**ระบบ extension** (ผู้ใช้เลือก A เมื่อ 2026-12-18)

| | แนวทาง | ได้ | เสีย |
| --- | --- | --- | --- |
| **A** | Hook point แบบ typed ชุดปิด + ส่วนขยายแยก process | Type-safe, ไม่มี dependency เพิ่ม, ภาษาใดก็ได้, ส่วนขยายพังไม่ลาก agent | แทนที่ไฟล์ extension ทั้งไฟล์แบบต้นฉบับไม่ได้ |
| B | A + ฝัง Lua | ใกล้ต้นฉบับที่สุด | เพิ่ม dependency ภาษา C, ผิว API ใหญ่ขึ้นมาก |
| C | WASM หรือ dylib | เร็ว | Runtime หนัก, ABI เปราะ |

**ลำดับงาน** (ผู้ใช้เลือก ข เมื่อ 2026-12-18)

| | แนวทาง | ได้ | เสีย |
| --- | --- | --- | --- |
| ก | Port a0lite ครบก่อน แล้วค่อยทำจอและเสียง | ฐานครบ | นานกว่าจะเห็นเป้าหมายจริง และเจอส่วนเสี่ยงช้า |
| **ข** | ตัดแนวตั้ง: kernel เท่าที่ต้องใช้ แล้วไป protocol, จอ, เสียง | เห็นผลเร็ว เจอความเสี่ยงของ macOS ก่อน | ช่วงแรก UI บนเทอร์มินัลเป็นแบบพื้นฐาน |

## 5. สถาปัตยกรรมของ kernel

### 5.1 Workspace

```
AgentZero/
├─ Cargo.toml            workspace: members = ["crates/*"], [workspace.dependencies], [workspace.lints]
├─ rust-toolchain.toml   rustfmt.toml   clippy.toml   deps-allow.txt
├─ LICENSE   README.md   AGENTS.md
├─ crates/
│  ├─ util/        error type, atomic write, flock, id, hash, เวลาท้องถิ่น
│  ├─ ai/          LLM library ล้วน: Transport, SSE, Protocol, Decoder, StreamEvent, LlmError
│  ├─ ai-replay/   CassetteTransport สำหรับ test
│  ├─ pty/         bash ค้างใน PTY: spawn, run, wait, input, reset, ทำความสะอาด output
│  ├─ core/        kernel: hooks, paths, config, plugins (ค้นหา), commands, ui, dispatch
│  ├─ ext/         extension ในตัว หนึ่งโมดูลต่อหนึ่งไฟล์ของ a0lite/extensions/
│  ├─ plugins/     plugin ในตัว หนึ่งโมดูลต่อหนึ่ง plugin ของ a0lite/plugins/a0lite/
│  └─ cli/         binary `waja`: main และตารางลำดับการลงทะเบียน
├─ assets/         prompts/, skills/, config.json (ฝังใน binary)
└─ docs/
```

ชื่อผลิตภัณฑ์คือ `waja` (วาจา: คำพูด) ผู้ใช้เลือกเมื่อ 2026-12-18 ชื่อ crate คือ `waja-<ชื่อโฟลเดอร์>`

**ทิศทางการพึ่งพา** (บนพึ่งล่างไม่ได้): `util` → `ai`, `pty` → `ai-replay` → `core` → `ext` → `plugins` → `cli` test หนึ่งตัวใน `cli` อ่าน `cargo metadata` แล้วล้มถ้ามี crate พึ่งผิดทิศ (รูปแบบจาก `crates/cli/tests/deps.rs` ของ opencode)

ชั้นนี้ตรงกับชั้นของ a0lite: kernel → `extensions/` → plugin ในตัว โมดูลของ `ext` รวมอยู่ใน crate เดียวเพราะโมดูล agent กับ UI อ้างถึงกันสองทาง แยก crate แล้วจะวน

**Lints ระดับ workspace** (จาก opencode): deny `unsafe_code`, `unused_must_use`, `clippy::await_holding_refcell_ref`, `clippy::dbg_macro`, `clippy::undocumented_unsafe_blocks` และ `clippy.toml` ห้าม `print!`/`println!`/`eprintln!` นอก `core::ui` `unsafe` อนุญาตได้สองที่เท่านั้น: crate `pty` ถ้าจำเป็น (หัวข้อ 9) และ `util::time` สำหรับ `localtime_r`

### 5.2 Runtime

- `tokio` แบบ `current_thread` + `LocalSet` ทั้งโปรแกรมอยู่บน thread เดียว เหมือน asyncio ของต้นฉบับ งานสื่อหนักของโปรเจคถัดไปอยู่นอก process นี้ จึงไม่ต้องมีหลาย thread
- สถานะทั้งหมดอยู่ใน `App` ซึ่งถือเป็น `Rc<App>` แต่ละโมดูลเก็บสถานะของตัวเองใน type map ของ `App` (แทน module global ของ Python)
- **กฎการยืมสถานะ:** ห้ามถือ borrow ของสถานะข้าม `.await` และห้ามถือข้ามการเรียก hook point ใด ๆ เพราะ hook แบบ sync เรียกซ้อนกันเป็นลูกโซ่ได้ ให้อ่านค่าออกมาก่อน ปล่อย borrow แล้วจึงเรียก lint จับได้แค่กรณี `.await`
- **หนึ่ง chat ต่อหนึ่ง process** `/new`, `/clear`, `/resume`, `/reload`, `/cwd` แทนที่ process ด้วย `exec()` เหมือนต้นฉบับ
- ข้อความออกทุกอย่างผ่าน `core::ui::write` ข้อความเข้าทุกอย่างผ่าน `core::ui::read` การจับ output ต่องาน (ที่ต้นฉบับใช้ `contextvars`) ใช้ task-local
- **การยกเลิก turn เป็นแบบร่วมมือ ไม่ใช่การ drop future:** turn ถือ `Cancel` (flag + `Notify`) จุดรอทุกจุดในฟังก์ชันหลักคืน `Err(Error::Interrupted { partial })` เมื่อถูกยกเลิก hook ฝั่ง after จึงยังได้รันและเห็นว่าจบอย่างไร
- **เวลาท้องถิ่น** (ส่วน `date` ของ prompt, `created` ใน `meta.json`) ได้จาก `localtime_r` ของระบบ ใช้ UTC แทนไม่ได้ เพราะ model จะเห็นวันที่ผิดช่วงใกล้เที่ยงคืน

### 5.3 ระบบ hook

แทน `core/extensions.py`

```rust
pub struct Point<A, R> { /* name: &'static str */ }          // กุญแจแบบ typed ประกาศเป็น const ในโมดูลเจ้าของ
pub struct Call<A, R> {
    pub args: A,                 // แก้ใน before เพื่อเปลี่ยน input
    pub result: Option<R>,       // ตั้งใน before = ข้ามฟังก์ชันหลัก, แก้ใน after = เปลี่ยน output
    pub error: Option<Error>,    // ตั้ง = ยก error, ล้างใน after = กลืน error
    pub extras: Extras,          // ที่ว่างของ hook มีอายุเท่าหนึ่ง call
    /* func: ฟังก์ชันหลัก เรียกซ้ำได้ด้วย args อื่น โดยไม่ผ่าน hook */
}
impl Setup<'_> {
    pub fn before<A, R>(&mut self, p: &Point<A, R>, order: i32, f: impl Fn(&App, &mut Call<A, R>) -> Result<()>);
    pub fn after <A, R>(&mut self, p: &Point<A, R>, order: i32, f: impl Fn(&App, &mut Call<A, R>) -> Result<()>);
    pub fn wrap  <A, R>(&mut self, p: &Point<A, R>, order: i32, f: impl Fn(&App, &mut Call<A, R>, Next<A, R>) -> Result<R>);
}
```

กติกา คงตามสัญญาใน `a0lite/core/AGENTS.md` ทุกข้อ:

- ด้าน (before/after) ไม่ขึ้นกับ `order` `order` เรียงเฉพาะในด้านเดียวกัน ต่ำสุดรันก่อน เท่ากันเรียงตามลำดับลงทะเบียน wrap ที่ `order` ต่ำสุดอยู่นอกสุด
- Hook ที่คืน `Err` ไม่ถูกจับ hook ที่เหลือไม่รัน wrap รอบนอกเห็น error นั้น
- **`Call` ให้เรียกฟังก์ชันหลักซ้ำได้** (เทียบ `call.func`) โดยไม่ผ่าน hook อื่น ต้นฉบับใช้สิ่งนี้ถาม model ใหม่จาก after-hook ใช้ `wrap` แทนไม่ได้ เพราะ `wrap` รัน hook อื่นซ้ำด้วย
- **Args ที่เป็นบทสนทนาส่งเป็น handle ที่ใช้ร่วม ไม่ใช่สำเนา** เพราะ hook ของต้นฉบับแก้ข้อความในที่
- `Point` แบบ async มีคู่ของมัน (`AsyncPoint`) ที่รับ hook ทั้ง sync และ async `Point` แบบ sync รับเฉพาะ hook แบบ sync
- ทะเบียนเติมครั้งเดียวตอน boot แล้วปิด ไม่มีการถอน
- **ชื่อ hook ใช้ชื่อเดิมตรงตัว** เช่น `core.kernel.message`, `extensions.agent.sections`, `extensions.tools.invoke`

**Hook point มีชุดไหนบ้าง:** ทุกเป้าหมายที่ถูก hook ในโค้ดจริงของ a0lite 0.14.0 (ภาคผนวก ก) บวก `extensions.tools.invoke`, `extensions.tools.list_tools` และ `extensions.tools.run` `@extensible` ที่เหลือกลายเป็นฟังก์ชันธรรมดา การเลื่อนฟังก์ชันขึ้นเป็น hook point ทีหลังเป็นการแก้เล็ก ๆ ในโมดูลเจ้าของ P1 ประกาศเฉพาะ point ของโมดูลที่ P1 สร้าง (หัวข้อ 6)

### 5.4 โมดูลในตัวและ plugin ในตัว

รูปแบบจาก `plugin-abi` ของ opencode:

```rust
pub struct Plugin { pub id: &'static str, pub setup: fn(&mut Setup) -> Result<()> }
```

- ไฟล์ `a0lite/extensions/<name>.py` แต่ละไฟล์ → โมดูล `ext::<name>` ที่มี `Plugin` ของตัวเอง ชื่อและขอบเขตไม่เปลี่ยน
- Plugin ในตัว `a0lite/<name>` → โมดูล `plugins::<name>` เปิดปิดด้วยคีย์ `plugins` ใน `config.json`
- **ลำดับการลงทะเบียนต้องเท่ากับลำดับ import ของต้นฉบับ** เพราะ hook ที่ `order` เท่ากันพึ่งลำดับนี้ ต้นฉบับ import ไฟล์ตามชื่อเรียงตัวอักษร แต่ไฟล์ที่ถูก import โดยไฟล์อื่นจะลงทะเบียนก่อน `cli` ถือตารางคงที่ที่ได้จากกราฟ import ของซอร์ส (จำกัดที่โมดูลที่มีอยู่) และมี test ตรึงตารางนี้ Plugin ในตัวตามหลัง เรียงตามชื่อ
- Plugin ที่ `setup` คืน error หรือ panic ถูกปิดเฉพาะตัว รายงานทาง stderr แล้ว boot ต่อ
- โมดูลของโปรเจคถัดไป (จอ, เสียง, protocol) เข้ามาเป็น `Plugin` แบบเดียวกันนี้

### 5.5 ส่วนขยายภายนอก (ไม่อยู่ใน P1)

Plugin แยก process แบบ JSONL ออกแบบไว้แล้วในรอบก่อน: manifest ประกาศ hook, คำสั่ง และ tool; process เริ่มเมื่อถูกเรียกครั้งแรก; hook แบบถามตอบเปิดเฉพาะ point ที่เป็น async; ส่วนขยายที่ช้าหรือตายถูกปิดเฉพาะตัว P2 จะออกแบบส่วนนี้ใหม่พร้อม protocol ของอุปกรณ์และ MCP เพื่อให้ทั้งสามช่องทางใช้หลักเดียวกัน

**สิ่งที่ P1 ต้องเตรียมไว้ให้:** hook point ที่ args และ result แปลงเป็น JSON ได้ที่จุดเหล่านี้ เพราะ P2 จะเปิดให้ภายนอก: `core.kernel.start`, `core.kernel.message`, `extensions.agent.more`, `extensions.agent.turn`, `extensions.llm.complete`, `extensions.tools.invoke`

### 5.6 ชั้น LLM

**Crate `ai`** ไม่รู้จัก `core` ออกแบบตาม `opencode-ai` ที่ตัดให้เล็ก:

- `Transport` trait (`send(HttpRequest) -> HttpResponse` ที่ body เป็น stream) มี 2 ตัว: reqwest และ `CassetteTransport`
- ตัวถอด SSE เขียนเอง แบบ incremental รับ chunk ที่ตัดตรงไหนก็ได้
- `Protocol` (encode request เป็น JSON) + `Decoder` (`push(event)`/`finish()` แบบ sync) หนึ่งคู่ต่อ wire protocol P1 มีสามคู่: `chat` (chat-completions), `anthropic` (Messages API) และ `gemini` (generateContent) ส่วน `codex` อยู่นอก P1 (หัวข้อ 5.6.1)
- `StreamEvent`: `TextDelta`, `ReasoningDelta`, `ToolCallDelta`, `ToolCall`, `Finish { reason, usage }` และ `LlmError { kind, status, retry_after, partial }`
- Usage แยก cache read และ cache write เวลารอลองใหม่มี jitter และเคารพ `retry-after` ตารางรอและการลองไม่จำกัดครั้งคงตามต้นฉบับ

**รูปแบบข้อความภายในคือ JSON แบบ chat-completions** (`serde_json::Map` ที่รักษาลำดับคีย์) เหมือนต้นฉบับ รวมคีย์ `_extras` เนื้อหาแบบหลายส่วนรวมถึงรูปภาพ (`image_url` แบบ data URL) จึงผ่านได้โดยไม่ต้องมีชนิดเพิ่ม ซึ่ง P3 จะใช้ส่งภาพจอ

**โมดูล `ext::llm`** ถือ hook point (`complete`, `fetch`, `auth`, `models`, `current`, `calling`), การหา provider จาก config และการลองใหม่ **`ext::tooltext`** คือทางสำรองแบบ `<tool_call>` เป็นข้อความเมื่อ provider ไม่รองรับ function calling

### 5.6.1 Provider

Provider คือหนึ่งแถวใน `providers` ของ `config.json` รูปร่างเดิมของ a0lite: `title`, `description`, `url`, `key` (ค่าเริ่มต้น `$<NAME>_API_KEY` อ่านจาก environment หรือ `.env`), `api` (ค่าเริ่มต้น `chat`), `headers`, `body` การเพิ่ม provider แบบ chat-completions จึงเป็นการเพิ่มข้อมูลหนึ่งแถว ไม่ต้องเขียนโค้ด

| Provider | Wire protocol | ที่มา | ตรวจใน P1 ด้วย |
| --- | --- | --- | --- |
| `litellm` | `chat` | ใหม่ | proxy จริงของผู้ใช้ และ cassette |
| `openai`, `openrouter` | `chat` | preset ของ a0lite | cassette |
| `ollama`, `lmstudio`, `llamacpp`, `vllm` | `chat` | preset ของ a0lite | cassette |
| `custom` (ใส่ URL เอง) | `chat` | preset ของ a0lite | cassette |
| `anthropic` | `anthropic` | plugin ของ a0lite (137 บรรทัด) | cassette |
| `gemini` | `gemini` | plugin ของ a0lite (116 บรรทัด) | cassette |
| อีก 19 preset แบบ chat-completions เช่น Groq, DeepSeek, Mistral, xAI, Together | `chat` | ยกแถวข้อมูลมาจาก a0lite | ไม่ทดสอบทีละตัว |

ไม่รวม: `a0` (API ของ Agent Zero) และ `codex` (login ด้วยบัญชี ChatGPT ผ่าน API ที่ไม่มีเอกสารทางการ รอผู้ใช้ตัดสิน)

**LiteLLM** (ตรวจกับ docs.litellm.ai เมื่อ 2026-12-18)

- Proxy พูด chat-completions: ฟังที่ port 4000, base URL คือรากของ proxy ต่อด้วย `/v1`, key ส่งเป็น `Authorization: Bearer` จึงใช้ protocol `chat` ได้ตรง ๆ
- Preset `litellm`: `url` เริ่มต้น `http://localhost:4000/v1` ผู้ใช้ตั้งเป็นที่อยู่ proxy ของตัวเอง key อ่านจาก `LITELLM_API_KEY`
- ชื่อ model เป็น alias ที่ตั้งใน config ของ proxy ไม่มีรายการตายตัว จึงอ่านจาก `GET /models` ของ proxy
- ผ่าน proxy นี้ผู้ใช้เข้าถึง model ของทุกค่ายที่ proxy ตั้งไว้ได้ด้วย protocol เดียว

สองอย่างที่เพิ่มจากต้นฉบับ เพราะ agent นี้เรียก tool เกือบทุก turn:

1. **ส่ง `thinking_blocks` กลับ** เอกสารของ LiteLLM ระบุว่า model ของ Anthropic ที่เปิด thinking ต้องได้ `thinking_blocks` ของคำตอบก่อนหน้ากลับไปพร้อมผล tool ไม่เช่นนั้นได้ 400 ต้นฉบับทิ้ง field นี้ในเส้นทาง chat-completions Preset จึงมีคีย์ `keep`: รายการ field ของข้อความ assistant ที่เก็บไว้ใน `_extras` แล้วใส่กลับเมื่อส่งให้ provider เดิม `litellm` ตั้ง `keep: ["thinking_blocks"]` ถ้า provider ปฏิเสธ block เหล่านั้น ให้ทิ้งแล้วถามใหม่หนึ่งครั้ง เหมือนที่ plugin `anthropic` ของต้นฉบับทำ รูปร่างของ field นี้ใน stream ยังไม่ได้ยืนยันจากเอกสาร ต้องตรวจกับ proxy จริงใน phase 2
2. **Prompt cache** LiteLLM รับ `cache_control: {"type": "ephemeral"}` บน content block แล้วแปลงให้ Anthropic, Bedrock และ Gemini ส่วนค่ายอื่นไม่สนใจ field นี้ ต้นฉบับไม่ใส่ marker ในเส้นทาง chat-completions model ของ Anthropic ที่เรียกผ่าน proxy จึงไม่ได้ cache Preset จึงมีคีย์ `cache` `litellm` ตั้งเป็น `cache_control`: ตัว encode ใส่ marker ที่ system prompt และที่ข้อความสุดท้าย ผลอ่านจาก `usage.prompt_tokens_details.cached_tokens` (อ่านจาก cache) และ `usage.cache_creation_input_tokens` (เขียนลง cache)

**Anthropic และ Gemini แบบตรง** port จาก plugin ของ a0lite

- Anthropic ใช้ Messages API ไม่ใช้ชั้น OpenAI-compatible เพราะ prompt cache และการส่ง thinking block กลับเป็นของ API ตัวจริง
- พฤติกรรมตาม plugin ต้นฉบับ: thinking block ส่งกลับตามที่ได้มา, `stop_reason: "refusal"` เป็น error ที่แจ้งผู้ใช้, `max_tokens` อ่านจาก `GET /models/{id}`, cache ด้วย `cache_control` ระดับบนสุดของ request
- Gemini ส่ง key ทาง header `x-goog-api-key`
- จุดที่ plugin ของ a0lite ต่างจากเอกสารทางการของ provider ให้ยึดเอกสารทางการ จุดที่รู้แล้ว: a0lite ส่ง key ของ Anthropic เป็น bearer ส่วนเอกสารของ Anthropic ใช้ header `x-api-key` สำหรับ API key

### 5.7 Tool `terminal`

Crate `pty` port ส่วน shell จาก `extensions/terminal.py`: bash หนึ่งตัวต่อหมายเลข session รันด้วย `--noprofile --norc --noediting` ใน PTY 25×80 ปิด echo จบคำสั่งและ exit code อ่านจาก prompt `[a0:<8hex>:$?]` Schema ของ tool (`command`, `input`, `reset`, `session`, `background`) คงเดิม ส่วนที่ผูกกับ agent อยู่ใน `ext::terminal` และ `ext::background`

### 5.8 Agent loop และการเก็บ

Port ตรงจาก `agent.py` และ `chat.py`:

- Loop ไม่จำกัดรอบ tool call ในข้อความเดียวรันขนานกัน call ที่ใช้ session เดียวกันเข้าคิว ทุก call ได้ผลลัพธ์เสมอแม้ถูกขัดจังหวะ
- System prompt ถูกตรึงต่อบทสนทนา ส่วนที่เปลี่ยนส่งตามหลังเป็นข้อความ user ติดตามด้วย sha256 16 ตัวแรกใน `meta.sections`
- Chat อยู่ที่ `<home>/chats/<id>/`: `meta.json`, `messages.jsonl`, `scrollback.jsonl`, `inputs.json` รูปร่างเหมือนต้นฉบับ

### 5.9 Config root และไฟล์ติดตั้ง

- ลำดับ root, กฎ "ใกล้สุดชนะ", trust ต่อโฟลเดอร์ และตำแหน่งบันทึก เหมือน `core/paths.py` และ `core/config.py`
- **มี home ของตัวเอง ไม่ใช้ร่วมกับ a0lite:** `~/.waja` หรือที่ `WAJA_HOME` ชี้ โฟลเดอร์ config ของโปรเจคคือ `.waja` ชื่อเหล่านี้มาจากค่าคงที่เดียว
- `AGENTS.md` และ `.agents/skills` ใช้ชื่อมาตรฐานเดิม เพราะใช้ร่วมกับ agent ตัวอื่น
- Root ของตัวติดตั้ง: binary ฝัง `assets/` ไว้ ตอน boot ถ้า `<home>/app/<version>/` ยังไม่มี จะเขียนไฟล์ลงที่นั่นแบบ atomic เหตุผล: model อ่าน `SKILL.md` ผ่าน shell ด้วย path จึงต้องมีไฟล์จริงบนดิสก์

## 6. ขอบเขตของ P1

โมดูลอ้างถึงกันด้วย `Point` แบบ typed จึงต้องมีโมดูลที่ถูกอ้างอยู่ก่อน โมดูลที่ P1 ยังไม่ทำเต็ม แต่ถูกโมดูลอื่นอ้าง ให้ทำ**บางส่วน**: hook point, สถานะ และพฤติกรรมที่ไม่ใช่การวาด UI ซึ่งโมดูลของ P1 ต้องเรียก (รายการใต้ตาราง)

| ส่วน | ใน P1 | เลื่อนไป |
| --- | --- | --- |
| `util`, `ai` (protocol `chat`, `anthropic`, `gemini`), `ai-replay`, `pty` | ครบ | protocol `codex` → P6 |
| `core` | ครบ: hooks, paths, trust, config, plugins (ค้นหาโฟลเดอร์ + เปิดปิด), commands, ui, dispatch | ตัวรัน plugin ภายนอก → P2 |
| `ext` เต็ม | `llm`, `tooltext`, `tools`, `terminal`, `background`, `agent`, `chat`, `commands`, `context`, `skills`, `cwd`, `today`, `trust` | |
| `ext` บางส่วน | `input`, `session`, `progress`, `header`, `statusline`, `model`, `steer` | ส่วนที่เหลือ → P6, socket → P2 |
| `ext` ไม่ทำ | | `wait`, `compact`, `paste`, `markdown`, `params`, `reasoning`, `cache`, `title`, `info`, `plugins`, `github` → P6 |
| `plugins` | `pipe`, `anthropic`, `gemini` | `goal`, `heal`, `image`, `tips`, `transcript`, `acp`, `codex` → P6; `update` ไม่ port |

**โมดูลที่ทำบางส่วน ทำอะไรใน P1:**

- `input`: ต้นฉบับผูกการเก็บ chat ไว้กับโมดูลนี้ จึงต้องมีพฤติกรรมจริง ไม่ใช่โครงเปล่า
  - stdin และ stdout เป็น TTY = โหมดเทอร์มินัล: สร้าง chat, อ่านทีละบรรทัด, บันทึกทุกบรรทัดที่ส่งลง `inputs.json` และ scrollback stdin ที่ไม่ใช่ TTY ไม่บันทึก chat เว้นแต่ใช้ `--isolated` เหมือนต้นฉบับ
  - แสดง chat เดิมซ้ำเป็นข้อความเรียบตอน resume
  - ธง "อยู่ใน session" ที่โมดูลอื่นตรวจ
  - Dialog ทุกชนิดคืน error ว่าถามผู้ใช้ไม่ได้
  - รับ SIGINT: ระหว่าง turn = ยกเลิก turn, ตอนว่าง = ปิดและออกด้วยรหัส 130
- `session`: แยก argv (`--config`, `--isolated`), รับคำสั่งและจับ output ให้ `pipe`, ตั้ง `WAJA_SESSION` และ `WAJA` ใน environment ไม่มี socket: `--session=` ถูกปฏิเสธ และ process ลูกรันแยกเอง กันการเปิด chat เดียวกันสอง process ด้วย `flock` แบบ exclusive บนไฟล์ `<home>/locks/<id>.lock` ตลอดอายุ process (ไม่ lock โฟลเดอร์ chat เพราะโฟลเดอร์นั้นยังไม่มีก่อนข้อความแรก)
- `progress`: แสดงข้อความของ model และการเรียก tool แบบเรียบ ปิดได้ที่ `begin` เพื่อให้ `pipe` ปิดได้เหมือนต้นฉบับ
- `header`, `statusline`: ชนิดข้อมูลและฟังก์ชันที่โมดูลอื่นเรียก
- `model`: เฉพาะคำสั่งแบบพิมพ์ ไม่มี dialog
  - `provider <name> [url]`: URL ที่ให้มาถูกบันทึกเป็น `url` ของ provider นั้น ใช้กับ LiteLLM, model ในเครื่อง และ `custom`
  - `model <id>`
  - `models`: แสดงรายการจาก `GET /models` ของ provider
- `steer`: เฉพาะคำสั่ง `/stop` ซึ่งเป็นทางเดียวที่ client ของ `pipe` ขัดจังหวะ turn ได้

**ผลของการตัดที่ผู้ใช้จะเจอใน P1:**

- อินพุตเป็นการอ่านบรรทัดธรรมดา ข้อความของ model และการเรียก tool แสดงเป็นข้อความเรียบ ๆ ไม่มีกล่อง input, markdown หรือ status line วางข้อความหลายบรรทัดจะกลายเป็นหนึ่งข้อความต่อบรรทัด
- เลือก provider และ model ด้วยคำสั่ง `provider <name> [url]` และ `model <id>` ดูชื่อ model ด้วย `models` ใส่ key ทางตัวแปร environment หรือ `.env` เช่น `LITELLM_API_KEY` ยังไม่มี dialog ให้เลือก `--config` มีผลกับ process นั้นเท่านั้น ไม่ตามไปหลัง `/new` หรือ `/resume` เหมือนต้นฉบับ
- โฟลเดอร์โปรเจคที่ยังไม่ trust ถูกข้ามพร้อมแจ้งหนึ่งบรรทัด trust ด้วยคำสั่ง `trust` ยังไม่มี dialog ถาม
- ไม่มี compaction: chat ที่ยาวเกิน context ของ model จะได้ error จาก provider ต้องเริ่ม chat ใหม่
- ส่งข้อความแทรกระหว่าง turn ไม่ได้ ขัดจังหวะได้ด้วย Ctrl+C หรือ `/stop`
- `/cleanup` ลบ chat เก่าโดยไม่ถามยืนยัน และ `resume` ที่ไม่ระบุ id แสดงแค่รายการ
- Model ตอบว่างเปล่าจะจบ turn เงียบ ๆ (`heal` อยู่ใน P6) และค่า `body` ต่อ model ยังไม่ถูกใช้ (`params` อยู่ใน P6)
- ตั้งระดับ reasoning ไม่ได้ ใช้ค่าเริ่มต้นของ model (`reasoning` อยู่ใน P6)

## 7. Test harness และเกณฑ์คุณภาพ

- **Contract test** port จาก `tests/test_*.py` ของ a0lite เป็น integration test ต่อ crate (`tests/all/main.rs` หนึ่ง binary ต่อ crate) **port ตามโมดูล ไม่ใช่ตามไฟล์** เพราะไฟล์ test ของต้นฉบับคร่อมหลายโมดูล test แต่ละตัวมาพร้อมโมดูลที่มันทดสอบ ทุก test ใช้ home ชั่วคราว และไม่แตะเครือข่าย
- **Cassette replay** (จาก `opencode-ai-replay`): ไฟล์ JSON `{version, interactions: [{request, response}]}` จับคู่ request แบบตรงตัวหลังลบความลับ, ตรวจว่าใช้ครบทุก interaction, และตัด body เป็น chunk ขนาดอื่นได้ Cassette ชุดแรกสร้างจาก SSE ที่ test ของ a0lite เสิร์ฟเอง
- **Chunk invariance:** สำหรับตัวถอด SSE และ `Decoder` ผลจากการป้อนทั้งก้อนต้องเท่ากับการป้อนโดยตัดที่ทุกตำแหน่ง เขียนเป็น loop ธรรมดา ไม่เพิ่ม dependency
- **Test tool จริง:** รัน bash จริงใน PTY เหมือน `test_tools.py`
- **Test โครงสร้าง:** ทิศทาง crate, `deps-allow.txt` ต้องตรงกับ dependency graph ที่ shipped, และตารางลำดับการลงทะเบียน
- **เกณฑ์ผ่านของทุก phase:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`

## 8. ลำดับงานของ P1

| Phase | เนื้อหา | พิสูจน์ด้วย |
| --- | --- | --- |
| 0 | Workspace, lints, toolchain, test โครงสร้าง, `util`, ชนิดข้อมูล transport ของ `ai`, `ai-replay` | test โครงสร้างและ test ของ cassette |
| 1 | `core` ทั้งหมด | ส่วนของ `test_core.py` ที่ใช้ core ล้วน |
| 2 | `ai` (SSE, protocol `chat`) + `ext::llm`, `ext::tooltext`, ตาราง preset รวม `litellm` พร้อม `keep` และ `cache` | ส่วน chat-completions ของ `test_llm.py` ด้วย cassette; test แบบ live ที่รันเฉพาะเมื่อตั้งตัวแปร environment: หนึ่งคำถามที่มี tool call กับ LiteLLM proxy ของผู้ใช้ แล้วบันทึกเป็น cassette ที่ลบความลับแล้ว |
| 3 | `pty` + `ext::tools` + ส่วนของ `ext::input`, `statusline`, `header` ที่ไม่ขึ้นกับ phase หลัง | test ของ `pty` กับ bash จริง |
| 4 | `ext::chat`, `session`, `progress`, `agent`, `terminal`, `background`, `commands`, `steer` (`/stop`), `model` (คำสั่ง) + plugin `pipe` | ส่วนที่เกี่ยวของ `test_tools.py` และ `test_chat.py`; หนึ่ง turn ครบวงจรผ่าน `pipe` กับ cassette |
| 5 | `ext::context`, `skills`, `cwd`, `today`, `trust` + ส่วนที่เหลือของ `header` | `test_skills.py`, ส่วนที่เหลือของ `test_core.py`; งานจริงหนึ่งงานกับ LiteLLM proxy ของผู้ใช้ |
| 6 | Protocol `anthropic` และ `gemini` ใน `ai` + `plugins::anthropic`, `plugins::gemini` + วัดผล | test ของ a0lite ที่เกี่ยวกับสอง provider นี้ ด้วย cassette; ตัวเลข RSS, เวลาเริ่มต้น, ขนาด binary; ยืนยันการ build บน Linux aarch64 |

Phase 5 เพิ่มส่วน `cwd` และ `date` เข้า system prompt ซึ่งเปลี่ยน request ที่ cassette ของ phase 4 จับคู่ไว้ fixture ของ test จึงตรึงค่าทั้งสองไว้

P1 เสร็จเมื่อ: (1) หนึ่ง turn ที่มีการเรียก tool หลายครั้งผ่านครบวงจรใน test แบบ offline, (2) session แบบโต้ตอบผ่าน stdin ทำงานจริงหนึ่งงานกับ LiteLLM proxy ของผู้ใช้ และเปิด chat เดิมต่อได้, (3) protocol `anthropic` และ `gemini` ผ่าน test แบบ cassette, (4) เกณฑ์ในหัวข้อ 7 ผ่าน

ข้อ (2) ต้องใช้ที่อยู่ proxy, ชื่อ model และ key จากผู้ใช้ ผู้ใช้ตั้ง key เองใน `.env` ไม่ส่งผ่านแชต การทดสอบ Anthropic และ Gemini กับ API จริงทำเมื่อผู้ใช้มี key ของค่ายนั้น ขนาดประมาณ 6,700 บรรทัด Rust ไม่รวม test (ประมาณการ)

## 9. สิ่งที่ปล่อยให้ผู้สร้างตัดสินใจ

- รูปร่างภายในของทะเบียน hook, วิธีทำ `AsyncPoint`, และชนิดของ handle บทสนทนา
- วิธีให้ bash มี controlling terminal: ใช้ API ที่ปลอดภัยถ้า toolchain ที่ pin รองรับ ถ้าไม่ ใช้ `unsafe` บล็อกเดียวใน crate `pty` พร้อมคำอธิบาย
- เลือกระหว่างเขียนตัวสแกนเองกับ `regex-lite` ในแต่ละจุดที่ต้นฉบับใช้ `re`
- ตัวให้ SHA-256 และตัวสุ่ม id
- วิธียืนยันการ build บน Linux aarch64 (cross-check, container หรือเครื่องจริง)
- เวอร์ชัน crate ที่แน่นอน (ตรวจจาก registry ตอนลงมือ)
- การแบ่ง test ภายในแต่ละ crate
- รูปแบบการแสดงข้อความของ model และ tool แบบเรียบใน P1

## 10. สิ่งที่ผู้เขียนตัดสินใจเอง

ผู้ใช้เลือกแนวทาง A และลำดับ ข ข้อต่อไปนี้ผู้ใช้ไม่ได้เลือก เป็นการตัดสินใจของผู้เขียน แก้ได้ทุกข้อ:

1. **เส้นแบ่งของ P1** ตามตารางในหัวข้อ 6 รวมถึงการเลื่อน compaction และ UI เต็มรูปไป P6
2. **Home ของตัวเอง** (`~/.waja`) ไม่ใช้ร่วมกับ a0lite ต่างจากรอบก่อนที่เสนอให้ใช้ร่วม เพราะเป้าหมายเปลี่ยนเป็นผลิตภัณฑ์ของตัวเอง
3. **การนำชื่อ `waja` ไปใช้** ผู้ใช้เลือกชื่อ ส่วนรูปแบบเป็นของผู้เขียน: binary `waja`, crate `waja-*`, home `~/.waja`, โฟลเดอร์โปรเจค `.waja` และตัวแปร environment `WAJA_*`
4. **Dependency:** `tokio` current-thread, `reqwest` + rustls, และ `libc` สำหรับเวลาท้องถิ่น (มี `unsafe` จุดที่สองใน `util::time`)
5. **Prompt เริ่มจากของ a0lite แล้วแก้จุดที่ระบุตัว:** บรรทัดแรกของ `system.md` ("Agent Zero Lite on user's machine") เปลี่ยนเป็นชื่อ Waja ส่วนอื่นคงเดิม
6. **Header ระบุตัว:** ตัด `HTTP-Referer`, `X-Title` และ `X-OpenRouter-Categories` ของ Agent Zero ออกจาก preset OpenRouter ตัด provider `a0` (API ของ Agent Zero) ออกจาก preset และใช้ `User-Agent: waja/<version>`
7. **Skill `a0lite_docs` ไม่นำมา** เพราะบรรยายการขยายด้วย Python เขียน skill ของตัวเองเมื่อมีส่วนขยายภายนอกใน P2
8. **ฟีเจอร์เสริมจาก opencode** (permission, จำกัดรอบ, จำกัดการลองใหม่, เก็บ output ฉบับเต็ม) ไม่อยู่ใน P1 ส่วนการกั้นการกระทำจะออกแบบใน P3 พร้อม safety gate ของจอ
9. **`AGENTS.md` ไฟล์เดียวที่ราก** บันทึกกฎของโปรเจคและคำสั่งตรวจ
10. **โค้ดอ้างอิง** clone ไว้ที่ `.reference/` (a0lite `601a7d3`, freefall `6557f21`) และ ignore จาก git
11. **เทอร์มินัลจริงนับเป็นโหมดเทอร์มินัล** แม้ P1 อ่านแค่ทีละบรรทัด chat จึงถูกบันทึกและเปิดต่อได้
12. **เพิ่มคำสั่ง `provider`, `model` และ `/stop`** เข้ามาใน P1 ทั้งที่โมดูลเจ้าของ (`model`, `steer`) ส่วนใหญ่อยู่ใน P6 เพราะไม่มีแล้วตั้งค่า model และขัดจังหวะผ่าน `pipe` ไม่ได้
13. **Ctrl+C ยกเลิก turn** เป็นพฤติกรรมใหม่ ต้นฉบับที่ไม่มีกล่อง input จะออกจากโปรแกรมทันที
14. **กันเปิด chat ซ้อนด้วย `flock`** แทน socket ของต้นฉบับ จนกว่า P2 จะมีช่องทางเชื่อมต่อ
15. **ชุด provider ของ P1** ตามตารางในหัวข้อ 5.6.1 ผู้ใช้ระบุ LiteLLM และขอ provider พื้นฐาน ส่วนรายการเป็นของผู้เขียน: ดึง `anthropic` และ `gemini` จาก P6 มาเป็น phase สุดท้ายของ P1 และยก preset แบบ chat-completions ของ a0lite มาทั้งชุดยกเว้น `a0`
16. **สองอย่างที่เพิ่มให้ LiteLLM นอกเหนือต้นฉบับ:** ส่ง `thinking_blocks` กลับ และใส่ marker ของ prompt cache
17. **Anthropic เรียกผ่าน `ai` crate ของเราเอง ไม่ใช้ Rust SDK ทางการ** (crate `anthropic` ยังเป็น beta และต้องมี C compiler) เหตุผล: ทุก provider ผ่าน `Transport` ตัวเดียว test แบบ cassette จึงใช้ได้กับทุก provider และไม่เพิ่ม dependency
18. **คำสั่ง `provider <name> [url]` และ `models`** เป็นของ port นี้ ต้นฉบับถาม URL และแสดงรายการ model ผ่าน dialog
19. **เมื่อ plugin ของ a0lite ต่างจากเอกสารทางการของ provider ให้ยึดเอกสารทางการ**

## ภาคผนวก ก: เป้าหมายที่ถูก hook ใน a0lite 0.14.0

**core:** `commands.list_commands`, `config.load`, `extensions.configure`, `kernel.answer`, `kernel.answered`, `kernel.message`, `kernel.run`, `kernel.start`, `ui.clear`, `ui.read`, `ui.write`

**extensions.agent:** `content`, `go_on`, `keep`, `more`, `restart`, `say`, `sections`, `stream`, `turn`, `work`

**extensions.chat:** `change`, `end`, `load`, `old` · **extensions.commands:** `cleanup`, `reload`, `restart`, `shutdown` · **extensions.compact:** `compact`, `report`, `summary`

**extensions.input:** `above`, `asking`, `completions`, `echo`, `hints`, `insert`, `layout`, `notes`, `prompt`, `refresh`, `resized`, `run`, `show`, `trace`

**extensions.llm:** `auth`, `complete`, `current`, `fetch`, `models` · **extensions.model:** `choose_provider` · **extensions.plugins:** `download`, `manage`, `manifest`

**extensions.progress:** `begin`, `rows`, `tint` · **extensions.session:** `receive` · **extensions.statusline:** `items` · **extensions.tools:** `finish`, `start`, `title`

รายการนี้มาจากการค้น decorator `@before/@after/@wrap` การลงทะเบียนที่ไม่ใช่ decorator (เช่น `@command`, `@tool`) ต้องตรวจจากซอร์สตอนวางแผน

## ภาคผนวก ข: ค่าคงที่สำคัญจากต้นฉบับ

| ค่า | ที่มา |
| --- | --- |
| Output ของ tool ตัดที่ 20,000 ตัวอักษร เก็บ 10,000 แรกและ 10,000 ท้าย | `extensions/tools.py` |
| ตัวจับเวลา `run` = (30, 30, 240, 2) วินาที, `wait` = (120, 60, 600, 2), poll 0.05 วินาที | `extensions/terminal.py` |
| สตรีมขาด: ถามใหม่ได้ 3 ครั้งติดกัน | `extensions/agent.py` |
| ลองใหม่เมื่อ 408, 429, ≥500 และ error เครือข่าย ตารางรอ `((0,60),(900,300),(7200,900))` | `extensions/llm.py` |
| HTTP timeout 600 วินาที, ตัด error body ที่ 500 ไบต์ | `extensions/llm.py` |
| Chat id 10 ตัวจาก `[a-z0-9]` | `extensions/chat.py` |
