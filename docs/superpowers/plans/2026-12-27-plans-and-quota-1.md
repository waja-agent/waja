# แผน ChatGPT และโควต้าคงเหลือ (ส่วนที่ 1 และ 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ล็อกอิน ChatGPT แล้วใช้โมเดลในแผนใน Waja ได้ และเห็นโควต้าคงเหลือของ Codex กับ OpenCode Go ในหน้าผู้ให้บริการ

**Architecture:** ผู้ให้บริการใหม่ `chatgpt` เป็นปลั๊กอินแบบเดียวกับ `anthropic` คุยผ่าน protocol ใหม่ `responses` ใน `crates/ai` ตัวล็อกอินใช้ชิ้นส่วน loopback และ PKCE ร่วมกับการเชื่อมแอป โควต้าอ่านด้วยคำสั่งสั้น `waja query quota` ซึ่งถามแต่ละเจ้าแยกกัน จอได้แค่ผลที่อ่านแล้ว

**Tech Stack:** Rust 1.100.1 (edition 2024), tokio, reqwest (rustls), serde_json, sha2, getrandom, Rune ไม่มี dependency ใหม่

**Spec:** `docs/superpowers/specs/2026-12-27-plans-and-quota-design.md` (อนุมัติ 2026-12-27) แผนนี้ทำหัวข้อ 5, 6, 8, 9 (ยกเว้น `runs`) และ 10 ข้อ 1–4 ส่วน Claude Code (หัวข้อ 7) มีแผนของตัวเอง

## Global Constraints

- Gate ก่อนทุก commit: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- Gate ของ `ui/` ก่อน commit ที่แตะ `ui/` หรือ `crates/protocol`: `cargo build -p waja-cli && cd ui && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo check -p waja-web --target wasm32-unknown-unknown`
- Protocol รุ่น 2 เพิ่มอย่างเดียว แก้ `protocol/waja.schema.json` ก่อนโค้ด
- Token ของ ChatGPT อยู่ใน `~/.waja/model-auth/chatgpt.json` เท่านั้น (โฟลเดอร์ 0700 ไฟล์ 0600) ไม่อยู่ใน argv, environment, `config.json`, ข้อผิดพลาด, log, `query` หรือ `Debug`
- Token ส่งไปได้แค่ `https://api.openai.com/v1` และ `https://auth.openai.com/api/accounts/oauth/token` แม้ config ของโปรเจกต์จะเปลี่ยน `url` ของ `chatgpt`
- Test offline ด้วยบ้านชั่วคราวและ transport ปลอม ไม่แตะ `~/.waja`, `~/.codex` หรือบัญชีจริง รัน `waja` ด้วย environment ที่ล้างแล้ว
- Repository เป็นสาธารณะ: ไม่มีชื่อบัญชีหรือตัวเลขโควต้าจริงของใครใน test และเอกสาร
- หนึ่ง commit ต่อ task หลัง gate ผ่าน บน branch `plans-and-quota` ไม่ push

## Review Focus

1. Config ของโปรเจกต์ตั้ง `providers.chatgpt.url` เป็นที่อื่น: ไม่ส่ง token ไป (Task 3)
2. แผนถึงขีดจำกัด (429): จบทันทีพร้อมลิงก์ ไม่วนลองซ้ำไม่รู้จบแบบ 429 อื่น (Task 3)
3. สลับจากผู้ให้บริการอื่นกลางแชท: reasoning ของเจ้าอื่นไม่ถูกส่งไป และของ ChatGPT ที่ถูกปฏิเสธไม่ทำให้แชทตาย (Task 2, 3)
4. `codex` ค้างหรือไม่มีใน `PATH`: หน้าโควต้ายังขึ้นเจ้าอื่นภายใน 20 วินาที (Task 4)
5. ผู้ใช้ปิดเบราว์เซอร์กลางทางแล้วกดล็อกอินใหม่: ครั้งใหม่ใช้ได้ ครั้งเก่าไม่ค้างพอร์ต (Task 3, 5)

---

### Task 1: Protocol ของโควต้าและการล็อกอิน

**Files:**
- Modify: `protocol/waja.schema.json`, `crates/protocol/src/query.rs`, `crates/protocol/src/lib.rs`, `crates/plugins/src/app.rs`
- Create: `crates/protocol/src/quota.rs`
- Test: `crates/protocol/tests/all/examples.rs`

