# คู่มือ Waja 0.2.4

เริ่มจากโฟลเดอร์งานใน CLI ลองพิมพ์ `/explore หาไฟล์ทดสอบที่เกี่ยวกับการย่อบริบท` แล้วใช้ `/plan` เพื่อวางแผนหรือ `/build` เพื่อลงมือทำ คำสั่งกำหนดบทบาทเพียงหนึ่งรอบ การอนุมัติและข้อจำกัดของโหมดที่เลือกยังมีผล

เพิ่มเฉพาะคีย์ที่ต้องการลงใน `$WAJA_HOME/config/.waja/config.json` ปกติอยู่ที่ `~/.waja/config/.waja/config.json` เก็บค่าเดิมของผู้ให้บริการไว้ ตัวอย่างทั้งหมดใช้ข้อมูลสมมติ เมื่อแก้ไฟล์แล้วให้เปิดเซสชันใหม่

## 1. ติดตามงานหลังย่อบริบท

- `/compact` สร้างจุดบันทึกเพื่อให้ทำงานต่อได้ ส่วน `/summary` สรุปบทสนทนาโดยเก็บประวัติไว้
- `/jobs` ใน CLI แสดงสถานะของ worker และ terminal ได้กลุ่มละ 20 รายการ Waja ส่งสถานะล่าสุดให้โมเดลพร้อมบริบทที่ย่อแล้ว
- `running` หมายถึงกำลังทำงาน ส่วน `result_pending` หมายถึงรอส่งผล หลังเปิดแชตใหม่ งานที่เคยทำอยู่แต่ไม่พบในระบบจะเป็น `no_longer_active` ให้ตรวจผลหรือไฟล์ก่อนสั่งซ้ำ สถานะนี้ไม่ได้ยืนยันว่างานสำเร็จ

## 2. Build, Plan และบทบาทเฉพาะ

| คำสั่ง | ขอบเขต |
| --- | --- |
| `/build`, `/general` | ทำงานด้วยเครื่องมือที่โหมดปัจจุบันอนุญาต |
| `/plan`, `/explore` | อ่านและค้นด้วย `read`, `glob`, `grep` ถามผู้ใช้ได้เมื่อช่องทางรองรับ |
| `/review` | ตรวจไฟล์ที่ Git ติดตาม ใช้ `review_diff` ดูการเปลี่ยนแปลงก่อนและหลัง stage แยกกัน |
| `/title`, `/summary` | เสนอชื่อหรือสรุปโดยไม่เรียกเครื่องมือ ชื่อที่เสนอไม่เปลี่ยนชื่อแชตเอง |
| `/role auditor ตรวจการแปลงจำนวนเงิน` | เรียกบทบาทจาก `roles` ด้านล่าง ค่าเริ่มต้นของบทบาทที่กำหนดเองคืออ่านอย่างเดียว |

```json
{
  "roles": {
    "auditor": {
      "prompt": "ตรวจความถูกต้องพร้อมระบุไฟล์และบรรทัด",
      "read_only": true,
      "tools": ["read", "grep"]
    }
  }
}
```

คำสั่งบทบาทที่ลงทะเบียนแล้วใช้ผ่านข้อความ `pipe 2` ได้ด้วย คำสั่งดูแลโปรแกรมอย่าง `/exit` ที่ส่งผ่านช่องข้อความนี้ยังถูกส่งเป็นข้อความธรรมดา

## 3. Skills, references และ MCP

วางคู่มือใน `.waja/skills/billing/SKILL.md` และเอกสารประกอบใน `.waja/skills/billing/references/` ของโครงการที่เชื่อถือ หากต้องการจำกัดรายการ ให้ตั้ง `"allowed_skills": ["billing"]` โดยใช้ชื่อโฟลเดอร์ เครื่องมือ `skill` รับ `name` และ `reference` ที่ได้จากดัชนีของ skill

เครื่องมือ `reference` แสดงชื่อไฟล์ใน `.waja/references/` และ `$WAJA_HOME/memory/docs/` กับ `$WAJA_HOME/memory/scripts/` เมื่อเรียกโดยไม่มีอาร์กิวเมนต์ ส่ง `name` จากรายการเพื่ออ่านเป็นข้อมูล สคริปต์จะไม่ถูกรันอัตโนมัติ

