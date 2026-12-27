# Claude Code as a Worker: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An agent of a team can do its work with the user's own Claude Code, under the gate of Waja, and the app shows what is left of the Claude plan.

**Architecture:** The worker process of Waja (`waja --isolated pipe 2 member=… agent=…`) stays as it is. When its agent has `runs: "claude"`, a hook ahead of `agent::TURN` starts the program `claude` in place of asking a model. Claude Code asks `waja --claude-gate <folder>` before every tool; that relays the question over a Unix socket to the worker, whose own gate decides with the mode, the rules and the callers that hold for it. Copies, landing, answer review, questions in the chat and token counts are those of any other worker.

**Tech Stack:** Rust 1.100.1, tokio, serde_json. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-27-plans-and-quota-design.md`, section 7 and what sections 8–10 say of Claude.

## Global Constraints

- Everything in `AGENTS.md`, above all: POSIX calls in `util` and `pty` only, no `print!`, no process-level state in library crates, no `RefCell` borrow across `.await`, tests offline with a temporary home, one commit per task after the gate, never push.
- The program is the user's own, unmodified `claude`. Waja reads none of its files and no token of it.
- `ANTHROPIC_*` never reaches it, and no key of another provider either.
- Off until the user switches it on. The switch is in the home of Waja alone, so that no project can set it.
- What cannot be read, answered or reached is a denial.
- Version tried: Claude Code 2.1.358.

## What the probes showed (real program, fake API on 127.0.0.1)

| Question | Answer |
|---|---|
| Do all six tools ask with the `ask` rules? | Yes: `Bash`, `Read`, `Edit`, `Write`, `Grep`, `Glob`, also two at a time |
| What comes to the gate? | `{"tool_name","input","tool_use_id"}`; first a request `server/discover`, which is not known |
| Where does `Grep` look? | Hidden files too, `.env` among them. Not `.git`, and nothing that Git ignores, but a `glob` brings both back: `*.local` finds `.env.local`, `*` finds `.git/config` |
| Does a `cd` last? | Not with `CLAUDE_BASH_MAINTAIN_PROJECT_WORKING_DIR=1` |
| Several messages to one process? | Yes, each ends with its own `result` |
| A command in the background? | It brings a further `result` that nobody asked for: refused, and switched off with `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` |
| SIGINT | It ends within 0.6 s and takes its shells along. These have process groups of their own, so killing its group alone would leave them |
| Unit of `utilization` | A fraction, 0–1, as the program's own description of the field says. `unifiedWindows` holds each window |
| How does it take a path? | `Read`, `Edit` and `Write` ask with the whole path, without blanks and `..`. `Grep` and `Glob` ask with the text as it came, take the blanks off its ends and take `..` out of the text ahead of any link |
| Does a message name files? | Yes: it reads each `@file` in the **last** part of a message by itself, without the gate, and takes a `/` at its beginning for a command. In a part ahead of the last it does neither |
| Is `grep` in its shell grep? | Here yes. In other sessions it was a function that goes through folders and reads what is hidden, so a `grep` of a folder is judged as a search through it |
| What marks a tool that was refused or failed? | `is_error: true` on its `tool_result`. One that ran has `false` there or nothing |
| How does `claude auth status` tell of the API? | `authMethod` is `api_key` and not `claude.ai` or `oauth_token`, with `apiKeySource` beside it |
| `--max-turns` | It is accepted, though `--help` does not list it, and ends with `error_max_turns` |

## Review Focus

1. A tool or a field of a tool that this Waja does not know → denied, and the worker says which.
2. A path that leads out of the project or to a key by a link, `..` or `~` → judged by where it leads.
3. The leader stops, or is gone, while a question is open → Claude Code ends within 2 s, nothing more runs.
4. Claude Code is not signed in, or its limit is reached → the job fails with words that tell what to do, and no other model does the work.
5. The answer is sent back for correction → same process, and every tool is refused meanwhile.

---

### Task 1: `runs` and the switch

**Files:** `protocol/waja.schema.json`, `protocol/examples/query.jsonl`, `crates/protocol/src/agents.rs` + tests, `crates/ext/src/agents/files.rs` (`from_package`), `crates/plugins/src/claude.rs` (new), `crates/plugins/src/app.rs`, `crates/plugins/src/lib.rs`, tests `crates/plugins/tests/all/claude.rs` (new)

**Interfaces, produces:**
- `AgentSettings.runs: Runs`, `enum Runs { Waja (default), Claude }`; in the JSON `"runs": "claude"`, written only then, so that an older Waja still reads the file of every other agent.
- `claude::allowed(app) -> bool`: `{"on": true}` in `<home>/claude-code.json`. Anything else is off.
- Command `claude on | off`, answers `{"ok":{}}`.

- [x] Tests: `runs` is read, written only for `claude`, and any other word is refused naming the field; an agent from a package never has it; the switch is off without a file and with a broken one, on after `claude on`, and a `config.json` of a trusted project does not turn it on.
- [x] Implement, run both gates, commit "Let an agent say that Claude Code does its work"

### Task 2: The gate for tools that another program runs

**Files:** `crates/ext/src/gate/foreign.rs` (new), `crates/ext/src/gate.rs`, tests `crates/ext/tests/all/gate/foreign.rs` (new)

**Interfaces, produces:** `gate::foreign(app, step: Option<Step>, tool: &str, args: Settings) -> Result<Option<String>>`. `None`: it may run just as it is. `Some(why)`: it may not. `tool` is `terminal`, `read`, `edit`, `write`, `grep` or `glob` with the arguments of Waja's own tools; anything else is refused.

Rules:
- `terminal` goes through `check` as Waja's own does, but nothing is put in the place of the command. If the arguments differ behind it all the same, it is refused.
- `read`, `edit`, `write`: judged by where the path really leads. In the home of Waja: refused. In the project or a further folder: what holds keys → `Secret`, what steers a program → `Critical`, else a read runs and a change is `Change`. Elsewhere → `External`. The modes decide on from there.
- `glob`: as a read of its folder. `grep`: also as a read of its folder; if a file that may hold keys lies there → `Secret`, if there is too much to look at (20 000 names) → `Review`. Not when `include` tells that only harmless names are met.
- An agent that only reads: `terminal`, `edit` and `write` are refused.
- With the gate off (a terminal session without `approve`) all of it runs, as for Waja's own worker.

- [x] Tests, each with the modes Manual, Auto, AcceptEdits, Plan, DontAsk: a read in the project; `.env` by `read`, `grep`, `terminal`; a link to `.ssh`; `..`; `~`; Waja's home; `.git/config` by `edit`; an edit in the project; `du` and `rg`, which Waja rewrites for itself, run as they are or are asked for; a reading agent; an unknown tool.
- [x] Implement, gate, commit "Judge the tools that another program runs". **Review this one alone.**

### Task 3: The program and the door

**Files:** `crates/util/src/child.rs` (`Tended`), `crates/plugins/src/claude/door.rs`, `crates/plugins/src/claude/ask.rs`, `crates/cli/src/main.rs`, tests in `crates/util/tests/all/`, `crates/plugins/tests/all/claude.rs`, `crates/cli/tests/all/claude.rs`

**Interfaces, produces:**
- `child::Tended::spawn(program, cwd, env, args) -> Result<Tended>` in a group of its own; `read() -> Result<Option<String>>` (cancel safe), `write(line)`, `stop()` (SIGINT, up to 2 s, then the group is killed); dropped = the group is killed. The leader gives a worker 3 s to end, so 2 s is all there is.
- `door::Door::open() -> Result<Door>`: folder `/tmp/waja-claude-<32 hex>`, mode 0700, removed when dropped; `next() -> Asked { id, tool, input, reply }`. Peers of another user are refused.
- `door::serve(folder) -> Result<()>`: `waja --claude-gate <folder>`, an MCP server on stdin and stdout with the one tool `approve`. Each call is a connection of its own. No connection, no answer or an unreadable one: `{"behavior":"deny"}`. An unknown method: error -32601. It starts no `App` and reads no home.
- `ask::translate(tool, input) -> Result<(&'static str, Settings), String>`: `Bash{command, description, timeout}`, `Read{file_path, offset, limit, pages}`, `Edit{file_path, old_string, new_string, replace_all}`, `Write{file_path, content}`, `Grep{pattern, path, glob, …}`, `Glob{pattern, path}`. Another tool, another field, a path that is missing or `run_in_background: true` is an `Err` with the words for Claude.

- [x] Tests: the server over pipes with the real binary: allowed (the input comes back unchanged), refused, two at once answered in the other order, no socket, the door closed in the middle, a broken line; `Tended`: a child that ignores SIGINT is gone after 2 s, one that heeds it at once, and its environment is just what was given.
- [x] Implement, gate, commit "Ask the worker before Claude Code uses a tool"

### Task 4: The work

**Files:** `crates/plugins/src/claude.rs`, `crates/plugins/src/claude/talk.rs`, `crates/plugins/src/swarm.rs`, tests `crates/plugins/tests/all/claude.rs`, `crates/cli/tests/all/claude.rs` with a pretended `claude` (a shell script that speaks the lines above and calls the gate it was given)

**Behaviour:**
- `before_async(&agent::TURN)`: only in a chat with `parent_chat` whose agent has `runs: claude`. Then `agent::hear`, `agent::work` around the exchange, and `call.result = Some(())`. A chat with the agent itself goes on with the model of Waja.
- Not switched on, not found or not signed in: an error that says so. No other model steps in.
- Arguments as in the spec, `--max-turns <steps>` when the agent has a limit, `--tools Read,Grep,Glob` when it only reads. Environment: `HOME USER LOGNAME PATH SHELL TMPDIR LANG LC_* CLAUDE_CONFIG_DIR` and the two switches from the probes, `MCP_TOOL_TIMEOUT` of a day.
- First line on stdin: who the agent is, what it remembers, the rules of the project if the user trusts it, then the task. Later lines: the text alone.
- `init` that names a tool besides ours, or our gate as not connected: stop with an error.
- `assistant` text → `agent::say`; `tool_use` → a step, ended by its `tool_result`; `result` → kept as the answer, tokens to `agent::count` under the provider `claude-code`; `is_error` → `Error::Runtime` with its text.
- `swarm`: `Hand.runs`; such a hand is told "Do not delegate." and a job with `required_depth` above 1 for it is refused before anything starts.
- The process lives as long as the worker, for the correction of an answer. While one is corrected every tool is refused.

- [x] Tests: allowed and refused step end to end from a leader; stop while a question is open; `is_error` with `subtype: success`; death in the middle; no `ANTHROPIC_API_KEY` in its environment; a reading agent gets three tools; a correction in the same process; the switch off.
- [x] Implement, gate, commit "Let Claude Code do the work of an agent"

**What the review of tasks 2 and 3 changed.** A search that only happens to meet keys, or too many names to tell, is refused with the advice to give `glob`, so it costs the user no question. With a `glob` it is asked for when a file of that ending may hold keys. A file with a second name by a hard link is not written. A path with a blank at an end, or with `..` behind a link, is refused. Without a gate the files of Waja stay out of reach, and an agent that only reads gets only what is free to all. A call with half a character in it is refused instead of left without an answer. `Tended` looks whether the program has ended without reaping it, so its number stays its own until its group is killed.

### Task 5: What is left of the Claude plan

**Files:** `crates/plugins/src/claude/kept.rs`, `crates/plugins/src/quota.rs`, tests `crates/plugins/tests/all/quota.rs`

- `rate_limit_event`: from `rate_limit_info.unifiedWindows` (`five_hour`/`5h`, `seven_day`/`7d`), else from `rateLimitType`, `utilization`, `resetsAt`. Kept per window with the time it was read in `<home>/claude-code-quota.json`, under the lock of the home. A window without `utilization` is not kept.
- In `query quota`, id `claude-code`, title `Claude Code`: `off` when the switch is off (nothing is started), `missing` with `npm install -g @anthropic-ai/claude-code`, `signed_out` with `claude auth login` by `claude auth status`, `unreadable` "Claude Code tells it only while it works" when nothing was kept, else `ok` with the time of the oldest number shown.

- [x] Tests for each state, for both shapes of the event, for values above 1 and for a broken file.
- [x] Implement, gate, commit "Keep what Claude Code tells of its limits"

### Task 6: The screens

**Files:** `ui/crates/app/src/views/setup/preferences/plans.rs`, `ui/crates/app/src/views/agents/form.rs`, `shell/plans.rs`, `event.rs`, `port.rs`, `words.rs`, `language.rs`, `ui/apps/desktop/src/process.rs`, `log.rs`, scenes, `ui/shots/`, `README.md`, `docs/waja-harness.md`

- The row of Claude Code in "แผนและโควต้า": the switch **ให้เอเจนต์ทำงานด้วย Claude Code** with the words of the spec (7.1) and a link to the terms, then the numbers or what to do.
- In the form of an agent **ทำงานด้วย**: `Waja` or `Claude Code`, the latter with "ใช้เมื่อหัวหน้าทีมส่งงานให้ แชทกับเอเจนต์นี้โดยตรงยังใช้โมเดลของ Waja". With Claude Code the choice of a model is not shown, and it is emptied. While the switch is off, the form says so and names the place in the settings (a button would ask to throw away what was typed). Whether it is on is read from the state `off` of the quota, so the protocol needs nothing new.

- [x] Tests, pictures in both grounds and at 360, both gates, commit "Choose Claude Code for an agent"
- [x] Review of the whole branch.
- [ ] The user tries it with their own accounts.
