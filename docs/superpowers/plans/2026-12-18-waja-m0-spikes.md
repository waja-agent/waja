# Waja M0 Spikes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** รู้จากของจริงว่า Rune ทำเกาะบน notch ได้, `waja-speech` แบบ process ลูกรับไมค์และถอดไทยได้, และหน้าเว็บของ Rune แสดงกับพิมพ์ไทยได้ ก่อนลงแรงกับ M1b และ M2

**Architecture:** โปรแกรมทดลองสามตัวใน `spikes/` ที่ git ไม่เก็บ แต่ละตัวเล็กที่สุดที่ตอบคำถามได้ ไม่มี test อัตโนมัติ ไม่ใช้โค้ดต่อใน M1 ผลที่เก็บคือ `docs/m0-results.md`

**Tech Stack:** Rust 1.100.1, Rune (`9abba7e5047e649493a4cfd80df465f4b9054398`), `sherpa-onnx` 2.0.4, `cpal`, wasm32

**Spec:** `docs/superpowers/specs/2026-12-18-waja-ui-design.md` (หัวข้อ 6.1, 6.5, 10.1, 14, 18)

## Global Constraints

- โค้ดใน `spikes/` ทิ้งหลังจบ ห้ามคัดลอกเข้า `ui/` โดยไม่เขียนใหม่ตามแผน M1b
- ทุก crate ของ Rune ใช้ `git = "https://github.com/anomalyco/rune"` และ `rev = "9abba7e5047e649493a4cfd80df465f4b9054398"` ตัวเดียวกัน
- ห้ามเปิดดูหรือคัดลอกอะไรจาก `alcove-re/`
- ห้ามพิมพ์ environment ของผู้ใช้ออกจอหรือลงไฟล์ ถ้าต้องรัน `waja` ใช้ `env -i`
- โหลดได้เฉพาะรายการใน Task 2 (โมเดล Zipformer Thai, Silero VAD) และ crate จาก crates.io กับ Rune อย่างอื่นต้องถามผู้ใช้
- ข้อที่ต้องใช้ตาหรือมือของผู้ใช้ ให้ผู้ใช้เป็นคนตอบ ผู้ลงมือห้ามเดาผลแทน
- Commit เฉพาะ `.gitignore` และ `docs/m0-results.md` ไม่ push

## Review Focus

M0 ไม่มี test อัตโนมัติ ข้อเหล่านี้จึงเป็นสิ่งที่ต้องลองด้วยมือใน task ที่ระบุ เพราะเป็นเงื่อนไขที่น่าจะพังในมือผู้ใช้ก่อนอย่างอื่น:

1. คลิกเมนูของแอพที่อยู่ใต้ส่วนโปร่งใสของเกาะ ต้องเปิดเมนูได้ (Task 1)
2. พิมพ์ไทยด้วยแป้นเกษมณีขณะแอพอื่นอยู่ข้างหน้า สระและวรรณยุกต์ต้องไม่หายและไม่สลับ (Task 1, Task 3)
3. แอพอื่นที่เปิดเต็มจอ เกาะต้องยังเห็นและใช้ได้ (Task 1)
4. ปฏิเสธสิทธิ์ไมค์แล้ว โปรแกรมต้องบอก ไม่ค้างและไม่แสดงว่าได้ยิน (Task 2)
5. สระอำที่โมเดลเขียนเป็นสองตัวอักษร (`ํ` + `า`) ต้องถูกรวมเป็น `ำ` (Task 2)

---

### Task 1: เกาะด้วย Rune บน notch จริง

**Files:**
- Modify: `.gitignore` (เพิ่มบรรทัด `spikes/`)
- Create: `spikes/island/{Cargo.toml,src/main.rs}`
- Create: `docs/m0-results.md` (หัวข้อ `## (ก) เกาะ`)