ตัวอย่างลงทะเบียนบริการภายนอกในไฟล์ส่วนตัว ให้เปลี่ยน URL ชื่อเครื่องมือ และตัวแปรคีย์ตามบริการที่ใช้งานจริง

```json
{
  "mcp": {
    "docs": {
      "url": "https://mcp.example.org/mcp",
      "description": "ค้นเอกสารโครงการ",
      "key": "$DOCS_TOKEN",
      "allowed_tools": ["find"],
      "prompts": {"research": "get-info"}
    }
  },
  "websearch": {
    "default": "manuals",
    "providers": {
      "manuals": {"type": "mcp", "server": "docs", "tool": "find"},
      "internet": {"type": "tavily", "key": "$TAVILY_API_KEY"}
    }
  }
}
```

Waja รองรับการตั้งค่าแบบเดิมข้างต้น และโครงสร้าง `mcp.servers` ที่รวมเซิร์ฟเวอร์ local กับ remote ได้ ตัวอย่างนี้เป็นทางเลือกแทนคีย์ `mcp` เดิม ให้แก้ชื่อโปรแกรม URL และชื่อตัวแปรให้ตรงกับบริการที่ใช้ก่อนเปิดใช้งาน

```json
{
  "mcp": {
    "timeout": {"startup": 15000, "catalog": 20000, "execution": 60000},
    "servers": {
      "localdocs": {
        "type": "local",
        "command": ["/absolute/path/to/mcp-server", "--stdio"],
        "cwd": ".",
        "pool": false,
        "environment": {"DOCS_KEY": "$DOCS_KEY"},
        "allowed_tools": ["lookup"]
      },
      "remote": {
        "type": "remote",
        "url": "https://mcp.example.org/mcp",
        "protocol": "auto",
        "pool": true,
        "oauth": {"client_id": "registered-client", "callback_port": 8765},
        "allowed_tools": ["lookup"],
        "codemode": true
      }
    }
  }
}
```

