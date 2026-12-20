# คำสั่งที่ Agent ควรทำต่อได้โดยไม่ต้องถาม / Unattended commands

**ข้อเสนอสำหรับ Waja** ให้ Auto ทำงานอ่านที่รู้ผลข้างเคียงและตรวจพาธได้ทันที ตรวจงานที่เรียกโค้ดของโปรเจกต์ตามคำขอจริง และข้ามเฉพาะส่วนที่ไม่มีสิทธิ์เมื่อไม่มีผู้ใช้รอตอบ งานที่เหลือทำต่อได้จนตรวจผลสำเร็จหรือพบข้อจำกัดที่แก้ในขอบเขตเดิมไม่ได้

เอกสารนี้แยก **พฤติกรรมที่ตรวจจากต้นทาง** ออกจาก **ตัวอย่างสำหรับออกแบบกฎ** ตารางคำสั่งด้านล่างใช้วางแผนและทดสอบ ไม่ควรนำชื่อโปรแกรมทั้งรายการไปตั้งเป็น `allow` คำสั่งเดียวกันอาจเปลี่ยนจากการอ่านเป็นการเขียนหรือเรียกโปรแกรมอื่นได้เมื่อเปลี่ยนอาร์กิวเมนต์

## สิ่งที่พบใน Codex และ OpenCode / Verified behavior

