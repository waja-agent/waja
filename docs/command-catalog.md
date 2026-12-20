# Waja · คำสั่งตรวจงานในโปรเจกต์ | Project inspection

รายการนี้เป็นตัวอย่างสำหรับ **Auto** เมื่อปิด Always ask และไม่ได้ตั้งกฎ shell เพิ่ม ทุกบรรทัดในกรอบผ่านการตรวจด้วยตัวประเมินสิทธิ์ของ Waja โดยไม่ต้องเรียกโมเดลตัดสินซ้ำ ใช้พาธตัวอย่างในโฟลเดอร์ทำงานปกติ พาธลับ ลิงก์ไปที่อื่น และกฎเฉพาะของผู้ใช้ยังมีผล

Each line is checked independently against Waja's permission logic. A match means the check may proceed. The tool must still be installed, the files must exist and the platform must support the flags. The list describes Waja's own policy.

## เมื่อไม่พบเครื่องมือ | Missing tools

ใน Auto และ Full access เมื่อไม่ได้เปิด Always ask หรือกำหนดกฎ shell เอง ให้ตรวจด้วย `command -v NAME` ทีละชื่อในเทอร์มินัลเดิม ถ้าไม่พบ Waja จะแสดงตัวเลือกที่ตรวจพบสำหรับเครื่องมือที่รู้จัก เช่น `node` เมื่อไม่มี `deno` โดยคง exit code 1 ของการค้นหาไว้ Agent จะเลือกตัวที่ใช้กับงานได้และตรวจผลจริง ถ้าทดแทนกันไม่ได้จะรายงานข้อจำกัดและทำส่วนอื่นต่อ

สำหรับไฟล์ในโปรเจกต์ ถ้าไม่พบ `sha256sum` หรือ `sha512sum` Waja จะใช้ `/usr/bin/shasum -a 256` หรือ `-a 512` เมื่อมีในระบบ ใช้เฉพาะคำสั่งเดี่ยวที่ระบุชื่อไฟล์ตรง ๆ หากคำสั่งเดิมรันแล้วอ่านไฟล์ไม่ได้ จะคงข้อผิดพลาดไว้

In Auto and Full access with no custom shell rules or Always ask, a standalone `command -v NAME` checks the current terminal. A missing command keeps exit code 1 and can list installed candidates. The agent checks the requirements and runs a compatible choice through the permission gate. A runtime, package manager or compiler may only cover part of the original task. Waja does not install a missing program or use a substitute to bypass a refusal.

For simple local file checksums, Waja can use the system `shasum` with the same algorithm if the original executable is absent. The output identifies the substitute and preserves its exit status. Native errors, pipelines, redirects, background jobs and shell conditions keep their original behavior.

## สำรวจระบบ | Local environment

~~~sh
pwd
pwd -P
pwd -L
whoami
id
id -u
id -gn
uname -a
uname -m
uname -s
hostname
arch
uptime
groups
nproc
date -u
date +%Y-%m-%d
locale charmap
locale -a
getconf ARG_MAX
getconf PAGESIZE
getconf LONG_BIT
sw_vers -productVersion
which git
which -a python3
type -a node
command -v cargo
command -v java
command -v go
command -v dotnet
command -v swift
command -v ruby
command -v php
command -v deno
command -v bun
command -v pnpm
command -v docker
git --version
rg --version
jq --version
~~~

## ชื่อไฟล์และขนาด | Files and sizes

~~~sh
ls
ls -la
ls -lh src
ls -lin src
ls -1 src
ls -d docs
ls -- src
basename src/main.rs
dirname src/main.rs
realpath src
readlink current
stat -x sample.txt
file sample.txt
file -b sample.txt
df -h .
du -sh src
du -d 1 .
test -d src
test -e README.md
test -f 'สรุป ผล.txt'
test -s results.csv
test -r README.md
test -w output
test -x tool
test -L current
cksum sample.txt
shasum -a 256 results.csv
shasum -a 512 results.csv
sha256sum sample.txt
sha512sum sample.txt
find . -maxdepth 2 -type d
find src -type f -name '*.rs'
find docs -type f -iname '*.md'
find . -type f -size +100M
find . -type f -mtime -1
find src -type f -empty
~~~