- `/mcp list` ดูสถานะใน CLI ใช้ `/mcp connect localdocs` เพื่อเชื่อมต่อและ ping และ `/mcp disconnect localdocs` เพื่อปล่อยการเชื่อมต่อ ตั้ง `disabled: true` เพื่อปิดเซิร์ฟเวอร์ และ `codemode: false` หากต้องการกันเซิร์ฟเวอร์ออกจาก JavaScript
- **Local** เปิดโปรแกรมตามอาร์กิวเมนต์ใน `command` เมื่อมีการเรียกใช้งาน ติดต่อผ่าน stdio ให้ระบุเฉพาะโปรแกรมที่เชื่อถือได้ โปรแกรมนี้เป็นโปรเซสจริงในเครื่องและมีสิทธิ์ของบัญชีผู้ใช้ ตัวแปรที่ต้องส่งให้โปรแกรมกำหนดด้วย `environment`
- **Remote** ใช้ Streamable HTTP กับ JSON หรือ SSE รองรับ HTTPS และ HTTP บน loopback กำหนด `"transport":"sse"` เพื่อใช้ GET รับ event และ POST ส่งข้อความกับเซิร์ฟเวอร์รุ่นเก่า ปลายทาง POST ต้องอยู่ origin เดียวกัน ใช้ `headers` สำหรับส่วนหัวเพิ่มเติมหรือ `key` สำหรับ Bearer token
- **Protocol** ค่าปริยายใน `servers` คือ `auto` ซึ่งลอง `server/discover` รุ่น `2026-07-28` และรองรับการย้อนมาใช้ `initialize` แบบเดิม เลือก `legacy` สำหรับรุ่น 2024-11-05 ถึง 2025-11-25 หรือ `2026-07-28` เพื่อบังคับรุ่นใหม่ การตั้งค่า remote แบบเดิมใช้ `legacy` เป็นค่าเริ่มต้น
- **OAuth** ใช้ `/mcp auth remote` แล้วเปิดลิงก์ในเบราว์เซอร์ ยืนยันกับผู้ให้บริการเพื่อส่งรหัสกลับทาง loopback ใช้ PKCE แบบ S256 หากไม่มี `client_id` ระบบจะลองลงทะเบียนกับเซิร์ฟเวอร์ที่รองรับ ตั้ง `auth_server_metadata_url` เพื่อเจาะจงปลายทาง metadata ได้ Waja เก็บโทเคนในไฟล์ส่วนตัวใต้ `$WAJA_HOME/mcp-auth` และต่ออายุด้วย refresh token หากมี ใช้ `/mcp logout remote` เพื่อลบโทเคนในเครื่อง การเพิกถอนสิทธิ์ฝั่งผู้ให้บริการทำผ่านบัญชีของบริการนั้น
- **เรียกใช้** เครื่องมือ `mcp` รับ `server` กับ `method` เช่น `tools/list`, `tools/call`, `prompts/list`, `prompts/get`, `resources/list`, `resources/templates/list`, `resources/read`, `skills/list` และ `skills/get` สำหรับเซิร์ฟเวอร์ที่ประกาศความสามารถนั้น ส่ง `cursor` เพื่อดูหน้าต่อไป การเรียก `tools/list` ทำให้ Waja ตรวจ input และ structured output ตาม schema ที่ได้รับได้
- **MCP `2026-07-28`** ส่งรุ่น ข้อมูล client และ capabilities ทุกครั้ง รุ่นนี้ไม่ส่ง session ID บน HTTP ตรวจ `x-mcp-header` จาก input schema ก่อนส่ง `Mcp-Param-*` โดยอ่าน catalog ให้อัตโนมัติถ้าเรียกเครื่องมือโดยตรง การตอบกลับแบบ modern ที่ปฏิเสธ header, capability หรือรุ่นจะไม่ทำให้สลับกลับไป handshake รุ่นเก่า ดู [สเปก Streamable HTTP](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/streamable-http)
- **ใช้ MCP ร่วมกันข้ามโปรเซส** CLI เปิดโฮสต์ในเครื่องเมื่อเริ่มใช้เซิร์ฟเวอร์ที่แชร์ได้ การเชื่อมต่อผ่าน Unix socket จำกัดเฉพาะบัญชีเดียวกันและแยกตาม `WAJA_HOME` กับไฟล์โปรแกรมที่รันอยู่ รองรับรุ่น `2026-07-28` เมื่อการตั้งค่า สิทธิ์และข้อมูลรับรองตรงกัน สำหรับ remote ใน `mcp.servers` เปิดเป็นค่าเริ่มต้น สำหรับ local ให้ตั้ง `pool: true` และใช้ไดเรกทอรีทำงานกับ environment ชุดเดียวกัน โฮสต์เก็บได้ 32 รายการและปิดเมื่อไม่มีการใช้งาน 30 นาที
- ใช้ `/mcp list` ตรวจสถานะ `(shared)` และ `/mcp disconnect <server>` เพื่อตัดการเชื่อมต่อที่แชร์ ตั้ง `pool: false` เพื่อแยกเซิร์ฟเวอร์ หรือตั้ง `WAJA_MCP_POOL=0` เพื่อให้ CLI ใช้เฉพาะ pool ของโปรเซสนั้น การเชื่อมต่อ legacy, SSE แบบเดิม และเซิร์ฟเวอร์ที่กำหนด `identity` จะแยกกันเสมอ สำหรับโฮสต์ Rust ที่มีหลาย App บน runtime เดียว ใช้ `waja_ext::tools::McpPool::default()` แล้วเรียก `pool.attach(&app)` ก่อนเริ่มแต่ละแชต
- ข้อมูลตอบกลับจำกัด 2 MiB ต่อข้อความ เวลารอเริ่มต้น 30 วินาทีต่อช่วง ตั้งค่า `timeout` เป็นมิลลิวินาที ตรวจผลก่อนสั่งซ้ำหากคำขอก่อนหน้าอาจเปลี่ยนข้อมูลแล้ว

## 4. ชื่อโมเดลและความยาวคำตอบ

```json
{
  "model_names": {"litellm/agilis-1": "Agilis 1 (Qwen4)"},
  "verbosity": {"litellm/agilis-1": "medium", "default": "low"},
  "edit_tools": {"litellm/agilis-1": "edit", "default": "all"}
}
```

Waja เลือกค่าตาม `provider/model` ก่อน `model` และ `default` ตามลำดับ ชื่อที่ตั้งมีผลกับบริบทของโมเดล รหัสที่ส่งให้ LiteLLM ยังคงเป็น `agilis-1` ระดับความละเอียดใช้ `low`, `medium` หรือ `high` กำหนดด้วยคำแนะนำใน prompt สำหรับ Agilis และส่งพารามิเตอร์เพิ่มเติมเฉพาะเส้นทางโมเดลที่รองรับ ผู้ใช้ยังระบุความยาวในคำถามได้