**Interfaces:**
- Consumes: API ของ Rune ที่ตรวจชื่อจากซอร์สแล้ว: `App::new(AppSpec)`, `App::windowless()`, `App::overlay(OverlaySpec<T>, T) -> OverlayHandle<T>`, `OverlaySpec::new(name, size, view)`, `OverlayOptions { placement, level, keys, input, .. }`, `OverlayPlacement::Edge { edge: ScreenEdge::Top, margin: 0.0, align: Align::Center, inset: 0.0 }`, `OverlayLevel`, `KeyPolicy::OnDemand`, `OverlayInput::Regions` กับ `El::hit()`, `App::global_shortcut_hold(accel, fn(&mut S, GlobalShortcutEvent, &mut Tx))`, `OverlayHandle::update`, `App::shared_window(SharedWindowSpec)`, `NSScreen::{safe_area_insets, auxiliary_top_left_area, auxiliary_top_right_area}` ใน `rune-objc`
- Produces: ชื่อเมธอดจริงและค่าที่ใช้ได้ บันทึกใน `docs/m0-results.md` แผน M1b Task 5 และ 8 ใช้ต่อ

- [ ] **Step 1: ตั้งโปรเจค** เพิ่ม `spikes/` ใน `.gitignore` แล้วสร้าง `spikes/island/Cargo.toml` ที่มี `[workspace]` ว่างของตัวเอง, `edition = "2024"`, `rune` ตาม rev (features ค่าเริ่มต้น) และ `rune-objc` rev เดียวกัน features `app-kit`, `foundation`

Run: `cd spikes/island && cargo build --release` ในเบื้องหลัง จดเวลา build ครั้งแรกและขนาด binary
Expected: build ผ่านบน toolchain 1.100.1 ถ้า Rune ต้องการ 1.99.1 เท่านั้น ให้จดและใช้ `rust-toolchain.toml` เฉพาะใน `spikes/island`

- [ ] **Step 2: เขียนเกาะขั้นต่ำ** ในไฟล์เดียว:
  - overlay กว้าง 720 สูง 420 pt โปร่งใส ติดขอบบนกลางจอที่มี notch ระดับเท่า status bar (25) input แบบ `Regions`
  - รูปสีดำเป็นส่วนเดียวที่รับเมาส์ มีสามขนาด: เท่า notch, 294 × 32, 560 × 256 เปลี่ยนด้วย spring
  - ขนาด notch คำนวณจาก `NSScreen` และพิมพ์ออกมาหนึ่งบรรทัดตอนเริ่ม
  - ชี้แล้วเป็นขนาดกลาง คลิกแล้วเป็นขนาดใหญ่ที่มี `text_input` หนึ่งช่องกับปุ่ม "เปิดแอพใหญ่"
  - `alt+space` แบบกดค้าง: กดแล้วข้อความบนเกาะเป็น "ฟัง" ปล่อยแล้วเป็น "ปล่อย"
  - ปุ่ม "เปิดแอพใหญ่" ขยายรูปสีดำไปเป็นกรอบ 1140 × 780 แล้วเปิดหน้าต่างปกติที่ตำแหน่งเดียวกัน
- [ ] **Step 3: ตรวจสิ่งที่เครื่องตอบได้เอง** รันแล้วดูบรรทัดที่พิมพ์

Expected บนเครื่องพัฒนา: ความกว้าง notch 179 และความสูง 32

- [ ] **Step 4: ให้ผู้ใช้ลอง 5 ข้อ** ส่งคำสั่งรันให้ผู้ใช้ แล้วถามทีละข้อ ผ่านหรือไม่ผ่าน:
  1. คลิกเมนูและหน้าต่างที่อยู่นอกรูปสีดำได้ตามปกติ รวมใต้ส่วนโปร่งใส
  2. เปิด Notes พิมพ์ค้างไว้ คลิกช่องในเกาะแล้วพิมพ์ "ที่นี่ น้ำ กตัญญู ๑๒๓" ได้ครบ และชื่อแอพบนแถบเมนูยังเป็น Notes
  3. เกาะอยู่เหนือแถบเมนู และยังเห็นเมื่อ Safari เต็มจอ รวมเมื่อสลับ Space
  4. กด ⌥Space ค้างแล้วปล่อย เห็นทั้งสองสถานะ
  5. ขยายเป็นหน้าต่างใหญ่และหุบกลับได้ลื่น ไม่กะพริบ
- [ ] **Step 5: วัดตอนว่าง** ปล่อยเกาะขนาดเท่า notch ไว้ 60 วินาที

Run: `top -l 7 -s 10 -pid <pid> -stats cpu,mem | tail -6`
Expected: จดค่า เป้าของ spec คือ CPU ต่ำกว่า 1%