**Interfaces (Produces):**

```rust
pub struct Quota { pub id: String, pub title: String, pub state: QuotaState, pub windows: Vec<QuotaWindow>,
    pub read: Option<i64>, pub why: Option<String>, pub help: Option<String> }
pub enum QuotaState { Ok, SignedOut, Missing, Off, Unreadable, Unknown } // ok signed_out missing off unreadable
pub struct QuotaWindow { pub name: String, pub minutes: Option<u64>, pub used: u64, pub resets: Option<i64> }
impl QuotaWindow { pub fn left(&self) -> u64 } // 100 - used ไม่ต่ำกว่า 0
Query::Quota(Vec<Quota>)
ProviderItem.sign_in: bool // เขียนเฉพาะเมื่อ true, ไม่มี = false
```

`name` เป็น `five_hour`, `week`, `month` หรือ `other` `help` เป็นคำสั่งหรือลิงก์ที่ผู้ใช้ทำต่อได้

- [ ] Test: ตัวอย่างไปกลับของ `quota` ทุก `state`, `used` เกิน 100 อ่านเป็น 100, state ที่ไม่รู้จักเป็น `Unknown`, `providers` เดิมที่ไม่มี `sign_in` ยังอ่านได้
- [ ] แก้ schema แล้วโค้ด รัน `cargo test -p waja-protocol` และ `cargo build -p waja-protocol --target wasm32-unknown-unknown`
- [ ] Gate ทั้งสอง แล้ว commit "Tell of quotas and of signing in to a provider in the protocol"

### Task 2: Responses API

**Files:**
- Create: `crates/ai/src/responses.rs`, `crates/ai/tests/all/responses.rs`
- Modify: `crates/ai/src/lib.rs`, `crates/ai/tests/all/main.rs`

**Interfaces (Produces):** `pub struct Responses; impl Protocol for Responses` และ `pub const KEPT: &str = "responses.items"`

การแปลงคำขอ (`POST /responses`):

| จาก | เป็น |
|---|---|
| ข้อความ `system` ทั้งหมด | `instructions` คั่นด้วยบรรทัดว่าง |
| `user` | `{role:"user", content:[input_text \| input_image]}` |
| `assistant` ที่มี `_extras[KEPT]` ของผู้ให้บริการและโมเดลเดียวกัน | output items เดิมทุกชิ้น |
| `assistant` อื่น | `{role:"assistant", content:[output_text]}` ตามด้วย `function_call` |
| `tool` | `function_call_output` (ข้อความ หรือรายการเมื่อมีรูป) |
| `tools` | `{type, name, description, parameters, strict:false}` |
| `body.reasoning_effort` | `reasoning: {effort, summary:"auto"}` |
| `body.verbosity` | `text: {verbosity}` |

`store: false` และ `stream: true` เสมอ และตัดช่องที่ปลายทางไม่รับ: `background conversation max_output_tokens max_tokens max_tool_calls metadata moderation multi_agent prompt prompt_cache_retention previous_response_id safety_identifier temperature top_logprobs top_p truncation user`

เก็บ output items (`KEPT`) เฉพาะเมื่อมี `reasoning` และทุกชิ้นมี `encrypted_content`

- [ ] Test การแปลง: ตารางข้างบนครบทุกแถว, items ของผู้ให้บริการอื่นหรือโมเดลอื่นไม่ถูกส่ง, ช่องต้องห้ามใน `body` หาย
- [ ] Test stream: ข้อความ, สรุปความคิด, เครื่องมือสองตัวในคำตอบเดียว, `response.incomplete` เพราะ `max_output_tokens` เป็น `truncated`, `response.failed` และ `error` เป็นข้อผิดพลาด (`server_error`, `rate_limit_exceeded`, `*_unavailable` ลองใหม่ได้ นอกนั้นไม่), หยุดกลางทางยังได้ข้อความที่มาแล้ว, `usage` เป็นชื่อแบบ chat completions พร้อม `cached_tokens` และ `reasoning_tokens`
- [ ] เขียนโค้ด, `cargo test -p waja-ai`, gate, commit "Speak the Responses API"

### Task 3: ผู้ให้บริการ `chatgpt`