## 5. เครื่องมือที่เสนอให้โมเดล

หากไม่ได้ตั้ง `edit_tools` โมเดล GPT ที่เข้าเงื่อนไขจะเห็น `patch` ส่วน Agilis จะเห็น `edit` และ `write` เมื่อเครื่องมือพร้อมใช้ เลือก `"all"` เพื่อเสนอทั้งสองวิธี Waja ปรับคำอธิบายตามรายชื่อที่มีจริง การตั้งค่านี้จัดรายการสำหรับโมเดล การควบคุมสิทธิ์ใช้โหมดและกฎอนุมัติของ Waja

พรีเซ็ตบริการ Zen และ Go ใน Waja ใช้ชื่อ `waja-zen` และ `waja-go` ตั้งคีย์ผ่าน `WAJA_ZEN_API_KEY` หรือ `WAJA_GO_API_KEY` ตามลำดับ การอ่านโปรไฟล์เก่ายังรองรับชื่อเดิมโดยไม่เขียนทับไฟล์ส่วนตัว

## 6. Code Mode และ schema

ตัวอย่างอาร์กิวเมนต์ของ `execute` สำหรับไฟล์ `meta.json` ที่มี `{"revision":42}`

```json
{
  "steps": [
    {"as":"cfg","tool":"read","args":{"path":"meta.json"},"format":"json",
     "schema":{"type":"object","required":["revision"],"properties":{"revision":{"type":"integer"}}}}
  ],
  "output":{"version":{"$ref":"cfg","path":["revision"]}},
  "schema":{"type":"object","required":["version"],"properties":{"version":{"type":"integer"}},"additionalProperties":false},
  "save_as":"release"
}
```

- ประกอบคำสั่ง JSON ได้ 1–8 ขั้น ทุกขั้นผ่านการตรวจสิทธิ์ ถ้าขั้นใดล้มเหลวจะหยุด งานที่สำเร็จไปแล้วจะคงอยู่ ให้ตรวจ schema ของข้อมูลก่อนขั้นที่เปลี่ยนไฟล์
- `llm` ภายใน `steps` รับ `args.prompt`, `format: "json"` และ `schema` เพื่อแปลงข้อมูลด้วยโมเดลโดยไม่ให้เรียกเครื่องมือ ใช้ `delegate` ได้เมื่อเปิดทีม
- ครั้งถัดไปในเซสชันเดียวกันใช้ `"load":["release"]` แล้วอ้าง `{"$ref":"release","path":["version"]}` เก็บได้ 16 ชื่อ ชื่อละไม่เกิน 16 KiB ในหน่วยความจำ ล้างเมื่อจบเซสชัน
- ใช้ `$ref` ใน `output` เพื่อเลือกผลจากขั้นก่อนหน้า ส่วน `$ref` ที่อยู่ภายใน `schema` มีความหมายตามมาตรฐาน JSON Schema

### JavaScript และ REPL

เลือกวิธีใดวิธีหนึ่งระหว่าง `code` กับ `steps` ตัวอย่างอาร์กิวเมนต์ `execute` ที่คืนค่าจำนวนเต็มจากไฟล์เดียวกับตัวอย่างด้านบน

```json
{
  "code": "globalThis.meta = await Bun.file('meta.json').json(); return meta.revision",
  "schema": {"type": "integer", "minimum": 1}
}
```

ครั้งต่อไปใช้ `{"code":"meta.revision + 1"}` ในแชตเดิม เก็บค่าด้วย `globalThis` หรือประกาศ `let`, `const`, `var`, `function` และ `class` ระดับบนสุดได้ ใช้ `reset: true` เพื่อเริ่มใหม่

```json
{
  "code_mode": {
    "full": true,
    "repl": true,
    "snapshots": true,
    "background_read_only": false,
    "fetch_origins": ["https://docs.example.org"]
  }
}
```