- [ ] **Step 6: เขียนผล** ใน `docs/m0-results.md`: ตาราง 5 ข้อ, ค่าที่วัด, ชื่อเมธอดของ Rune ที่ใช้จริง, สิ่งที่ต้องอ้อม ข้อที่ไม่ผ่านให้ลองทางของ spec หัวข้อ 6.5 (`LayerHost` ใน `NSPanel`) เฉพาะข้อนั้นก่อนสรุป
- [ ] **Step 7: Commit** `.gitignore` และ `docs/m0-results.md`: `docs: m0 result of the island spike`

---

### Task 2: `waja-speech` แบบ process ลูก

**Files:**
- Create: `spikes/speech/{Cargo.toml,src/main.rs,src/parent.rs,Info.plist,bundle.sh,fetch.sh}`
- Modify: `docs/m0-results.md` (หัวข้อ `## (ข) เสียง`)

**Interfaces:**
- Produces: ค่าที่ M2 ใช้: เวลาโหลดโมเดล, เวลาถอดต่อวินาทีเสียง, หน่วยความจำ, คำตอบว่า process ลูกได้สิทธิ์ไมค์หรือไม่, รูปบรรทัด JSON ที่ใช้ได้

- [ ] **Step 1: โหลดโมเดล** `fetch.sh` โหลดลง `spikes/speech/models/` แล้วตรวจด้วย `shasum -a 256 -c` ไฟล์ไหนไม่ตรงให้หยุด ฐาน URL ของ Zipformer คือ `https://huggingface.co/yfyeung/icefall-asr-gigaspeech2-th-zipformer-2024-06-20/resolve/e33c75c3e75fd0830acec75bc41f4e5d711bbec9/`

| ไฟล์ | SHA-256 |
| --- | --- |
| `exp/encoder-epoch-12-avg-5.int8.onnx` | `9ceb14519103b854bafb41b952ac0aaedc037825c9d5aa991a8849f93d8cfc7d` |
| `exp/decoder-epoch-12-avg-5.int8.onnx` | `08c81d3be3d55c5b54094267785ca90ceb397d76c79c68250c63f136a088a187` |
| `exp/joiner-epoch-12-avg-5.int8.onnx` | `6ee983924b39ed7d5a57a57963daeaaeafcfc2095f0eae5bb0446fbba34842cf` |
| `data/lang_bpe_2000/tokens.txt`, `test_wavs/{0,1,2}.wav`, `test_wavs/trans.txt` | จดค่าที่ได้ครั้งแรกลง `docs/m0-results.md` เพื่อ pin ใน M2 |

Silero VAD: `https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.int8.onnx` ขนาด 212,860 ไบต์ จด SHA-256 ที่ได้

- [ ] **Step 2: ถอดไฟล์** โหมด `speech file <wav>...` ใช้ `OfflineRecognizer` แบบ transducer, `decoding_method = "greedy_search"`, 2 threads พิมพ์หนึ่งบรรทัด JSON ต่อไฟล์: `{"text","audio_s","decode_ms"}`

Run: `cargo run --release -- file models/test_wavs/{0,1,2}.wav`
Expected: ข้อความใกล้กับ `trans.txt` เช่นไฟล์ 0 มี "ท่าเรือ" และ "เพนกวิน" ก่อนเทียบให้แทน `U+0E4D U+0E32` ด้วย `U+0E33` ทั้งสองฝั่ง (`trans.txt` เขียนสระอำแบบสองตัว)

- [ ] **Step 3: รับไมค์** โหมด `speech listen`: เปิดไมค์ตัวหลัก, แปลงเป็น 16 kHz mono, VAD (`threshold` 0.5, `min_speech_duration` 0.25, `min_silence_duration` 0.1, `max_speech_duration` 8), ถอดทีละช่วง พิมพ์ `{"level": 0..1}` ไม่เกิน 20 ครั้งต่อวินาที, `{"segment": text}`, และ `{"error": text}` เมื่อเปิดไมค์ไม่ได้ อ่าน stdin ปิดแล้วจบ
- [ ] **Step 4: ทดสอบสิทธิ์ไมค์ของ process ลูก** `bundle.sh` สร้าง `Waja Speech Test.app` ที่มี `parent` เป็นตัวหลัก (เปิดหน้าต่างไม่ต้องมี, `LSUIElement` = true, `NSMicrophoneUsageDescription` = "ทดสอบการถอดเสียงไทย") และ `speech` ใน `Contents/Helpers/` sign แบบ ad-hoc ทั้งสองตัว `parent` เปิด `speech listen` แล้วเขียนทุกบรรทัดลง `~/Library/Logs/waja-speech-test.log`