## อ่านและค้นหา | Text and search

~~~sh
cat README.md
cat -- 'Project รายงาน.txt'
cat 'คู่มือการใช้งาน.md'
cat '日本語.txt'
cat '한국어.txt'
cat 'مرحبا.txt'
cat 'résumé.md'
cat 'हिन्दी.txt'
head -n 12 README.md
tail -20 results.log
head -- notes.txt
tail -- notes.txt
sed -n '2,20p' README.md
wc -l log.txt
wc -w notes.txt
wc -c data.csv
wc -m 'ข้อความ.txt'
wc -L notes.txt
wc -- notes.txt
nl README.md
cut -d, -f1 results.csv
sort -n counts.txt
sort -u names.txt
uniq -c names.txt
comm -12 a.txt b.txt
cmp -s a.txt b.txt
diff -u old.txt new.txt
grep -n 'ข้อผิดพลาด' log.txt
grep --line-number --fixed-strings error log.txt
grep --ignore-case warning log.txt
grep --count TODO src/main.rs
grep --files-with-matches FIXME src/main.rs
grep --only-matching OK report.txt
rg --files src
rg -n 'สถานะ|status' src
rg -i TODO docs
rg --no-heading TODO src
rg --line-number --fixed-strings 'คำสั่ง' docs
rg --smart-case message src
rg --count-matches foo src
rg --stats error src
rg --color=never --files docs
rg --files-with-matches TODO src
rg --files-without-match FIXME src
rg -m 3 TODO src
~~~

## สถานะ Git | Repository metadata

~~~sh
git status
git status -sb
git status --porcelain
git status --porcelain=v1
git status --porcelain=v2 --branch
git status --untracked-files=no
git --no-pager status --short
git branch
git branch --show-current
git branch --list
git branch -a
git branch -r
git tag --list
git remote
git stash list
git worktree list
git worktree list --porcelain
git symbolic-ref --short HEAD
git rev-parse HEAD
git rev-parse --short HEAD
git rev-parse --abbrev-ref HEAD
git rev-parse --is-inside-work-tree
git rev-parse --is-bare-repository
git rev-parse --show-toplevel
git rev-parse --show-prefix
git rev-parse --git-dir
git rev-list --count HEAD
git ls-files
git ls-files --modified
git ls-files --deleted
git ls-files --others --exclude-standard
git ls-files --stage
git ls-tree --name-only HEAD
git ls-tree -r --name-only HEAD
git log --oneline -5
git --no-pager log --oneline -10
git log --oneline --no-merges --max-count=5
git log --graph --decorate --all --oneline
git log --first-parent --oneline -10
git show --no-patch --oneline HEAD
git diff --stat
git diff --name-only
git diff --staged --name-only
git diff --name-status
git diff --cached --numstat
git diff --shortstat HEAD
git diff --summary
git --no-pager diff --no-ext-diff --no-textconv --stat
~~~

## ใช้ร่วมกัน | Combinations

~~~sh
git branch --show-current && git status --short
git diff --name-status | head -20
git ls-files --modified | wc -l
git log --oneline -5 | head -3
test -f README.md && head -n 8 README.md
test -s 'รายงาน ผล.txt' && cksum 'รายงาน ผล.txt'
rg --files src | sort | head -20
rg --no-heading 'hello|สวัสดี' src | head -10
find src -type f -name '*.ts' | wc -l
sort names.txt | uniq -c | sort -nr | head -10
~~~

การตรวจพื้นที่นอกโปรเจกต์ใช้ตัวตรวจแยก ดู [คำแนะนำการทำงานต่อเนื่อง](../README.md#working-without-interruptions) และ [ผลการเปรียบเทียบกับ Codex และ OpenCode](command-research.md)