- `full` รวมเครื่องมือที่โมเดลใช้ผ่าน `execute` และเปิด `wait` เมื่อมีงานค้าง โหมดปกติยังเรียกเครื่องมือโดยตรงได้ ปิดการเก็บสถานะด้วย `repl: false`
- **เปิดแชตเดิมหลังรีสตาร์ต** เมื่อเปิด `full` ในไฟล์ส่วนตัว ระบบเปิด `snapshots` เป็นค่าปริยายสำหรับแชตที่บันทึกไว้ ปิดได้ด้วย `snapshots: false` ใช้ `reset: true` ใน `execute` เพื่อล้างค่าเดิมขณะเปิดใช้การบันทึก
- Waja ใช้ `psychoscript 0.20.0` กับ `acorn 8.16.0` ที่ฝังใน QuickJS เก็บสถานะ VM ใน `repl-vm` ของแชตแยกตามโฟลเดอร์งาน กู้ค่าตัวแปร คลาส และ closure ได้โดยไม่ประมวลผลโปรแกรมเก่าซ้ำ การประกาศ `let` ใหม่ไม่เปลี่ยนค่าที่ closure เก่าจับไว้ รองรับวงอ้างอิงใน `Map` ส่วนการกำหนด `obj.self = obj` ถูกปฏิเสธโดย interpreter
- ไฟล์สถานะอาจมีโค้ด อินพุต และข้อมูลจากเครื่องมือ ระวังข้อมูลลับ จำกัด 8 MiB ต่อไฟล์ หากเก็บไม่ได้จะมีคำเตือนและยังเก็บสถานะที่บันทึกสำเร็จครั้งล่าสุด เมื่ออัปเกรดจากรูปแบบเดิม Waja อ่านตัวแปร JSON ที่มีสำเนาอยู่ ต้องประกาศฟังก์ชันเก่าอีกครั้ง หากรุ่น VM ไม่ตรงหรือไฟล์เสีย ให้ใช้ `reset: true` เมื่อต้องการล้างข้อมูลเดิม
- ใช้ `crypto.randomUUID()` หรือ `crypto.getRandomValues()` ได้ ค่าที่บันทึกไว้จะคงเดิมเมื่อกู้สถานะ
- ใช้ `await search({query:"read"})` เพื่อดูชื่อและพารามิเตอร์ หรือ `await search({namespace:"localdocs"})` เพื่อดูรายการ MCP สูงสุด 8 หน้า จากนั้นเรียก `await tools.localdocs.lookup({query:"manual"})`
- ใช้ `await tools.read({path:"meta.json",format:"json"})`, `Bun.file(path).text()`, `Bun.write(path,content)` และ `new Bun.Glob(pattern).scan()` ผ่านเครื่องมือของ Waja รองรับ `Promise.all` และ `console.log` ส่งข้อมูลดิบผ่าน `inputs` หรือบล็อก `// @input: name <<'END'` ตามด้วยข้อความและบรรทัด `END` แล้วอ่านจาก `inputs.name`
- `fetch` ใช้รายชื่อ origin จากไฟล์ส่วนตัวเท่านั้น เช่น `await (await fetch("https://docs.example.org/data.json")).json()` ตั้งเฉพาะ origin ที่อนุญาตให้ส่งข้อมูลไปได้
- เริ่มงานด้วย `background: true` หรือให้ `timeout` เป็นมิลลิวินาทีก่อนย้ายงานไปเบื้องหลัง แล้วใช้ `wait` กับ `{"id":"…"}` หรือเพิ่ม `"cancel":true` เพื่อยกเลิก โหมด `full` ใช้เครื่องมือเขียนไฟล์ เชลล์ และ MCP ภายใต้การตรวจสิทธิ์ปกติ เลือก `background_read_only: true` เพื่อจำกัดงานไว้ที่ `read`, `glob` และ `grep` เช่นเดียวกับโหมดปกติ จำกัดงานค้าง 8 รายการ
- เมื่อเปิด `snapshots` แล้วปิด CLI ระหว่างงาน ให้เปิดแชตเดิมจากโฟลเดอร์เดิมด้วยนโยบายสิทธิ์เดิม ใช้ `/jobs` เพื่อดู ID แล้วใช้ `wait` เพื่อทำงานต่อ ก่อนส่งคำสั่งแบบ async ระบบเก็บจุดพักของโปรแกรมและบันทึกผลของแต่ละคำสั่งแยกกัน รวมถึงใน `Promise.all` โฮสต์ MCP ที่ยังทำงานอยู่จะเก็บผลไว้ให้แม้ CLI ปิดไปแล้ว
- งานเบื้องหลังเริ่มจากสถานะ REPL ที่บันทึกล่าสุด ถ้ามีโปรแกรมอื่นบันทึกสถานะใหม่ระหว่างที่รอ Waja จะเก็บสถานะใหม่นั้นไว้และคืนผลของงานผ่าน `wait`
- หากขาดผลการเขียนไฟล์ Waja จะตรวจเนื้อหากับ snapshot ของการเปลี่ยนแปลงครั้งนั้น ถ้าไฟล์ถูกแก้ภายหลัง หรือคำสั่งภายนอกที่อาจเปลี่ยนข้อมูลไม่มีหลักฐานยืนยันผล ระบบจะหยุดและไม่สั่งซ้ำ ให้ตรวจผลก่อนยกเลิกงานด้วย `wait` ที่ระบุ `cancel: true`
- ใช้ `Bun.file(path)` กับ `size`, `lastModified`, `type`, `exists()`, `stat()`, `slice()`, `bytes()`, `arrayBuffer()`, `text()`, `json()`, `write()`, `writer()`, `delete()` และ `unlink()` ได้ รองรับ `Bun.write` และ `Bun.Glob` ที่มี `scan`, `scanSync` และ `match` การอ่านไฟล์และการเขียนทับยังใช้ข้อกำหนดเส้นทางและขนาดไฟล์ของ Waja การแก้ข้อมูลไบนารีรองรับ Revert
- โปรแกรมไม่มีสิทธิ์ใช้ Node.js, โหลดโมดูลจากดิสก์ หรือเข้าถึงระบบโดยตรง API ที่ใช้ชื่อ `Bun` เป็นฟังก์ชันของ Waja จำกัดหน่วยความจำ QuickJS 64 MiB เวลา JavaScript ประมาณ 2 วินาทีต่อช่วงประมวลผล และการเรียกเครื่องมือ 64 ครั้งต่อโปรแกรม การแก้ไฟล์ที่สำเร็จแล้วจะไม่ถูกย้อนอัตโนมัติเมื่อขั้นถัดไปล้มเหลว