ให้ผู้ใช้เปิดแอพแล้วตอบ: macOS ถามสิทธิ์ในชื่อไหน, อนุญาตแล้วพูดสามประโยคของตัวเองแล้วข้อความถูกแค่ไหน, ลบสิทธิ์ใน System Settings แล้วเปิดใหม่เห็น `error` หรือเห็นแต่ `level` เป็นศูนย์

- [ ] **Step 5: วัด** เวลาโหลดโมเดล, `decode_ms` ต่อเสียง 5 วินาที, หน่วยความจำสูงสุดจาก `/usr/bin/time -l` เป้าของ spec คือไม่เกิน 500 ms ต่อช่วงพูด 5 วินาที
- [ ] **Step 6: เขียนผลและ commit** `docs: m0 result of the speech spike` ถ้า process ลูกไม่ได้สิทธิ์ไมค์ ให้เขียนข้อเสนอว่าใครควรรับไมค์แทน แล้วให้ผู้ใช้ตัดสินก่อนทำแผน M2 ลบแอพทดสอบและ log

---

### Task 3: หน้าเว็บของ Rune กับภาษาไทย

**Files:**
- Create: `spikes/web/{Cargo.toml,src/lib.rs,index.html}`
- Modify: `docs/m0-results.md` (หัวข้อ `## (ค) เว็บ` และ `## สรุป`)

**Interfaces:**
- Consumes: `AppSpec { fonts, families, .. }`, `text_input`, `rune_kit::Markdown`, ขั้นตอน build ใน `WEB.md` ของ Rune
- Produces: feature ของ Rune ที่ M1b ใช้, ขนาดไฟล์เว็บ, รายการเบราว์เซอร์ที่ผ่าน

- [ ] **Step 1: เตรียมเครื่องมือ** `rustup target add wasm32-unknown-unknown` และ `cargo install wasm-bindgen-cli --version <ตรงกับ wasm-bindgen ใน spikes/web/Cargo.lock> --locked`
- [ ] **Step 2: เขียนหน้าแชทหนึ่งหน้า** ฟังก์ชัน `view` เดียวที่ build ได้ทั้ง native และ wasm32: ข้อความตัวอย่าง 3 ข้อความ (ย่อหน้าไทยยาว 300 ตัวอักษร, รายการ markdown, โค้ดหนึ่งบล็อก), ช่องพิมพ์, ปุ่มส่งที่เพิ่มข้อความ ฝังฟอนต์ `Anuphan[wght].ttf` จาก `https://github.com/cadsondemak/Anuphan` commit `a8ee8448324cc13fb69d585c4f6da4994f7652b0`
- [ ] **Step 3: ภาพจากโหมดไม่เปิดหน้าต่าง** รัน native ด้วย `--snap page.png --size 900x700` เปิดดูว่าการตัดบรรทัดไทยไม่ตัดกลางคำ และสระกับวรรณยุกต์ซ้อนถูกตำแหน่งในคำว่า "ที่นี่", "ผู้ใหญ่", "น้ำ", "กตัญญู"
- [ ] **Step 4: เปิดในเบราว์เซอร์** เสิร์ฟโฟลเดอร์ผลลัพธ์ที่ `127.0.0.1` ให้ผู้ใช้ลองใน Chrome และ Safari: พิมพ์ไทยด้วยแป้นเกษมณี, ลบทีละตัว, วางข้อความไทย, ดับเบิลคลิกเลือกคำ
- [ ] **Step 5: วัด** ขนาด `.wasm` ดิบและหลัง gzip, เวลาจนเห็นหน้าแรกใน Chrome
- [ ] **Step 6: เขียน `## สรุป`** ตารางสามแถว (ก), (ข), (ค): ผ่าน, ผ่านแบบมีเงื่อนไข, หรือไม่ผ่าน กับผลต่อแผน M1b และ M2 ระบุ rev ของ Rune และ features ที่จะใช้
- [ ] **Step 7: ให้ผู้ใช้อ่านสรุปและตัดสิน** ว่าไปต่อ M1b หรือไม่ แล้ว commit `docs: m0 result of the web spike and the summary`