**Files:**
- Create: `crates/ext/src/signin.rs` (ย้าย `base64` และการรับ callback มาจาก `tools/integrations/oauth.rs`), `crates/plugins/src/chatgpt.rs`, `crates/plugins/src/chatgpt/sign_in.rs`, `crates/plugins/src/app/provider.rs`, `crates/plugins/tests/all/chatgpt.rs`
- Modify: `crates/ext/src/llm.rs`, `crates/ext/src/lib.rs`, `crates/ext/src/tools/integrations/oauth.rs`, `crates/plugins/src/app.rs`, `crates/plugins/src/lib.rs`

**Interfaces (Produces):**

```rust
// waja_ext::signin
pub fn base64_url(input: &[u8]) -> String;
pub fn challenge(verifier: &str) -> String;
pub async fn callback(listener: TcpListener, redirect: &Url, state: &str) -> Result<BTreeMap<String, String>>;
pub async fn post_form(app: &App, url: &str, pairs: &[(&str, &str)]) -> Result<Value>;
// waja_ext::llm::Provider
pub sign_in: bool
// waja_plugins::chatgpt
pub(crate) async fn connect(app: &App, visit: &dyn Fn(&str) -> Result<()>) -> Result<()>;
pub(crate) fn disconnect(app: &App) -> Result<()>;
pub(crate) fn signed_in(app: &App) -> bool;
```

ค่าที่ตรึง: ที่อยู่ `https://auth.openai.com/api/accounts/{authorize,oauth/token}`, scope `openid profile email offline_access resource.invoke chatgpt.tokens.use.direct`, resource `https://api.openai.com/v1`, callback `http://127.0.0.1:1455/auth/callback` ถ้าไม่ว่างใช้พอร์ตใดก็ได้, รอ 15 นาที, ต่ออายุเมื่อเหลือไม่ถึง 60 วินาที

- ต่ออายุใน hook ก่อน `llm::FETCH` ใต้ lock `model-auth/chatgpt.lock` แล้วอ่านไฟล์ซ้ำก่อนถาม `AUTH` อ่าน token จากไฟล์อย่างเดียว และให้เฉพาะเมื่อ `url` คือที่ตรึงไว้
- `invalid_grant`, `invalid_refresh_token`, `token_expired`, `refresh_token_expired`, `refresh_token_invalidated`, `refresh_token_reused` ลบ token แต่เก็บ client id และ host id ไว้ล็อกอินครั้งต่อไป
- `disconnect` ลบทั้งไฟล์
- รายชื่อโมเดลจาก `GET /models`: `models[]` ที่ `visibility == "list"` ใช้ `slug`
- ข้อความเมื่อถึงขีดจำกัด: "ChatGPT plan limit reached. See https://chatgpt.com/settings/usage" เป็น `Error::Runtime`

- [ ] Test ล็อกอิน: สำเร็จครั้งแรกและครั้งที่สอง (ใช้ client id เดิม), `state` ผิด, `nonce`/`aud`/`iss` ผิด, หมดอายุ, ไม่ได้ scope ของแผน, ปฏิเสธในเบราว์เซอร์ ทุกกรณีที่พลาดไม่มีไฟล์ และไม่มีค่า token ในผลลัพธ์ใด
- [ ] Test ใช้งาน: ส่ง token ถูก, ต่ออายุครั้งเดียวเมื่อเรียกพร้อมกันสองทาง, `url` อื่นไม่มี `Authorization`, 429 ของแผนไม่ลองซ้ำ, 400 ที่มี items เก่าลองใหม่โดยไม่มี, สิทธิ์ไฟล์ 0600
- [ ] เขียนโค้ด, gate, commit "Sign in with ChatGPT and use the models of the plan"

### Task 4: อ่านโควต้า

**Files:**
- Create: `crates/plugins/src/quota.rs`, `crates/plugins/tests/all/quota.rs`
- Modify: `crates/plugins/src/app.rs`, `crates/plugins/src/lib.rs`, `crates/util/src/child.rs`

**Interfaces (Produces):** `pub(crate) async fn all(app: &App) -> Vec<Quota>` ลำดับ `codex`, `opencode-go`, `opencode-zen` เจ้าหลังมีเฉพาะเมื่อมี key ของ `waja-zen`