### คำตอบที่ตรวจด้วย JSON Schema

```text
/structured {"type":"object","properties":{"n":{"type":"integer","multipleOf":2}},"required":["n"],"additionalProperties":false} ส่งเลขคู่หนึ่งตัว
```

รองรับ Draft 4, 6, 7, 2019-09 และ 2020-12 ระบุ `$schema` ในเอกสาร หรือเลือก `schemaDraft` เป็นสตริง เช่น `"2020-12"` โดย `$schema` มีผลก่อน กำหนด `validateFormats` เพื่อเลือกว่าจะบังคับตรวจ `format` หรือใช้มาตรฐานของแต่ละรุ่น ใช้ `externalSchemas` เป็นแผนที่ URI ไปยัง schema ที่แนบมา ตัวตรวจไม่เปิดไฟล์หรือดาวน์โหลดจาก URI จำกัด schema หลัก 256 KiB และเอกสารอ้างอิงรวม 1 MiB

ใช้ `/structured` ต่อครั้ง หรือกำหนด `output_format` ใน config เพื่อใช้กับทุกคำตอบหลัก Waja ตรวจผลและให้โมเดลแก้ใหม่ตาม `retryCount` ซึ่งเริ่มต้นที่ 2 ครั้ง หากยังผิดจะรายงาน `StructuredOutputError` การแก้คำตอบมีค่าใช้โมเดลเพิ่มเติม

```json
{
  "output_format": {
    "type":"json_schema",
    "retryCount":2,
    "schemaDraft":"2020-12",
    "schema":{"type":"object","required":["code"],"properties":{"code":{"$ref":"https://schemas.example.org/code"}}},
    "externalSchemas":{"https://schemas.example.org/code":{"type":"string","pattern":"^[A-Z]{2}$"}}
  }
}
```

## 7. Memory ข้ามแชต

ใช้ `/memory set language Thai` เพื่อบันทึกโน้ตโครงการ หรือ `/memory global set language Thai` เพื่อใช้ข้ามโครงการ ดูด้วย `/memory list` และลบด้วย `/memory forget language` โหมด Auto ใช้ Memory และ Revert ได้ตามกฎสิทธิ์ที่ตั้งไว้

