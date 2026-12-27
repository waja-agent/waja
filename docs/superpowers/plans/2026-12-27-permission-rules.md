# Permission Rules like those of Claude Code: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The core of Waja reads `allow`, `ask` and `deny` rules from its own config, and `ask` and `deny` from the settings of Claude Code, and holds to them in the app, in the terminal and in every worker.

**Architecture:** What is the user's own moves from `~/.waja/config/.waja/` to `~/.waja/` first. Then a new module `gate/rules` has three parts: the grammar and matching, which touch no disk; the files, which are read anew for each message; and the verdict on one call. `gate::check` asks for the verdict before anything else. `deny` ends the call there, `ask` is held until the present gate is done, `allow` answers only what the present gate would ask about a plain change or a place outside. A parent hands its `ask` and `deny` to its workers, which add those they find themselves.

**Tech Stack:** Rust 1.100.1, `regex-lite`, `serde_json`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-27-permission-rules-design.md`

**Branch:** `permission-rules`, from `plans-and-quota` at `81f0e39`, because Task 5 needs `gate::foreign`.

## Global Constraints

- Everything in `AGENTS.md`, above all: the schema changes first and in version 2 only by additions; `crates/protocol` depends on `serde` and `serde_json` alone and builds for wasm; no process-level state in library crates; no `RefCell` borrow across `.await` or a hook point; tests offline with a temporary home; one commit per task after the gate; never push.
- Order of effects between files: `deny`, then `ask`, then `allow`. Within the `rules` of one file the last match wins.
- `allow` is never taken from a file of Claude Code, and from a project only when it is trusted.
- Of the files of Claude Code only the object `permissions` is kept. Nothing else of them reaches an answer, an error or a log.
- What cannot be read is told with the name of the file. A single bad rule is skipped; a file that cannot be read makes every call a question.
- A file is at most 1 MB.
- The user's own settings are never lost: no step deletes a config file or writes over one that it has not read.
- No release between Task 2 and Task 5: until then a `deny` is kept but not yet held to.

## Review Focus

1. Auto, `deny: ["Bash(rm *)"]`, and the command `for f in $(ls); do echo "$f"; done` → goes on as without the rule, with no question.
2. `deny: ["Read(.env)"]` and `git commit -m "take .env out of the docs"` → runs, as the file is not named there.
3. `~/.claude/settings.json` breaks while a chat is open → from the next message on every call is asked for and the card names the file; repaired → the message after that is as before.
4. An agent edits `.claude/settings.json` of the project to take a `deny` out, by `edit`, by `sed -i` and by `git checkout` with that name → asked for in every mode, refused in the terminal.
5. A worker in its copy of the project, with `deny: ["Edit(/src/**)"]` in a `settings.local.json` that Git does not track → refused in the copy and in the original.

6. The installed app of an earlier version is open while the new one starts for the first time → it goes on with its provider and model, and so does the new one.

---

### Task 1: What is the user's own lies in `~/.waja`

**Files:** `crates/core/src/paths.rs`, `crates/core/src/paths/moved.rs` (new), `crates/core/src/config.rs` (`closest`), `crates/core/src/boot.rs`, `crates/ext/src/trust.rs`, `ui/crates/app/src/views/market/write.rs`, tests `crates/core/tests/all/{paths,config,moved}.rs`, `crates/cli/tests/all/binary.rs`, the helpers of the tests that write to `config/.waja`, `README.md`, `docs/waja-harness.md`

**Interfaces, produces:**

```rust
/// The user's own config root for all folders: the home of Waja itself.
/// It is the old place, `<home>/config/.waja`, when that could not be moved or is a link of the user to elsewhere.
pub fn global(app: &App) -> PathBuf;
/// Moves what lies in the old place into the home, once, and leaves a link there for earlier versions. An error is kept for `left`.
pub(crate) fn settle(app: &App);
/// Whether a folder is the home of Waja, by whatever name: its `AGENTS.md` is the user's own and no project's.
pub fn is_home(app: &App, folder: &Path) -> bool;
/// As `is_home`, or `~/.waja` when this home is another.
pub fn is_a_home(app: &App, folder: &Path) -> bool;
/// What the user should know of it: files that are not read any more, or an old place that could not be moved.
pub fn left(app: &App) -> Option<String>;
```

`personal(app, None)` and `personal(app, Some("/"))` are `global(app)`. The configs for single folders stay in `<home>/config/<folder>/.waja/`.

Rules:
- All that lies in the old place moves: `config.json`, `.env`, `AGENTS.md`, `skills/`, `prompts/`, `plugins/`, `commands/`, `references/`, `extensions/` and whatever else is there. None of these names is taken in the home.
- It happens at the start of a program, under `paths::locked`, and only when the old place is a real folder. `config.json` and `.env` move last.
- When all has moved, the old folder is replaced by a link to the home, `<home>/config/.waja -> ..`, so that an earlier version reads and writes the very same files.
- A name that is in both places: the one in the old place counts, as it was in use. The other is laid aside in `<home>/config/.waja-before`. Nothing is merged or deleted, and a session names it in one line on stderr until the user takes it away. When one is a link to the other, the file stays and the link goes.
- A name that the home has for itself, as `trust.json`, does not come in from the old place: it is laid aside too.
- Where nothing is at the old place, the link is made all the same: an earlier version would begin anew there.
- `.env` and `config.json` become readable by the user alone.
- `~/.waja` is no project of the home folder, also for a Waja with another home.
- An error on the way: what has moved goes back, all is read at the old place, and the session says why.
- A relative link that leads out of what moves gets the full path of the same place, before the move.
- An old place that is a link of the user to elsewhere stays, and is what counts.

- [x] Tests: a new home; every name above, with modes and contents; the old path reads and writes the same file afterwards; twice, and by two programs at once; a name in both places; a home that cannot be written; a relative link among the skills; the old place as a link of the user; a folder of its own still wins; `closest` saves to `<home>/config.json`; the line on stderr, and none for `query`.
- [x] Run them, see them fail, implement, both gates, commit "Keep what is the user's own in ~/.waja itself"

### Task 2: Keep `ask` and `deny`

**Files:** `protocol/waja.schema.json`, `crates/protocol/src/permissions.rs`, `crates/ext/src/gate/shell.rs`, tests in `crates/protocol/src/permissions.rs`, `crates/ext/tests/all/gate.rs`, `ui/apps/desktop/tests/all/`

**Interfaces, produces:**
- `Permissions { ask: Vec<String>, deny: Vec<String>, .. }`, read, written and handed on by `json()` and `argument()`.
- `ShellRule` becomes `ActionRule { action: String, resource: String, effect: Effect }`. `action` is one word that Waja knows, the tool of an app or a pattern: another one, as `bash`, would do nothing and closes the list as before. `*` and `?` may stand anywhere in `resource`.

Rules:
- `ask` or `deny` that is there and is no list of texts → `*` is added to `deny`, as a malformed `rules` already ends in a denial. The texts in it are kept as they were written.
- `can_allow_all_commands` looks at `rules` alone, as today.
- `shell::rule` takes the rules whose action is `shell` or `*`.

- [x] Tests: `Permissions::read(&p.json()) == p` with both lists; `{"permissions":{"deny":["Bash(rm *)"]}}` comes back out of `json()`; `{"deny":"Bash"}` gives `deny == ["*"]`; the app writes its `settings.json` and `deny` is still in it; the keeper takes rights with both lists; a rule with action `read` no longer closes the whole list; every present test of shell rules passes unchanged.
- [x] Run them, see them fail, implement, run both gates, commit "Keep the ask and deny rules of a permission file"

### Task 3: The grammar and the matching

**Files:** `crates/ext/src/gate/rules.rs`, `crates/ext/src/gate/rules/text.rs`, `crates/ext/src/gate/rules/paths.rs` (all new, with their tests inside), `crates/ext/src/gate.rs` (`mod rules`)

**Interfaces, produces:**

```rust
/// Where the paths of a rule begin.
pub(crate) struct Anchors { pub work: Vec<PathBuf>, pub source: PathBuf, pub home: PathBuf }
/// What a call does, as far as rules can tell.
pub(crate) enum Deed<'a> {
    Command { text: &'a str, folder: &'a Path, home: &'a Path },
    Files { tool: &'a str, writes: bool, named: Vec<PathBuf> },
    Url(&'a str),
    Search,
    App { server: &'a str, tool: Option<&'a str> },
    Skill(&'a str),
    /// The agents that get a task, each by all the names it has.
    Agents(Vec<Vec<String>>),
    Other(&'a str),
}
impl Rule {
    /// `Err` says for the user why it cannot be used.
    pub fn parse(text: &str, effect: Effect, at: &Anchors) -> Result<Rule, String>;
    pub fn covers(&self, deed: &Deed) -> bool;
}
/// `*` is any text, blanks too. One `*` at the end behind a blank also stands for nothing.
pub(crate) fn wild(pattern: &str, text: &str) -> bool;
/// The commands in a text, roughly: without assignments, wrappers and the folder of the program.
pub(crate) fn pieces(command: &str) -> Vec<String>;
```

Rules:
- `pieces` parts at `;`, `&`, `|`, line ends, brackets and `` ` `` outside quotes. It goes into the text behind `sh -c`, `bash -c`, `zsh -c` and `eval`, and into what follows `-exec` and its like (`shell::RUNS_EACH`). It takes off `shell::WRAPPERS`, `command`, `stdbuf`, `noglob` and `sudo` with their options and numbers.
- For `allow` it is not `pieces` that counts but the sure parser `commands`: see Task 6. `covers` of a rule that allows takes the text it gets as one command, so the caller has to take a text apart first: `Bash(npm run *)` covers `npm run a && rm x` as it stands.
- `pieces` never gives up. With too many commands in commands it parts at every sign instead of following them.
- A path of a command is a whole word: a text in quotes is one word. A word with a pattern stands for the files it meets now, 1000 at most, and beyond that for its folder.
- `Read(path)` covers every named file. `Edit(path)` covers a file tool that writes, and in a command each named file unless `known_read` takes the command; the word behind `>` always.
- A pattern that covers a folder covers all in it. `ask` and `deny` look at the path as named and as it leads, without regard to case; `allow` needs both, with case.
- Names of apps: every character but letters, digits, `_` and `-` counts as `_`.
- Refused by `parse`, each with its reason: an open bracket, `Tool(param:value)`, a path beginning with `!`, a tool that Waja does not have, `*` in the name of a tool in `allow` unless behind `mcp__<server>__`, `Write(path)` and its like in `allow`.

- [x] Tests, as tables: the eight rows of "Wildcard patterns" and the four of `src/**` from the documents of Claude Code; `//`, `~/`, `/`, `./` and bare names; `.ENV`, a link to `.env` and `a/../.env`; `pieces` of `FOO=1 timeout 30 /bin/rm -rf x`, `sh -c 'rm x'`, `find . -exec rm {} +`, `echo "a; rm x"` (no `rm`), `cd a && $(rm x)`; lines 1 and 2 of Review Focus as calls of `covers`; every refusal of `parse`.
- [x] Run them, see them fail, implement, gate, commit "Read permission rules as Claude Code writes them"

### Task 4: The files

**Files:** `crates/ext/src/gate/rules/files.rs` (new), `crates/ext/src/gate/rules.rs`, tests `crates/ext/tests/all/gate/rules.rs` (new)

**Interfaces, consumes:** `Rule::parse`, `Anchors`. **Produces:**

```rust
pub enum Kind { App, Own, Project, Claude, Managed, Parent }
pub struct Source {
    pub kind: Kind,
    pub file: Option<PathBuf>,
    /// Whether what it allows counts.
    pub grants: bool,
    pub rules: Vec<(Effect, String)>,
    /// A rule that is not used, and why.
    pub skipped: Vec<(String, String)>,
    /// Why the file could not be read.
    pub broken: Option<String>,
    // and the parsed rules
}
/// Those that hold now, read anew when a message or another folder of work has come since.
pub fn sources(app: &App) -> Rc<Vec<Source>>;
/// `system` is where an organization puts its files: `/Library/Application Support/ClaudeCode` or `/etc/claude-code`.
pub fn find(app: &App, system: &Path) -> Vec<Source>;
```

`gate` hands on `Source`, `Kind`, `sources` and `find`, for the tests here and for the query of Task 8.

Rules:
- The files and their order are those of section 6 of the spec. The same file by two ways counts once.
- The root of a repository is the closest folder with `.git`. Where `.git` is a file, `gitdir:` leads to the main checkout. No program runs for that.
- `/x` begins at the folder of the file for `~/.claude/settings.json` and the managed files, and at the folder of work for all others.
- `claudeFiles: false` counts only in the `config.json` of `paths::global`.
- An error about a file tells the place of the fault and never a piece of its text.

- [x] Tests: each file of the table by itself; a project that is not trusted: `deny` holds, `allow` does not; a worktree; the settings of an organization in a temporary folder; `allow` in `~/.claude/settings.json` is not taken and is not told as skipped; `claudeFiles: false` in a trusted project does nothing; broken JSON, a list that is a text, a folder in place of the file, 1 MB and one byte; a file changed between two messages; `"env":{"TOKEN":"made-up-secret"}` in every file and that text in no `Source`, printed with `{:?}`.
- [x] Run them, see them fail, implement, gate, commit "Find the permission rules of the user, the project and Claude Code"

### Task 5: `deny` and `ask` in the gate

**Files:** `crates/ext/src/gate.rs`, `crates/ext/src/gate/modes.rs`, `crates/ext/src/gate/foreign.rs`, `crates/ext/src/gate/rules.rs`, `crates/ext/src/tools/files.rs`, tests `crates/ext/tests/all/gate/rules.rs`, `crates/ext/tests/all/gate/foreign.rs`, `crates/cli/tests/all/claude.rs`

**Interfaces, consumes:** `sources`, `Deed`. **Produces:**

```rust
pub(crate) struct Verdict { pub effect: Effect, pub rule: String, pub from: String }
pub(super) fn verdict(app: &App, tool: &str, args: &Settings) -> Result<Option<Verdict>>;
/// The files that a search in `base` passes over: those that a `Read` rule denies, and those it asks for, unless it asked for `base` itself.
impl Hidden { pub fn of(app: &App, base: &Path) -> Hidden; pub fn has(&self, path: &Path) -> bool; }
```

The body of `check` becomes `judge_call(app, call, verdict) -> Result<bool>`, which tells whether the user was asked. `check` is then:
1. `Deny` → `ToolResult::blocked`, before the return for a gate that is off and before that for Full access.
2. `judge_call`, as today.
3. `Ask`, and the user was not asked, and the call was not refused → the question, with `Reason::Review` and `rule` in its arguments. `Turn` counts as `Once`.

Rules:
- In `modes::decide` and `evaluate`, `required` keeps Full access and an answer for the whole turn from answering in place of the user.
- With no gate, `DontAsk` or `deny_prompts`, an `Ask` is refused with words that tell the model to leave the step to the user.
- A broken file is an `Ask` for every call, with the file in the place of the rule.
- As soon as one `ask` or `deny` holds, the files of the spec's table are under a built-in `ask` for whatever writes to them or names them in a command that is no known read. They need not exist yet.
- `grep` and `glob` pass over what `Hidden` has. `foreign::meets_kept` refuses a search of another program that may meet such a file.
- `land` counts as a tool that writes: `Edit(path)` is about the files it would land.
- An `Ask` is not about what asks for itself or only shows something: `ask_user`, `env_status`, `execute`, `room`, `todo`, `wait`, and a call of the terminal that only waits.
- The refusal: `Refused by the rule {rule} in {from}. Nothing ran. Do not try another way to the same end. Finish what is independent of it and tell the user.`

- [x] Tests, each with Manual, AcceptEdits, Auto, Plan, DontAsk, Full access and no gate: `deny` and `ask` for `Bash`, `Read`, `Edit`, `WebFetch`, `mcp__`, `Skill`, `Agent`; one question and not two when the present gate asks as well; the disk scan that Waja rewrites for itself is asked for as it came; Review Focus 1–4; a child of `execute`; the pretended `claude` of `crates/cli/tests/all/claude.rs` meets a `deny` from `~/.claude/settings.json`.
- [x] Run them, see them fail, implement, gate, commit "Hold to deny and ask rules in every mode". **Review this one with Tasks 6 and 7 alone, by somebody who looks for a way around it.**

### Task 6: `allow` and `rules`

**Files:** `crates/ext/src/gate.rs`, `crates/ext/src/gate/shell.rs`, `crates/ext/src/gate/modes.rs`, `crates/ext/src/gate/rules.rs`, tests `crates/ext/tests/all/gate/rules.rs`

Rules:
- `Allow` answers only for `Reason::Change` and `Reason::External`, and never in Plan, with `always_ask`, for typed input, a background command or `reset`.
- A command is allowed when the sure parser reads all of it and each part is a known read or is covered by an `allow`. `shell::inspect` keeps its present limits on words with blanks and patterns.
- The exact `allow` of the app holds as before in the folder of work, and now in the folders below it too.
- A level `ask` of the Marketplace is not loosened.
- `rules` of a file with another action than `shell` are translated into the same `Deed`s: `read`, `edit`, `webfetch`, `websearch`, `skill`, `subagent`, `<server>_<tool>`, `*`.
- A command is allowed by the files only while the shell is in the folder of work or below it. One that reaches outside needs an `allow` for each part, known reads too.
- The `rules` for commands that the app sends stay with `shell::inspect`; those for other actions are translated like those of a file.
- `rules` for `read` and `edit` are also about the files that a command names, but for a rule with the action `*`, which has its say on the command.
- `rules` of a project that is not trusted: the last match is found among all of them, and if it allows, the file has no say.

- [x] Tests: `Bash(npm run *)` with `npm run a`, `npm run a && git status`, `npm run a && rm b`, `npm run a > .git/config`, `npm run $X`; `Read(~/notes/**)` in Manual, and a link in there to `.ssh`; `allow: ["Edit"]` does not reach `.git/config`, `.env` or Waja's home; the example of `rules` in `README.md`, in one file and spread over two; `deny` of the user against `allow` of a trusted project, both ways of writing.
- [x] Run them, see them fail, implement, gate, commit "Let allow rules answer for plain changes"

### Task 7: Workers and what outlives a turn

**Files:** `crates/plugins/src/swarm.rs`, `crates/plugins/src/pipe.rs`, `crates/plugins/src/front.rs`, `crates/ext/src/gate/rules/limits.rs`, `crates/ext/src/terminal.rs`, `crates/ext/src/gate.rs`, `crates/ext/src/agents.rs`, `crates/ext/src/terminal/host.rs`, tests in `crates/plugins/tests/all/`, `crates/cli/tests/all/`

**Interfaces, produces:**

```rust
/// The `ask` and `deny` of this process for a worker in `copy` of the folder `from`: rules as they were written, with their anchors.
pub fn limits(app: &App, copy: Option<(&Path, &Path)>) -> Result<String>;
/// Takes them in a worker. What cannot be read ends the worker.
pub fn inherit(app: &App, limits: &str) -> Result<()>;
/// The policy and the rules in force, for what outlives a turn.
pub(crate) fn standing(app: &App) -> String;
```

Rules:
- `swarm::worker` passes `limits=<json>` always, also when no front end is served. `pipe 2` takes it beside `approve=` or `permissions=`, once.
- An anchor in `from` stands for the same place in the copy and for the original.
- The argument is one word and at most 120 KB. With more rules than that the worker does not start and its caller is told why.
- A shell without a host is known by `standing` as well: an idle one is replaced in its folder, and one that still runs something gets no answer. Its output can be read.
- `terminal/host.rs` and `agents::policy` use `standing` in the place of `gate::argument`.

- [x] Tests: Review Focus 5; a worker of a worker; a worker of a session in the terminal; the `deny` of the host's `permissions` in a worker; `limits=` twice, broken and with an unknown field; a shell in the background does not go on after a `deny` was added, and does after another chat's message; the README's promise that a worker is never freer than its caller, as a table.
- [x] Run them, see them fail, implement, gate, commit "Hand permission rules on to workers". Then the review of Tasks 5–7; fix what is real.
- [x] The review found twelve ways around the rules. All are closed in "Close the ways around the rules that a review found", each with a test in `crates/ext/tests/all/gate/rules/around.rs` or, for `land`, in `crates/cli/tests/all/binary.rs`. What the rules now cover beyond this plan stands in 5.1 and 5.3 of the spec.

### Task 8: Tell what holds

**Files:** `protocol/waja.schema.json`, `protocol/examples/query.jsonl`, `crates/protocol/src/query.rs`, `crates/protocol/src/rule_file.rs`, `crates/plugins/src/app.rs`, `crates/ext/src/trust.rs`, tests in `crates/protocol/tests/all/`, `crates/plugins/tests/all/app.rs`, `crates/cli/tests/all/binary.rs`

**Interfaces, produces:** `Query::Permissions(Vec<RuleFile>)`, for `waja query permissions`:

```json
{"permissions":[{"file":"~/.claude/settings.json","kind":"claude","grants":false,
  "rules":[{"effect":"deny","rule":"Bash(rm *)"}],
  "skipped":[{"rule":"NotebookEdit(a.ipynb)","why":"…"}],"broken":"line 3, column 5"}]}
```

- `kind`: `app`, `own`, `project`, `claude`, `managed`, `parent`; another word is read as unknown. `skipped` and `broken` are left out when empty.
- At the start of a session, one line on stderr for each file with `skipped` or `broken`, beside the line of `trust` and with the same commands left quiet.

- [x] Tests: the example against the schema and through both directions; the command with a file of each kind; stderr of `waja` with one bad rule and with none; no text of `env` anywhere.
- [x] Run them, see them fail, implement, both gates, commit "Tell which permission rules hold"

### Task 9: The screens

**Files:** `ui/crates/app/src/{port,event,shell,card,words,language}.rs`, `ui/crates/app/src/shell/rules.rs` (new), `ui/crates/app/src/views/setup/preferences/rules.rs` (new), `ui/crates/app/src/views/permissions.rs`, `ui/apps/desktop/src/process.rs`, scenes, `ui/shots/`

- Settings → **สิทธิ์การทำงาน**: the group **กฎจากไฟล์**, one block for each file with its path, its rules with the effect in words (ห้าม, ถามก่อน, อนุญาต), those that are skipped with the reason, a broken file in the colour of what goes wrong, and **อ่านใหม่**. Nothing there can be changed. With no file: "ยังไม่มีกฎ" and the path where to write one.
- The card of a question: "ตามกฎ {rule} ใน {file}" when `rule` is among the arguments, and then no button for the whole turn. An argument `rule` that the agent has given itself is told as `given rule`, so that no card names a rule that is none.
- The words on Full access say that rules still hold.

- [x] Tests: the page asks once and again on **อ่านใหม่**; each kind and state; a card with and without `rule`; English and Thai.
- [x] Scenes `window-settings-rules`, `-none`, `-broken` and `window-ask-rule`, dark, light and 360. Look at them, send them to the user, both gates, commit "Show the permission rules and where they come from"

### Task 10: The guide and the last look

**Files:** `README.md`, `docs/waja-harness.md`, `docs/superpowers/plans/2026-12-27-permission-rules.md`

- `README.md`: the files, the tools, the order, what a rule cannot see, `claudeFiles`; the passages on Full access, on `permissions.rules`, on the terminal that asks nothing, and "does not read its files" under Claude Code, which is then true of all but `permissions`. A note for who updates: rules in `~/.claude/settings.json` hold in Waja from now on, and an `ask` is a refusal in the terminal.
- [ ] By hand, with a temporary home and `env -i`: the built `waja` in the terminal with a pretended provider, a `deny` in `$HOME/.claude/settings.json`, and the real Claude Code against the pretended API with the same file.
- [ ] Both gates, commit "Tell how permission rules work"
- [ ] One review of the whole branch; fix what is real.