- Codex: หา `codex` ใน `PATH` ของแอป เปิด `codex app-server` ด้วย environment แค่ `HOME USER PATH SHELL TMPDIR LANG CODEX_HOME` ส่ง `initialize`, `initialized`, `account/rateLimits/read` แล้วปิด ใช้ `rateLimits.primary` และ `secondary` ข้ามที่เป็น `null` ชื่อช่วงมาจาก `windowDurationMins` (300 = `five_hour`, 10080 = `week`, 40320–44640 = `month`, อื่น = `other`)
- Go: `GET https://opencode.ai/inference/go/v1/usage` ด้วย key ของ `waja-go` เฉพาะเมื่อ `url` ขึ้นต้น `https://opencode.ai/` 401 = `signed_out`, 403 = `unreadable` พร้อมเหตุผล
- แต่ละเจ้าไม่เกิน 20 วินาที ข้อผิดพลาดเป็น `state` ไม่ใช่ error ของคำสั่ง

- [ ] Test ด้วยสคริปต์ `codex` ปลอมในโฟลเดอร์ชั่วคราว: สองช่วง, ช่วงเดียว, ยังไม่ล็อกอิน, ค้าง, ตาย, ไม่มีโปรแกรม และไม่ได้รับตัวแปรอื่น
- [ ] Test Go: สามช่วง, 401, 403, ไม่มี key (ไม่ถามเครือข่าย), `url` ถูกเปลี่ยน
- [ ] เขียนโค้ด, ลอง `waja query quota` กับ Codex จริงในบ้านชั่วคราว, gate, commit "Read what is left of the plans"

### Task 5: หน้าจอ

**Files:**
- Create: `ui/crates/app/src/shell/plans.rs`, `ui/crates/app/src/views/setup/preferences/plans.rs`
- Modify: `ui/crates/app/src/{shell,event,port,words,language}.rs`, `ui/crates/app/src/shell/commands.rs`, `ui/crates/app/src/views/setup.rs`, `ui/crates/app/src/views/setup/preferences.rs`, `ui/crates/app/src/views/window_scenes.rs`, `ui/apps/desktop/src/process.rs`, `README.md`
- Test: `ui/crates/app/tests/all/{shell,window,setup}.rs`

**Interfaces (Produces):** `Action::ReadQuota`, `Action::SignIn { provider }`, `Action::StopSignIn`, `Action::SignOut { provider }`, `Shell::quota() -> Option<&[Quota]>`, `Shell::signs_in() -> Option<&Signing>`

- ถามเมื่อเปิดหน้าและเมื่อกด **อ่านใหม่** ระหว่างถามไม่ถามซ้ำ ผลเก่ายังอยู่พร้อมเวลาที่อ่าน
- ขั้น key ของผู้ให้บริการที่ `sign_in` เป็นปุ่ม **ล็อกอินด้วย ChatGPT** แทนช่อง key
- แสดง "เหลือ N%" พร้อมแถบ ช่วงที่พ้นเวลารีเซ็ตแล้วแสดงว่ารีเซ็ตแล้ว

- [ ] Test shell: ถามครั้งเดียวต่อการเปิด, ล็อกอินเปิดลิงก์เฉพาะ `https`, ยกเลิกแล้วผลที่มาทีหลังไม่มีผล, ล็อกอินเสร็จแล้วถามผู้ให้บริการใหม่
- [ ] Test จอ: ครบทุก `state` ทั้งไทยและอังกฤษ ที่กว้าง 360
- [ ] วาดภาพด้วย `ui/scripts/shots.sh`, gate ทั้งสอง, commit "Show what is left of the plans"
- [ ] ส่งภาพให้ผู้ใช้ และให้ผู้ใช้ล็อกอิน ChatGPT กับวาง key ของ Go เพื่อลองจริงตามหัวข้อ 10 ของ spec

## ต่างจาก spec

- ไม่มี cache 60 วินาที ถามเมื่อเปิดหน้าหรือกดปุ่มเท่านั้น จึงไม่ต้องมีไฟล์ผลเก่าให้เข้าใจผิด
- ส่วนที่ 3 จะรัน `claude` จาก process ลูกมือของ Waja ตัวเดิมแทนการแยกเส้นใน `Team::worker` ด่าน สิทธิ์ และการถามผู้ใช้จึงใช้ของเดิมทั้งหมด รายละเอียดอยู่ในแผนของส่วนนั้น