`/memory refresh` ให้โมเดลเลือกข้อความผู้ใช้จากแชตเก่าในโฟลเดอร์งานเดียวกัน ดูข้อความพร้อมที่มาด้วย `/memory recall` และล้างด้วย `/memory clear_recall` แยกจากโน้ตที่บันทึกเอง หากต้องการทำอัตโนมัติให้เปิด `"memory_maintenance": true` ในไฟล์ส่วนตัว เมื่อใช้ Auto และอนุญาต memory จะทำได้วันละครั้งตาม UTC พิจารณาสูงสุด 48 ข้อความจาก 32 แชต เก็บได้ 8 รายการ

การทบทวนความจำส่งข้อความที่คัดไว้ให้ผู้ให้บริการโมเดลและอาจมีค่าใช้จ่าย ตัวกรองความลับอาจตรวจได้ไม่ครบ ควรเปิดเฉพาะเมื่อสามารถส่งข้อมูลในประวัติให้ผู้ให้บริการนั้นได้

## 8. ส่งงานข้ามเซสชัน

เปิด `"session_messaging": true` ในไฟล์ส่วนตัว จากนั้นใช้เครื่องมือ `session` ในแชตที่บันทึกไว้ของโครงการเดียวกัน

1. ใช้ `{"action":"list"}` หรือ `{"action":"create"}` เพื่อหา `chat_id` ปลายทาง
2. ส่ง `{"action":"send","chat_id":"…","text":"ตรวจชื่อไฟล์ทดสอบ"}` แล้วเก็บ `request_id` ไว้
3. ดูผลด้วย `{"action":"status","chat_id":"…","request_id":"…"}` หรือใช้ `interrupt` กับงานที่ส่งเอง

ปลายทางรับเมื่อเปิดแชตและว่าง งานรออยู่ในคิวหากแชตปิด การสร้างแชตไม่ได้เปิดโปรเซสใหม่ ผู้รับใช้ได้เฉพาะ `read`, `glob` และ `grep` และส่งต่อไม่ได้ คิวเก็บข้อความไว้บนดิสก์ หลีกเลี่ยงการส่งข้อมูลลับ

## 9. ถามผู้ใช้และค้นข้อมูลออนไลน์

ในเทอร์มินัลที่รองรับ `ask_user` ตอบด้วย `/reply 1`, `/reply 1,2` สำหรับหลายตัวเลือก, `/reply ข้อความ` หรือ `/reply skip` การตอบคำถามไม่อนุมัติการใช้เครื่องมือ

`websearch` ใช้การตั้งค่าข้อ 3 เช่น `{"query":"release notes","provider":"internet","limit":3}` เลือกได้ 1–10 ผลลัพธ์ เมื่อใช้ MCP เครื่องมือที่ลงทะเบียนต้องรับ `query` และ `limit` คำค้นจะถูกส่งให้ผู้ให้บริการที่เลือก

## 10. คำสั่งเฉพาะโครงการและคำสั่งสำเร็จรูป

- `/init agents` ให้โมเดลจัดทำหรือปรับ `AGENTS.md` ผ่านเครื่องมือและสิทธิ์ปกติ ตรวจการเปลี่ยนแปลงด้วย `/review`
- `/prompts` แสดงคำสั่งที่กำหนดเพิ่ม ลอง `/prompts docs` เพื่อค้น prompt จาก MCP ในข้อ 3 แล้วเรียก `/docs-ชื่อคำสั่ง` หรือ alias `/research` ด้วยข้อความ หรือ JSON object ของอาร์กิวเมนต์ คำสั่งจาก MCP ทำงานในบทบาท explore
- เพิ่มไฟล์ `.waja/commands/check.md` ในโครงการที่เชื่อถือ จากนั้นพิมพ์ `/check src`

```markdown
---
role: explore
---
ค้นหาจุดที่ยังไม่มีการทดสอบใน $ARGUMENTS พร้อมระบุไฟล์และบรรทัด
```

ใช้ `agent` แทน `role` ได้ หรือกำหนดใน config ด้วย `"commands":{"check":{"role":"explore","template":"ตรวจ $ARGUMENTS"}}` ค่า `false` ปิดเทมเพลตชื่อนั้น ชื่อคำสั่งมาตรฐานมีสิทธิ์ก่อนเทมเพลต Waja แทน `$ARGUMENTS` ด้วยข้อความและไม่รัน shell ระหว่างขยายเทมเพลต