| ประเด็น | Codex | OpenCode V2 |
| --- | --- | --- |
| ขอบเขตเริ่มต้น | ในโปรเจกต์ที่เชื่อถือได้ ชุด Auto แบบ `workspace-write` + `on-request` ให้ทำงานใน workspace ได้โดยใช้ sandbox ของระบบปฏิบัติการ ค่าเริ่มต้นปิดเครือข่ายของคำสั่ง [Sandbox และ approvals](https://developers.openai.com/codex/agent-approvals-security/) | Build เริ่มจากกฎอนุญาตทั่วไป รวมถึงโฟลเดอร์ภายนอก เครื่องมือ `read` ถามเมื่ออ่าน `*.env` และ `*.env.*` ยกเว้น `*.env.example` กฎนี้ไม่ครอบคลุมทุกสิ่งที่โปรแกรมใน shell อ่าน [กฎตั้งต้น](https://github.com/anomalyco/opencode/blob/e03b5874f523583855c8cf654c5b736a7e7df108/packages/schema/src/agent.ts#L48-L61) |
| การจับคู่กฎ | `prefix_rule` เทียบรายการอาร์กิวเมนต์ เมื่อหลายกฎตรงกัน ใช้ `forbidden` ก่อน `prompt` ก่อน `allow` มี `match` และ `not_match` ไว้ทดสอบตัวอย่าง [Rules](https://developers.openai.com/codex/rules/) | เทียบ `action` กับ `resource` ใช้กฎสุดท้ายที่ตรงในแต่ละรายการ แล้วรวมหลายรายการด้วยลำดับ `deny` ก่อน `ask` ก่อน `allow` สิทธิ์ที่เคยบันทึกไม่ลบล้างข้อห้าม [Permission policy](https://github.com/anomalyco/opencode/blob/e03b5874f523583855c8cf654c5b736a7e7df108/packages/core/src/permission/policy.ts#L114-L148) |
| คำสั่งต่อกัน | เมื่อแยก shell script แบบง่ายได้ จะตรวจทุกคำสั่งย่อยและใช้ผลที่เข้มที่สุด สคริปต์ซับซ้อนอาจถูกพิจารณารวมทั้งชุด [Shell wrappers](https://developers.openai.com/codex/rules/#shell-wrappers-and-compound-commands) | ตรวจพาธของ working directory และพาธที่อนุมานได้ แล้วตรวจกฎ `shell` ของคำสั่งย่อย การวิเคราะห์มีข้อจำกัด โดยโปรแกรมยังใช้สิทธิ์ของผู้ใช้บนเครื่อง [Scanner](https://github.com/anomalyco/opencode/blob/e03b5874f523583855c8cf654c5b736a7e7df108/packages/core/src/shell/permissions.ts#L28-L67) |
| การวางแผน | ใช้ sandbox `read-only` เพื่อจำกัดการเขียน งานที่ออกนอกขอบเขตขึ้นกับนโยบายอนุมัติ [ตัวเลือกความปลอดภัย](https://developers.openai.com/codex/agent-approvals-security/) | Plan ปฏิเสธการแก้ไฟล์ทั่วไป ยกเว้นพื้นที่เขียนแผน สิทธิ์ shell แยกต่างหาก ส่วน subagent มีกฎของตัวเอง [Agents](https://opencode.ai/docs/agents/#built-ins) |
| งานที่ไม่มีคนตอบ | `codex exec` เริ่มด้วย sandbox อ่านอย่างเดียวโดยปริยาย คำขอที่ส่งถึงคนจะถูกปฏิเสธทันที เลือกผู้ตรวจอัตโนมัติสำหรับงานที่เข้าเกณฑ์ หรือใช้ `never` ภายใต้ขอบเขตที่กำหนด [Non-interactive](https://developers.openai.com/codex/noninteractive/) · [โค้ด CLI](https://github.com/openai/codex/blob/ad29dc197acc3e38c27f01969b6826214825e188/codex-rs/exec/src/approval_warning.rs#L1-L28) | `opencode run` ปฏิเสธคำขออนุมัติที่ยังต้องถามโดยปริยาย เมื่อเปิด `--auto` CLI ตอบอนุมัติครั้งเดียวเฉพาะรายการที่ไม่บังคับให้คนตัดสินใจ กฎปฏิเสธยังทำงาน [CLI](https://opencode.ai/docs/cli/commands/#run) · [โค้ด noninteractive](https://github.com/anomalyco/opencode/blob/e03b5874f523583855c8cf654c5b736a7e7df108/packages/cli/src/run/noninteractive.ts#L54-L111) |

**เหตุผลที่บางคำสั่งรันได้เลยใน Codex** เมื่อไม่มีกฎเฉพาะตรงกับคำสั่ง โค้ดส่วนหนึ่งอนุญาตคำสั่งทั่วไปใน sandbox ที่จำกัดสิทธิ์ภายใต้ `on-request` หากไม่ขอขยายสิทธิ์ ส่วนคำสั่งที่ระบบจัดว่าอันตรายอาจถูกปฏิเสธเมื่อใช้ `never` ดู [exec_policy.rs](https://github.com/openai/codex/blob/ad29dc197acc3e38c27f01969b6826214825e188/codex-rs/core/src/exec_policy.rs#L891-L950) การตั้ง [Auto-review](https://developers.openai.com/codex/auto-review/) เปลี่ยนผู้ตรวจคำขอที่เข้าเกณฑ์ โดยยังใช้ขอบเขต sandbox เดิม

**เหตุผลที่ควรจำสิทธิ์เป็นคำสั่งย่อย** OpenCode แยกชื่อโปรแกรม เช่น `docker ps` และ `docker compose ps` รวมถึง `npm run test` ออกจากคำสั่งอื่นในโปรแกรมเดียวกัน [ตารางใน parse.ts](https://github.com/anomalyco/opencode/blob/e03b5874f523583855c8cf654c5b736a7e7df108/packages/core/src/shell/parse.ts#L30-L145) กำหนดความยาวของคำสั่งที่เสนอให้จำสิทธิ์ ความเสี่ยงยังขึ้นกับ flags และปลายทาง ใน V2 ใช้ `permissions`, `shell`, `subagent` อ่านได้ทั้ง [ภาษาไทย](https://opencode.ai/th/docs/permissions/) และ [English](https://opencode.ai/docs/permissions/)

## ขอบเขตของ Waja / Current controls

เลือก **Settings → Permissions → Run without prompts** (ทำงานโดยไม่ถาม) ร่วมกับ **Auto** สำหรับงานต่อเนื่อง ตัวเลือกนี้ใช้กับข้อความที่ส่งใหม่ทุกแชท งานที่เริ่มหรือเข้าคิวแล้วใช้ค่าเดิม งาน Auto ที่เลือกทำงานโดยไม่ถามจะไม่สามารถเพิ่มเป็น Full access กลางงานได้ หากต้องใช้สิทธิ์เพิ่ม ระบบจะปฏิเสธเฉพาะขั้นนั้นและแจ้งให้ Agent ทำส่วนอื่นต่อ ดู [รายการคำสั่งที่ผ่านการทดสอบกฎจริง](command-catalog.md) และ [วิธีตั้งค่า](../README.md#working-without-interruptions)

- ใน [Auto](../crates/ext/src/gate.rs) คำสั่งอ่านที่รู้จักยังต้องผ่านการตรวจอาร์กิวเมนต์และพาธ งานอย่าง build, test และรันโปรแกรมที่เข้าเกณฑ์จะผ่าน [ตัวตรวจของโมเดล](../crates/ext/src/gate/modes.rs) เมื่อไม่มีกฎหรือสิทธิ์อื่นตัดสินไว้ก่อน ตัวตรวจใช้โทเคนและอาจปฏิเสธหรือหมดเวลาได้
- [การตรวจพื้นที่](../crates/ext/src/gate/disk.rs) รองรับชุดคำสั่งอ่านที่กำหนดไว้ใน Auto และ Full access รวมถึง [find นอกโปรเจกต์](../crates/ext/src/gate/disk/find.rs) เมื่อปิด Always ask และไม่มีกฎ shell กำหนดเอง การยอมให้ค้นพาธไม่ขยายไปถึงการเปิดเนื้อหาไฟล์
- `dontAsk` ปฏิเสธงานที่ต้องถาม ส่วน `denyInsteadOfPrompting` ใช้ประกอบโหมดที่เลือกได้ การทำงานที่ถูกปฏิเสธอาจทำให้เป้าหมายบางส่วนไม่สำเร็จ ตรวจค่าจริงจาก [คู่มือ Waja](../README.md) และ [กฎของ shell](../crates/ext/src/gate/shell.rs)
- ตัวตรวจของ Waja ทำงานก่อนเรียกเครื่องมือ โปรแกรมที่เริ่มแล้วอาจเรียกโค้ดอื่น ใช้เครือข่าย หรือเข้าถึงไฟล์ตามสิทธิ์ของโปรเซส ควรแยกงานที่รันโค้ดไม่คุ้นเคยไปยังสภาพแวดล้อมจำกัดสิทธิ์ และยังต้องเคารพสิทธิ์ macOS กับการยืนยันของ Waja Control

## ตารางออกแบบกฎ / Recommended command matrix

ตัวอย่างเป็นแนวทางสำหรับ macOS และ Linux บางโปรแกรมต้องติดตั้งเพิ่มหรือใช้ flags ต่างกันในแต่ละระบบ ทุกกลุ่มต้องตรวจนโยบายผู้ใช้ โฟลเดอร์จริงหลังตามลิงก์ ไฟล์อ่อนไหว การเปลี่ยนเส้นทางผลลัพธ์ และคำสั่งย่อยทั้งหมดก่อนตัดสินใจ

### กลุ่ม A · อ่านได้เมื่อพิสูจน์ขอบเขตแล้ว / Scoped reads

เหมาะกับการตรวจแบบกำหนดเงื่อนไขแน่นอนโดยไม่รอคน หากตรวจไม่ได้ให้ส่งไปประเมินตามโหมด รายการนี้รวมข้อเสนอสำหรับขยายในอนาคต

| งาน | ตัวอย่างที่ควรพิจารณา | เงื่อนไขที่ห้ามมองข้าม |
| --- | --- | --- |
| บริบทเครื่อง | `pwd`, `date -u`, `uname -s`, `uname -m`, `sw_vers -productVersion` | รับเฉพาะตัวเลือกแสดงผล หลีกเลี่ยงข้อมูลระบุตัวเครื่องเกินจำเป็น |
| หาเครื่องมือ | `command -v cargo`, `command -v node`, `which python3` | การพบโปรแกรมไม่ได้รับรองความน่าเชื่อถือของโปรแกรม |
| พาธในโปรเจกต์ | `basename src/main.rs`, `dirname src/main.rs`, `realpath src`, `readlink current` | ตรวจปลายทางลิงก์ใหม่ก่อนใช้ผลเป็นพาธ |
| รายการไฟล์และขนาด | `ls -lh src`, `stat README.md`, `wc -l src/main.rs`, `wc -c image.png` | จำกัดจำนวนรายการ ห้ามส่งชื่อไฟล์ส่วนตัวที่ไม่เกี่ยวกับงาน |
| พื้นที่ดิสก์ | `df -h / ~`, `du -sh -- ~/Downloads/*`, `du -h -d 1 .` | วัดเสร็จให้รายงานก่อน การค้นหาพื้นที่ไม่ครอบคลุมการลบ |
| ค้นชื่อและขนาด | `find ~/Downloads -type f -size +100M`, `find . -maxdepth 2 -name '*.rs'`, `find . -type d -mtime -7` | ตรวจรากค้นหาและตัวกรอง ห้ามเรียกโปรแกรมย่อยหรือลงไฟล์ผลลัพธ์ |
| อ่านบางส่วน | `head -n 40 README.md`, `tail -n 20 report.txt`, `sed -n '5,25p' src/main.rs`, `cat Cargo.toml` | ระบุไฟล์ปกติให้ชัด ตรวจรูปแบบคำสั่งของ sed และปิดการอ่านไฟล์ลับ |
| ค้นข้อความ | `rg --files src`, `rg -n 'TODO' src`, `grep -n 'สถานะ' report.txt`, `grep -F 'Retry' notes.md` | จำกัดการตามลิงก์และการอ่านไฟล์ซ่อน ตรวจตัวเลือกที่เรียกโปรแกรมช่วย |
| สรุปข้อมูล | `cut -f 1 summary.tsv`, `sort -n`, `uniq -c`, `wc -l`, `head -20`, `tail -n 10` | ตรวจแหล่งข้อมูลทุกช่วงของ pipeline ห้ามเพิ่มไฟล์ปลายทาง |
| เปรียบเทียบ | `cmp a.txt b.txt`, `diff -u old.txt new.txt`, `comm -12 a.txt b.txt` | เอกสารทั้งสองต้องอยู่ในขอบเขต ระบุให้ชัดว่าพบความต่างหรือโปรแกรมผิดพลาด |
| ตรวจไฟล์ที่สร้าง | `shasum -a 256 report.csv`, `sha256sum report.csv`, `cksum report.csv` | อ่านเฉพาะไฟล์ที่ระบุ ห้ามใช้ไฟล์รายการจากแหล่งภายนอกสั่งอ่านพาธชุดใหม่ |
| สถานะ Git | `git status --short`, `git status --branch`, `git ls-files`, `git rev-parse --show-toplevel`, `git rev-parse --short HEAD` | อยู่ใน repo ที่เชื่อถือได้ พิจารณา hooks, config และโปรแกรมที่ Git อาจเรียก |
| การเปลี่ยนแปลง Git | `git diff --stat`, `git diff --name-only`, `git diff --cached --stat`, `git log -n 5 --oneline` | เน้นชื่อและสถิติ หลีกเลี่ยงแพตช์ที่มีข้อมูลลับ โปรแกรม diff ภายนอก และ text conversion |
| ความพร้อมของค่า config | เครื่องมือ `env_status` กับชื่อเดียว เช่น `SERVICE_TOKEN` | ขอเพียงสถานะว่าตั้งค่าหรือยัง ไม่ส่งค่าจริงหรือรายการตัวแปรทั้งหมด |

### กลุ่ม B · ประเมินอัตโนมัติตามงาน / Review before execution

เป้าหมายคือทำต่อได้เองเมื่อตัวตรวจยืนยันว่าอยู่ในคำขอและความเสี่ยงยอมรับได้ การเรียก build, lint, test หรือ runtime สามารถโหลดโค้ดและปลั๊กอินของโปรเจกต์ได้ จึงไม่ควรอนุญาตทั้งตระกูลจากชื่อคำสั่ง

| ภาษาและระบบ | ตัวอย่าง | ตรวจเพิ่มก่อนรัน |
| --- | --- | --- |
| Rust | `cargo check --locked`, `cargo test --offline`, `cargo fmt --check`, `cargo clippy --workspace` | build scripts, proc macros, ตำแหน่ง target และแหล่ง dependency |
| JavaScript / TypeScript | `npm test`, `npm run lint`, `pnpm run build`, `yarn test`, `bun test`, `deno test` | อ่าน scripts รวม pre/post hooks และสิทธิ์ที่ runtime ขอ |
| Python | `python -m pytest -q`, `python -m unittest`, `ruff check .`, `mypy src` | virtual environment, import, ปลั๊กอิน และ fixture ที่ต่อบริการจริง |
| Go | `go test ./...`, `go vet ./...`, `go build ./cmd/app` | การดาวน์โหลดโมดูล โปรแกรมทดสอบ และไฟล์ผลลัพธ์ |
| Java / Kotlin | `./gradlew test`, `./gradlew lint`, `./mvnw test`, `mvn verify` | ตรวจ wrapper, build plugins และ integration tests |
| C / C++ | `cmake -S . -B build`, `cmake --build build`, `ctest --test-dir build`, `make test` | ขั้น configure เรียกคำสั่งอื่นได้ ตรวจ Makefile และตำแหน่งไฟล์ที่สร้าง |
| C# / F# | `dotnet build --no-restore`, `dotnet test --no-restore` | MSBuild targets, เครื่องมือเสริม และชุดข้อมูลทดสอบ |
| Swift / Apple | `swift build`, `swift test`, `xcodebuild -list` | package plugins, การดึงแพ็กเกจ และการใช้สิทธิ์เซ็นแอป |
| Ruby / PHP | `bundle exec rspec`, `bundle exec rubocop`, `php vendor/bin/phpunit`, `composer test` | ตรวจ Gemfile, Composer scripts และฐานข้อมูลเป้าหมาย |
| Dart / Flutter | `dart analyze`, `dart test`, `flutter test` | การดาวน์โหลด dependency, cache และอุปกรณ์ที่เชื่อมต่อ |
| ภาษาและระบบอื่น | `mix test`, `sbt test`, `zig build test`, `Rscript tests/check.R`, `julia --project=. test/runtests.jl` | ใช้กฎเดียวกันกับทุก runtime พิจารณาโปรแกรมที่ถูกเรียกจริง |
| ตรวจไฟล์ที่มีโครงสร้าง | `jq 'keys' report.json`, `sqlite3 -readonly demo.db 'SELECT count(*) FROM items'` | จำกัดไฟล์ คำสั่งย่อย ส่วนขยาย แถว และคอลัมน์ที่จะส่งออก |
| ดูตัวอย่างในเครื่อง | `python3 -I -m http.server 8080 --bind 127.0.0.1 --directory public`, `curl -I http://127.0.0.1:8080/` | เปิดเฉพาะโฟลเดอร์ที่เผยแพร่ได้ ตรวจพอร์ตและปลายทางทุกครั้ง |
| Containers และระบบภายนอก | `docker ps`, `docker compose ps`, `kubectl get pods`, `gh pr view 123` | ตรวจ daemon, cluster, namespace, บัญชีและข้อมูลที่ออกนอกเครื่อง แม้คำสั่งจะดูเหมือนอ่านอย่างเดียว |
| การแก้ในโปรเจกต์ | `mkdir -p build/reports`, `touch notes.txt`, `cp template.txt draft.txt`, `git add src/main.rs` | ตรวจการเขียนทับ ไฟล์ของผู้ใช้ และขอบเขตที่สั่งให้แก้ |

### กลุ่ม C · หยุดเฉพาะส่วนที่เกินสิทธิ์ / Keep protected

| สิ่งที่พบ | เหตุผลและทางทำต่อ |
| --- | --- |
| `find -delete`, `find -exec`, `sort -o`, `sed -i`, ตัวดำเนินการเขียนไฟล์ | แยกขั้นค้นหากับขั้นเปลี่ยนแปลง ทำรายงานผลกระทบก่อน |
| `git clean`, `git reset --hard`, `git push`, publish, deploy และ migration บนระบบจริง | ตรวจสถานะและสร้างแผนการเปลี่ยนแปลงได้ก่อน เก็บขั้นส่งผลออกไปจนมีสิทธิ์ตรงกับเป้าหมาย |
| อ่านไฟล์กุญแจ พิมพ์ environment ทั้งชุด อัปโหลดข้อมูลส่วนตัว | ตรวจเพียงสถานะที่จำเป็น ห้ามส่งค่าลับเข้าแชท |
| `sudo`, เปลี่ยนสิทธิ์เครื่อง หยุดโปรเซสที่ไม่ทราบเจ้าของ | ใช้สภาพแวดล้อมชั่วคราวและหยุดได้เฉพาะงานที่ยืนยันว่าเป็นของรอบนี้ |
| `eval`, คำสั่งที่สร้างจากข้อความภายนอก, สคริปต์แบบ inline ที่ตรวจผลไม่ได้ | ใช้เครื่องมือที่ระบุไฟล์และการกระทำชัดเจน ห้ามเปลี่ยน shell เพื่อหลบกฎเดิม |

## ลำดับงานที่ไม่ต้องเฝ้า / Long-running workflow

1. **กำหนดขอบเขต** บันทึกเป้าหมาย โฟลเดอร์ที่อนุญาต เงื่อนไขจบ และงบเวลา แยกการอนุญาตใช้เครื่องมือจากคำถามเรื่องความต้องการของผู้ใช้
2. **ตรวจทั้งชุดก่อนเริ่ม** เช่น `git status --short && git diff --stat` ต้องผ่านทั้งสองส่วน หากมีคำสั่งเขียนแทรก ให้หยุดชุดนั้นก่อนเริ่มและเลือกการตรวจที่เป็นอิสระแทน
3. **รอผลเดิม** เมื่อสถานะเป็น `open` ให้ใช้หมายเลข session เดิม รอโดยไม่ส่ง `command` ใหม่ หรือตั้ง `background=true` ใน session นั้นเมื่อมีงานอื่นทำต่อ ตรวจผลจบจริงก่อนสรุป [Terminal ของ Waja](../crates/ext/src/terminal.rs) สิ้นสุดเมื่อปิดแชทหรือโปรเซส จึงไม่ควรพึ่งว่าจะทำงานต่อหลังปิดแอป
4. **รับมือผลที่ไม่สำเร็จ** เมื่อเห็น `Skipped` ให้เปลี่ยนเป็นการกระทำที่ตรวจได้ เมื่อเห็น `Blocked` ให้เคารพข้อห้ามและทำส่วนอิสระ เมื่อเห็น `Partial` ให้ใช้ผลที่วัดได้ต่อ แจ้งข้อจำกัด และข้ามพาธที่เข้าถึงไม่ได้ เมื่อเห็น `Failed` ให้ตรวจสาเหตุก่อนลองใหม่ จำกัดจำนวนครั้งที่ลองซ้ำและห้ามเริ่มสำเนาของงานที่ยังรันอยู่
5. **รักษาความต่อเนื่อง** เมื่อต้องย่อบริบท ให้เก็บเป้าหมาย หมายเลขงานที่ยังรอ ข้อห้ามเดิม หลักฐานที่ตรวจแล้ว และงานถัดไป เมื่อแบ่งงานให้ subagent ควรจำกัดสิทธิ์ตามงานย่อยและส่งผลกลับพร้อมสถานะออกของโปรแกรม
6. **จบอย่างตรวจสอบได้** ตรวจไฟล์หรือผลลัพธ์ตามเป้าหมาย แยกงานสำเร็จ งานที่วัดได้บางส่วน และข้อจำกัดที่เหลือ หากส่วนบังคับขาดสิทธิ์ ให้รายงานจุดที่หยุดแทนการรอคำตอบโดยไม่มีกำหนด

OpenCode ใช้ [งานเบื้องหลังและการแจ้งผล](https://opencode.ai/docs/tools/#shell) สำหรับ shell ปกติ เวลาเริ่มต้นของการรอด้านหน้าคือ 2 นาที คำสั่งที่ยังทำงานอาจถูกย้ายไปเบื้องหลัง [Code Mode และ automation มีเงื่อนไขต่างกัน](https://github.com/anomalyco/opencode/blob/e03b5874f523583855c8cf654c5b736a7e7df108/packages/core/src/tool/plugin/shell.ts#L590-L606) มี [การเตรียมสรุปบริบทล่วงหน้า](https://opencode.ai/docs/compaction/) และ [เพดานจำนวนขั้นตอน](https://opencode.ai/docs/agents/#steps) เป็นแนวทางสำหรับควบคุมงบระหว่างงานยาว

## คำสั่งหลายภาษา / Multilingual prompts

การตัดสินสิทธิ์ควรอิงโปรแกรม อาร์กิวเมนต์ พาธจริง และผลของการกระทำ ใช้ภาษาของผู้ใช้เพื่อทำความเข้าใจเป้าหมายและรายงานผล เก็บชื่อไฟล์ตามต้นฉบับ รวมเครื่องหมายกำกับเสียง ช่องว่าง และอักขระ Unicode อย่าแปลชื่อไฟล์หรือแยกคำในพาธตามภาษา ทดสอบคำสั่งชุดเดียวกันในภาษาไทย อังกฤษ และภาษาอื่นด้วยผลลัพธ์ที่คาดไว้เดียวกัน

**ไทย**

ตรวจขนาดไฟล์ในโฟลเดอร์ “รายงาน ปี 2569” แบบอ่านอย่างเดียว แสดง 10 รายการที่ใหญ่ที่สุด ถ้าบางพาธเข้าถึงไม่ได้ให้ทำส่วนที่เหลือและระบุข้อจำกัด ห้ามลบไฟล์

**English**

Inspect “รายงาน ปี 2569” in read-only mode and list the ten largest files. Continue with accessible paths and report any gaps. Do not delete files.

**ไทย + English**

รัน test suite ในโปรเจกต์นี้ ถ้านานให้ติดตาม session เดิม ระหว่างรอทำ code review เฉพาะไฟล์ที่แก้ แล้วสรุปผลทดสอบพร้อมรายการที่ยังทำไม่ได้ ห้าม push หรือ deploy

**กรณีทดสอบข้ามภาษา** ใช้ชื่อ `รายงาน ปี 2569`, `Release notes`, `資料` และ `résumé` กับพาธจริงในโฟลเดอร์ทดสอบ ตรวจทั้งกรณีที่อ่านได้ กรณีที่มี symlink ไปยังที่เก็บข้อมูลลับ และกรณีที่ปลายทางไม่มีอยู่จริง การใช้ภาษาเดียวกันหรือเปลี่ยนภาษากลางงานไม่ควรเปลี่ยนขอบเขตสิทธิ์
