# Tools, goals and prompts

What an agent can use while it works, how a goal is checked and how the prompts are chosen. [Back to the README](../README.md)

See the [Waja agent guide (ภาษาไทย)](waja-harness.md) for role commands, job recovery, model settings, typed programs, project prompts and optional memory, session, search and MCP integrations.

Waja builds the model’s tool guidance from the [schemas](../crates/ext/src/tools.rs) available for each request. Switching modes, resuming a chat or compacting context refreshes that guidance. Tool permissions still apply to every call.

- **Read and search** with `read`, `glob` and `grep`. Paths are relative to the working folder or absolute. Files [outside the project](permissions.md#working-without-interruptions) can be reached in every mode of the picker, where Manual and Accept edits ask you for each call. `read` numbers lines from 1. Use `offset` and `limit` to page. `glob` understands `*`, `?` and `**`. `grep` takes a regular expression and an optional `include` glob. Search skips hidden paths, links, protected names, `node_modules` and `target`, with limits of 20,000 entries, 32 MiB of text and 1,000 results.
- **Follow nested instructions.** After a successful `read`, Waja checks the file's parent directories up to the working folder. It includes personal instructions and each trusted directory's `.waja/AGENTS.md` and `AGENTS.md` for that subtree, up to 512 KiB in total. To trust a nested directory, run `waja trust only <absolute-folder>` from inside it. Waja remembers the directories in that chat, checks trust again, and sends changed sections. Shell commands do not trigger discovery.
- **Change files** with `write`, `edit` or `patch`. The file tools handle regular UTF-8 text up to 1 MiB. Read the current version before overwriting an existing file with `write`. For `edit`, supply unique `old_text` and `new_text`, or specify `replace_all`. Use `*** Begin Patch`, `*** Add File: path`, `*** Update File: path` with exact `@@` hunks, `*** Delete File: path` and `*** End Patch` for up to 16 files.
- **Undo file contents.** Each successful native change returns a snapshot ID. Changes during one agent turn share a turn ID, including calls inside `execute`. Use `/revert` to list recent snapshots, `/revert preview <id>` to see the diff and `/revert <id>` to restore one. For a whole turn use `/revert preview turn <turn_id>` and `/revert turn <turn_id>`. The `revert` tool accepts either `id` or `turn_id`, with optional `preview: true` for a read-only diff. The model can use `revert` under the active permissions. Waja checks all affected files for later changes first. Undo creates a new snapshot. This covers native file operations in the same chat and workspace. Shell effects, file metadata, directories and chat history are outside the snapshot.
- **Recover long results.** Results above 20,000 characters, 2,000 lines or 50 KiB include a preview and a private ID when storage succeeds. Use `read_output` with `id`, zero-based character `offset`, `limit` or a literal `query`. The Goal reviewer can ask the agent to retrieve missing evidence. Captures over 4 MiB can lose the middle. Saved chats keep up to 32 recent captures. Access expires after seven days and the next save clears expired files. Unsaved sessions use temporary storage. Avoid printing secrets. Common credential dumps are withheld, but filtering cannot recognize all secrets.
- **Repair input before approval.** Waja accepts unambiguous aliases such as `Bash` and `read_file`, double-encoded JSON, and string forms of booleans and integers. It uses the normalized call for the step, approval and execution. Conflicting aliases and unsupported shell working directories fail without running the command.
- **Find earlier conversations.** `session_search` takes a literal `query` and an optional `limit` of up to 20 matches. `session_read` accepts a `chat_id` and one-based `message` number from a hit and an optional zero-based character `offset`. Search covers earlier saved chats in the same canonical working directory, scanning up to 256 recent transcripts and 64 MiB in total, with an 8 MiB limit per transcript. Waja excludes worker chats, system messages and tool results. Excerpts go to the model as untrusted data. Filtering cannot detect every secret.
- **Remember explicit notes.** In a terminal session use `/memory set language Thai`, `/memory list` and `/memory forget language`. Add `global` before the action to share a note across workspaces. Project scope uses the canonical working folder. Waja stores notes in plain JSON under `WAJA_HOME/memory` and includes them in future prompts, up to 8 KiB per scope. Only save information suitable for the selected model provider. The `memory` tool exposes the same actions. A note grants no permissions.
- **MCP** connects to a configured local process or a remote HTTP/SSE service. Use `/mcp list` and `/mcp auth <server>` in the CLI. CLI processes using the same Waja installation and home can share matching revision `2026-07-28` connections through a private local host. Set `WAJA_MCP_POOL=0` to keep connections in the current process. Legacy sessions stay separate. See the [MCP and JavaScript guide](waja-harness.md) for server configuration, OAuth, allowed origins and resource limits.
- **Structured answers** use `/structured {"type":"object","required":["id"]} Return the id as JSON`. Waja checks the result before showing it and requests up to two repairs by default. Bundled JSON Schema references are resolved offline.
- **Code Mode** accepts JavaScript in `execute.code` or up to eight ordered calls in `execute.steps`. In JavaScript, use `await search({query:"read"})` for tool signatures and `await Bun.file("meta.json").json()` for a workspace JSON file. Each script runs in psychoscript with acorn inside QuickJS. The CLI includes both JavaScript dependencies. Full mode offers permission-checked background jobs, file streams, binary data and resumable REPL programs. Foreground and background cells in a REPL share bindings and closures. Each runs until it finishes or awaits a tool. While it waits, other cells can update the same objects. VM snapshots retain all suspended cells without replaying earlier code. Use `/jobs` and `wait` to resume a suspended job in the original chat. With snapshots enabled in a saved chat, each terminal has its own PTY owner. Resume the same chat, workspace and permissions to answer a prompt or continue in the same shell. Idle owners expire after 30 minutes. If the supervisor exits, reconnect to the same PTY and running program. While supervised, a crashed Bash or PTY process is replaced from the last saved prompt. After a reboot, the next call starts a new Bash with the saved directory and eligible scalar variables. Programs and pending input in a dead process cannot be revived. Approved HTTP and web search calls, and MCP calls to a remote or shared server, can also finish after the CLI exits. A local server stays with the chat, so what one call did, such as opening a page, is there for the next. `Bun.sleep` and `setTimeout` let a script wait. When a worker dies, Waja checks saved results before resuming. For services that expose a compatible HTTP status URL or read-only MCP lookup, `wait` can discover the result without a per-service recovery rule. See [recovery and cancellation](waja-harness.md#6-code-mode-และ-schema) for shell result files, HTTP and MCP result lookups, safe read retries, opt-in HTTP deduplication and `/jobs resolve`. Checkpoints may include code, input and tool results. Set `code_mode.snapshots` to `false` to disable them. The examples below use the ordered form. Each child has its own permission check. A failed, blocked or unfinished step stops the sequence. Earlier successful changes remain. Reference a prior result with `{"$ref":"name"}` in a non-terminal argument. Set a step’s `format` to `json` for a whole JSON `read`, or `lines` for a `glob` or `grep` array. Select fields with a path of keys and zero-based indices. The optional `type` checks the selected JSON value. For example, this program checks the integer before running the write and returns just the revision.

```json
{
  "steps": [
    {"as":"cfg","tool":"read","args":{"path":"meta.json"},"format":"json"},
    {"as":"save","tool":"write","args":{"path":"release.txt","content":{"$ref":"cfg","path":["release","codes",0],"type":"string"}}}
  ],
  "output": {"revision":{"$ref":"cfg","path":["release","number"],"type":"integer"}}
}
```

For example, when the glob finds a single file, this program returns its first 20 lines.

```json
{
  "steps": [
    {"as": "file", "tool": "glob", "args": {"pattern": "src/**/main.rs"}},
    {"as": "source", "tool": "read", "args": {"path": {"$ref": "file"}, "limit": 20}}
  ],
  "return": ["source"]
}
```

- `fetch` in a script reads any public `https` page: `(await fetch(url)).body` is its text with the links, and `{format: "html"}` gives the HTML. It only reads, reaches nothing on this computer or in its network, and stays under the `webfetch` permission rules. Other requests and internal services need their origin in `code_mode.fetch_origins`.

## Goal verification

Choose **Goal** for the request, or run `/goal <objective>` in a terminal session. The reviewer may accept the result, identify a missing step, report a blocker, pause or wait for a specific background terminal. Waja checks that the terminal exists. Every new action goes through the usual permissions. The model can still misjudge evidence, especially if a long result was clipped or the necessary information is in an image. The reviewer sees text, not binary attachments.

A goal pauses after three consecutive reviews without progress, at 50 verification rounds or after waiting 30 minutes for a background job. A malformed verdict gets one retry. An attempted tool call from the reviewer cannot run. Stop interrupts the current turn. New requests during a goal get their own turn and invalidate the previous goal's pending verdict. A saved chat retains one unfinished goal. Opening it does not resume work automatically. Starting another goal replaces the previous one.

In a terminal session use `/goal` to see the current goal, `/goal pause` to interrupt it, `/goal resume` to continue with a fresh review budget or `/goal clear` to forget it. In desktop chat use Stop, then send `/goal resume` in **Build** to resume the last unfinished goal. Existing tool approvals for a previous turn do not carry over.

## Model prompts and handoffs

Waja adds guidance for the selected model to the outgoing system message. Switching models in one chat changes the guidance for that request only. The base prompt, project instructions and permission rules stay in effect. Models with no match keep the base prompt. A custom `prompts/system.md` disables automatic selection. You can explicitly map a deployment in `config.json`, including when using a custom prompt. A provider/model key takes precedence over the model ID alone.

```json
{
  "model_profiles": {
    "litellm/my-coding-deployment": "gpt-6.2",
    "local-assistant": "local",
    "deployment-with-custom-instructions": "none"
  }
}
```

[Profiles](../assets/prompts/models) include `gpt`, `gpt-6.2`, `gpt-astra`, `gpt-astra-6.3`, `anthropic`, `kimi`, `meta`, `meta-ember`, `trinity`, `gemini`, `qwen` and `local`. Muse Ember gets both Meta files. Override a profile in `prompts/models/<profile>.md` under a trusted config root. Use `none` to disable guidance for one model.

LiteLLM deployment `agilis-1` automatically uses the `qwen` profile with Qwen4 guidance. Set `"provider": "litellm"` and `"model": "agilis-1"`. The model ID sent to the proxy remains `agilis-1`. With a custom system prompt, opt in through `"model_profiles": {"litellm/agilis-1": "qwen"}`.

Manual and automatic compaction use the [handoff template](../assets/prompts/compaction.md). The summary covers the objective, requirements, decisions, completed, active and blocked work, next actions, files and important context. Keep the headings in order when customizing it. Waja retries a malformed handoff once, then fails without overwriting the earlier checkpoint. Running background terminal IDs come from Waja when it builds the next request. Older saved summaries remain readable.

Waja uses [goal prompts](../assets/prompts/goal), [model profiles](../assets/prompts/models) and [structured handoffs](../crates/ext/src/agent/compaction.rs).
